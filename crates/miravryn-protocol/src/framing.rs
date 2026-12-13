use std::io::Read;

use crate::error::ProtocolError;

/// Compatible reference protocol version string passed as the first `app_process` server argument.
pub const PROTOCOL_COMPAT_VERSION: &str = "5.0.1";

/// Fixed-length UTF-8 null-padded device name header sent on the first connected stream socket.
pub const DEVICE_NAME_FIELD_LEN: usize = 64;

/// Fixed 12-byte packet metadata header size preceding each video/audio frame or session update.
pub const PACKET_HEADER_LEN: usize = 12;

/// Maximum permitted video packet payload size (32 MiB sanity cap against malformed allocations).
pub const MAX_VIDEO_PACKET_SIZE: u32 = 32 * 1024 * 1024;

/// Maximum permitted audio packet payload size (1 MiB sanity cap).
pub const MAX_AUDIO_PACKET_SIZE: u32 = 1024 * 1024;

/// Maximum permitted video dimension on either axis.
pub const MAX_VIDEO_DIM: u32 = 16384;

const SESSION_FLAG_BIT: u64 = 1 << 63;
const PACKET_FLAG_CONFIG: u64 = 1 << 62;
const PACKET_FLAG_KEY_FRAME: u64 = 1 << 61;
const PACKET_PTS_MASK: u64 = PACKET_FLAG_KEY_FRAME - 1;

/// Video codecs defined in `scrcpy 5.0.1` (`VideoCodec.java` / `demuxer.c`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum VideoCodec {
    H264 = 0x6832_3634,
    H265 = 0x6832_3635,
    Av1 = 0x0061_7631,
    Vp8 = 0x0076_7038,
    Vp9 = 0x0076_7039,
}

impl VideoCodec {
    pub fn as_u32(self) -> u32 {
        self as u32
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::H264 => "h264",
            Self::H265 => "h265",
            Self::Av1 => "av1",
            Self::Vp8 => "vp8",
            Self::Vp9 => "vp9",
        }
    }

    pub fn parse_cli(s: &str) -> Option<Self> {
        match s {
            "h264" => Some(Self::H264),
            "h265" => Some(Self::H265),
            "av1" => Some(Self::Av1),
            "vp8" => Some(Self::Vp8),
            "vp9" => Some(Self::Vp9),
            _ => None,
        }
    }

    pub fn from_u32(raw: u32) -> Option<Self> {
        match raw {
            0x6832_3634 => Some(Self::H264),
            0x6832_3635 => Some(Self::H265),
            0x0061_7631 => Some(Self::Av1),
            0x0076_7038 => Some(Self::Vp8),
            0x0076_7039 => Some(Self::Vp9),
            _ => None,
        }
    }
}

/// Audio codecs defined in `scrcpy 5.0.1` (`AudioCodec.java` / `demuxer.c`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum AudioCodec {
    Opus = 0x6f70_7573,
    Aac = 0x0061_6163,
    Flac = 0x666c_6163,
    Raw = 0x0072_6177,
}

impl AudioCodec {
    pub fn parse_cli(value: &str) -> Option<Self> {
        match value {
            "opus" => Some(Self::Opus),
            "aac" => Some(Self::Aac),
            "flac" => Some(Self::Flac),
            "raw" => Some(Self::Raw),
            _ => None,
        }
    }

    pub fn as_u32(self) -> u32 {
        self as u32
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Opus => "opus",
            Self::Aac => "aac",
            Self::Flac => "flac",
            Self::Raw => "raw",
        }
    }

    pub fn from_u32(raw: u32) -> Option<Self> {
        match raw {
            0x6f70_7573 => Some(Self::Opus),
            0x0061_6163 => Some(Self::Aac),
            0x666c_6163 => Some(Self::Flac),
            0x0072_6177 => Some(Self::Raw),
            _ => None,
        }
    }
}

