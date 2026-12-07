//! Zwift Click V2 button frames. The controller sends a protobuf bitmap with
//! active-low buttons; the left pod can relay right-side events as well.
//! Protocol reference: zwiftboard, MIT, https://github.com/thomaschampagne/zwiftboard

use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

impl Side {
    pub fn from_manufacturer_data(data: &[u8]) -> Option<Self> {
        match data.first()? {
            0x0a => Some(Self::Right),
            0x0b => Some(Self::Left),
            _ => None,
        }
    }
}

/// Decode field 1 of a Click V2 keypad message. Ignore malformed and other frames.
pub fn bitmap(frame: &[u8]) -> Option<u32> {
    if frame.get(..2)? != [0x23, 0x08] {
        return None;
    }
    let mut value = 0u32;
    for (i, &byte) in frame[2..].iter().take(5).enumerate() {
        if i == 4 && byte > 15 {
            return None;
        }
        value |= u32::from(byte & 0x7f) << (i * 7);
        if byte & 0x80 == 0 {
            return Some(value);
        }
    }
    None
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Button {
    Left,
    Up,
    Right,
    Down,
    A,
    B,
    Y,
    Z,
    Minus,
    Plus,
}

const LEFT_BUTTONS: [(u32, Button); 5] = [(0x001, Button::Left), (0x002, Button::Up), (0x004, Button::Right), (0x008, Button::Down), (0x100, Button::Minus)];

const RIGHT_BUTTONS: [(u32, Button); 5] = [(0x010, Button::A), (0x020, Button::B), (0x040, Button::Y), (0x080, Button::Z), (0x1000, Button::Plus)];

pub struct ClickButtons {
    side: Side,
    previous: u32,
}

impl ClickButtons {
    pub fn new(side: Side) -> Self {
        Self { side, previous: u32::MAX }
    }

    /// Report only the local pod's new presses, avoiding duplicate relayed events.
    pub fn update(&mut self, frame: &[u8]) -> impl Iterator<Item = Button> + use<> {
        let newly_pressed = bitmap(frame).map_or(0, |current| {
            let pressed = self.previous & !current;
            self.previous = current;
            pressed
        });
        let buttons = match self.side {
            Side::Left => LEFT_BUTTONS,
            Side::Right => RIGHT_BUTTONS,
        };
        buttons.into_iter().filter_map(move |(mask, button)| (newly_pressed & mask != 0).then_some(button))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identify_only_click_v2_pods() {
        assert_eq!(Side::from_manufacturer_data(&[0x0a, 0x00]), Some(Side::Right));
        assert_eq!(Side::from_manufacturer_data(&[0x0b]), Some(Side::Left));
        assert_eq!(Side::from_manufacturer_data(&[0x09]), None);
        assert_eq!(Side::from_manufacturer_data(&[]), None);
    }

    #[test]
    fn decode_varint_and_reject_bad_frames() {
        assert_eq!(bitmap(&[0x23, 0x08, 0xff, 0x3f]), Some(8191));
        assert_eq!(bitmap(&[0x23, 0x08, 0xff]), None);
        assert_eq!(bitmap(&[0xff, 0x03]), None);
        assert_eq!(bitmap(&[0x23, 0x08, 0xff, 0xff, 0xff, 0xff, 0x10]), None);
    }

    #[test]
    fn each_pod_emits_its_own_new_presses_once() {
        let mut left = ClickButtons::new(Side::Left);
        let mut right = ClickButtons::new(Side::Right);
        let released = [0x23, 0x08, 0xff, 0x3f];
        let pressed = [0x23, 0x08, 0xee, 0x1d]; // Left, A, Minus and Plus.
        assert_eq!(left.update(&released).next(), None);
        assert_eq!(right.update(&released).next(), None);
        assert_eq!(left.update(&pressed).collect::<Vec<_>>(), [Button::Left, Button::Minus]);
        assert_eq!(right.update(&pressed).collect::<Vec<_>>(), [Button::A, Button::Plus]);
        assert_eq!(right.update(&[0xff, 0x03]).next(), None);
        assert_eq!(right.update(&pressed).next(), None);
        assert_eq!(right.update(&released).next(), None);
        assert_eq!(right.update(&pressed).collect::<Vec<_>>(), [Button::A, Button::Plus]);
    }

    #[test]
    fn all_buttons_have_serialized_names_for_the_ui() {
        let all_pressed = [0x23, 0x08, 0x00];
        let left = ClickButtons::new(Side::Left).update(&all_pressed).collect::<Vec<_>>();
        let right = ClickButtons::new(Side::Right).update(&all_pressed).collect::<Vec<_>>();
        assert_eq!(serde_json::to_string(&left).unwrap(), r#"["left","up","right","down","minus"]"#);
        assert_eq!(serde_json::to_string(&right).unwrap(), r#"["a","b","y","z","plus"]"#);
    }
}
