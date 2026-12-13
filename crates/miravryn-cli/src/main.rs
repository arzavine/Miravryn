#![forbid(unsafe_code)]

use std::ops::RangeInclusive;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{CommandFactory, Parser};
use miravryn_core::{
    AudioCodec, AudioConfig, ExitCodeKind, HwDecMode, LogVerbosity, RecordFormat, RenderDriverPref,
    RenderFit, SessionAction, SessionConfig, SessionManager, VideoCodec, init_tracing,
    parse_audio_bitrate, parse_hex_color, parse_time_limit, parse_video_bitrate,
};

#[derive(Debug, Parser)]
#[command(
    name = "miravryn",
    version = env!("CARGO_PKG_VERSION"),
    about = "Mirror, control and record Android devices",
    after_help = "Environment  ADB, ANDROID_SERIAL, MIRAVRYN_SERVER_PATH, MIRAVRYN_ICON_DIR.\n\
                  Exit codes  0 normal, 1 startup or configuration error, 2 disconnected.\n\
                  Use --manpage or --completions=SHELL to generate documentation.",
    disable_version_flag = true
)]
struct CliArgs {
    #[command(flatten, next_help_heading = "Connection, desktop and platform")]
    phase07: Phase07Args,
    #[arg(long, value_parser = ["display", "camera"], default_value = "display")]
    video_source: String,
    #[arg(long, num_args = 0..=1, require_equals = true, default_missing_value = "")]
    new_display: Option<String>,
    #[arg(short = 'x', long)]
    flex_display: bool,
    #[arg(long, value_parser = ["local", "fallback", "hide"])]
    display_ime_policy: Option<String>,
    #[arg(long)]
    no_vd_destroy_content: bool,
    #[arg(long)]
    no_vd_system_decorations: bool,
    #[arg(long)]
    capture_orientation: Option<String>,
    #[arg(long)]
    crop: Option<String>,
    #[arg(long)]
    start_app: Option<String>,
    #[arg(long)]
    list_apps: bool,
    #[arg(long)]
    list_cameras: bool,
    #[arg(long)]
    list_camera_sizes: bool,
    #[arg(long)]
    camera_id: Option<String>,
    #[arg(long, value_parser = ["front", "back", "external"])]
    camera_facing: Option<String>,
    #[arg(long)]
    camera_size: Option<String>,
    #[arg(long)]
    camera_ar: Option<String>,
    #[arg(long)]
    camera_fps: Option<u16>,
    #[arg(long)]
    camera_high_speed: bool,
    #[arg(long)]
    camera_torch: bool,
    #[arg(long)]
    camera_zoom: Option<String>,
    #[arg(short = 'K', overrides_with = "keyboard")]
    physical_keyboard: bool,
    #[arg(short = 'M', overrides_with = "mouse")]
    physical_mouse: bool,
    #[arg(short = 'G', overrides_with = "gamepad")]
    physical_gamepad: bool,
    #[arg(long, value_parser = ["disabled", "uhid", "aoa"], overrides_with = "physical_gamepad")]
    gamepad: Option<String>,
    #[arg(long)]
    otg: bool,

    /// Print version information and exit
    #[arg(short = 'v', long = "version")]
    version: bool,

    /// Device serial number (falls back to ANDROID_SERIAL)
    #[arg(short = 's', long = "serial")]
    serial: Option<String>,

    /// Use the single connected USB device
    #[arg(short = 'd', long = "select-usb")]
    select_usb: bool,

    /// Use the single connected TCP/IP device
    #[arg(short = 'e', long = "select-tcpip")]
    select_tcpip: bool,

    /// List video and audio encoders available on the Android device
    #[arg(long = "list-encoders")]
    list_encoders: bool,

    /// List displays available on the Android device
    #[arg(long = "list-displays")]
    list_displays: bool,

    /// Force adb forward instead of adb reverse
    #[arg(long = "force-adb-forward")]
    force_adb_forward: bool,

    /// Local TCP port or port:port range for ADB tunnel (default 27183:27199)
    #[arg(short = 'p', long = "port", value_name = "port[:port]")]
    port: Option<String>,

    /// Do not delete server JAR after execution
    #[arg(long = "no-cleanup")]
    no_cleanup: bool,

    /// Set log verbosity (verbose, debug, info, warn, error)
    #[arg(short = 'V', long = "verbosity", default_value = "info")]
    verbosity: String,

    /// Override server JAR path (or set MIRAVRYN_SERVER_PATH / SCRCPY_SERVER_PATH)
    #[arg(long = "server-path", hide = true)]
    server_path: Option<PathBuf>,

    /// Limit both width and height of Android video (0 = unlimited)
    #[arg(short = 'm', long = "max-size", value_name = "pixels")]
    max_size: Option<u32>,

