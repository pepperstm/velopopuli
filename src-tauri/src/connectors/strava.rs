//! Strava: OAuth through the system browser and a loopback listener, and FIT upload.
//!
//! Strava requires every API application to have its own client ID/secret, and a
//! secret can't be shipped in an open-source binary. Each user registers a free
//! app at https://www.strava.com/settings/api with callback domain "localhost".
//!
//! Implements every part of [`Connector`]: link, unlink, upload, the rider's recent
//! rides and their tracks for ghosts, and segments near a route.

use std::collections::BTreeMap;
use std::time::Duration;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use velopopuli_core::types::UploadRecord;

use super::{
    field, AuthKind, ConfigField, Connector, ConnectorInfo, ConnectorStatus, Ctx, FieldKind, OpenBrowser, RemoteRide, RemoteRoute, RemoteSegment, RidePage, RideTrack, RouteList, SetupStep,
    UploadRequest,
};
use crate::now_ms;
use velopopuli_core::segments::decode_polyline;

/// The connector id, and the keychain entry name the tokens have always been kept under.
pub const ID: &str = "strava";
/// The loopback port the sign-in redirect comes back to. Any free port would do: Strava checks
/// only the callback domain set in the rider's own API app (localhost), not the port.
const PORT: u16 = 53682;

pub struct Strava;

#[derive(Default, Serialize, Deserialize)]
struct Creds {
    client_id: String,
    client_secret: String,
    access_token: Option<String>,
    refresh_token: Option<String>,
    expires_at: Option<u64>,
    athlete: Option<String>,
    /// The permissions granted when last connected, as Strava lists them ("read,activity:write").
    /// None for a link made before this was kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    scope: Option<String>,
}

/// Whether a granted scope list includes reading private routes (`read_all`, not to be
/// confused with `activity:read_all`).
fn reads_private(scope: Option<&str>) -> bool {
    scope.is_some_and(|s| s.split(',').any(|p| p.trim() == "read_all"))
}

fn load(ctx: &Ctx) -> Creds {
    ctx.load_creds(ID)
}

fn save(ctx: &Ctx, creds: &Creds) -> Result<(), String> {
    ctx.save_creds(ID, creds)
}

fn to_status(c: &Creds) -> ConnectorStatus {
    ConnectorStatus {
        id: ID,
        configured: !c.client_id.is_empty() && !c.client_secret.is_empty(),
        connected: c.refresh_token.is_some(),
        account: c.athlete.clone().unwrap_or_default(),
        fields: BTreeMap::from([("clientId", c.client_id.clone())]),
    }
}

#[async_trait]
impl Connector for Strava {
    fn info(&self) -> ConnectorInfo {
        ConnectorInfo {
            id: ID,
            name: "Strava",
            description: "Rides upload as Virtual Rides with power, heart rate and the route map.",
            auth: AuthKind::OAuth,
            fields: vec![
                ConfigField { key: "clientId", label: "Client ID", hint: "", kind: FieldKind::Text },
                ConfigField { key: "clientSecret", label: "Client secret", hint: "", kind: FieldKind::Secret },
            ],
            setup: vec![
                SetupStep { text: "Strava gives every app its own key, and an open-source app can't ship one — so you create a free personal key once (about a minute).", link: None },
                SetupStep { text: "Open strava.com/settings/api and create an application (any name and website).", link: Some("https://www.strava.com/settings/api") },
                SetupStep { text: "Set \"Authorization Callback Domain\" to localhost.", link: None },
                SetupStep { text: "Paste the Client ID and Client Secret below, then connect.", link: None },
            ],
        }
    }

    fn status(&self, ctx: &Ctx) -> ConnectorStatus {
        to_status(&load(ctx))
    }

    fn configure(&self, ctx: &Ctx, fields: &BTreeMap<String, String>) -> Result<ConnectorStatus, String> {
        let prev = load(ctx);
        let client_secret = field(fields, "clientSecret");
        let secret = if client_secret.is_empty() { prev.client_secret } else { client_secret };
        let next = Creds { client_id: field(fields, "clientId"), client_secret: secret, ..Default::default() };
        save(ctx, &next)?;
        Ok(to_status(&next))
    }

    async fn connect(&self, ctx: &Ctx, open_browser: OpenBrowser) -> Result<ConnectorStatus, String> {
        connect(ctx, open_browser).await
    }

    async fn disconnect(&self, ctx: &Ctx) -> Result<ConnectorStatus, String> {
        let creds = load(ctx);
        if let Some(token) = &creds.access_token {
            let _ = ctx.http.post("https://www.strava.com/oauth/deauthorize").bearer_auth(token).send().await;
        }
        let next = Creds { client_id: creds.client_id, client_secret: creds.client_secret, ..Default::default() };
        save(ctx, &next)?;
        Ok(to_status(&next))
    }