/// Unified 4-byte stream codec header returned at stream start (`u32be`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CodecId {
    Video(VideoCodec),
    Audio(AudioCodec),
    /// Server intentionally disabled this stream (`0x0000_0000`, e.g., audio unsupported).
    Disabled,
    /// Server encountered a stream configuration error (`0x0000_0001`).
    ConfigError,
}

/// Wrapper for encoding/decoding stream codec headers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CodecHeader(pub CodecId);

impl CodecHeader {
    pub fn from_be_bytes(bytes: [u8; 4]) -> Result<CodecId, ProtocolError> {
        let raw = u32::from_be_bytes(bytes);
        match raw {
            0 => Ok(CodecId::Disabled),
            1 => Ok(CodecId::ConfigError),
            _ => {
                if let Some(v) = VideoCodec::from_u32(raw) {
                    Ok(CodecId::Video(v))
                } else if let Some(a) = AudioCodec::from_u32(raw) {
                    Ok(CodecId::Audio(a))
                } else {
                    Err(ProtocolError::UnsupportedCodec(raw))
                }
            }
        }
    }

    pub fn to_be_bytes(codec: CodecId) -> [u8; 4] {
        let raw = match codec {
            CodecId::Disabled => 0,
            CodecId::ConfigError => 1,
            CodecId::Video(v) => v.as_u32(),
            CodecId::Audio(a) => a.as_u32(),
        };
        raw.to_be_bytes()
    }

    pub fn read_from<R: Read>(reader: &mut R) -> Result<CodecId, ProtocolError> {
        let mut buf = [0u8; 4];
        reader
            .read_exact(&mut buf)
            .map_err(|_| ProtocolError::UnexpectedEof {
                context: "4-byte codec header",
            })?;
        Self::from_be_bytes(buf)
    }
}

/// 64-byte UTF-8 null-padded device name sent once by `DesktopConnection.sendDeviceMeta`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceMeta {
    pub device_name: String,
}

impl DeviceMeta {
    /// Decodes a 64-byte device metadata block, stripping trailing NUL padding.
    ///
    /// Invalid UTF-8 bytes are replaced lossily rather than failing session bootstrap.
    pub fn from_bytes(raw: &[u8; DEVICE_NAME_FIELD_LEN]) -> Self {
        let end = raw
            .iter()
            .position(|&b| b == 0)
            .unwrap_or(DEVICE_NAME_FIELD_LEN);
        let device_name = String::from_utf8_lossy(&raw[..end]).into_owned();
        Self { device_name }
    }

    /// Encodes device name into a 64-byte zero-padded UTF-8 field cleanly on a character boundary.
    pub fn to_bytes(&self) -> [u8; DEVICE_NAME_FIELD_LEN] {
        let mut out = [0u8; DEVICE_NAME_FIELD_LEN];
        let cut =
            crate::validation::utf8_truncation_index(&self.device_name, DEVICE_NAME_FIELD_LEN - 1);
        out[..cut].copy_from_slice(&self.device_name.as_bytes()[..cut]);
        out
    }
}

/// Flags embedded in the upper bits of media packet PTS headers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PacketFlags {
    pub is_config: bool,
    pub is_key_frame: bool,
}

/// Video session dimension update packet (`bit 63 == 1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionPacket {
    pub client_resized: bool,
    pub width: u32,
    pub height: u32,
}

/// Media packet frame header (`bit 63 == 0`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MediaHeader {
    pub flags: PacketFlags,
    /// Presentation timestamp in microseconds (`bits 0..=60`). Always `None` when `is_config == true`.
    pub pts_us: Option<u64>,
    /// Payload size in bytes (`>= 1` and `<= max_packet_size`).
    pub size: u32,
}

/// Parsed 12-byte stream packet header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PacketHeader {
    Session(SessionPacket),
    Media(MediaHeader),
}

