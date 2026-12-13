use std::collections::HashMap;

use miravryn_protocol::{
    ControlMsg, control::INJECT_TEXT_MAX_LEN, validation::utf8_truncation_index,
};
use winit::event::ElementState;
use winit::keyboard::{Key, KeyCode, ModifiersState, NamedKey, PhysicalKey};

pub const AKEY_EVENT_ACTION_DOWN: u8 = 0;
pub const AKEY_EVENT_ACTION_UP: u8 = 1;

// Android KeyEvent keycodes (`android/view/KeyEvent.java`).
pub const AKEYCODE_HOME: u32 = 3;
pub const AKEYCODE_BACK: u32 = 4;
pub const AKEYCODE_0: u32 = 7;
pub const AKEYCODE_1: u32 = 8;
pub const AKEYCODE_2: u32 = 9;
pub const AKEYCODE_3: u32 = 10;
pub const AKEYCODE_4: u32 = 11;
pub const AKEYCODE_5: u32 = 12;
pub const AKEYCODE_6: u32 = 13;
pub const AKEYCODE_7: u32 = 14;
pub const AKEYCODE_8: u32 = 15;
pub const AKEYCODE_9: u32 = 16;
pub const AKEYCODE_DPAD_UP: u32 = 19;
pub const AKEYCODE_DPAD_DOWN: u32 = 20;
pub const AKEYCODE_DPAD_LEFT: u32 = 21;
pub const AKEYCODE_DPAD_RIGHT: u32 = 22;
pub const AKEYCODE_DPAD_CENTER: u32 = 23;
pub const AKEYCODE_VOLUME_UP: u32 = 24;
pub const AKEYCODE_VOLUME_DOWN: u32 = 25;
pub const AKEYCODE_POWER: u32 = 26;
pub const AKEYCODE_A: u32 = 29;
pub const AKEYCODE_Z: u32 = 54;
pub const AKEYCODE_COMMA: u32 = 55;
pub const AKEYCODE_PERIOD: u32 = 56;
pub const AKEYCODE_ALT_LEFT: u32 = 57;
pub const AKEYCODE_ALT_RIGHT: u32 = 58;
pub const AKEYCODE_SHIFT_LEFT: u32 = 59;
pub const AKEYCODE_SHIFT_RIGHT: u32 = 60;
pub const AKEYCODE_TAB: u32 = 61;
pub const AKEYCODE_SPACE: u32 = 62;
pub const AKEYCODE_ENTER: u32 = 66;
pub const AKEYCODE_DEL: u32 = 67;
pub const AKEYCODE_GRAVE: u32 = 68;
pub const AKEYCODE_MINUS: u32 = 69;
pub const AKEYCODE_EQUALS: u32 = 70;
pub const AKEYCODE_LEFT_BRACKET: u32 = 71;
pub const AKEYCODE_RIGHT_BRACKET: u32 = 72;
pub const AKEYCODE_BACKSLASH: u32 = 73;
pub const AKEYCODE_SEMICOLON: u32 = 74;
pub const AKEYCODE_APOSTROPHE: u32 = 75;
pub const AKEYCODE_SLASH: u32 = 76;
pub const AKEYCODE_MENU: u32 = 82;
pub const AKEYCODE_MEDIA_PLAY_PAUSE: u32 = 85;
pub const AKEYCODE_MEDIA_NEXT: u32 = 87;
pub const AKEYCODE_MEDIA_PREVIOUS: u32 = 88;
pub const AKEYCODE_PAGE_UP: u32 = 92;
pub const AKEYCODE_PAGE_DOWN: u32 = 93;
pub const AKEYCODE_ESCAPE: u32 = 111;
pub const AKEYCODE_FORWARD_DEL: u32 = 112;
pub const AKEYCODE_CTRL_LEFT: u32 = 113;
pub const AKEYCODE_CTRL_RIGHT: u32 = 114;
pub const AKEYCODE_CAPS_LOCK: u32 = 115;
pub const AKEYCODE_SCROLL_LOCK: u32 = 116;
pub const AKEYCODE_META_LEFT: u32 = 117;
pub const AKEYCODE_META_RIGHT: u32 = 118;
pub const AKEYCODE_SYSRQ: u32 = 120;
pub const AKEYCODE_BREAK: u32 = 121;
pub const AKEYCODE_MOVE_HOME: u32 = 122;
pub const AKEYCODE_MOVE_END: u32 = 123;
pub const AKEYCODE_INSERT: u32 = 124;
pub const AKEYCODE_F1: u32 = 131;
pub const AKEYCODE_F12: u32 = 142;
pub const AKEYCODE_NUM_LOCK: u32 = 143;
pub const AKEYCODE_NUMPAD_0: u32 = 144;
pub const AKEYCODE_NUMPAD_9: u32 = 153;
pub const AKEYCODE_NUMPAD_DIVIDE: u32 = 154;
pub const AKEYCODE_NUMPAD_MULTIPLY: u32 = 155;
pub const AKEYCODE_NUMPAD_SUBTRACT: u32 = 156;
pub const AKEYCODE_NUMPAD_ADD: u32 = 157;
pub const AKEYCODE_NUMPAD_DOT: u32 = 158;
pub const AKEYCODE_NUMPAD_ENTER: u32 = 160;
pub const AKEYCODE_APP_SWITCH: u32 = 187;
pub const AKEYCODE_BRIGHTNESS_DOWN: u32 = 220;
pub const AKEYCODE_BRIGHTNESS_UP: u32 = 221;