    async fn upload(&self, ctx: &Ctx, req: &UploadRequest) -> Result<UploadRecord, String> {
        let id = upload(ctx, req).await?;
        Ok(UploadRecord { uploaded_at: now_ms(), reference: Some(id.to_string()), url: Some(format!("https://www.strava.com/activities/{id}")), message: None })
    }

    fn lists_rides(&self) -> bool {
        true
    }

    async fn recent_rides(&self, ctx: &Ctx, page: u32) -> Result<RidePage, String> {
        recent_rides(ctx, page).await
    }

    async fn ride_track(&self, ctx: &Ctx, id: &str) -> Result<RideTrack, String> {
        let id: u64 = id.parse().map_err(|_| "Not a Strava activity id.".to_string())?;
        activity_track(ctx, id).await
    }

    fn finds_segments(&self) -> bool {
        true
    }

    async fn segments_near(&self, ctx: &Ctx, boxes: &[[f64; 4]]) -> Result<Vec<RemoteSegment>, String> {
        segments_near(ctx, boxes).await
    }

    fn lists_routes(&self) -> bool {
        true
    }

    async fn saved_routes(&self, ctx: &Ctx) -> Result<RouteList, String> {
        saved_routes(ctx).await
    }

    async fn route_gpx(&self, ctx: &Ctx, id: &str) -> Result<String, String> {
        // It goes into the request path, so digits only.
        if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
            return Err("Not a Strava route id.".into());
        }
        route_gpx(ctx, id).await
    }
}

async fn token_request(http: &reqwest::Client, form: &[(&str, &str)]) -> Result<serde_json::Value, String> {
    let res = http.post("https://www.strava.com/oauth/token").form(form).send().await.map_err(|e| format!("Could not reach Strava: {e}"))?;
    let status = res.status();
    let json: serde_json::Value = res.json().await.unwrap_or_default();
    if !status.is_success() {
        return Err(format!("Strava token request failed ({}): {}", status.as_u16(), json["message"].as_str().unwrap_or("unknown error")));
    }
    Ok(json)
}

fn apply_tokens(creds: &mut Creds, tok: &serde_json::Value) {
    creds.access_token = tok["access_token"].as_str().map(str::to_string);
    creds.refresh_token = tok["refresh_token"].as_str().map(str::to_string);
    creds.expires_at = tok["expires_at"].as_u64();
}

/// Waits for Strava's redirect on the loopback port and returns the authorization code and the
/// permissions the rider granted.
async fn await_callback(listener: TcpListener, state: &str) -> Result<(String, String), String> {
    loop {
        let (mut socket, _) = listener.accept().await.map_err(|e| e.to_string())?;
        let mut buf = vec![0u8; 8192];
        let n = socket.read(&mut buf).await.unwrap_or(0);
        let request = String::from_utf8_lossy(&buf[..n]);
        let path = request.split_whitespace().nth(1).unwrap_or("/");
        let Ok(url) = reqwest::Url::parse(&format!("http://localhost{path}")) else { continue };
        if url.path() != "/callback" {
            let _ = socket.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
            continue;
        }
        let param = |name: &str| url.query_pairs().find(|(k, _)| k == name).map(|(_, v)| v.into_owned());
        let code = param("code").filter(|_| param("state").as_deref() == Some(state));
        let scope = param("scope").unwrap_or_default();
        let granted = code.is_some() && scope.split(',').any(|p| p == "activity:write");
        let (title, detail) = if granted {
            ("VeloPopuli is connected to Strava", "You can close this tab.")
        } else if code.is_some() {
            ("Strava authorization failed", "The \u{201c}Upload your activities\u{201d} permission is required.")
        } else {
            ("Strava authorization failed", "The request was denied or invalid.")
        };
        let body = format!("<body style=\"font-family:system-ui;padding:3em;text-align:center\"><h2>{title}</h2><p>{detail}</p></body>");
        let _ = socket.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await;
        let _ = socket.shutdown().await;
        return match (granted, code) {
            (true, Some(code)) => Ok((code, scope)),
            (false, Some(_)) => Err("Upload permission was not granted.".into()),
            _ => Err("Strava authorization was denied.".into()),
        };
    }
}