    /// Target Android video bitrate (e.g. 8M, 4000K, 8000000)
    #[arg(short = 'b', long = "video-bit-rate", value_name = "rate")]
    video_bit_rate: Option<String>,

    /// Cap Android video capture frame rate
    #[arg(long = "max-fps", value_name = "fps")]
    max_fps: Option<f32>,

    /// Enforce minimum video resolution alignment on Android server
    #[arg(long = "min-size-alignment", value_name = "pixels")]
    min_size_alignment: Option<u32>,

    /// Select video codec (h264, h265, av1)
    #[arg(long = "video-codec", default_value = "h264", value_name = "name")]
    video_codec: String,

    /// Select explicit Android MediaCodec video encoder name
    #[arg(long = "video-encoder", value_name = "name")]
    video_encoder: Option<String>,

    /// Comma-separated MediaCodec MediaFormat key[:type]=value options
    #[arg(long = "video-codec-options", value_name = "list")]
    video_codec_options: Option<String>,

    /// Bypass Android server MediaCodec capability pre-checks for custom sizes/rates
    #[arg(long = "ignore-video-encoder-constraints")]
    ignore_video_encoder_constraints: bool,

    /// Disable automatic resolution downsize fallback on MediaCodec failure
    #[arg(long = "no-downsize-on-error")]
    no_downsize_on_error: bool,

    /// Physical Android display ID to mirror
    #[arg(long = "display-id", value_name = "id")]
    display_id: Option<u32>,

    /// Target video buffering delay in milliseconds (0 = automatic on TCP/IP)
    #[arg(long = "video-buffer", default_value = "0", value_name = "ms")]
    video_buffer: u32,

    /// Hardware video decoder preference (auto, disabled, d3d11va, d3d12va)
    #[arg(long = "hwdec", default_value = "auto", value_name = "mode")]
    hwdec: String,

    /// Desktop GPU backend preference (auto, dx12, vulkan, opengl)
    #[arg(long = "render-driver", default_value = "auto", value_name = "driver")]
    render_driver: String,

    /// Video presentation scaling inside mirroring window (letterbox, stretched, unscaled)
    #[arg(long = "render-fit", default_value = "letterbox", value_name = "mode")]
    render_fit: String,

    /// Disable mipmap/trilinear filtering bias during GPU sampling (nearest min filter)
    #[arg(long = "no-mipmaps")]
    no_mipmaps: bool,