// Android KeyEvent metastate bitmasks.
pub const AMETA_ALT_ON: u32 = 0x02;
pub const AMETA_ALT_LEFT_ON: u32 = 0x10;
pub const AMETA_ALT_RIGHT_ON: u32 = 0x20;
pub const AMETA_SHIFT_ON: u32 = 0x01;
pub const AMETA_SHIFT_LEFT_ON: u32 = 0x40;
pub const AMETA_SHIFT_RIGHT_ON: u32 = 0x80;
pub const AMETA_CTRL_ON: u32 = 0x1000;
pub const AMETA_CTRL_LEFT_ON: u32 = 0x2000;
pub const AMETA_CTRL_RIGHT_ON: u32 = 0x4000;
pub const AMETA_META_ON: u32 = 0x10000;
pub const AMETA_META_LEFT_ON: u32 = 0x20000;
pub const AMETA_META_RIGHT_ON: u32 = 0x40000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PressedKind {
    Keycode(u32),
    TextSuppressed,
}

#[derive(Debug, Default)]
pub struct KeyboardTranslator {
    pressed_physical: HashMap<KeyCode, PressedKind>,
    key_repeats: HashMap<u32, u32>,
    last_pressed_keycode: Option<u32>,
    last_pressed_meta: u32,
    prefer_text: bool,
    raw_key_events: bool,
}

impl KeyboardTranslator {
    pub fn new() -> Self {
        Self::default()
    }

    pub(crate) fn set_text_mode(&mut self, prefer_text: bool, raw_key_events: bool) {
        self.prefer_text = prefer_text;
        self.raw_key_events = raw_key_events;
    }

    pub fn modifiers_to_metastate(mods: ModifiersState) -> u32 {
        let mut meta = 0u32;
        if mods.shift_key() {
            meta |= AMETA_SHIFT_ON | AMETA_SHIFT_LEFT_ON;
        }
        if mods.alt_key() {
            meta |= AMETA_ALT_ON | AMETA_ALT_LEFT_ON;
        }
        if mods.control_key() {
            meta |= AMETA_CTRL_ON | AMETA_CTRL_LEFT_ON;
        }
        if mods.super_key() {
            meta |= AMETA_META_ON | AMETA_META_LEFT_ON;
        }
        meta
    }

