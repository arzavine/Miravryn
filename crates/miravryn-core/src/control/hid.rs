//! HID reports shared by UHID and Android Open Accessory.
//! Report descriptors adapted from scrcpy 5.0.1 (Genymobile and Romain Vimont, Apache-2.0).

use std::{collections::BTreeSet, sync::Arc};

use miravryn_protocol::ControlMsg;
use winit::keyboard::KeyCode;

pub(crate) const KEYBOARD_ID: u16 = 1;
pub(crate) const MOUSE_ID: u16 = 2;
pub(crate) const FIRST_GAMEPAD_ID: u16 = 3;

pub(crate) type HidSink = Arc<dyn Fn(ControlMsg) -> bool + Send + Sync>;

// Extend the keyboard usage range to cover international physical keys.
const LAST_KEY_USAGE: u8 = 0xA4;

pub(crate) const KEYBOARD_DESCRIPTOR: &[u8] = &[
    0x05,
    0x01,
    0x09,
    0x06,
    0xA1,
    0x01,
    0x05,
    0x07,
    0x19,
    0xE0,
    0x29,
    0xE7,
    0x15,
    0x00,
    0x25,
    0x01,
    0x75,
    0x01,
    0x95,
    0x08,
    0x81,
    0x02,
    0x75,
    0x08,
    0x95,
    0x01,
    0x81,
    0x01,
    0x05,
    0x08,
    0x19,
    0x01,
    0x29,
    0x05,
    0x75,
    0x01,
    0x95,
    0x05,
    0x91,
    0x02,
    0x75,
    0x03,
    0x95,
    0x01,
    0x91,
    0x01,
    0x05,
    0x07,
    0x19,
    0x00,
    0x29,
    LAST_KEY_USAGE,
    0x15,
    0x00,
    0x26,
    LAST_KEY_USAGE,
    0x00,
    0x75,
    0x08,
    0x95,
    0x06,
    0x81,
    0x00,
    0xC0,
];

pub(crate) const MOUSE_DESCRIPTOR: &[u8] = &[
    0x05, 0x01, 0x09, 0x02, 0xA1, 0x01, 0x09, 0x01, 0xA1, 0x00, 0x05, 0x09, 0x19, 0x01, 0x29, 0x05,
    0x15, 0x00, 0x25, 0x01, 0x95, 0x05, 0x75, 0x01, 0x81, 0x02, 0x95, 0x01, 0x75, 0x03, 0x81, 0x01,
    0x05, 0x01, 0x09, 0x30, 0x09, 0x31, 0x09, 0x38, 0x15, 0x81, 0x25, 0x7F, 0x75, 0x08, 0x95, 0x03,
    0x81, 0x06, 0x05, 0x0C, 0x0A, 0x38, 0x02, 0x15, 0x81, 0x25, 0x7F, 0x75, 0x08, 0x95, 0x01, 0x81,
    0x06, 0xC0, 0xC0,
];

pub(crate) const GAMEPAD_DESCRIPTOR: &[u8] = &[
    0x05, 0x01, 0x09, 0x05, 0xA1, 0x01, 0xA1, 0x00, 0x05, 0x01, 0x09, 0x30, 0x09, 0x31, 0x09, 0x33,
    0x09, 0x34, 0x15, 0x00, 0x27, 0xFF, 0xFF, 0x00, 0x00, 0x75, 0x10, 0x95, 0x04, 0x81, 0x02, 0x05,
    0x01, 0x09, 0x32, 0x09, 0x35, 0x15, 0x00, 0x26, 0xFF, 0x7F, 0x75, 0x10, 0x95, 0x02, 0x81, 0x02,
    0x05, 0x09, 0x19, 0x01, 0x29, 0x10, 0x15, 0x00, 0x25, 0x01, 0x95, 0x10, 0x75, 0x01, 0x81, 0x02,
    0x05, 0x01, 0x09, 0x39, 0x15, 0x01, 0x25, 0x08, 0x75, 0x04, 0x95, 0x01, 0x81, 0x42, 0xC0, 0xC0,
];

pub(crate) fn create(id: u16, descriptor: &[u8], name: &str) -> ControlMsg {
    ControlMsg::UhidCreate {
        id,
        vendor_id: 0,
        product_id: 0,
        name: name.to_owned(),
        report_desc: descriptor.to_vec(),
    }
}