    /// Letterbox background color (#RRGGBB or #RGB)
    #[arg(
        long = "background-color",
        default_value = "#000000",
        value_name = "hex"
    )]
    background_color: String,

    /// Custom mirroring window title
    #[arg(long = "window-title", value_name = "text")]
    window_title: Option<String>,

    /// Initial mirroring window X position
    #[arg(long = "window-x", allow_hyphen_values = true, value_name = "px")]
    window_x: Option<i32>,

    /// Initial mirroring window Y position
    #[arg(long = "window-y", allow_hyphen_values = true, value_name = "px")]
    window_y: Option<i32>,

    /// Initial mirroring window width
    #[arg(long = "window-width", value_name = "px")]
    window_width: Option<u32>,

    /// Initial mirroring window height
    #[arg(long = "window-height", value_name = "px")]
    window_height: Option<u32>,

    /// Disable window decorations (borderless window)
    #[arg(long = "window-borderless")]
    window_borderless: bool,

    /// Keep mirroring window always on top of other windows
    #[arg(long = "always-on-top")]
    always_on_top: bool,

    /// Start mirroring window in fullscreen mode
    #[arg(short = 'f', long = "fullscreen")]
    fullscreen: bool,

    /// Run mirroring pipeline headless without opening a desktop window
    #[arg(long = "no-window")]
    no_window: bool,

    /// Allow free non-proportional resizing instead of locking to Android aspect ratio
    #[arg(long = "no-window-aspect-ratio-lock")]
    no_window_aspect_ratio_lock: bool,

    /// Log instantaneous presented frames per second every second
    #[arg(long = "print-fps")]
    print_fps: bool,

    /// Automatically stop mirroring after the specified duration in seconds
    #[arg(long = "time-limit", value_name = "seconds")]
    time_limit: Option<String>,

    /// Disable Android audio forwarding
    #[arg(long)]
    no_audio: bool,

    /// Disable Android video forwarding
    #[arg(long)]
    no_video: bool,

    /// Disable all desktop playback while retaining enabled streams for recording
    #[arg(short = 'N', long)]
    no_playback: bool,

    /// Disable playback of audio on the desktop
    #[arg(long)]
    no_audio_playback: bool,

    /// Disable desktop video presentation and decoding
    #[arg(long)]
    no_video_playback: bool,

    /// Android source (output, playback, mic, mic-unprocessed, mic-camcorder,
    /// mic-voice-recognition, mic-voice-communication, voice-call, voice-call-uplink,
    /// voice-call-downlink, voice-performance)
    #[arg(long, value_name = "source")]
    audio_source: Option<String>,

    /// Android audio codec (opus, aac, flac, raw)
    #[arg(long, default_value = "opus", value_parser = ["opus", "aac", "flac", "raw"])]
    audio_codec: String,

    /// Select an exact Android audio encoder (see --list-encoders)
    #[arg(long, value_name = "name")]
    audio_encoder: Option<String>,

    /// Audio bit rate in bits/s (default 128K). Ignored for FLAC and raw
    #[arg(long, value_name = "rate", value_parser = parse_audio_bitrate)]
    audio_bit_rate: Option<u32>,

    /// Android MediaCodec audio options (key[:type]=value list)
    #[arg(long, value_name = "list")]
    audio_codec_options: Option<String>,

    /// Target playback buffer in ms (default 50, or 120 for FLAC)
    #[arg(long, value_name = "ms")]
    audio_buffer: Option<u32>,

    /// Requested audio-device buffer size in ms
    #[arg(long, default_value = "10", value_name = "ms")]
    audio_output_buffer: u32,

    /// Keep audio playing on the Android device using playback capture (API 33+)
    #[arg(long)]
    audio_dup: bool,

    /// Stop the session if audio is unavailable
    #[arg(long)]
    require_audio: bool,

    /// Remux the forwarded streams to a new file
    #[arg(short = 'r', long, value_name = "file")]
    record: Option<PathBuf>,

    /// Recording format (default inferred from extension)
    #[arg(long, value_parser = ["mp4", "mkv", "m4a", "mka", "opus", "aac", "flac", "wav"])]
    record_format: Option<String>,

    /// Set the recording's clockwise display rotation in degrees
    #[arg(long, value_parser = clap::value_parser!(u16), default_value = "0")]
    record_orientation: u16,

    /// Disable device input control (mirror-only mode)
    #[arg(short = 'n', long = "no-control")]
    no_control: bool,

    /// Keyboard input mode (Phase 04: sdk, disabled)
    #[arg(
        long = "keyboard",
        value_name = "mode",
        overrides_with = "physical_keyboard"
    )]
    keyboard: Option<String>,

    /// Mouse input mode (Phase 04: sdk, disabled)
    #[arg(long = "mouse", value_name = "mode", overrides_with = "physical_mouse")]
    mouse: Option<String>,

    /// Shortcut modifier keys (comma-separated, e.g. lalt,lsuper)
    #[arg(
        long = "shortcut-mod",
        default_value = "lalt,lsuper",
        value_name = "list"
    )]
    shortcut_mod: String,

    /// Mouse secondary button bindings (4 chars per pri[:sec] from +, -, b, h, s, n)
    #[arg(long = "mouse-bind", value_name = "spec")]
    mouse_bind: Option<String>,

    /// Disable automatic host/device clipboard synchronization
    #[arg(long = "no-clipboard-autosync")]
    no_clipboard_autosync: bool,

    /// Disable two-way media volume synchronization with the host
    #[arg(long = "no-volume-sync")]
    no_volume_sync: bool,

    /// Disable two-way screen brightness synchronization with the host
    #[arg(long = "no-brightness-sync")]
    no_brightness_sync: bool,

    /// Inject clipboard text as keystrokes instead of Android clipboard paste
    #[arg(long = "legacy-paste")]
    legacy_paste: bool,

    /// Turn physical Android screen off while mirroring
    #[arg(short = 'S', long = "turn-screen-off")]
    turn_screen_off: bool,

    /// Do not turn on the Android device screen on start
    #[arg(long = "no-power-on")]
    no_power_on: bool,

    /// Turn physical Android screen off when Miravryn closes
    #[arg(long = "power-off-on-close")]
    power_off_on_close: bool,

    /// Keep Android screen awake while plugged in during mirroring
    #[arg(short = 'w', long = "stay-awake")]
    stay_awake: bool,

    /// Temporary Android screen-off timeout in seconds (or ms if >= 1000? Pass seconds as integer, matching scrcpy; converted to ms)
    #[arg(
        long = "screen-off-timeout",
        allow_hyphen_values = true,
        value_name = "seconds"
    )]
    screen_off_timeout: Option<i64>,

    /// Enable visual touch feedback indicator on the Android display
    #[arg(short = 't', long = "show-touches")]
    show_touches: bool,

    /// Keep Android system-awake / screen active hints active
    #[arg(long = "keep-active")]
    keep_active: bool,

    /// Remote Android directory for dropped non-APK files
    #[arg(
        long = "push-target",
        default_value = "/sdcard/Download/",
        value_name = "path"
    )]
    push_target: String,

    /// Diagnostic: verify live ADB reverse/forward tunnel + 64-byte DeviceMeta handshake
    #[arg(long = "bootstrap-probe")]
    bootstrap_probe: bool,

    /// Diagnostic: validate GATE-FFMPEG-01 dynamic LGPL library loading
    #[arg(long = "check-ffmpeg")]
    check_ffmpeg: bool,
}

