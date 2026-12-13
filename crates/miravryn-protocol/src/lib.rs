#![forbid(unsafe_code)]
//! Pure-Rust binary wire protocol compatible with `scrcpy 5.0.1`.

pub mod control;
pub mod device;
pub mod error;
pub mod framing;
pub mod validation;

pub use control::{ControlMsg, CopyKey, TouchPosition};
pub use device::{DeviceMsg, DeviceMsgDecode};
pub use error::ProtocolError;
pub use framing::{
    AudioCodec, CodecHeader, CodecId, DEVICE_NAME_FIELD_LEN, DeviceMeta, MAX_AUDIO_PACKET_SIZE,
    MAX_VIDEO_DIM, MAX_VIDEO_PACKET_SIZE, MediaHeader, PACKET_HEADER_LEN, PROTOCOL_COMPAT_VERSION,
    PacketFlags, PacketHeader, SessionPacket, VideoCodec,
};
pub use validation::{Scid, validate_server_arg};