    /// Converts a single `winit` key event into zero or more Android `ControlMsg` messages without
    /// emitting duplicate characters (either an `InjectKeycode` or chunked `InjectText`, never both).
    pub fn translate_key_event(
        &mut self,
        physical_key: PhysicalKey,
        logical_key: &Key,
        text: Option<&str>,
        state: ElementState,
        repeat: bool,
        mods: ModifiersState,
    ) -> Vec<ControlMsg> {
        let down = state == ElementState::Pressed;
        let metastate = Self::modifiers_to_metastate(mods);
        let ctrl_alt_super = mods.control_key() || mods.alt_key() || mods.super_key();

        let phys_code = match physical_key {
            PhysicalKey::Code(c) => Some(c),
            PhysicalKey::Unidentified(_) => None,
        };

        if !down {
            if let Some(pc) = phys_code
                && let Some(prev) = self.pressed_physical.remove(&pc)
            {
                match prev {
                    PressedKind::TextSuppressed => return Vec::new(),
                    PressedKind::Keycode(kc) => {
                        self.key_repeats.remove(&kc);
                        return vec![ControlMsg::InjectKeycode {
                            action: AKEY_EVENT_ACTION_UP,
                            keycode: kc,
                            repeat: 0,
                            metastate,
                        }];
                    }
                }
            }
            if let Some(kc) = map_key_to_android_keycode(phys_code, logical_key) {
                self.key_repeats.remove(&kc);
                return vec![ControlMsg::InjectKeycode {
                    action: AKEY_EVENT_ACTION_UP,
                    keycode: kc,
                    repeat: 0,
                    metastate,
                }];
            }
            return Vec::new();
        }

        // Key pressed (`down == true`):
        // If Ctrl/Alt/Super is NOT active and the event delivers printable Unicode text or shifted symbol
        // that isn't an unmodified simple keycode (letters/digits/space/Enter/Tab/Backspace), inject as text
        // so non-US layouts, accents, and emojis work reliably with zero double-character injection.
        if !ctrl_alt_super
            && !self.raw_key_events
            && let Some(txt) = text.filter(|s| !s.is_empty())
            && ((self.prefer_text && txt.chars().all(|c| !c.is_control()))
                || should_prefer_text_injection(phys_code, logical_key, txt, mods.shift_key()))
        {
            if let Some(pc) = phys_code {
                self.pressed_physical
                    .insert(pc, PressedKind::TextSuppressed);
            }
            return chunk_inject_text(txt);
        }

        let Some(keycode) = map_key_to_android_keycode(phys_code, logical_key) else {
            // Fallback for keys with text but no Android keycode.
            if let Some(txt) = text.filter(|s| !self.raw_key_events && !s.is_empty()) {
                if let Some(pc) = phys_code {
                    self.pressed_physical
                        .insert(pc, PressedKind::TextSuppressed);
                }
                return chunk_inject_text(txt);
            }
            return Vec::new();
        };

        if repeat
            && matches!(
                keycode,
                AKEYCODE_CTRL_LEFT
                    | AKEYCODE_CTRL_RIGHT
                    | AKEYCODE_SHIFT_LEFT
                    | AKEYCODE_SHIFT_RIGHT
                    | AKEYCODE_ALT_LEFT
                    | AKEYCODE_ALT_RIGHT
                    | AKEYCODE_META_LEFT
                    | AKEYCODE_META_RIGHT
            )
        {
            return Vec::new();
        }

        let repeat_count = if repeat {
            let entry = self.key_repeats.entry(keycode).or_insert(0);
            *entry = entry.saturating_add(1);
            *entry
        } else {
            self.key_repeats.insert(keycode, 0);
            self.last_pressed_keycode = Some(keycode);
            self.last_pressed_meta = metastate;
            0
        };

        if let Some(pc) = phys_code {
            self.pressed_physical
                .insert(pc, PressedKind::Keycode(keycode));
        }

        vec![ControlMsg::InjectKeycode {
            action: AKEY_EVENT_ACTION_DOWN,
            keycode,
            repeat: repeat_count,
            metastate,
        }]
    }