#[derive(Debug, clap::Args)]
struct Phase07Args {
    /// Connect to a device over TCP/IP. Omit the address to switch the selected USB device.
    #[arg(long, num_args = 0..=1, require_equals = true, default_missing_value = "")]
    tcpip: Option<String>,
    /// Connect to the forwarded tunnel at this IPv4 address.
    #[arg(long)]
    tunnel_host: Option<std::net::Ipv4Addr>,
    /// Connect to this forwarded tunnel port instead of the allocated local port.
    #[arg(long)]
    tunnel_port: Option<u16>,
    /// Stop the ADB daemon when the session ends.
    #[arg(long)]
    kill_adb_on_close: bool,
    /// Inhibit the host screensaver while the session runs.
    #[arg(long)]
    disable_screensaver: bool,
    /// Leave the terminal title alone.
    #[arg(long)]
    no_terminal_title: bool,
    /// Pause before exiting. Values are true, false and if-error.
    #[arg(long, num_args = 0..=1, require_equals = true, default_missing_value = "true",
        value_parser = ["true", "false", "if-error"])]
    pause_on_exit: Option<String>,
    /// Prefer injecting printable text in SDK keyboard mode.
    #[arg(long, conflicts_with = "raw_key_events")]
    prefer_text: bool,
    /// Inject key events in SDK keyboard mode without text conversion.
    #[arg(long)]
    raw_key_events: bool,
    /// Disable repeated SDK key events.
    #[arg(long)]
    no_key_repeat: bool,
    /// Forward mouse movement only while a button is held in SDK mode.
    #[arg(long)]
    no_mouse_hover: bool,
    /// Rotate the Android capture clockwise by this angle in degrees.
    #[arg(long, allow_negative_numbers = true)]
    angle: Option<f32>,
    /// Set desktop orientation (0/90/180/270, optionally prefixed with flip).
    #[arg(long)]
    display_orientation: Option<String>,
    /// Set display and recording orientation.
    #[arg(long, conflicts_with_all = ["display_orientation", "record_orientation"])]
    orientation: Option<String>,
    /// Output decoded video to a Linux V4L2 loopback device.
    #[arg(long)]
    v4l2_sink: Option<PathBuf>,
    /// Buffer V4L2 frames by this many milliseconds.
    #[arg(long, requires = "v4l2_sink")]
    v4l2_buffer: Option<u32>,
    /// Print completions for a shell (bash, zsh or powershell).
    #[arg(long, value_enum)]
    completions: Option<clap_complete::Shell>,
    /// Print the miravryn(1) man page.
    #[arg(long)]
    manpage: bool,
}

