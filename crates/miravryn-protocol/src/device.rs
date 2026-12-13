use crate::error::ProtocolError;

/// Maximum serialized device-to-client message size (`256 KiB`).
pub const MAX_DEVICE_MSG_SIZE: usize = 1 << 18;
/// Maximum UTF-8 clipboard payload length (`262144 - 5`).
pub const DEVICE_MSG_TEXT_MAX_LEN: usize = MAX_DEVICE_MSG_SIZE - 5;
/// Maximum UHID output payload length (`262144 - 5`, also bounded by `u16::MAX`).
pub const DEVICE_MSG_UHID_OUTPUT_MAX_LEN: usize = u16::MAX as usize;

/// All 3 server-to-client device messages (`scrcpy 5.0.1` `device_msg.h`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceMsg {
    /// Type 0
    Clipboard { text: String },
    /// Type 1
    AckClipboard { sequence: u64 },
    /// Type 2
    UhidOutput { id: u16, data: Vec<u8> },
    /// Type 3 (Miravryn extension): phone media volume, `0..=1000` per mille.
    Volume { permille: u16 },
    /// Type 4 (Miravryn extension): phone screen brightness, `0..=1000` per mille.
    Brightness { permille: u16 },
}

/// Incremental parsing result for fragmented TCP reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceMsgDecode {
    /// More bytes are required before this message can be decoded.
    Incomplete,
    /// A full valid message was decoded, consuming `consumed` bytes from the front of the slice.
    Complete { msg: DeviceMsg, consumed: usize },
}

impl DeviceMsg {
    pub fn type_id(&self) -> u8 {
        match self {
            Self::Clipboard { .. } => 0,
            Self::AckClipboard { .. } => 1,
            Self::UhidOutput { .. } => 2,
            Self::Volume { .. } => 3,
            Self::Brightness { .. } => 4,
        }
    }

    /// Attempts to deserialize one `DeviceMsg` from `buf`, returning `Incomplete` for fragmented frames
    /// and validating length limits strictly before allocating.
    pub fn deserialize(buf: &[u8]) -> Result<DeviceMsgDecode, ProtocolError> {
        if buf.is_empty() {
            return Ok(DeviceMsgDecode::Incomplete);
        }
        let msg_type = buf[0];
        match msg_type {
            0 => {
                if buf.len() < 5 {
                    return Ok(DeviceMsgDecode::Incomplete);
                }
                let text_len_u32 = u32::from_be_bytes([buf[1], buf[2], buf[3], buf[4]]);
                let text_len = text_len_u32 as usize;
                if text_len > DEVICE_MSG_TEXT_MAX_LEN {
                    return Err(ProtocolError::PayloadTooLarge {
                        field: "device_msg.clipboard.text",
                        max: DEVICE_MSG_TEXT_MAX_LEN,
                        actual: text_len,
                    });
                }
                let total = 5usize
                    .checked_add(text_len)
                    .ok_or(ProtocolError::IntegerOverflow)?;
                if buf.len() < total {
                    return Ok(DeviceMsgDecode::Incomplete);
                }
                let text = std::str::from_utf8(&buf[5..total])
                    .map_err(|_| ProtocolError::InvalidUtf8 {
                        field: "device_msg.clipboard.text",
                    })?
                    .to_owned();
                Ok(DeviceMsgDecode::Complete {
                    msg: Self::Clipboard { text },
                    consumed: total,
                })
            }
            1 => {
                if buf.len() < 9 {
                    return Ok(DeviceMsgDecode::Incomplete);
                }
                let sequence = u64::from_be_bytes([
                    buf[1], buf[2], buf[3], buf[4], buf[5], buf[6], buf[7], buf[8],
                ]);
                Ok(DeviceMsgDecode::Complete {
                    msg: Self::AckClipboard { sequence },
                    consumed: 9,
                })
            }
            2 => {
                if buf.len() < 5 {
                    return Ok(DeviceMsgDecode::Incomplete);
                }
                let id = u16::from_be_bytes([buf[1], buf[2]]);
                let size = u16::from_be_bytes([buf[3], buf[4]]) as usize;
                let total = 5usize
                    .checked_add(size)
                    .ok_or(ProtocolError::IntegerOverflow)?;
                if total > MAX_DEVICE_MSG_SIZE {
                    return Err(ProtocolError::PayloadTooLarge {
                        field: "device_msg.uhid_output.data",
                        max: DEVICE_MSG_UHID_OUTPUT_MAX_LEN,
                        actual: size,
                    });
                }
                if buf.len() < total {
                    return Ok(DeviceMsgDecode::Incomplete);
                }
                Ok(DeviceMsgDecode::Complete {
                    msg: Self::UhidOutput {
                        id,
                        data: buf[5..total].to_vec(),
                    },
                    consumed: total,
                })
            }
            3 | 4 => {
                if buf.len() < 3 {
                    return Ok(DeviceMsgDecode::Incomplete);
                }
                let permille = u16::from_be_bytes([buf[1], buf[2]]).min(1000);
                let msg = if msg_type == 3 {
                    Self::Volume { permille }
                } else {
                    Self::Brightness { permille }
                };
                Ok(DeviceMsgDecode::Complete { msg, consumed: 3 })
            }
            other => Err(ProtocolError::UnknownDeviceMsgType(other)),
        }
    }

    pub fn serialize(&self) -> Result<Vec<u8>, ProtocolError> {
        let mut out = Vec::new();
        out.push(self.type_id());
        match self {
            Self::Clipboard { text } => {
                if text.len() > DEVICE_MSG_TEXT_MAX_LEN {
                    return Err(ProtocolError::PayloadTooLarge {
                        field: "device_msg.clipboard.text",
                        max: DEVICE_MSG_TEXT_MAX_LEN,
                        actual: text.len(),
                    });
                }
                out.extend_from_slice(&(text.len() as u32).to_be_bytes());
                out.extend_from_slice(text.as_bytes());
            }
            Self::AckClipboard { sequence } => {
                out.extend_from_slice(&sequence.to_be_bytes());
            }
            Self::UhidOutput { id, data } => {
                if data.len() > DEVICE_MSG_UHID_OUTPUT_MAX_LEN {
                    return Err(ProtocolError::PayloadTooLarge {
                        field: "device_msg.uhid_output.data",
                        max: DEVICE_MSG_UHID_OUTPUT_MAX_LEN,
                        actual: data.len(),
                    });
                }
                out.extend_from_slice(&id.to_be_bytes());
                out.extend_from_slice(&(data.len() as u16).to_be_bytes());
                out.extend_from_slice(data);
            }
            Self::Volume { permille } | Self::Brightness { permille } => {
                out.extend_from_slice(&(*permille).min(1000).to_be_bytes());
            }
        }
        Ok(out)
    }
}
