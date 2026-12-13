use std::ops::RangeInclusive;
use std::path::PathBuf;
use std::time::Duration;

use miravryn_adb::DeviceSelector;
use miravryn_media::HwDecMode;
use miravryn_media::audio::AudioOutputConfig;
use miravryn_media::recorder::{RecordFormat, RecordingConfig};
use miravryn_protocol::{AudioCodec, VideoCodec, validate_server_arg};
use miravryn_render::{RenderDriverPref, RenderFit};

use crate::control::{
    KeyboardMode, MouseBindings, MouseMode, ShortcutMods, parse_keyboard_mode, parse_mouse_bind,
    parse_mouse_mode, parse_shortcut_mods,
};
use crate::error::MiravrynError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LogVerbosity {
    Verbose,
    Debug,
    #[default]
    Info,
    Warn,
    Error,
}

impl LogVerbosity {
    pub fn as_server_arg(self) -> &'static str {
        match self {
            Self::Verbose => "verbose",
            Self::Debug => "debug",
            Self::Info => "info",
            Self::Warn => "warn",
            Self::Error => "error",
        }
    }

    pub fn parse(s: &str) -> Result<Self, MiravrynError> {
        match s.to_ascii_lowercase().as_str() {
            "verbose" => Ok(Self::Verbose),
            "debug" => Ok(Self::Debug),
            "info" => Ok(Self::Info),
            "warn" => Ok(Self::Warn),
            "error" => Ok(Self::Error),
            _ => Err(MiravrynError::Config(format!(
                "invalid verbosity '{s}' (expected verbose, debug, info, warn, or error)"
            ))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum SessionAction {
    #[default]
    MirrorVideo,
    ListEncoders,
    ListDisplays,
    ListBoth,
    ListAdvanced {
        encoders: bool,
        displays: bool,
    },
    BootstrapProbe {
        force_forward: bool,
    },
    CheckFfmpeg,
}

pub type Phase02Action = SessionAction;

#[derive(Debug, Clone)]
pub struct AudioConfig {
    pub enabled: bool,
    pub playback: bool,
    pub required: bool,
    pub source: Option<String>,
    pub codec: AudioCodec,
    pub encoder: Option<String>,
    pub bit_rate: Option<u32>,
    pub codec_options: Option<String>,
    pub buffer_ms: Option<u32>,
    pub output_buffer_ms: u32,
    pub duplicate: bool,
}

impl Default for AudioConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            playback: true,
            required: false,
            source: None,
            codec: AudioCodec::Opus,
            encoder: None,
            bit_rate: None,
            codec_options: None,
            buffer_ms: None,
            output_buffer_ms: 10,
            duplicate: false,
        }
    }
}

impl AudioConfig {
    pub fn source(&self) -> &str {
        self.source
            .as_deref()
            .unwrap_or(if self.duplicate { "playback" } else { "output" })
    }

    pub fn output(&self) -> AudioOutputConfig {
        AudioOutputConfig {
            target_ms: self.buffer_ms.unwrap_or(if self.codec == AudioCodec::Flac {
                120
            } else {
                50
            }),
            device_buffer_ms: self.output_buffer_ms,
        }
    }