impl CliArgs {
    fn phase06(&mut self) -> Result<miravryn_core::AdvancedConfig, String> {
        let camera = self.video_source == "camera";
        let new_display = self.new_display.is_some();
        let shorthand_mode = if self.otg { "aoa" } else { "uhid" };
        if self.physical_keyboard {
            self.keyboard = Some(shorthand_mode.into());
        }
        if self.physical_mouse {
            self.mouse = Some(shorthand_mode.into());
        }
        if self.otg {
            self.keyboard.get_or_insert_with(|| "aoa".into());
            self.mouse.get_or_insert_with(|| "aoa".into());
        }
        let gamepad = if self.physical_gamepad {
            shorthand_mode
        } else {
            self.gamepad.as_deref().unwrap_or("disabled")
        };
        if camera && (self.no_video || self.display_id.is_some() || new_display) {
            return Err("camera capture requires video and cannot target a display".into());
        }
        if new_display && (self.no_video || self.display_id.is_some()) {
            return Err("--new-display requires video and conflicts with --display-id".into());
        }
        if self.flex_display
            && (!new_display
                || self.no_control
                || self.no_window
                || self.max_size.is_some()
                || self.crop.is_some()
                || self.no_playback
                || self.no_video_playback)
        {
            return Err("--flex-display requires a visible, controlled --new-display without crop or max-size".into());
        }
        if self.display_ime_policy.is_some() && !new_display && self.display_id.unwrap_or(0) == 0 {
            return Err("--display-ime-policy requires a secondary display".into());
        }
        if self.start_app.as_ref().is_some_and(|name| {
            let query = name.trim_start_matches('+').trim_start_matches('?');
            query.is_empty() || name.len() > miravryn_core::START_APP_NAME_MAX_LEN
        }) || self.start_app.is_some() && (self.no_control || camera || self.otg)
        {
            return Err(
                "--start-app requires a valid app name and a display control session".into(),
            );
        }
        let camera_values = [
            ("camera_id", self.camera_id.as_deref()),
            ("camera_facing", self.camera_facing.as_deref()),
            ("camera_size", self.camera_size.as_deref()),
            ("camera_ar", self.camera_ar.as_deref()),
            ("camera_zoom", self.camera_zoom.as_deref()),
        ];
        if !camera
            && (camera_values.iter().any(|(_, value)| value.is_some())
                || self.camera_fps.is_some()
                || self.camera_high_speed
                || self.camera_torch)
        {
            return Err("camera options require --video-source=camera".into());
        }
        if self.camera_id.is_some() && self.camera_facing.is_some()
            || self.camera_size.is_some() && (self.max_size.is_some() || self.camera_ar.is_some())
            || self.camera_high_speed && self.camera_fps.unwrap_or(0) == 0
        {
            return Err("conflicting camera selection, sizing or frame-rate options".into());
        }
        if camera
            && (matches!(self.keyboard.as_deref().unwrap_or("sdk"), "uhid" | "aoa")
                || matches!(self.mouse.as_deref().unwrap_or("sdk"), "uhid" | "aoa")
                || gamepad != "disabled")
        {
            return Err("camera capture cannot be combined with HID input".into());
        }
        if self.capture_orientation.as_deref().is_some_and(|value| {
            value != "@"
                && miravryn_core::DisplayOrientation::parse(
                    value.strip_prefix('@').unwrap_or(value),
                )
                .is_err()
        }) {
            return Err("invalid --capture-orientation".into());
        }
        if let Some(crop) = &self.crop {
            let values = crop
                .split(':')
                .map(str::parse::<u32>)
                .collect::<Result<Vec<_>, _>>();
            if !matches!(values.as_deref(), Ok([w, h, x, y]) if *w > 0 && *h > 0
                && w.checked_add(*x).is_some_and(|right| right <= i32::MAX as u32)
                && h.checked_add(*y).is_some_and(|bottom| bottom <= i32::MAX as u32))
            {
                return Err("--crop requires width:height:x:y with positive dimensions".into());
            }
        }
        if self.phase07.angle.is_some_and(|angle| !angle.is_finite()) {
            return Err("--angle requires a finite number".into());
        }
        if self.phase07.v4l2_sink.is_some() {
            let orientation = self
                .capture_orientation
                .take()
                .unwrap_or_else(|| "@".into());
            self.capture_orientation = Some(if orientation.starts_with('@') {
                orientation
            } else {
                format!("@{orientation}")
            });
        }
        let mut server_args = Vec::new();
        for (name, value) in camera_values.into_iter().chain([
            ("new_display", self.new_display.as_deref()),
            ("display_ime_policy", self.display_ime_policy.as_deref()),
            ("capture_orientation", self.capture_orientation.as_deref()),
            ("crop", self.crop.as_deref()),
        ]) {
            if let Some(value) = value {
                server_args.push(format!("{name}={value}"));
            }
        }
        for (name, enabled) in [
            ("flex_display", self.flex_display),
            ("camera_high_speed", self.camera_high_speed),
            ("camera_torch", self.camera_torch),
        ] {
            if enabled {
                server_args.push(format!("{name}=true"));
            }
        }
        if let Some(angle) = self.phase07.angle {
            server_args.push(format!("angle={angle}"));
        }
        if let Some(fps) = self.camera_fps {
            server_args.push(format!("camera_fps={fps}"));
        }
        if self.no_vd_destroy_content {
            server_args.push("vd_destroy_content=false".into());
        }
        if self.no_vd_system_decorations {
            server_args.push("vd_system_decorations=false".into());
        }
        if camera {
            server_args.push("video_source=camera".into());
            self.keyboard = Some("disabled".into());
            self.mouse = Some("disabled".into());
        }
        let enumeration = [
            ("list_apps", self.list_apps),
            ("list_cameras", self.list_cameras),
            ("list_camera_sizes", self.list_camera_sizes),
        ]
        .into_iter()
        .filter_map(|(key, enabled)| enabled.then(|| format!("{key}=true")))
        .collect();
        Ok(miravryn_core::AdvancedConfig {
            server_args,
            enumeration,
            start_app: self.start_app.take(),
            camera,
            flex_display: self.flex_display,
            gamepad: gamepad.to_owned(),
            otg: self.otg,
        })
    }
}