    /// Releases held `Ctrl`/`Shift` Android modifier keycodes (e.g. before multitouch pinch).
    pub fn release_modifiers(&mut self) -> Vec<ControlMsg> {
        let mut msgs = Vec::new();
        self.pressed_physical.retain(|_, kind| match kind {
            PressedKind::Keycode(kc)
                if matches!(
                    *kc,
                    AKEYCODE_CTRL_LEFT
                        | AKEYCODE_CTRL_RIGHT
                        | AKEYCODE_SHIFT_LEFT
                        | AKEYCODE_SHIFT_RIGHT
                ) =>
            {
                let kc_val = *kc;
                self.key_repeats.remove(&kc_val);
                if self.last_pressed_keycode == Some(kc_val) {
                    self.last_pressed_keycode = None;
                }
                msgs.push(ControlMsg::InjectKeycode {
                    action: AKEY_EVENT_ACTION_UP,
                    keycode: kc_val,
                    repeat: 0,
                    metastate: 0,
                });
                false
            }
            _ => true,
        });
        msgs
    }

    /// Emits `ACTION_UP` for all currently held keycodes on focus loss or session teardown.
    pub fn release_all(&mut self) -> Vec<ControlMsg> {
        let mut msgs = Vec::new();
        for (_, kind) in self.pressed_physical.drain() {
            if let PressedKind::Keycode(kc) = kind {
                msgs.push(ControlMsg::InjectKeycode {
                    action: AKEY_EVENT_ACTION_UP,
                    keycode: kc,
                    repeat: 0,
                    metastate: 0,
                });
            }
        }
        self.key_repeats.clear();
        self.last_pressed_keycode = None;
        self.last_pressed_meta = 0;
        msgs
    }
}

pub fn chunk_inject_text(text: &str) -> Vec<ControlMsg> {
    let mut out = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        let idx = utf8_truncation_index(rest, INJECT_TEXT_MAX_LEN);
        if idx == 0 {
            break;
        }
        out.push(ControlMsg::InjectText {
            text: rest[..idx].to_owned(),
        });
        rest = &rest[idx..];
    }
    out
}

fn should_prefer_text_injection(
    phys_code: Option<KeyCode>,
    logical_key: &Key,
    text: &str,
    shifted: bool,
) -> bool {
    // Control/control-like characters (\r, \n, \x08, \t, \x1b, \x7f) belong to Keycode, never InjectText.
    if text.chars().any(|c| c.is_control()) {
        return false;
    }
    if matches!(
        logical_key,
        Key::Named(
            NamedKey::Enter
                | NamedKey::Backspace
                | NamedKey::Tab
                | NamedKey::Escape
                | NamedKey::Delete
                | NamedKey::Space
        )
    ) {
        return false;
    }
    // Non-ASCII characters (Unicode, accents, CJK, emoji) must go via InjectText.
    if !text.is_ascii() {
        return true;
    }
    // Shifted punctuation (e.g. '!', '@', '#', '$', '+', '{', '?', etc.) or symbols without direct
    // unshifted keycodes work consistently across keyboard layouts when sent via InjectText.
    if text.len() == 1 {
        let ch = text.as_bytes()[0];
        if ch.is_ascii_alphabetic() || (ch.is_ascii_digit() && !shifted) {
            return false;
        }
        if shifted {
            return true;
        }
        // Unshifted punctuation that has no direct 1:1 Android keycode when layout remaps it:
        let _ = phys_code;
        return !matches!(
            ch,
            b'-' | b'=' | b'[' | b']' | b'\\' | b';' | b'\'' | b',' | b'.' | b'/' | b'`'
        );
    }
    true
}