    fn validate(&self) -> Result<(), MiravrynError> {
        if !matches!(
            self.source(),
            "output"
                | "playback"
                | "mic"
                | "mic-unprocessed"
                | "mic-camcorder"
                | "mic-voice-recognition"
                | "mic-voice-communication"
                | "voice-call"
                | "voice-call-uplink"
                | "voice-call-downlink"
                | "voice-performance"
        ) {
            return Err(MiravrynError::Config(format!(
                "unsupported audio source '{}'",
                self.source()
            )));
        }
        if self.duplicate && (!self.enabled || self.source() != "playback") {
            return Err(MiravrynError::Config(
                "--audio-dup requires enabled audio and --audio-source=playback".into(),
            ));
        }
        if self.required && !self.enabled {
            return Err(MiravrynError::Config(
                "--require-audio requires audio playback or recording".into(),
            ));
        }
        if self.buffer_ms.is_some_and(|value| value > 10_000)
            || !(1..=1_000).contains(&self.output_buffer_ms)
        {
            return Err(MiravrynError::Config(
                "audio buffer must be 0–10000 ms and output buffer 1–1000 ms".into(),
            ));
        }
        if self
            .bit_rate
            .is_some_and(|rate| rate == 0 || rate > i32::MAX as u32)
        {
            return Err(MiravrynError::Config(
                "audio bit rate is outside the Android encoder range".into(),
            ));
        }
        for (key, value) in [
            ("audio_encoder", &self.encoder),
            ("audio_codec_options", &self.codec_options),
        ] {
            if let Some(value) = value {
                if value.is_empty() {
                    return Err(MiravrynError::Config(format!("{key} must not be empty")));
                }
                validate_server_arg(&format!("{key}={value}"))?;
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Default)]
pub struct AdvancedConfig {
    pub server_args: Vec<String>,
    pub enumeration: Vec<String>,
    pub start_app: Option<String>,
    pub camera: bool,
    pub flex_display: bool,
    pub gamepad: String,
    pub otg: bool,
}

#[derive(Debug, Clone, Default)]
pub struct RuntimeConfig {
    /// None leaves the current ADB transport in place. An empty value requests USB-to-TCP/IP.
    pub tcpip: Option<String>,
    pub tunnel_host: Option<std::net::Ipv4Addr>,
    pub tunnel_port: Option<u16>,
    pub kill_adb_on_close: bool,
    pub disable_screensaver: bool,
    pub prefer_text: bool,
    pub raw_key_events: bool,
    pub no_key_repeat: bool,
    pub no_mouse_hover: bool,
    pub v4l2_sink: Option<PathBuf>,
    pub v4l2_buffer_ms: Option<u32>,
    pub display_orientation: miravryn_render::DisplayOrientation,
}

#[derive(Debug, Clone)]
pub struct SessionConfig {
    pub runtime: RuntimeConfig,
    pub advanced: AdvancedConfig,
    pub serial: Option<String>,
    pub select_usb: bool,
    pub select_tcpip: bool,
    pub env_android_serial: Option<String>,
    pub force_adb_forward: bool,
    pub port_range: RangeInclusive<u16>,
    pub cleanup: bool,
    pub verbosity: LogVerbosity,
    pub server_path_override: Option<PathBuf>,
    pub action: SessionAction,
    pub video: bool,
    pub audio: AudioConfig,
    pub video_playback: bool,
    pub record_path: Option<PathBuf>,
    pub record_format: Option<RecordFormat>,
    pub record_orientation: u16,
    // Phase 03 video stream / server options
    pub video_codec: VideoCodec,
    pub video_encoder: Option<String>,
    pub max_size: Option<u32>,
    pub video_bit_rate: Option<u32>,
    pub max_fps: Option<f32>,
    pub min_size_alignment: Option<u32>,
    pub video_codec_options: Option<String>,
    pub downsize_on_error: bool,
    pub ignore_video_encoder_constraints: bool,
    pub display_id: Option<u32>,
    pub video_buffer_ms: u32,
    // Phase 03 decode & GPU presentation options
    pub hwdec: HwDecMode,
    pub render_driver: RenderDriverPref,
    pub render_fit: RenderFit,
    pub no_mipmaps: bool,
    pub background_rgb: [u8; 3],
    // Phase 03 window & runtime options
    pub window_title: Option<String>,
    pub window_x: Option<i32>,
    pub window_y: Option<i32>,
    pub window_width: Option<u32>,
    pub window_height: Option<u32>,
    pub window_borderless: bool,
    pub always_on_top: bool,
    pub fullscreen: bool,
    pub window_aspect_ratio_lock: bool,
    pub no_window: bool,
    pub print_fps: bool,
    pub time_limit: Option<Duration>,
    // Phase 04 control, input, clipboard, display/power & file-drop options
    pub control: bool,
    pub keyboard_mode: String,
    pub mouse_mode: String,
    pub shortcut_mods: String,
    pub mouse_bind: String,
    pub clipboard_autosync: bool,
    pub volume_sync: bool,
    pub brightness_sync: bool,
    pub legacy_paste: bool,
    pub turn_screen_off: bool,
    pub power_on: bool,
    pub power_off_on_close: bool,
    pub stay_awake: bool,
    pub screen_off_timeout: Option<i64>,
    pub show_touches: bool,
    pub keep_active: bool,
    pub push_target: String,
}

impl Default for SessionConfig {
    fn default() -> Self {
        Self {
            runtime: RuntimeConfig::default(),
            advanced: AdvancedConfig::default(),
            serial: None,
            select_usb: false,
            select_tcpip: false,
            env_android_serial: None,
            force_adb_forward: false,
            port_range: 27183..=27199,
            cleanup: true,
            verbosity: LogVerbosity::Info,
            server_path_override: None,
            action: SessionAction::MirrorVideo,
            video: true,
            audio: AudioConfig::default(),
            video_playback: true,
            record_path: None,
            record_format: None,
            record_orientation: 0,
            video_codec: VideoCodec::H264,
            video_encoder: None,
            max_size: None,
            video_bit_rate: None,
            max_fps: None,
            min_size_alignment: None,
            video_codec_options: None,
            downsize_on_error: true,
            ignore_video_encoder_constraints: false,
            display_id: None,
            video_buffer_ms: 0,
            hwdec: HwDecMode::Auto,
            render_driver: RenderDriverPref::Auto,
            render_fit: RenderFit::Letterbox,
            no_mipmaps: false,
            background_rgb: [0, 0, 0],
            window_title: None,
            window_x: None,
            window_y: None,
            window_width: None,
            window_height: None,
            window_borderless: false,
            always_on_top: false,
            fullscreen: false,
            window_aspect_ratio_lock: true,
            no_window: false,
            print_fps: false,
            time_limit: None,
            control: true,
            keyboard_mode: "sdk".to_owned(),
            mouse_mode: "sdk".to_owned(),
            shortcut_mods: "lalt,lsuper".to_owned(),
            mouse_bind: "bhsn:++++".to_owned(),
            clipboard_autosync: true,
            volume_sync: true,
            brightness_sync: true,
            legacy_paste: false,
            turn_screen_off: false,
            power_on: true,
            power_off_on_close: false,
            stay_awake: false,
            screen_off_timeout: None,
            show_touches: false,
            keep_active: false,
            push_target: "/sdcard/Download/".to_owned(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ValidatedConfig {
    pub runtime: RuntimeConfig,
    pub advanced: AdvancedConfig,
    pub selector: DeviceSelector,
    pub prefer_reverse: bool,
    pub port_range: RangeInclusive<u16>,
    pub cleanup: bool,
    pub verbosity: LogVerbosity,
    pub server_path_override: Option<PathBuf>,
    pub action: SessionAction,
    pub video: bool,
    pub audio: AudioConfig,
    pub decode_video: bool,
    pub recording: Option<RecordingConfig>,
    pub video_codec: VideoCodec,
    pub video_encoder: Option<String>,
    pub max_size: Option<u32>,
    pub video_bit_rate: Option<u32>,
    pub max_fps: Option<f32>,
    pub min_size_alignment: Option<u32>,
    pub video_codec_options: Option<String>,
    pub downsize_on_error: bool,
    pub ignore_video_encoder_constraints: bool,
    pub display_id: Option<u32>,
    pub video_buffer_ms: u32,
    pub hwdec: HwDecMode,
    pub render_driver: RenderDriverPref,
    pub render_fit: RenderFit,
    pub no_mipmaps: bool,
    pub background_rgb: [u8; 3],
    pub window_title: Option<String>,
    pub window_x: Option<i32>,
    pub window_y: Option<i32>,
    pub window_width: Option<u32>,
    pub window_height: Option<u32>,
    pub window_borderless: bool,
    pub always_on_top: bool,
    pub fullscreen: bool,
    pub window_aspect_ratio_lock: bool,
    pub no_window: bool,
    pub print_fps: bool,
    pub time_limit: Option<Duration>,
    pub control: bool,
    pub keyboard_mode: KeyboardMode,
    pub mouse_mode: MouseMode,
    pub shortcut_mods: ShortcutMods,
    pub mouse_bindings: MouseBindings,
    pub clipboard_autosync: bool,
    pub volume_sync: bool,
    pub brightness_sync: bool,
    pub legacy_paste: bool,
    pub turn_screen_off: bool,
    pub power_on: bool,
    pub power_off_on_close: bool,
    pub stay_awake: bool,
    pub screen_off_timeout: Option<i64>,
    pub show_touches: bool,
    pub keep_active: bool,
    pub push_target: String,
}

impl SessionConfig {
    /// Validates mutual-exclusion and numeric/protocol bounds matching `scrcpy 5.0.1` (`cli.c`)
    /// before touching ADB, FFmpeg, or GPU resources.
    pub fn validate(mut self) -> Result<ValidatedConfig, MiravrynError> {
        if !self.hwdec.available_on_host() {
            return Err(MiravrynError::Config(format!(
                "--hwdec={} is unavailable on {}",
                self.hwdec.as_str(),
                std::env::consts::OS
            )));
        }
        if !self.render_driver.available_on_host() {
            return Err(MiravrynError::Config(format!(
                "render driver {:?} is unavailable on {}",
                self.render_driver,
                std::env::consts::OS
            )));
        }
        let runtime = &self.runtime;
        let explicit_tcpip = runtime
            .tcpip
            .as_ref()
            .is_some_and(|target| !target.is_empty());
        if explicit_tcpip && (self.serial.is_some() || self.select_usb || self.select_tcpip) {
            return Err(MiravrynError::Config(
                "--tcpip=<addr> conflicts with device selectors".into(),
            ));
        }
        if self.advanced.otg
            && (runtime.tcpip.is_some()
                || runtime.tunnel_host.is_some()
                || runtime.tunnel_port.is_some())
        {
            return Err(MiravrynError::Config(
                "--otg does not use ADB or a TCP/IP tunnel".into(),
            ));
        }
        if runtime.prefer_text && runtime.raw_key_events {
            return Err(MiravrynError::Config(
                "--prefer-text conflicts with --raw-key-events".into(),
            ));
        }
        if runtime.v4l2_buffer_ms.is_some() && runtime.v4l2_sink.is_none() {
            return Err(MiravrynError::Config(
                "--v4l2-buffer requires --v4l2-sink".into(),
            ));
        }
        if runtime.v4l2_sink.is_some() {
            if !cfg!(target_os = "linux") {
                return Err(MiravrynError::Config(
                    "--v4l2-sink is available only on Linux".into(),
                ));
            }
            if !self.video || self.advanced.flex_display || self.advanced.otg {
                return Err(MiravrynError::Config("--v4l2-sink requires fixed-size video and conflicts with --otg and --flex-display".into()));
            }
            if !matches!(self.hwdec, HwDecMode::Auto | HwDecMode::Disabled) {
                return Err(MiravrynError::Config(
                    "--v4l2-sink requires software decoding".into(),
                ));
            }
            self.hwdec = HwDecMode::Disabled;
            self.downsize_on_error = false;
        }
        let mut selector_count = 0u8;
        if self.serial.is_some() {
            selector_count += 1;
        }
        if self.select_usb {
            selector_count += 1;
        }
        if self.select_tcpip {
            selector_count += 1;
        }
        if selector_count > 1 {
            return Err(MiravrynError::Config(
                "at most one device selector (-s/--serial, -d/--select-usb, -e/--select-tcpip) may be specified".to_owned(),
            ));
        }

        if self.port_range.start() == &0 || self.port_range.start() > self.port_range.end() {
            return Err(MiravrynError::Config(format!(
                "invalid TCP tunnel port range: {}..={}",
                self.port_range.start(),
                self.port_range.end()
            )));
        }

        if let Some(fps) = self.max_fps
            && (!fps.is_finite() || fps <= 0.0 || fps > 1000.0)
        {
            return Err(MiravrynError::Config(format!(
                "invalid --max-fps value '{fps}': must be > 0 and <= 1000"
            )));
        }

        if let Some(br) = self.video_bit_rate
            && br == 0
        {
            return Err(MiravrynError::Config(
                "--video-bit-rate must be > 0".to_owned(),
            ));
        }

        if let Some(align) = self.min_size_alignment
            && (align == 0 || align > 1024 || !align.is_multiple_of(2))
        {
            return Err(MiravrynError::Config(format!(
                "invalid --min-size-alignment '{align}': must be an even positive integer <= 1024"
            )));
        }

        if let Some(w) = self.window_width
            && w == 0
        {
            return Err(MiravrynError::Config(
                "--window-width must be > 0".to_owned(),
            ));
        }
        if let Some(h) = self.window_height
            && h == 0
        {
            return Err(MiravrynError::Config(
                "--window-height must be > 0".to_owned(),
            ));
        }

        let keyboard_mode =
            parse_keyboard_mode(&self.keyboard_mode).map_err(MiravrynError::Config)?;
        let mouse_mode = parse_mouse_mode(&self.mouse_mode).map_err(MiravrynError::Config)?;
        if keyboard_mode != KeyboardMode::Sdk
            && (runtime.prefer_text || runtime.raw_key_events || runtime.no_key_repeat)
        {
            return Err(MiravrynError::Config(
                "keyboard text and repeat options require --keyboard=sdk".into(),
            ));
        }
        if mouse_mode != MouseMode::Sdk && runtime.no_mouse_hover {
            return Err(MiravrynError::Config(
                "--no-mouse-hover requires --mouse=sdk".into(),
            ));
        }
        let aoa = keyboard_mode == KeyboardMode::Aoa
            || mouse_mode == MouseMode::Aoa
            || self.advanced.gamepad == "aoa";
        let uhid = keyboard_mode == KeyboardMode::Uhid
            || mouse_mode == MouseMode::Uhid
            || self.advanced.gamepad == "uhid";
        if self.advanced.otg {
            if !aoa
                || uhid
                || keyboard_mode == KeyboardMode::Sdk
                || mouse_mode == MouseMode::Sdk
                || self.select_tcpip
                || !self.control
                || self.record_path.is_some()
                || self.advanced.camera
                || self.turn_screen_off
                || !self.advanced.server_args.is_empty()
            {
                return Err(MiravrynError::Config(
                    "--otg requires AOA input and is incompatible with SDK/UHID, TCP/IP, recording, and Android server options".into(),
                ));
            }
        } else if matches!(self.action, SessionAction::MirrorVideo) && (aoa || uhid) {
            if !self.control || self.advanced.camera {
                return Err(MiravrynError::Config(
                    "HID requires a display control session".into(),
                ));
            }
            if cfg!(windows) && aoa {
                return Err(MiravrynError::Config(
                    "Windows supports AOA input in --otg mode only".into(),
                ));
            }
            let interactive = matches!(keyboard_mode, KeyboardMode::Uhid | KeyboardMode::Aoa)
                || matches!(mouse_mode, MouseMode::Uhid | MouseMode::Aoa);
            if interactive && (self.no_window || !self.video || !self.video_playback) {
                return Err(MiravrynError::Config(
                    "HID keyboard and mouse require a visible mirroring window".into(),
                ));
            }
        }
        let shortcut_mods =
            parse_shortcut_mods(&self.shortcut_mods).map_err(MiravrynError::Config)?;
        let mouse_bindings = parse_mouse_bind(&self.mouse_bind).map_err(MiravrynError::Config)?;

        if !self.control && self.turn_screen_off {
            return Err(MiravrynError::Config(
                "--turn-screen-off (-S) requires control channel (cannot combine with --no-control)"
                    .to_owned(),
            ));
        }

        if let Some(timeout_ms) = self.screen_off_timeout
            && timeout_ms < -1
        {
            return Err(MiravrynError::Config(format!(
                "invalid --screen-off-timeout '{timeout_ms}': must be >= 0 ms or -1"
            )));
        }

        let push_target = self.push_target.trim().to_owned();
        if push_target.is_empty()
            || !push_target.starts_with('/')
            || push_target.contains('\0')
            || push_target.split('/').any(|seg| seg == "..")
        {
            return Err(MiravrynError::Config(format!(
                "invalid --push-target '{push_target}': must be an absolute Android path without '..'"
            )));
        }

        if let Some(ref enc) = self.video_encoder {
            if enc.trim().is_empty() {
                return Err(MiravrynError::Config(
                    "--video-encoder must not be empty".to_owned(),
                ));
            }
            validate_server_arg(&format!("video_encoder={enc}"))?;
        }
        if let Some(ref opts) = self.video_codec_options {
            if opts.trim().is_empty() {
                return Err(MiravrynError::Config(
                    "--video-codec-options must not be empty".to_owned(),
                ));
            }
            validate_server_arg(&format!("video_codec_options={opts}"))?;
        }

        let selector = if let Some(serial) = self.serial {
            if serial.trim().is_empty() {
                return Err(MiravrynError::Config(
                    "--serial value must not be empty".to_owned(),
                ));
            }
            DeviceSelector::Serial(serial)
        } else if self.select_usb {
            DeviceSelector::UsbOnly
        } else if self.select_tcpip {
            DeviceSelector::TcpIpOnly
        } else if let Some(env_serial) = self.env_android_serial.filter(|s| !s.trim().is_empty()) {
            DeviceSelector::Serial(env_serial)
        } else {
            DeviceSelector::AutoSingle
        };

        let max_size = self.max_size.filter(|&v| v > 0);

        let recording = self
            .record_path
            .map(|path| {
                let format = self
                    .record_format
                    .or_else(|| RecordFormat::from_path(&path))
                    .ok_or_else(|| {
                        MiravrynError::Config(
                            "unknown recording format, specify --record-format".into(),
                        )
                    })?;
                let recording = RecordingConfig {
                    path,
                    format,
                    clockwise_degrees: self.record_orientation,
                };
                recording.validate_target()?;
                Ok::<_, MiravrynError>(recording)
            })
            .transpose()?;
        if recording.is_none() && (self.record_format.is_some() || self.record_orientation != 0) {
            return Err(MiravrynError::Config(
                "record format and orientation require --record".into(),
            ));
        }
        if !matches!(self.record_orientation, 0 | 90 | 180 | 270)
            || (!self.video && self.record_orientation != 0)
        {
            return Err(MiravrynError::Config(
                "record orientation must be 0, 90, 180 or 270 for a video recording".into(),
            ));
        }

        // Keep the Phase 03 decode-only --no-window diagnostic. Explicit no-video-playback
        // disables the decoder, and any recording-only session takes encoded packets directly.
        let decode_video = runtime.v4l2_sink.is_some()
            || self.video && self.video_playback && (!self.no_window || recording.is_none());
        let video_window = self.video && self.video_playback && !self.no_window;
        let video = self.video && (decode_video || recording.is_some());
        let mut audio = self.audio;
        audio.enabled &= audio.playback || recording.is_some();
        audio.validate()?;
        if audio.enabled && !video {
            audio.required = true;
        }
        if matches!(self.action, SessionAction::MirrorVideo)
            && !video
            && !audio.enabled
            && !self.control
        {
            return Err(MiravrynError::Config(
                "no enabled video, audio or control channel".into(),
            ));
        }
        if let Some(rec) = &recording {
            rec.format.validate(
                video.then_some(self.video_codec),
                audio.enabled.then_some(audio.codec),
            )?;
        }

        let prefer_reverse = !self.force_adb_forward
            && runtime.tunnel_host.is_none()
            && runtime.tunnel_port.is_none();
        Ok(ValidatedConfig {
            runtime: self.runtime,
            advanced: self.advanced,
            selector,
            prefer_reverse,
            port_range: self.port_range,
            cleanup: self.cleanup,
            verbosity: self.verbosity,
            server_path_override: self.server_path_override,
            action: self.action,
            video,
            decode_video,
            audio,
            recording,
            video_codec: self.video_codec,
            video_encoder: self.video_encoder,
            max_size,
            video_bit_rate: self.video_bit_rate,
            max_fps: self.max_fps,
            min_size_alignment: self.min_size_alignment,
            video_codec_options: self.video_codec_options,
            downsize_on_error: self.downsize_on_error,
            ignore_video_encoder_constraints: self.ignore_video_encoder_constraints,
            display_id: self.display_id,
            video_buffer_ms: self.video_buffer_ms,
            hwdec: self.hwdec,
            render_driver: self.render_driver,
            render_fit: self.render_fit,
            no_mipmaps: self.no_mipmaps,
            background_rgb: self.background_rgb,
            window_title: self.window_title,
            window_x: self.window_x,
            window_y: self.window_y,
            window_width: self.window_width,
            window_height: self.window_height,
            window_borderless: self.window_borderless,
            always_on_top: self.always_on_top,
            fullscreen: self.fullscreen,
            window_aspect_ratio_lock: self.window_aspect_ratio_lock,
            no_window: !video_window,
            print_fps: self.print_fps,
            time_limit: self.time_limit,
            control: self.control,
            keyboard_mode,
            mouse_mode,
            shortcut_mods,
            mouse_bindings,
            clipboard_autosync: self.clipboard_autosync,
            volume_sync: self.volume_sync,
            brightness_sync: self.brightness_sync,
            legacy_paste: self.legacy_paste,
            turn_screen_off: self.turn_screen_off,
            power_on: self.power_on && video,
            power_off_on_close: self.power_off_on_close,
            stay_awake: self.stay_awake,
            screen_off_timeout: self.screen_off_timeout,
            show_touches: self.show_touches,
            keep_active: self.keep_active,
            push_target,
        })
    }
}

/// Parses `scrcpy`-style video bitrate strings (`8000000`, `8M`, `4000K`, `8m`, `4000k`).
pub fn parse_video_bitrate(raw: &str) -> Result<u32, MiravrynError> {
    parse_bit_rate(raw, "video")
}

pub fn parse_audio_bitrate(raw: &str) -> Result<u32, MiravrynError> {
    parse_bit_rate(raw, "audio")
}

fn parse_bit_rate(raw: &str, media: &str) -> Result<u32, MiravrynError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(MiravrynError::Config(format!(
            "empty --{media}-bit-rate value"
        )));
    }
    let (digits, mul): (&str, u64) = match trimmed.as_bytes().last().copied() {
        Some(b'k' | b'K') => (&trimmed[..trimmed.len() - 1], 1_000),
        Some(b'm' | b'M') => (&trimmed[..trimmed.len() - 1], 1_000_000),
        Some(b'g' | b'G') => (&trimmed[..trimmed.len() - 1], 1_000_000_000),
        _ => (trimmed, 1),
    };
    let base: u64 = digits.parse().map_err(|_| {
        MiravrynError::Config(format!(
            "invalid --{media}-bit-rate '{raw}' (expected integer or integer with K/M suffix)"
        ))
    })?;
    let val = base.checked_mul(mul).ok_or_else(|| {
        MiravrynError::Config(format!("--{media}-bit-rate '{raw}' overflows u32"))
    })?;
    let u32_val = u32::try_from(val).map_err(|_| {
        MiravrynError::Config(format!("--{media}-bit-rate '{raw}' exceeds u32::MAX"))
    })?;
    if u32_val == 0 {
        return Err(MiravrynError::Config(format!(
            "--{media}-bit-rate must be > 0"
        )));
    }
    Ok(u32_val)
}

/// Parses `scrcpy`-style `--time-limit` values in seconds (`10`, `1.5`, `30s`).
pub fn parse_time_limit(raw: &str) -> Result<Duration, MiravrynError> {
    let trimmed = raw.trim();
    let num_str = trimmed
        .strip_suffix('s')
        .or_else(|| trimmed.strip_suffix('S'))
        .unwrap_or(trimmed);
    let secs: f64 = num_str.parse().map_err(|_| {
        MiravrynError::Config(format!(
            "invalid --time-limit '{raw}' (expected positive seconds, e.g. 15 or 1.5s)"
        ))
    })?;
    if !secs.is_finite() || secs <= 0.0 || secs > 86_400.0 * 30.0 {
        return Err(MiravrynError::Config(format!(
            "invalid --time-limit '{raw}': must be > 0"
        )));
    }
    Ok(Duration::from_secs_f64(secs))
}