fn parse_port_range(raw: Option<&str>) -> Result<RangeInclusive<u16>, String> {
    let Some(s) = raw else {
        return Ok(27183..=27199);
    };
    if let Some((a, b)) = s.split_once(':') {
        let start: u16 = a.parse().map_err(|_| format!("invalid start port '{a}'"))?;
        let end: u16 = b.parse().map_err(|_| format!("invalid end port '{b}'"))?;
        if start == 0 || start > end {
            return Err(format!("invalid port range '{s}'"));
        }
        Ok(start..=end)
    } else {
        let p: u16 = s.parse().map_err(|_| format!("invalid port '{s}'"))?;
        if p == 0 {
            return Err("port must be non-zero".to_owned());
        }
        Ok(p..=p)
    }
}

fn run(mut args: CliArgs) -> ExitCode {
    if let Some(shell) = args.phase07.completions {
        clap_complete::generate(
            shell,
            &mut CliArgs::command(),
            "miravryn",
            &mut std::io::stdout(),
        );
        return ExitCode::SUCCESS;
    }
    if args.phase07.manpage {
        return match clap_mangen::Man::new(CliArgs::command()).render(&mut std::io::stdout()) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("ERROR: {error}");
                ExitCode::FAILURE
            }
        };
    }

    if args.version {
        println!(
            "miravryn {} (protocol compat scrcpy 5.0.1)",
            env!("CARGO_PKG_VERSION")
        );
        return ExitCode::from(ExitCodeKind::Normal as u8);
    }

    let verbosity = match LogVerbosity::parse(&args.verbosity) {
        Ok(v) => v,
        Err(err) => {
            eprintln!("ERROR: {err}");
            return ExitCode::from(ExitCodeKind::StartFailure as u8);
        }
    };
    init_tracing(verbosity);

    let port_range = match parse_port_range(args.port.as_deref()) {
        Ok(r) => r,
        Err(msg) => {
            eprintln!("ERROR: {msg}");
            return ExitCode::from(ExitCodeKind::StartFailure as u8);
        }
    };

    let video_codec = match VideoCodec::parse_cli(&args.video_codec.to_ascii_lowercase()) {
        Some(c) => c,
        None => {
            eprintln!(
                "ERROR: unsupported --video-codec '{}' (expected h264, h265, av1, vp8, or vp9)",
                args.video_codec
            );
            return ExitCode::from(ExitCodeKind::StartFailure as u8);
        }
    };

    let video_bit_rate = match args.video_bit_rate.as_deref() {
        Some(raw) => match parse_video_bitrate(raw) {
            Ok(v) => Some(v),
            Err(err) => {
                eprintln!("ERROR: {err}");
                return ExitCode::from(ExitCodeKind::StartFailure as u8);
            }
        },
        None => None,
    };

    let time_limit = match args.time_limit.as_deref() {
        Some(raw) => match parse_time_limit(raw) {
            Ok(d) => Some(d),
            Err(err) => {
                eprintln!("ERROR: {err}");
                return ExitCode::from(ExitCodeKind::StartFailure as u8);
            }
        },
        None => None,
    };

    let hwdec = match HwDecMode::parse(&args.hwdec) {
        Ok(m) => m,
        Err(err) => {
            eprintln!("ERROR: {err}");
            return ExitCode::from(ExitCodeKind::StartFailure as u8);
        }
    };

    let render_driver = match RenderDriverPref::parse(&args.render_driver) {
        Ok(d) => d,
        Err(err) => {
            eprintln!("ERROR: {err}");
            return ExitCode::from(ExitCodeKind::StartFailure as u8);
        }
    };

    let render_fit = match RenderFit::parse(&args.render_fit) {
        Ok(f) => f,
        Err(msg) => {
            eprintln!("ERROR: {msg}");
            return ExitCode::from(ExitCodeKind::StartFailure as u8);
        }
    };

    let background_rgb = match parse_hex_color(&args.background_color) {
        Ok(c) => c,
        Err(msg) => {
            eprintln!("ERROR: {msg}");
            return ExitCode::from(ExitCodeKind::StartFailure as u8);
        }
    };

    let advanced = match args.phase06() {
        Ok(config) => config,
        Err(message) => {
            eprintln!("ERROR: {message}");
            return ExitCode::from(ExitCodeKind::StartFailure as u8);
        }
    };
    if advanced.camera && args.audio_source.is_none() {
        args.audio_source = Some("mic".into());
    }

    let action = if args.check_ffmpeg {
        SessionAction::CheckFfmpeg
    } else if args.bootstrap_probe {
        SessionAction::BootstrapProbe {
            force_forward: args.force_adb_forward,
        }
    } else if args.list_apps || args.list_cameras || args.list_camera_sizes {
        SessionAction::ListAdvanced {
            encoders: args.list_encoders,
            displays: args.list_displays,
        }
    } else if args.list_encoders && args.list_displays {
        SessionAction::ListBoth
    } else if args.list_encoders {
        SessionAction::ListEncoders
    } else if args.list_displays {
        SessionAction::ListDisplays
    } else {
        SessionAction::MirrorVideo
    };

    let orientation_value = args
        .phase07
        .display_orientation
        .as_deref()
        .or(args.phase07.orientation.as_deref());
    let display_orientation =
        match miravryn_core::DisplayOrientation::parse(orientation_value.unwrap_or("0")) {
            Ok(orientation) => orientation,
            Err(message) => {
                eprintln!("ERROR: {message}");
                return ExitCode::FAILURE;
            }
        };
    if let Some(value) = &args.phase07.orientation
        && args.record.is_some()
    {
        let Ok(angle) = value.parse() else {
            eprintln!("ERROR: flipped orientation is unsupported for recording");
            return ExitCode::FAILURE;
        };
        args.record_orientation = angle;
    }
    let env_android_serial = std::env::var("ANDROID_SERIAL")
        .ok()
        .filter(|_| args.phase07.tcpip.as_ref().is_none_or(String::is_empty));
    let physical_mouse = matches!(args.mouse.as_deref(), Some("uhid" | "aoa"));
    let cfg = match (SessionConfig {
        runtime: miravryn_core::RuntimeConfig {
            tcpip: args.phase07.tcpip,
            tunnel_host: args.phase07.tunnel_host,
            tunnel_port: args.phase07.tunnel_port.filter(|port| *port != 0),
            kill_adb_on_close: args.phase07.kill_adb_on_close,
            disable_screensaver: args.phase07.disable_screensaver,
            prefer_text: args.phase07.prefer_text,
            raw_key_events: args.phase07.raw_key_events,
            no_key_repeat: args.phase07.no_key_repeat,
            no_mouse_hover: args.phase07.no_mouse_hover,
            v4l2_sink: args.phase07.v4l2_sink,
            v4l2_buffer_ms: args.phase07.v4l2_buffer,
            display_orientation,
        },
        advanced,
        serial: args.serial,
        select_usb: args.select_usb,
        select_tcpip: args.select_tcpip,
        env_android_serial,
        force_adb_forward: args.force_adb_forward,
        port_range,
        cleanup: !args.no_cleanup,
        verbosity,
        server_path_override: args.server_path,
        action,
        video: !args.no_video,
        video_playback: !args.no_playback && !args.no_video_playback,
        audio: AudioConfig {
            enabled: !args.no_audio,
            playback: !args.no_playback && !args.no_audio_playback,
            required: args.require_audio,
            source: args.audio_source,
            codec: AudioCodec::parse_cli(&args.audio_codec).expect("validated by clap"),
            encoder: args.audio_encoder,
            bit_rate: args.audio_bit_rate,
            codec_options: args.audio_codec_options,
            buffer_ms: args.audio_buffer,
            output_buffer_ms: args.audio_output_buffer,
            duplicate: args.audio_dup,
        },
        record_path: args.record,
        record_format: args.record_format.as_deref().and_then(RecordFormat::parse),
        record_orientation: args.record_orientation,
        video_codec,
        video_encoder: args.video_encoder,
        max_size: args.max_size,
        video_bit_rate,
        max_fps: args.max_fps,
        min_size_alignment: args.min_size_alignment,
        video_codec_options: args.video_codec_options,
        downsize_on_error: !args.no_downsize_on_error,
        ignore_video_encoder_constraints: args.ignore_video_encoder_constraints,
        display_id: args.display_id,
        video_buffer_ms: args.video_buffer,
        hwdec,
        render_driver,
        render_fit: if args.flex_display && args.render_fit == "letterbox" {
            RenderFit::Stretched
        } else {
            render_fit
        },
        no_mipmaps: args.no_mipmaps,
        background_rgb,
        window_title: args.window_title,
        window_x: args.window_x,
        window_y: args.window_y,
        window_width: args.window_width,
        window_height: args.window_height,
        window_borderless: args.window_borderless,
        always_on_top: args.always_on_top,
        fullscreen: args.fullscreen,
        window_aspect_ratio_lock: !args.no_window_aspect_ratio_lock && !args.flex_display,
        no_window: args.no_window,
        print_fps: args.print_fps,
        time_limit,
        control: !args.no_control,
        keyboard_mode: args.keyboard.unwrap_or_else(|| "sdk".into()),
        mouse_mode: args.mouse.unwrap_or_else(|| "sdk".into()),
        shortcut_mods: args.shortcut_mod,
        mouse_bind: args.mouse_bind.unwrap_or_else(|| {
            if physical_mouse {
                "++++:bhsn".into()
            } else {
                "bhsn:++++".into()
            }
        }),
        clipboard_autosync: !args.no_clipboard_autosync,
        volume_sync: !args.no_volume_sync,
        brightness_sync: !args.no_brightness_sync,
        legacy_paste: args.legacy_paste,
        turn_screen_off: args.turn_screen_off,
        power_on: !args.no_power_on,
        power_off_on_close: args.power_off_on_close,
        stay_awake: args.stay_awake,
        screen_off_timeout: args
            .screen_off_timeout
            .map(|s| if s >= 0 { s.saturating_mul(1000) } else { s }),
        show_touches: args.show_touches,
        keep_active: args.keep_active,
        push_target: args.push_target,
    })
    .validate()
    {
        Ok(v) => v,
        Err(err) => {
            eprintln!("ERROR: {err}");
            return ExitCode::from(err.exit_code() as u8);
        }
    };

    if !args.phase07.no_terminal_title && matches!(cfg.action, SessionAction::MirrorVideo) {
        terminal::set_title();
    }
    match SessionManager::execute(&cfg) {
        Ok(output) => {
            if !output.is_empty() {
                println!("{output}");
            }
            ExitCode::from(ExitCodeKind::Normal as u8)
        }
        Err(err) => {
            eprintln!("ERROR: {err}");
            ExitCode::from(err.exit_code() as u8)
        }
    }
}