impl PacketHeader {
    /// Parses a 12-byte big-endian frame/session header, validating dimensions and payload bounds
    /// strictly before any packet payload buffer allocation.
    pub fn parse(
        raw: &[u8; PACKET_HEADER_LEN],
        max_packet_size: u32,
    ) -> Result<Self, ProtocolError> {
        let top_u64 = u64::from_be_bytes([
            raw[0], raw[1], raw[2], raw[3], raw[4], raw[5], raw[6], raw[7],
        ]);
        if (top_u64 & SESSION_FLAG_BIT) != 0 {
            let flags = u32::from_be_bytes([raw[0], raw[1], raw[2], raw[3]]);
            let width = u32::from_be_bytes([raw[4], raw[5], raw[6], raw[7]]);
            let height = u32::from_be_bytes([raw[8], raw[9], raw[10], raw[11]]);
            if width == 0 || height == 0 || width > MAX_VIDEO_DIM || height > MAX_VIDEO_DIM {
                return Err(ProtocolError::InvalidSessionDimensions {
                    width,
                    height,
                    max_dim: MAX_VIDEO_DIM,
                });
            }
            return Ok(Self::Session(SessionPacket {
                client_resized: (flags & 1) != 0,
                width,
                height,
            }));
        }

        let size = u32::from_be_bytes([raw[8], raw[9], raw[10], raw[11]]);
        if size == 0 || size > max_packet_size {
            return Err(ProtocolError::PacketSizeOutOfBounds {
                size,
                max_size: max_packet_size,
            });
        }

        let is_config = (top_u64 & PACKET_FLAG_CONFIG) != 0;
        let is_key_frame = (top_u64 & PACKET_FLAG_KEY_FRAME) != 0;
        let pts_us = if is_config {
            None
        } else {
            Some(top_u64 & PACKET_PTS_MASK)
        };

        Ok(Self::Media(MediaHeader {
            flags: PacketFlags {
                is_config,
                is_key_frame,
            },
            pts_us,
            size,
        }))
    }

    pub fn to_bytes(self) -> [u8; PACKET_HEADER_LEN] {
        let mut out = [0u8; PACKET_HEADER_LEN];
        match self {
            Self::Session(s) => {
                let flags: u32 = 0x8000_0000 | u32::from(s.client_resized);
                out[0..4].copy_from_slice(&flags.to_be_bytes());
                out[4..8].copy_from_slice(&s.width.to_be_bytes());
                out[8..12].copy_from_slice(&s.height.to_be_bytes());
            }
            Self::Media(m) => {
                let mut pts_flags: u64 = 0;
                if m.flags.is_config {
                    pts_flags |= PACKET_FLAG_CONFIG;
                }
                if m.flags.is_key_frame {
                    pts_flags |= PACKET_FLAG_KEY_FRAME;
                }
                if let Some(pts) = m.pts_us {
                    pts_flags |= pts & PACKET_PTS_MASK;
                }
                out[0..8].copy_from_slice(&pts_flags.to_be_bytes());
                out[8..12].copy_from_slice(&m.size.to_be_bytes());
            }
        }
        out
    }

    /// Reads the next 12-byte packet header from `reader`.
    /// Returns `Ok(None)` on clean EOF at packet boundary (0 bytes read),
    /// or `Err(UnexpectedEof)` if EOF occurs mid-header (1..11 bytes).
    pub fn read_from<R: Read>(
        reader: &mut R,
        max_packet_size: u32,
    ) -> Result<Option<Self>, ProtocolError> {
        let mut buf = [0u8; PACKET_HEADER_LEN];
        let mut read_total = 0usize;
        while read_total < PACKET_HEADER_LEN {
            match reader.read(&mut buf[read_total..]) {
                Ok(0) => {
                    if read_total == 0 {
                        return Ok(None);
                    }
                    return Err(ProtocolError::UnexpectedEof {
                        context: "12-byte packet header",
                    });
                }
                Ok(n) => read_total += n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => {
                    return Err(ProtocolError::UnexpectedEof {
                        context: "12-byte packet header",
                    });
                }
            }
        }
        Self::parse(&buf, max_packet_size).map(Some)
    }
}
