use thiserror::Error;

/// Errors emitted while validating, serializing, or parsing Miravryn/scrcpy 5.0.1 wire messages.
#[derive(Debug, Error, Clone, PartialEq)]
pub enum ProtocolError {
    #[error("unexpected EOF while reading {context}")]
    UnexpectedEof { context: &'static str },

    #[error("unsupported or invalid codec id: 0x{0:08x}")]
    UnsupportedCodec(u32),

    #[error("video session dimensions out of bounds: {width}x{height} (max {max_dim}x{max_dim})")]
    InvalidSessionDimensions {
        width: u32,
        height: u32,
        max_dim: u32,
    },

    #[error("packet payload length out of bounds: {size} bytes (max {max_size} bytes)")]
    PacketSizeOutOfBounds { size: u32, max_size: u32 },

    #[error("invalid utf-8 payload in {field}")]
    InvalidUtf8 { field: &'static str },

    #[error("control message field '{field}' exceeds max length {max} bytes (got {actual})")]
    PayloadTooLarge {
        field: &'static str,
        max: usize,
        actual: usize,
    },

    #[error("numeric overflow while computing message length or bounds")]
    IntegerOverflow,

    #[error("unknown device message type: {0}")]
    UnknownDeviceMsgType(u8),

    #[error("invalid fixed-point range for {field}: value {value} out of [{min}, {max}]")]
    FixedPointOutOfRange {
        field: &'static str,
        value: String,
        min: f32,
        max: f32,
    },

    #[error("invalid server argument '{value}': contains forbidden characters or is empty")]
    InvalidServerArg { value: String },

    #[error("invalid scid: 0x{0:08x} (must be -1 or 31-bit non-negative)")]
    InvalidScid(i64),
}