/// Runs the OAuth authorization-code flow. `open_browser` is handed the URL to show the user.
async fn connect(ctx: &Ctx, open_browser: OpenBrowser) -> Result<ConnectorStatus, String> {
    let http = &ctx.http;
    let mut creds = load(ctx);
    if creds.client_id.is_empty() || creds.client_secret.is_empty() {
        return Err("Enter your Strava API client ID and secret first.".into());
    }
    let listener = TcpListener::bind(("127.0.0.1", PORT)).await.map_err(|e| format!("Could not listen for Strava's reply on port {PORT}: {e}"))?;
    let state = uuid::Uuid::new_v4().simple().to_string();
    let redirect = format!("http://localhost:{PORT}/callback");
    let auth = reqwest::Url::parse_with_params(
        "https://www.strava.com/oauth/authorize",
        &[
            ("client_id", creds.client_id.as_str()),
            ("response_type", "code"),
            ("redirect_uri", &redirect),
            // Always ask, so a link made before routes were read gets the chance to add read_all.
            ("approval_prompt", "force"),
            ("scope", "read,read_all,activity:read_all,activity:write"),
            ("state", &state),
        ],
    )
    .map_err(|e| e.to_string())?;
    open_browser(auth.as_str());

    let (code, scope) = tokio::time::timeout(Duration::from_secs(300), await_callback(listener, &state)).await.map_err(|_| "Timed out waiting for Strava authorization.".to_string())??;
    let tok = token_request(http, &[("client_id", &creds.client_id), ("client_secret", &creds.client_secret), ("code", &code), ("grant_type", "authorization_code")]).await?;
    apply_tokens(&mut creds, &tok);
    let name = [tok["athlete"]["firstname"].as_str(), tok["athlete"]["lastname"].as_str()].into_iter().flatten().collect::<Vec<_>>().join(" ");
    creds.athlete = Some(name);
    creds.scope = Some(scope);
    save(ctx, &creds)?;
    Ok(to_status(&creds))
}

async fn access_token(ctx: &Ctx) -> Result<String, String> {
    let http = &ctx.http;
    let mut creds = load(ctx);
    let refresh = creds.refresh_token.clone().ok_or("Not connected to Strava.")?;
    if let (Some(token), Some(expires)) = (&creds.access_token, creds.expires_at) {
        // Refresh two minutes early, so a token can't run out during the request it's used for.
        if expires > now_ms() / 1000 + 120 {
            return Ok(token.clone());
        }
    }
    let tok = token_request(http, &[("client_id", &creds.client_id), ("client_secret", &creds.client_secret), ("grant_type", "refresh_token"), ("refresh_token", &refresh)]).await?;
    apply_tokens(&mut creds, &tok);
    save(ctx, &creds)?;
    creds.access_token.ok_or_else(|| "Strava did not return an access token.".into())
}