mod terminal;

fn main() -> ExitCode {
    let (code, pause) = match CliArgs::try_parse() {
        Ok(args) => {
            let pause = args.phase07.pause_on_exit.clone();
            (run(args), pause)
        }
        Err(error) => {
            let code = ExitCode::from(error.exit_code().clamp(0, 1) as u8);
            let _ = error.print();
            let pause = std::env::args_os()
                .filter_map(|arg| arg.into_string().ok())
                .filter_map(|arg| {
                    if arg == "--pause-on-exit" {
                        Some("true".to_owned())
                    } else {
                        arg.strip_prefix("--pause-on-exit=").map(str::to_owned)
                    }
                })
                .last();
            (code, pause)
        }
    };
    terminal::pause(pause.as_deref(), code != ExitCode::SUCCESS);
    code
}

#[cfg(test)]
mod tests {
    use super::CliArgs;
    use clap::Parser;
    use miravryn_core::{parse_keyboard_mode, parse_mouse_mode};

    #[test]
    fn parses_phase04_control_clipboard_power_and_push_flags() {
        let args = CliArgs::try_parse_from([
            "miravryn",
            "--no-control",
            "--keyboard",
            "disabled",
            "--mouse",
            "sdk",
            "--shortcut-mod",
            "lctrl+lalt",
            "--mouse-bind",
            "bhsn:b-++",
            "--no-clipboard-autosync",
            "--legacy-paste",
            "--no-power-on",
            "--power-off-on-close",
            "-w",
            "--screen-off-timeout",
            "120",
            "-t",
            "--keep-active",
            "--push-target",
            "/sdcard/Documents/",
        ])
        .expect("parse Phase 04 flags");

        assert!(args.no_control);
        assert_eq!(args.keyboard.as_deref(), Some("disabled"));
        assert_eq!(args.mouse.as_deref(), Some("sdk"));
        assert_eq!(args.shortcut_mod, "lctrl+lalt");
        assert_eq!(args.mouse_bind.as_deref(), Some("bhsn:b-++"));
        assert!(args.no_clipboard_autosync);
        assert!(args.legacy_paste);
        assert!(args.no_power_on);
        assert!(args.power_off_on_close);
        assert!(args.stay_awake);
        assert_eq!(args.screen_off_timeout, Some(120));
        assert!(args.show_touches);
        assert!(args.keep_active);
        assert_eq!(args.push_target, "/sdcard/Documents/");
    }

