use miravryn_adb::AdbError;
use miravryn_media::MediaError;
use miravryn_protocol::ProtocolError;
use miravryn_render::RenderError;
use thiserror::Error;

/// Exit codes matching `scrcpy 5.0.1` semantics (`0` normal, `1` start error, `2` disconnect).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum ExitCodeKind {
    Normal = 0,
    StartFailure = 1,
    DeviceDisconnected = 2,
}

#[derive(Debug, Error)]
pub enum MiravrynError {
    #[error("configuration error: {0}")]
    Config(String),

    #[error("server artifact not found: {0}")]
    ServerArtifactMissing(String),

    #[error(transparent)]
    Adb(#[from] AdbError),

    #[error(transparent)]
    Protocol(#[from] ProtocolError),

    #[error(transparent)]
    Media(#[from] MediaError),

    #[error(transparent)]
    Render(#[from] RenderError),

    #[error("device server execution failed: {0}")]
    ServerFailed(String),

    #[error("USB HID: {0}")]
    Usb(String),

    #[error("session interrupted by user")]
    Interrupted,

    #[error("device disconnected during session")]
    Disconnected,

    #[error("feature deferred beyond Phase 03: {0}")]
    DeferredFeature(&'static str),
}

impl MiravrynError {
    pub fn exit_code(&self) -> ExitCodeKind {
        match self {
            Self::Disconnected => ExitCodeKind::DeviceDisconnected,
            Self::Interrupted => ExitCodeKind::Normal,
            _ => ExitCodeKind::StartFailure,
        }
    }
}