pub(crate) fn input(id: u16, report: &[u8]) -> ControlMsg {
    ControlMsg::UhidInput {
        id,
        data: report.to_vec(),
    }
}

#[derive(Default)]
pub(crate) struct Keyboard {
    pressed: BTreeSet<u8>,
}

impl Keyboard {
    pub(crate) fn update(&mut self, key: KeyCode, down: bool) -> Option<[u8; 8]> {
        let usage = key_usage(key)?;
        let changed = if down {
            self.pressed.insert(usage)
        } else {
            self.pressed.remove(&usage)
        };
        changed.then(|| self.report())
    }

    pub(crate) fn reset(&mut self) -> Option<[u8; 8]> {
        if self.pressed.is_empty() {
            return None;
        }
        self.pressed.clear();
        Some(self.report())
    }

    fn report(&self) -> [u8; 8] {
        let mut report = [0; 8];
        for &usage in self.pressed.range(0xe0..=0xe7) {
            report[0] |= 1 << (usage - 0xe0);
        }
        let keys = self.pressed.range(..0xe0);
        if keys.clone().count() > 6 {
            report[2..].fill(1);
        } else {
            for (slot, usage) in report[2..].iter_mut().zip(keys) {
                *slot = *usage;
            }
        }
        report
    }
}

fn key_usage(key: KeyCode) -> Option<u8> {
    use KeyCode::*;
    Some(match key {
        KeyA => 0x04,
        KeyB => 0x05,
        KeyC => 0x06,
        KeyD => 0x07,
        KeyE => 0x08,
        KeyF => 0x09,
        KeyG => 0x0a,
        KeyH => 0x0b,
        KeyI => 0x0c,
        KeyJ => 0x0d,
        KeyK => 0x0e,
        KeyL => 0x0f,
        KeyM => 0x10,
        KeyN => 0x11,
        KeyO => 0x12,
        KeyP => 0x13,
        KeyQ => 0x14,
        KeyR => 0x15,
        KeyS => 0x16,
        KeyT => 0x17,
        KeyU => 0x18,
        KeyV => 0x19,
        KeyW => 0x1a,
        KeyX => 0x1b,
        KeyY => 0x1c,
        KeyZ => 0x1d,
        Digit1 => 0x1e,
        Digit2 => 0x1f,
        Digit3 => 0x20,
        Digit4 => 0x21,
        Digit5 => 0x22,
        Digit6 => 0x23,
        Digit7 => 0x24,
        Digit8 => 0x25,
        Digit9 => 0x26,
        Digit0 => 0x27,
        Enter => 0x28,
        Escape => 0x29,
        Backspace => 0x2a,
        Tab => 0x2b,
        Space => 0x2c,
        Minus => 0x2d,
        Equal => 0x2e,
        BracketLeft => 0x2f,
        BracketRight => 0x30,
        Backslash => 0x31,
        Semicolon => 0x33,
        Quote => 0x34,
        Backquote => 0x35,
        Comma => 0x36,
        Period => 0x37,
        Slash => 0x38,
        CapsLock => 0x39,
        F1 => 0x3a,
        F2 => 0x3b,
        F3 => 0x3c,
        F4 => 0x3d,
        F5 => 0x3e,
        F6 => 0x3f,
        F7 => 0x40,
        F8 => 0x41,
        F9 => 0x42,
        F10 => 0x43,
        F11 => 0x44,
        F12 => 0x45,
        PrintScreen => 0x46,
        ScrollLock => 0x47,
        Pause => 0x48,
        Insert => 0x49,
        Home => 0x4a,
        PageUp => 0x4b,
        Delete => 0x4c,
        End => 0x4d,
        PageDown => 0x4e,
        ArrowRight => 0x4f,
        ArrowLeft => 0x50,
        ArrowDown => 0x51,
        ArrowUp => 0x52,
        NumLock => 0x53,
        NumpadDivide => 0x54,
        NumpadMultiply => 0x55,
        NumpadSubtract => 0x56,
        NumpadAdd => 0x57,
        NumpadEnter => 0x58,
        Numpad1 => 0x59,
        Numpad2 => 0x5a,
        Numpad3 => 0x5b,
        Numpad4 => 0x5c,
        Numpad5 => 0x5d,
        Numpad6 => 0x5e,
        Numpad7 => 0x5f,
        Numpad8 => 0x60,
        Numpad9 => 0x61,
        Numpad0 => 0x62,
        NumpadDecimal => 0x63,
        IntlBackslash => 0x64,
        ContextMenu => 0x65,
        Power => 0x66,
        NumpadEqual => 0x67,
        F13 => 0x68,
        F14 => 0x69,
        F15 => 0x6a,
        F16 => 0x6b,
        F17 => 0x6c,
        F18 => 0x6d,
        F19 => 0x6e,
        F20 => 0x6f,
        F21 => 0x70,
        F22 => 0x71,
        F23 => 0x72,
        F24 => 0x73,
        IntlRo => 0x87,
        KanaMode => 0x88,
        IntlYen => 0x89,
        Convert => 0x8a,
        NonConvert => 0x8b,
        Lang1 => 0x90,
        Lang2 => 0x91,
        ControlLeft => 0xe0,
        ShiftLeft => 0xe1,
        AltLeft => 0xe2,
        SuperLeft => 0xe3,
        ControlRight => 0xe4,
        ShiftRight => 0xe5,
        AltRight => 0xe6,
        SuperRight => 0xe7,
        _ => return None,
    })
}