    #[test]
    fn parses_uhid_and_aoa_modes() {
        let args =
            CliArgs::try_parse_from(["miravryn", "--keyboard", "uhid", "--mouse", "aoa"]).unwrap();
        assert!(parse_keyboard_mode(args.keyboard.as_deref().unwrap()).is_ok());
        assert!(parse_mouse_mode(args.mouse.as_deref().unwrap()).is_ok());
    }

    #[test]
    fn phase06_resolves_display_camera_and_otg_options() {
        let mut display =
            CliArgs::try_parse_from(["miravryn", "--new-display", "-x", "--start-app=+?Settings"])
                .unwrap();
        let advanced = display.phase06().unwrap();
        assert!(advanced.flex_display);
        assert!(advanced.server_args.iter().any(|arg| arg == "new_display="));
        assert_eq!(advanced.start_app.as_deref(), Some("+?Settings"));

        let mut camera =
            CliArgs::try_parse_from(["miravryn", "--video-source=camera", "--camera-high-speed"])
                .unwrap();
        assert!(camera.phase06().is_err());
        let mut otg = CliArgs::try_parse_from(["miravryn", "--otg", "-M"]).unwrap();
        assert!(otg.phase06().unwrap().otg);
        assert_eq!(otg.mouse.as_deref(), Some("aoa"));
        assert_eq!(otg.keyboard.as_deref(), Some("aoa"));
    }
}
