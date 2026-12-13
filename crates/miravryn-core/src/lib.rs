//! Core session orchestration, configuration, server lifecycle, and diagnostics for Miravryn.
//!
//! Phase 03 extends the Phase 02 foundation (device discovery, native ADB transport,
//! server deployment & cleanup, `--list-encoders`/`--list-displays`, FFmpeg gate) with
//! end-to-end live Android video streaming, hardware/software FFmpeg decoding, low-latency
//! frame pacing, GPU rendering, and deterministic LIFO session teardown.

mod aoa;
mod audio_session;
pub mod config;
pub mod control;
pub mod error;
#[cfg(windows)]
pub mod host_console;
mod inhibit;
pub mod logging;
mod otg;
pub mod server_locator;
pub mod session;

pub use config::{
    AudioConfig, LogVerbosity, Phase02Action, RuntimeConfig, SessionAction, SessionConfig,
    ValidatedConfig, parse_audio_bitrate, parse_time_limit, parse_video_bitrate,
};
pub use control::{
    KeyboardMode, MouseBinding, MouseBindingSet, MouseBindings, MouseMode, ShortcutMods,
    parse_keyboard_mode, parse_mouse_bind, parse_mouse_mode, parse_shortcut_mods,
};
pub use error::{ExitCodeKind, MiravrynError};
pub use logging::init_tracing;
pub use miravryn_media::recorder::RecordFormat;
pub use miravryn_media::{ActiveDecodePath, HwDecMode};
pub use miravryn_protocol::{AudioCodec, VideoCodec, control::START_APP_NAME_MAX_LEN};
pub use miravryn_render::{
    DisplayOrientation, RenderDriverPref, RenderFit, RenderTier, parse_hex_color,
};
pub use server_locator::resolve_server_jar;
pub use session::{
    BootstrapProbeResult, EngineHandle, EnumerationOutput, SessionManager, SessionState,
    TunnelProbeMode, VideoSessionSummary,
};

pub use audio_session::SessionAudioStats;

pub use config::AdvancedConfig;