#[derive(Default)]
pub(crate) struct Mouse {
    buttons: u8,
    motion: (f64, f64),
    scroll: (f64, f64),
}

impl Mouse {
    pub(crate) fn is_pressed(&self, mask: u8) -> bool {
        self.buttons & mask != 0
    }

    pub(crate) fn click(&mut self, button: u8, down: bool) -> [u8; 5] {
        if down {
            self.buttons |= button;
        } else {
            self.buttons &= !button;
        }
        [self.buttons, 0, 0, 0, 0]
    }

    pub(crate) fn move_by(&mut self, dx: f64, dy: f64, sink: &HidSink) {
        add_delta(&mut self.motion, dx, dy);
        while let Some((x, y)) = take_delta(&mut self.motion) {
            sink(input(MOUSE_ID, &[self.buttons, x, y, 0, 0]));
        }
    }

    pub(crate) fn scroll_by(&mut self, x: f64, y: f64, sink: &HidSink) {
        add_delta(&mut self.scroll, x, y);
        while let Some((x, y)) = take_delta(&mut self.scroll) {
            sink(input(MOUSE_ID, &[self.buttons, 0, 0, y, x]));
        }
    }

    pub(crate) fn reset(&mut self) -> bool {
        let pressed = self.buttons != 0;
        *self = Self::default();
        pressed
    }
}

fn add_delta(delta: &mut (f64, f64), x: f64, y: f64) {
    // Cap individual input events while retaining sub-pixel motion between events.
    if x.is_finite() && y.is_finite() {
        delta.0 += x.clamp(-4096.0, 4096.0);
        delta.1 += y.clamp(-4096.0, 4096.0);
    }
}

fn take_delta(delta: &mut (f64, f64)) -> Option<(u8, u8)> {
    let x = delta.0.trunc().clamp(-127.0, 127.0) as i8;
    let y = delta.1.trunc().clamp(-127.0, 127.0) as i8;
    delta.0 -= f64::from(x);
    delta.1 -= f64::from(y);
    (x != 0 || y != 0).then_some((x as u8, y as u8))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyboard_reports_preserve_modifiers_and_release() {
        assert!(KEYBOARD_DESCRIPTOR.ends_with(&[
            0x29,
            LAST_KEY_USAGE,
            0x15,
            0x00,
            0x26,
            LAST_KEY_USAGE,
            0x00,
            0x75,
            0x08,
            0x95,
            0x06,
            0x81,
            0x00,
            0xC0,
        ]));
        let mut keyboard = Keyboard::default();
        assert_eq!(
            keyboard.update(KeyCode::ControlRight, true).unwrap()[0],
            0x10
        );
        assert_eq!(
            keyboard.update(KeyCode::KeyV, true),
            Some([0x10, 0, 25, 0, 0, 0, 0, 0])
        );
        assert_eq!(keyboard.reset(), Some([0; 8]));
    }

    #[test]
    fn relative_reports_preserve_overflow_and_fraction() {
        let mut movement = (130.25, -128.5);
        assert_eq!(take_delta(&mut movement), Some((127, 129)));
        assert_eq!(take_delta(&mut movement), Some((3, 255)));
        assert_eq!(movement, (0.25, -0.5));
    }
}
