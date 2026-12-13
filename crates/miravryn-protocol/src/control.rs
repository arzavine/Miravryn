use crate::error::ProtocolError;
use crate::validation::utf8_truncation_index;

/// Maximum serialized control message size (`256 KiB`).
pub const MAX_CONTROL_MSG_SIZE: usize = 1 << 18;
/// Maximum UTF-8 byte length for `INJECT_TEXT`.
pub const INJECT_TEXT_MAX_LEN: usize = 300;
/// Maximum UTF-8 byte length for `SET_CLIPBOARD` (`262144 - 14`).
pub const CLIPBOARD_TEXT_MAX_LEN: usize = MAX_CONTROL_MSG_SIZE - 14;
/// Maximum UTF-8 byte length for `SCAN_FILE` path.
pub const SCAN_FILE_PATH_MAX_LEN: usize = 256;
/// Maximum UTF-8 byte length for `START_APP` name.
pub const START_APP_NAME_MAX_LEN: usize = 255;
/// Maximum UTF-8 byte length for `UHID_CREATE` device name.
pub const UHID_NAME_MAX_LEN: usize = 127;
/// Maximum HID input report size defined by `scrcpy 5.0.1` (`SC_HID_MAX_SIZE`).
pub const UHID_INPUT_MAX_LEN: usize = 15;

