//! Makes sure the web view offers WebGL 2, which the 3D view needs.
//!
//! On some older macOS versions (seen on Big Sur 11.7 with Safari 16.6, issue #93) the web view
//! apps get refuses every WebGL 2 context while WebGL 1 works, although Safari on the same Mac
//! draws WebGL 2. WebKit keeps WebGL 2 behind a feature switch; this logs every WebGL switch
//! and its state at launch, and turns WebGL 2 on if it is off.
//!
//! The switches are WebKit's private `WKPreferences` feature API, looked up by name at run time
//! and only called when present, so a WebKit without them is left alone.

/// Logs the web view's WebGL switches and turns WebGL (1 and 2) on where a switch for it exists.
/// `VP_WEBGL_OFF=<key>` turns that switch off instead, to check on a Mac where WebGL works that
/// changing a switch here really reaches the page (`VP_WEBGL_OFF=WebGLEnabled` should break the 3D view).
#[cfg(target_os = "macos")]
pub fn ensure_webgl2(window: &tauri::WebviewWindow) {
    let test_off = std::env::var("VP_WEBGL_OFF").ok();
    let started = window.with_webview(move |webview| {
        use objc2::rc::Retained;
        use objc2::runtime::{AnyClass, AnyObject, Bool, Sel};
        use objc2::{msg_send, sel};
        use objc2_foundation::{NSArray, NSString};

        // SAFETY: on macOS Tauri's platform webview is a live WKWebView, used here on the main thread.
        let view = webview.inner() as *mut AnyObject;
        let view: &AnyObject = unsafe { &*view };
        let config: Retained<AnyObject> = unsafe { msg_send![view, configuration] };
        let prefs: Retained<AnyObject> = unsafe { msg_send![&*config, preferences] };
        let Some(class) = AnyClass::get(c"WKPreferences") else { return crate::diag::event("3d", "no WKPreferences class") };

        let responds = |obj: &AnyObject, s: Sel| -> bool { unsafe { msg_send![obj, respondsToSelector: s] } };
        let class_obj: &AnyObject = unsafe { &*(class as *const AnyClass as *const AnyObject) };

        // Newer WebKit: _features with _isEnabledForFeature:/_setEnabled:forFeature:.
        // Older: _experimentalFeatures and _internalDebugFeatures, each with its own pair.
        // The selectors have to be literal for msg_send!, hence one arm per kind.
        let get = |kind: usize, f: &AnyObject| -> bool {
            let on: Bool = unsafe {
                match kind {
                    0 => msg_send![&*prefs, _isEnabledForFeature: f],
                    1 => msg_send![&*prefs, _isEnabledForExperimentalFeature: f],
                    _ => msg_send![&*prefs, _isEnabledForInternalDebugFeature: f],
                }
            };
            on.as_bool()
        };
        let set = |kind: usize, f: &AnyObject, on: bool| unsafe {
            let on = Bool::new(on);
            match kind {
                0 => msg_send![&*prefs, _setEnabled: on, forFeature: f],
                1 => msg_send![&*prefs, _setEnabled: on, forExperimentalFeature: f],
                _ => msg_send![&*prefs, _setEnabled: on, forInternalDebugFeature: f],
            }
        };
        let kinds = [
            (sel!(_features), sel!(_isEnabledForFeature:)),
            (sel!(_experimentalFeatures), sel!(_isEnabledForExperimentalFeature:)),
            (sel!(_internalDebugFeatures), sel!(_isEnabledForInternalDebugFeature:)),
        ];
        let mut seen = Vec::new();
        for (kind, &(list, getter)) in kinds.iter().enumerate() {
            if !responds(class_obj, list) || !responds(&prefs, getter) {
                continue;
            }
            let features: Option<Retained<NSArray<AnyObject>>> = unsafe {
                match kind {
                    0 => msg_send![class, _features],
                    1 => msg_send![class, _experimentalFeatures],
                    _ => msg_send![class, _internalDebugFeatures],
                }
            };
            let Some(features) = features else { continue };
            for feature in features.iter() {
                let key: Option<Retained<NSString>> = unsafe { msg_send![&*feature, key] };
                let Some(key) = key.map(|k| k.to_string()) else { continue };
                if !key.to_ascii_lowercase().contains("webgl") || seen.iter().any(|s: &String| s.starts_with(&format!("{key}="))) {
                    continue;
                }
                let on = get(kind, &feature);
                let mut state = if on { "on" } else { "off" }.to_string();
                let want = match test_off.as_deref() {
                    Some(off) if off == key => Some(false),
                    _ if key == "WebGLEnabled" || key == "WebGL2Enabled" => Some(true),
                    _ => None,
                };
                if let Some(want) = want {
                    if on != want {
                        let _: () = set(kind, &feature, want);
                        state = format!("{state}, turned {}", if get(kind, &feature) { "on" } else { "off" });
                    }
                }
                seen.push(format!("{key}={state}"));
            }
        }
        // Which WebKit the app got: on older macOS, Safari updates may bring a newer one than the system's.
        let webkit: String = (|| {
            let bundle_class = AnyClass::get(c"NSBundle")?;
            let id = NSString::from_str("com.apple.WebKit");
            let bundle: Option<Retained<AnyObject>> = unsafe { msg_send![bundle_class, bundleWithIdentifier: &*id] };
            let bundle = bundle?;
            let key = NSString::from_str("CFBundleVersion");
            let version: Option<Retained<AnyObject>> = unsafe { msg_send![&*bundle, objectForInfoDictionaryKey: &*key] };
            let path: Option<Retained<NSString>> = unsafe { msg_send![&*bundle, bundlePath] };
            let version = version.map(|v| unsafe { msg_send![&*v, description] }).map(|d: Retained<NSString>| d.to_string());
            Some(format!("{} at {}", version.unwrap_or_else(|| "?".into()), path.map_or_else(|| "?".into(), |p| p.to_string())))
        })()
        .unwrap_or_else(|| "unknown".into());
        crate::diag::event("3d", format!("WebKit {webkit}"));
        if seen.is_empty() {
            crate::diag::event("3d", "web view: no WebGL feature switches found");
        } else {
            crate::diag::event("3d", format!("web view WebGL switches: {}", seen.join(" ")));
        }
    });
    if let Err(e) = started {
        crate::diag::event("3d", format!("could not reach the web view's settings: {e}"));
    }
}

#[cfg(not(target_os = "macos"))]
pub fn ensure_webgl2(_: &tauri::WebviewWindow) {}