/// Uploads a FIT file and waits for Strava to process it. Resolves to the new activity ID.
async fn upload(ctx: &Ctx, req: &UploadRequest) -> Result<u64, String> {
    let http = &ctx.http;
    let token = access_token(ctx).await?;
    let file_name = req.file.file_name().and_then(|n| n.to_str()).unwrap_or("ride.fit").to_string();
    let bytes = tokio::task::spawn_blocking({
        let file = req.file.clone();
        move || std::fs::read(file)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| format!("Could not read the ride file: {e}"))?;
    let form = reqwest::multipart::Form::new()
        .part("file", reqwest::multipart::Part::bytes(bytes).file_name(file_name.clone()))
        .text("data_type", "fit")
        .text("name", req.name.clone())
        .text("description", req.description.clone())
        .text("sport_type", "VirtualRide")
        .text("external_id", file_name);

    let res = http.post("https://www.strava.com/api/v3/uploads").bearer_auth(&token).multipart(form).send().await.map_err(|e| format!("Could not reach Strava: {e}"))?;
    let status = res.status();
    let mut json: serde_json::Value = res.json().await.unwrap_or_default();
    if !status.is_success() {
        let reason = json["error"].as_str().or(json["message"].as_str()).unwrap_or("unknown error");
        return Err(format!("Strava upload failed ({}): {reason}", status.as_u16()));
    }
    for _ in 0..30 {
        if let Some(e) = json["error"].as_str() {
            return Err(format!("Strava rejected the file: {e}"));
        }
        if let Some(id) = json["activity_id"].as_u64() {
            return Ok(id);
        }
        // Strava processes an upload in the background; poll for up to a minute (a judgement call).
        tokio::time::sleep(Duration::from_secs(2)).await;
        let Some(upload_id) = json["id"].as_u64() else { break };
        if let Ok(poll) = http.get(format!("https://www.strava.com/api/v3/uploads/{upload_id}")).bearer_auth(&token).send().await {
            json = poll.json().await.unwrap_or(json);
        }
    }
    Err("Strava is still processing the upload — check your Strava feed in a minute.".into())
}

async fn get_json(http: &reqwest::Client, token: &str, url: &str) -> Result<serde_json::Value, String> {
    let res = http.get(url).bearer_auth(token).send().await.map_err(|e| format!("Could not reach Strava: {e}"))?;
    let status = res.status();
    let json: serde_json::Value = res.json().await.unwrap_or_default();
    match status.as_u16() {
        200..=299 => Ok(json),
        401 | 403 => Err("Strava refused: reconnect Strava in Settings so VeloPopuli may read your activities and segments.".into()),
        429 => Err("Strava's rate limit was reached — try again in 15 minutes.".into()),
        code => Err(format!("Strava request failed ({code}): {}", json["message"].as_str().unwrap_or("unknown error"))),
    }
}

/// Segments Strava suggests in each part of the route, plus the rider's starred segments.
/// `boxes` are `[south, west, north, east]` areas covering the route; the explore call
/// returns at most ten segments per area.
async fn segments_near(ctx: &Ctx, boxes: &[[f64; 4]]) -> Result<Vec<RemoteSegment>, String> {
    let http = &ctx.http;
    let token = access_token(ctx).await?;
    let mut found: Vec<RemoteSegment> = Vec::new();
    let mut push = |v: &serde_json::Value| {
        let Some(id) = v["id"].as_u64() else { return };
        if found.iter().any(|f| f.id == id.to_string()) {
            return;
        }
        let points = decode_polyline(v["points"].as_str().or(v["map"]["polyline"].as_str()).unwrap_or(""));
        if points.is_empty() {
            return;
        }
        found.push(RemoteSegment {
            id: id.to_string(),
            name: v["name"].as_str().unwrap_or("Segment").trim().to_string(),
            points,
            distance: v["distance"].as_f64().unwrap_or(0.0),
            avg_grade: v["avg_grade"].as_f64().or(v["average_grade"].as_f64()).unwrap_or(0.0) / 100.0,
            record: None,
        });
    };
    for b in boxes {
        let url = format!("https://www.strava.com/api/v3/segments/explore?bounds={:.5},{:.5},{:.5},{:.5}&activity_type=riding", b[0], b[1], b[2], b[3]);
        let json = get_json(http, &token, &url).await?;
        json["segments"].as_array().into_iter().flatten().for_each(&mut push);
    }
    let starred = get_json(http, &token, "https://www.strava.com/api/v3/segments/starred?per_page=200").await?;
    starred.as_array().into_iter().flatten().for_each(&mut push);
    Ok(found)
}

/// Activities per page; Strava allows up to 200.
const PAGE_SIZE: usize = 100;

/// One page of the rider's rides with GPS, for picking one to race as a ghost.
async fn recent_rides(ctx: &Ctx, page: u32) -> Result<RidePage, String> {
    let http = &ctx.http;
    let token = access_token(ctx).await?;
    let json = get_json(http, &token, &format!("https://www.strava.com/api/v3/athlete/activities?per_page={PAGE_SIZE}&page={page}")).await?;
    let all = json.as_array().cloned().unwrap_or_default();
    let rides = all
        .iter()
        .filter(|a| a["type"].as_str().is_some_and(|t| t.contains("Ride")) && a["start_latlng"].as_array().is_some_and(|l| !l.is_empty()))
        .filter_map(|a| {
            Some(RemoteRide {
                id: a["id"].as_u64()?.to_string(),
                name: a["name"].as_str().unwrap_or("Ride").to_string(),
                start: a["start_date_local"].as_str().unwrap_or("").to_string(),
                distance: a["distance"].as_f64().unwrap_or(0.0),
                moving_time: a["moving_time"].as_f64().unwrap_or(0.0),
                sport: a["sport_type"].as_str().or(a["type"].as_str()).unwrap_or("").to_string(),
                outline: decode_polyline(a["map"]["summary_polyline"].as_str().unwrap_or("")),
                ..Default::default()
            })
        })
        .collect();
    // A full page of activities (rides or not) means there may be older ones.
    Ok(RidePage { rides, more: all.len() == PAGE_SIZE })
}

/// An activity's timed GPS track as `(unix seconds, lat, lon)`.
async fn activity_track(ctx: &Ctx, id: u64) -> Result<RideTrack, String> {
    let http = &ctx.http;
    let token = access_token(ctx).await?;
    let info = get_json(http, &token, &format!("https://www.strava.com/api/v3/activities/{id}")).await?;
    let start = info["start_date"].as_str().and_then(velopopuli_core::gpx::parse_iso_time).unwrap_or(0.0);
    let streams = get_json(http, &token, &format!("https://www.strava.com/api/v3/activities/{id}/streams?keys=latlng,time&key_by_type=true")).await?;
    let (Some(ll), Some(tt)) = (streams["latlng"]["data"].as_array(), streams["time"]["data"].as_array()) else {
        return Err("That activity has no GPS track.".into());
    };
    let points = ll.iter().zip(tt).filter_map(|(p, t)| Some((start + t.as_f64()?, p[0].as_f64()?, p[1].as_f64()?))).collect();
    Ok(RideTrack { name: info["name"].as_str().unwrap_or("Strava ride").to_string(), points })
}

/// Routes per page; Strava allows up to 200.
const ROUTES_PAGE: usize = 200;
/// Pages of routes to read at most.
const ROUTE_PAGES: u32 = 3;

/// The routes the rider has made or starred on Strava, starred first, newest first after that.
async fn saved_routes(ctx: &Ctx) -> Result<RouteList, String> {
    let http = &ctx.http;
    let token = access_token(ctx).await?;
    let athlete = get_json(http, &token, "https://www.strava.com/api/v3/athlete").await?;
    let athlete = athlete["id"].as_u64().ok_or("Strava didn't say which athlete you are.")?;
    let mut routes = Vec::new();
    for page in 1..=ROUTE_PAGES {
        let json = get_json(http, &token, &format!("https://www.strava.com/api/v3/athletes/{athlete}/routes?per_page={ROUTES_PAGE}&page={page}")).await?;
        let all = json.as_array().cloned().unwrap_or_default();
        routes.extend(all.iter().filter_map(parse_route));
        if all.len() < ROUTES_PAGE {
            break;
        }
    }
    routes.sort_by_key(|r| !r.starred);
    Ok(RouteList { routes, private_hidden: !reads_private(load(ctx).scope.as_deref()) })
}

/// One route from Strava's list. Its id is read from `id_str`: the number is too big for a double.
fn parse_route(v: &serde_json::Value) -> Option<RemoteRoute> {
    let id = v["id_str"].as_str().map(str::to_string).or_else(|| v["id"].as_u64().map(|n| n.to_string()))?;
    Some(RemoteRoute {
        id,
        name: v["name"].as_str().map(str::trim).filter(|n| !n.is_empty()).unwrap_or("Strava route").to_string(),
        distance: v["distance"].as_f64().unwrap_or(0.0),
        ascent: v["elevation_gain"].as_f64().unwrap_or(0.0),
        private: v["private"].as_bool().unwrap_or(false),
        starred: v["starred"].as_bool().unwrap_or(false),
    })
}

/// A route as Strava exports it: GPX with the route's line and elevation.
async fn route_gpx(ctx: &Ctx, id: &str) -> Result<String, String> {
    let token = access_token(ctx).await?;
    let res = ctx.http.get(format!("https://www.strava.com/api/v3/routes/{id}/export_gpx")).bearer_auth(&token).send().await.map_err(|e| format!("Could not reach Strava: {e}"))?;
    match res.status().as_u16() {
        200..=299 => res.text().await.map_err(|e| format!("Could not read the route from Strava: {e}")),
        401 | 403 => Err("Strava refused: this route may be private. Connect Strava again in Settings and allow VeloPopuli to read private routes.".into()),
        404 => Err("That route is no longer on Strava.".into()),
        429 => Err("Strava's rate limit was reached — try again in 15 minutes.".into()),
        code => Err(format!("Strava request failed ({code}).")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_routes_need_read_all_not_activity_read_all() {
        assert!(reads_private(Some("read,read_all,activity:read_all,activity:write")));
        assert!(!reads_private(Some("read,activity:read_all,activity:write")));
        assert!(!reads_private(None));
    }

    #[test]
    fn route_ids_are_read_as_text() {
        // Bigger than 2^53: a JavaScript number would round it.
        let v = serde_json::json!({"id": 3_344_556_677_889_900_123u64, "id_str": "3344556677889900123", "name": " Lanes loop ", "distance": 42_195.0, "elevation_gain": 610.0, "private": true, "starred": true});
        let r = parse_route(&v).unwrap();
        assert_eq!((r.id.as_str(), r.name.as_str(), r.private, r.starred), ("3344556677889900123", "Lanes loop", true, true));
        assert_eq!((r.distance, r.ascent), (42_195.0, 610.0));
        assert_eq!(parse_route(&serde_json::json!({"id": 5, "name": ""})).unwrap().name, "Strava route");
        assert!(parse_route(&serde_json::json!({"name": "no id"})).is_none());
    }
}