pub fn map_key_to_android_keycode(physical: Option<KeyCode>, logical: &Key) -> Option<u32> {
    match logical {
        Key::Named(named) => match named {
            NamedKey::Enter => Some(AKEYCODE_ENTER),
            NamedKey::Tab => Some(AKEYCODE_TAB),
            NamedKey::Space => Some(AKEYCODE_SPACE),
            NamedKey::Backspace => Some(AKEYCODE_DEL),
            NamedKey::Delete => Some(AKEYCODE_FORWARD_DEL),
            NamedKey::Escape => Some(AKEYCODE_ESCAPE),
            NamedKey::ArrowUp => Some(AKEYCODE_DPAD_UP),
            NamedKey::ArrowDown => Some(AKEYCODE_DPAD_DOWN),
            NamedKey::ArrowLeft => Some(AKEYCODE_DPAD_LEFT),
            NamedKey::ArrowRight => Some(AKEYCODE_DPAD_RIGHT),
            NamedKey::Home => Some(AKEYCODE_MOVE_HOME),
            NamedKey::End => Some(AKEYCODE_MOVE_END),
            NamedKey::PageUp => Some(AKEYCODE_PAGE_UP),
            NamedKey::PageDown => Some(AKEYCODE_PAGE_DOWN),
            NamedKey::Insert => Some(AKEYCODE_INSERT),
            NamedKey::CapsLock => Some(AKEYCODE_CAPS_LOCK),
            NamedKey::NumLock => Some(AKEYCODE_NUM_LOCK),
            NamedKey::ScrollLock => Some(AKEYCODE_SCROLL_LOCK),
            NamedKey::PrintScreen => Some(AKEYCODE_SYSRQ),
            NamedKey::Pause => Some(AKEYCODE_BREAK),
            NamedKey::AudioVolumeUp => Some(AKEYCODE_VOLUME_UP),
            NamedKey::AudioVolumeDown => Some(AKEYCODE_VOLUME_DOWN),
            NamedKey::BrightnessDown => Some(AKEYCODE_BRIGHTNESS_DOWN),
            NamedKey::BrightnessUp => Some(AKEYCODE_BRIGHTNESS_UP),
            NamedKey::MediaPlayPause => Some(AKEYCODE_MEDIA_PLAY_PAUSE),
            NamedKey::MediaTrackNext => Some(AKEYCODE_MEDIA_NEXT),
            NamedKey::MediaTrackPrevious => Some(AKEYCODE_MEDIA_PREVIOUS),
            NamedKey::F1 => Some(AKEYCODE_F1),
            NamedKey::F2 => Some(AKEYCODE_F1 + 1),
            NamedKey::F3 => Some(AKEYCODE_F1 + 2),
            NamedKey::F4 => Some(AKEYCODE_F1 + 3),
            NamedKey::F5 => Some(AKEYCODE_F1 + 4),
            NamedKey::F6 => Some(AKEYCODE_F1 + 5),
            NamedKey::F7 => Some(AKEYCODE_F1 + 6),
            NamedKey::F8 => Some(AKEYCODE_F1 + 7),
            NamedKey::F9 => Some(AKEYCODE_F1 + 8),
            NamedKey::F10 => Some(AKEYCODE_F1 + 9),
            NamedKey::F11 => Some(AKEYCODE_F1 + 10),
            NamedKey::F12 => Some(AKEYCODE_F12),
            _ => map_physical_keycode(physical?),
        },
        Key::Character(s) => {
            if s.len() == 1 {
                let c = s.chars().next()?;
                if let Some(kc) = map_ascii_char_to_keycode(c) {
                    return Some(kc);
                }
            }
            map_physical_keycode(physical?)
        }
        _ => map_physical_keycode(physical?),
    }
}