pub const POINTER_ID_MOUSE: u64 = u64::MAX;
pub const POINTER_ID_GENERIC_FINGER: u64 = u64::MAX - 1;
pub const POINTER_ID_VIRTUAL_FINGER: u64 = u64::MAX - 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum CopyKey {
    None = 0,
    Copy = 1,
    Cut = 2,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TouchPosition {
    pub x: i32,
    pub y: i32,
    pub screen_width: u16,
    pub screen_height: u16,
}

/// The 23 client-to-server control messages of `scrcpy 5.0.1` (`control_msg.h`) plus the
/// Miravryn volume/brightness extensions (types 23 and 24).
#[derive(Debug, Clone, PartialEq)]
pub enum ControlMsg {
    /// Type 0
    InjectKeycode {
        action: u8,
        keycode: u32,
        repeat: u32,
        metastate: u32,
    },
    /// Type 1
    InjectText { text: String },
    /// Type 2
    InjectTouchEvent {
        action: u8,
        pointer_id: u64,
        position: TouchPosition,
        pressure: f32,
        action_button: u32,
        buttons: u32,
    },
    /// Type 3
    InjectScrollEvent {
        position: TouchPosition,
        hscroll: f32,
        vscroll: f32,
        buttons: u32,
    },
    /// Type 4
    BackOrScreenOn { action: u8 },
    /// Type 5
    ExpandNotificationPanel,
    /// Type 6
    ExpandSettingsPanel,
    /// Type 7
    CollapsePanels,
    /// Type 8
    GetClipboard { copy_key: CopyKey },
    /// Type 9
    SetClipboard {
        sequence: u64,
        paste: bool,
        text: String,
    },
    /// Type 10
    SetDisplayPower { on: bool },
    /// Type 11
    RotateDevice,
    /// Type 12
    UhidCreate {
        id: u16,
        vendor_id: u16,
        product_id: u16,
        name: String,
        report_desc: Vec<u8>,
    },
    /// Type 13
    UhidInput { id: u16, data: Vec<u8> },
    /// Type 14
    UhidDestroy { id: u16 },
    /// Type 15
    OpenHardKeyboardSettings,
    /// Type 16
    StartApp { name: String },
    /// Type 17
    ResetVideo,
    /// Type 18
    CameraSetTorch { on: bool },
    /// Type 19
    CameraZoomIn,
    /// Type 20
    CameraZoomOut,
    /// Type 21
    ResizeDisplay { width: u16, height: u16 },
    /// Type 22
    ScanFile { path: String },
    /// Type 23 (Miravryn extension): set phone media volume, `0..=1000` per mille.
    SetVolume { permille: u16 },
    /// Type 24 (Miravryn extension): set phone screen brightness, `0..=1000` per mille.
    SetBrightness { permille: u16 },
}

impl ControlMsg {
    pub fn type_id(&self) -> u8 {
        match self {
            Self::InjectKeycode { .. } => 0,
            Self::InjectText { .. } => 1,
            Self::InjectTouchEvent { .. } => 2,
            Self::InjectScrollEvent { .. } => 3,
            Self::BackOrScreenOn { .. } => 4,
            Self::ExpandNotificationPanel => 5,
            Self::ExpandSettingsPanel => 6,
            Self::CollapsePanels => 7,
            Self::GetClipboard { .. } => 8,
            Self::SetClipboard { .. } => 9,
            Self::SetDisplayPower { .. } => 10,
            Self::RotateDevice => 11,
            Self::UhidCreate { .. } => 12,
            Self::UhidInput { .. } => 13,
            Self::UhidDestroy { .. } => 14,
            Self::OpenHardKeyboardSettings => 15,
            Self::StartApp { .. } => 16,
            Self::ResetVideo => 17,
            Self::CameraSetTorch { .. } => 18,
            Self::CameraZoomIn => 19,
            Self::CameraZoomOut => 20,
            Self::ResizeDisplay { .. } => 21,
            Self::ScanFile { .. } => 22,
            Self::SetVolume { .. } => 23,
            Self::SetBrightness { .. } => 24,
        }
    }

    /// Serializes this control message into big-endian wire bytes matching `control_msg.c`.
    pub fn serialize(&self) -> Result<Vec<u8>, ProtocolError> {
        let mut buf = Vec::with_capacity(64);
        self.serialize_into(&mut buf)?;
        Ok(buf)
    }

    pub fn serialize_into(&self, out: &mut Vec<u8>) -> Result<(), ProtocolError> {
        out.clear();
        out.push(self.type_id());
        match self {
            Self::InjectKeycode {
                action,
                keycode,
                repeat,
                metastate,
            } => {
                out.push(*action);
                out.extend_from_slice(&keycode.to_be_bytes());
                out.extend_from_slice(&repeat.to_be_bytes());
                out.extend_from_slice(&metastate.to_be_bytes());
            }
            Self::InjectText { text } => {
                let len = utf8_truncation_index(text, INJECT_TEXT_MAX_LEN);
                out.extend_from_slice(&(len as u32).to_be_bytes());
                out.extend_from_slice(&text.as_bytes()[..len]);
            }
            Self::InjectTouchEvent {
                action,
                pointer_id,
                position,
                pressure,
                action_button,
                buttons,
            } => {
                let pressure_fp = float_to_u16fp(*pressure, "pressure")?;
                out.push(*action);
                out.extend_from_slice(&pointer_id.to_be_bytes());
                write_position(out, *position);
                out.extend_from_slice(&pressure_fp.to_be_bytes());
                out.extend_from_slice(&action_button.to_be_bytes());
                out.extend_from_slice(&buttons.to_be_bytes());
            }
            Self::InjectScrollEvent {
                position,
                hscroll,
                vscroll,
                buttons,
            } => {
                if !hscroll.is_finite() || !vscroll.is_finite() {
                    return Err(ProtocolError::FixedPointOutOfRange {
                        field: "scroll",
                        value: format!("({hscroll}, {vscroll})"),
                        min: -16.0,
                        max: 16.0,
                    });
                }
                let h_norm = (*hscroll / 16.0).clamp(-1.0, 1.0);
                let v_norm = (*vscroll / 16.0).clamp(-1.0, 1.0);
                let h_fp = float_to_i16fp(h_norm);
                let v_fp = float_to_i16fp(v_norm);
                write_position(out, *position);
                out.extend_from_slice(&(h_fp as u16).to_be_bytes());
                out.extend_from_slice(&(v_fp as u16).to_be_bytes());
                out.extend_from_slice(&buttons.to_be_bytes());
            }
            Self::BackOrScreenOn { action } => {
                out.push(*action);
            }
            Self::ExpandNotificationPanel
            | Self::ExpandSettingsPanel
            | Self::CollapsePanels
            | Self::RotateDevice
            | Self::OpenHardKeyboardSettings
            | Self::ResetVideo
            | Self::CameraZoomIn
            | Self::CameraZoomOut => {}
            Self::GetClipboard { copy_key } => {
                out.push(*copy_key as u8);
            }
            Self::SetClipboard {
                sequence,
                paste,
                text,
            } => {
                let len = utf8_truncation_index(text, CLIPBOARD_TEXT_MAX_LEN);
                out.extend_from_slice(&sequence.to_be_bytes());
                out.push(u8::from(*paste));
                out.extend_from_slice(&(len as u32).to_be_bytes());
                out.extend_from_slice(&text.as_bytes()[..len]);
            }
            Self::SetDisplayPower { on } => {
                out.push(u8::from(*on));
            }
            Self::UhidCreate {
                id,
                vendor_id,
                product_id,
                name,
                report_desc,
            } => {
                let name_len = utf8_truncation_index(name, UHID_NAME_MAX_LEN);
                let max_desc = MAX_CONTROL_MSG_SIZE
                    .checked_sub(10 + name_len)
                    .ok_or(ProtocolError::IntegerOverflow)?
                    .min(u16::MAX as usize);
                if report_desc.is_empty() || report_desc.len() > max_desc {
                    return Err(ProtocolError::PayloadTooLarge {
                        field: "uhid_create.report_desc",
                        max: max_desc,
                        actual: report_desc.len(),
                    });
                }
                out.extend_from_slice(&id.to_be_bytes());
                out.extend_from_slice(&vendor_id.to_be_bytes());
                out.extend_from_slice(&product_id.to_be_bytes());
                out.push(name_len as u8);
                out.extend_from_slice(&name.as_bytes()[..name_len]);
                out.extend_from_slice(&(report_desc.len() as u16).to_be_bytes());
                out.extend_from_slice(report_desc);
            }
            Self::UhidInput { id, data } => {
                if data.len() > UHID_INPUT_MAX_LEN {
                    return Err(ProtocolError::PayloadTooLarge {
                        field: "uhid_input.data",
                        max: UHID_INPUT_MAX_LEN,
                        actual: data.len(),
                    });
                }
                out.extend_from_slice(&id.to_be_bytes());
                out.extend_from_slice(&(data.len() as u16).to_be_bytes());
                out.extend_from_slice(data);
            }
            Self::UhidDestroy { id } => {
                out.extend_from_slice(&id.to_be_bytes());
            }
            Self::StartApp { name } => {
                let len = utf8_truncation_index(name, START_APP_NAME_MAX_LEN);
                out.push(len as u8);
                out.extend_from_slice(&name.as_bytes()[..len]);
            }
            Self::CameraSetTorch { on } => {
                out.push(u8::from(*on));
            }
            Self::ResizeDisplay { width, height } => {
                out.extend_from_slice(&width.to_be_bytes());
                out.extend_from_slice(&height.to_be_bytes());
            }
            Self::ScanFile { path } => {
                let len = utf8_truncation_index(path, SCAN_FILE_PATH_MAX_LEN);
                out.extend_from_slice(&(len as u32).to_be_bytes());
                out.extend_from_slice(&path.as_bytes()[..len]);
            }
            Self::SetVolume { permille } | Self::SetBrightness { permille } => {
                out.extend_from_slice(&(*permille).min(1000).to_be_bytes());
            }
        }
        debug_assert!(out.len() <= MAX_CONTROL_MSG_SIZE);
        Ok(())
    }
}

fn write_position(out: &mut Vec<u8>, pos: TouchPosition) {
    out.extend_from_slice(&pos.x.to_be_bytes());
    out.extend_from_slice(&pos.y.to_be_bytes());
    out.extend_from_slice(&pos.screen_width.to_be_bytes());
    out.extend_from_slice(&pos.screen_height.to_be_bytes());
}

fn float_to_u16fp(f: f32, field: &'static str) -> Result<u16, ProtocolError> {
    if !f.is_finite() || !(0.0..=1.0).contains(&f) {
        return Err(ProtocolError::FixedPointOutOfRange {
            field,
            value: f.to_string(),
            min: 0.0,
            max: 1.0,
        });
    }
    let scaled = (f * 65536.0) as u32;
    Ok(scaled.min(0xffff) as u16)
}

fn float_to_i16fp(f: f32) -> i16 {
    let scaled = (f * 32768.0) as i32;
    scaled.clamp(-0x8000, 0x7fff) as i16
}