fn map_ascii_char_to_keycode(c: char) -> Option<u32> {
    let lower = c.to_ascii_lowercase();
    match lower {
        'a'..='z' => Some(AKEYCODE_A + (lower as u32 - 'a' as u32)),
        '0'..='9' => Some(AKEYCODE_0 + (lower as u32 - '0' as u32)),
        ' ' => Some(AKEYCODE_SPACE),
        '-' => Some(AKEYCODE_MINUS),
        '=' => Some(AKEYCODE_EQUALS),
        '[' => Some(AKEYCODE_LEFT_BRACKET),
        ']' => Some(AKEYCODE_RIGHT_BRACKET),
        '\\' => Some(AKEYCODE_BACKSLASH),
        ';' => Some(AKEYCODE_SEMICOLON),
        '\'' => Some(AKEYCODE_APOSTROPHE),
        ',' => Some(AKEYCODE_COMMA),
        '.' => Some(AKEYCODE_PERIOD),
        '/' => Some(AKEYCODE_SLASH),
        '`' => Some(AKEYCODE_GRAVE),
        _ => None,
    }
}

pub fn map_physical_keycode(code: KeyCode) -> Option<u32> {
    match code {
        KeyCode::KeyA => Some(AKEYCODE_A),
        KeyCode::KeyB => Some(AKEYCODE_A + 1),
        KeyCode::KeyC => Some(AKEYCODE_A + 2),
        KeyCode::KeyD => Some(AKEYCODE_A + 3),
        KeyCode::KeyE => Some(AKEYCODE_A + 4),
        KeyCode::KeyF => Some(AKEYCODE_A + 5),
        KeyCode::KeyG => Some(AKEYCODE_A + 6),
        KeyCode::KeyH => Some(AKEYCODE_A + 7),
        KeyCode::KeyI => Some(AKEYCODE_A + 8),
        KeyCode::KeyJ => Some(AKEYCODE_A + 9),
        KeyCode::KeyK => Some(AKEYCODE_A + 10),
        KeyCode::KeyL => Some(AKEYCODE_A + 11),
        KeyCode::KeyM => Some(AKEYCODE_A + 12),
        KeyCode::KeyN => Some(AKEYCODE_A + 13),
        KeyCode::KeyO => Some(AKEYCODE_A + 14),
        KeyCode::KeyP => Some(AKEYCODE_A + 15),
        KeyCode::KeyQ => Some(AKEYCODE_A + 16),
        KeyCode::KeyR => Some(AKEYCODE_A + 17),
        KeyCode::KeyS => Some(AKEYCODE_A + 18),
        KeyCode::KeyT => Some(AKEYCODE_A + 19),
        KeyCode::KeyU => Some(AKEYCODE_A + 20),
        KeyCode::KeyV => Some(AKEYCODE_A + 21),
        KeyCode::KeyW => Some(AKEYCODE_A + 22),
        KeyCode::KeyX => Some(AKEYCODE_A + 23),
        KeyCode::KeyY => Some(AKEYCODE_A + 24),
        KeyCode::KeyZ => Some(AKEYCODE_Z),
        KeyCode::Digit0 => Some(AKEYCODE_0),
        KeyCode::Digit1 => Some(AKEYCODE_1),
        KeyCode::Digit2 => Some(AKEYCODE_2),
        KeyCode::Digit3 => Some(AKEYCODE_3),
        KeyCode::Digit4 => Some(AKEYCODE_4),
        KeyCode::Digit5 => Some(AKEYCODE_5),
        KeyCode::Digit6 => Some(AKEYCODE_6),
        KeyCode::Digit7 => Some(AKEYCODE_7),
        KeyCode::Digit8 => Some(AKEYCODE_8),
        KeyCode::Digit9 => Some(AKEYCODE_9),
        KeyCode::Space => Some(AKEYCODE_SPACE),
        KeyCode::Enter => Some(AKEYCODE_ENTER),
        KeyCode::Backspace => Some(AKEYCODE_DEL),
        KeyCode::Delete => Some(AKEYCODE_FORWARD_DEL),
        KeyCode::Tab => Some(AKEYCODE_TAB),
        KeyCode::Escape => Some(AKEYCODE_ESCAPE),
        KeyCode::ArrowUp => Some(AKEYCODE_DPAD_UP),
        KeyCode::ArrowDown => Some(AKEYCODE_DPAD_DOWN),
        KeyCode::ArrowLeft => Some(AKEYCODE_DPAD_LEFT),
        KeyCode::ArrowRight => Some(AKEYCODE_DPAD_RIGHT),
        KeyCode::Home => Some(AKEYCODE_MOVE_HOME),
        KeyCode::End => Some(AKEYCODE_MOVE_END),
        KeyCode::PageUp => Some(AKEYCODE_PAGE_UP),
        KeyCode::PageDown => Some(AKEYCODE_PAGE_DOWN),
        KeyCode::Insert => Some(AKEYCODE_INSERT),
        KeyCode::AltLeft => Some(AKEYCODE_ALT_LEFT),
        KeyCode::AltRight => Some(AKEYCODE_ALT_RIGHT),
        KeyCode::ShiftLeft => Some(AKEYCODE_SHIFT_LEFT),
        KeyCode::ShiftRight => Some(AKEYCODE_SHIFT_RIGHT),
        KeyCode::ControlLeft => Some(AKEYCODE_CTRL_LEFT),
        KeyCode::ControlRight => Some(AKEYCODE_CTRL_RIGHT),
        KeyCode::SuperLeft => Some(AKEYCODE_META_LEFT),
        KeyCode::SuperRight => Some(AKEYCODE_META_RIGHT),
        KeyCode::Minus => Some(AKEYCODE_MINUS),
        KeyCode::Equal => Some(AKEYCODE_EQUALS),
        KeyCode::BracketLeft => Some(AKEYCODE_LEFT_BRACKET),
        KeyCode::BracketRight => Some(AKEYCODE_RIGHT_BRACKET),
        KeyCode::Backslash => Some(AKEYCODE_BACKSLASH),
        KeyCode::Semicolon => Some(AKEYCODE_SEMICOLON),
        KeyCode::Quote => Some(AKEYCODE_APOSTROPHE),
        KeyCode::Comma => Some(AKEYCODE_COMMA),
        KeyCode::Period => Some(AKEYCODE_PERIOD),
        KeyCode::Slash => Some(AKEYCODE_SLASH),
        KeyCode::Backquote => Some(AKEYCODE_GRAVE),
        KeyCode::Numpad0 => Some(AKEYCODE_NUMPAD_0),
        KeyCode::Numpad1 => Some(AKEYCODE_NUMPAD_0 + 1),
        KeyCode::Numpad2 => Some(AKEYCODE_NUMPAD_0 + 2),
        KeyCode::Numpad3 => Some(AKEYCODE_NUMPAD_0 + 3),
        KeyCode::Numpad4 => Some(AKEYCODE_NUMPAD_0 + 4),
        KeyCode::Numpad5 => Some(AKEYCODE_NUMPAD_0 + 5),
        KeyCode::Numpad6 => Some(AKEYCODE_NUMPAD_0 + 6),
        KeyCode::Numpad7 => Some(AKEYCODE_NUMPAD_0 + 7),
        KeyCode::Numpad8 => Some(AKEYCODE_NUMPAD_0 + 8),
        KeyCode::Numpad9 => Some(AKEYCODE_NUMPAD_9),
        KeyCode::NumpadDivide => Some(AKEYCODE_NUMPAD_DIVIDE),
        KeyCode::NumpadMultiply => Some(AKEYCODE_NUMPAD_MULTIPLY),
        KeyCode::NumpadSubtract => Some(AKEYCODE_NUMPAD_SUBTRACT),
        KeyCode::NumpadAdd => Some(AKEYCODE_NUMPAD_ADD),
        KeyCode::NumpadDecimal => Some(AKEYCODE_NUMPAD_DOT),
        KeyCode::NumpadEnter => Some(AKEYCODE_NUMPAD_ENTER),
        _ => None,
    }
}
