use miravryn_i18n::{Language, english, message, tr};

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use miravryn_core::{
    AudioCodec, DisplayOrientation, HwDecMode, RecordFormat, RenderFit, SessionConfig,
    ValidatedConfig, VideoCodec, parse_audio_bitrate, parse_video_bitrate,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Appearance {
    Dark,
    Light,
    GlassLight,
    GlassDark,
    #[default]
    System,
}

impl std::fmt::Display for Appearance {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Light => tr("ui.light"),
            Self::Dark => tr("ui.dark"),
            Self::GlassLight => tr("ui.liquid.glass.light"),
            Self::GlassDark => tr("ui.liquid.glass.dark"),
            Self::System => tr("ui.system"),
        })
    }
}

impl Appearance {
    pub const ALL: [Self; 5] = [
        Self::Light,
        Self::Dark,
        Self::GlassLight,
        Self::GlassDark,
        Self::System,
    ];

    pub fn glass(self) -> bool {
        matches!(self, Self::GlassLight | Self::GlassDark)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Source {
    #[default]
    Physical,
    Virtual,
    Camera,
    AudioOnly,
}

impl Source {
    pub const ALL: [Self; 4] = [Self::Physical, Self::Virtual, Self::Camera, Self::AudioOnly];

    pub fn display(self) -> bool {
        matches!(self, Self::Physical | Self::Virtual)
    }

    pub fn label_id(self) -> &'static str {
        match self {
            Self::Physical => "ui.device.display",
            Self::Virtual => "ui.virtual.display",
            Self::Camera => "ui.device.camera",
            Self::AudioOnly => "ui.audio.only",
        }
    }
}

impl std::fmt::Display for Source {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(tr(self.label_id()))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Field {
    Size,
    Fps,
    VideoRate,
    VideoCodec,
    VideoEncoder,
    Decoder,
    Display,
    Crop,
    CaptureRotation,
    Rotation,
    Fit,
    VideoBuffer,
    Title,
    WindowWidth,
    WindowHeight,
    WindowX,
    WindowY,
    AudioSource,
    AudioCodec,
    AudioEncoder,
    AudioRate,
    AudioBuffer,
    OutputBuffer,
    Keyboard,
    Mouse,
    Gamepad,
    Shortcuts,
    MouseBind,
    PushTarget,
    ScreenTimeout,
    VirtualSize,
    Dpi,
    CameraFacing,
    CameraId,
    CameraSize,
    CameraFps,
    CameraAspect,
    CameraZoom,
    RecordDir,
    RecordName,
    RecordFormat,
}

impl Field {
    fn initial(self) -> &'static str {
        use Field::*;
        match self {
            VideoCodec => "h264",
            Decoder => "auto",
            CaptureRotation => "auto",
            Rotation => "0",
            Fit => "letterbox",
            AudioSource => "auto",
            AudioCodec => "opus",
            OutputBuffer => "10",
            Keyboard | Mouse => "sdk",
            Gamepad => "disabled",
            Shortcuts => "lalt,lsuper",
            MouseBind => "bhsn:++++",
            PushTarget => "/sdcard/Download/",
            VirtualSize => "1080x1920",
            CameraFacing => "back",
            RecordFormat => "mkv",
            _ => "",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Flag {
    Control,
    Clipboard,
    VolumeSync,
    BrightnessSync,
    PowerOn,
    ScreenOff,
    PowerOff,
    StayAwake,
    ShowTouches,
    KeepActive,
    NoRepeat,
    PreferText,
    RawKey,
    NoHover,
    ViewAudio,
    PlayAudio,
    AudioRequired,
    AudioDuplicate,
    Flex,
    Torch,
    HighSpeed,
    Record,
    Fullscreen,
    Topmost,
    Borderless,
    AspectLock,
    DisableScreensaver,
}

impl Flag {
    fn initial(self) -> bool {
        use Flag::*;
        matches!(
            self,
            Control
                | Clipboard
                | VolumeSync
                | BrightnessSync
                | PowerOn
                | ViewAudio
                | PlayAudio
                | AspectLock
        )
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Preset {
    Performance,
    #[default]
    Balanced,
    Quality,
    Custom,
}

impl Preset {
    pub const CHOICES: [Self; 3] = [Self::Performance, Self::Balanced, Self::Quality];

    pub fn description(self) -> &'static str {
        match self {
            Self::Performance => tr("ui.720.px.max.30.fps.3.mbps"),
            Self::Balanced => tr("ui.1080.px.max.60.fps.8.mbps"),
            Self::Quality => tr("ui.device.resolution.16.mbps"),
            Self::Custom => tr("ui.your.video.settings"),
        }
    }
}

impl std::fmt::Display for Preset {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(tr(match self {
            Self::Performance => "preset.performance",
            Self::Balanced => "preset.balanced",
            Self::Quality => "preset.quality",
            Self::Custom => "preset.custom",
        }))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Draft {
    pub source: Source,
    pub preset: Preset,
    values: BTreeMap<Field, String>,
    toggles: BTreeSet<Flag>,
}

impl Default for Draft {
    fn default() -> Self {
        let mut draft = Self {
            source: Source::Physical,
            preset: Preset::Balanced,
            values: BTreeMap::new(),
            toggles: BTreeSet::new(),
        };
        draft.apply(Preset::Balanced);
        draft
    }
}

impl Draft {
    pub fn value(&self, field: Field) -> &str {
        self.values
            .get(&field)
            .map_or(field.initial(), String::as_str)
    }

    fn filled(&self, field: Field) -> Option<&str> {
        let value = self.value(field).trim();
        (!value.is_empty()).then_some(value)
    }

    fn number<T: std::str::FromStr>(&self, field: Field, label: &str) -> Result<Option<T>, String> {
        self.filled(field)
            .map(|value| {
                value
                    .parse()
                    .map_err(|_| message("ui.enter.a.valid.value.for.label", &[("label", label)]))
            })
            .transpose()
    }

    pub fn flag(&self, flag: Flag) -> bool {
        flag.initial() ^ self.toggles.contains(&flag)
    }

    pub fn set(&mut self, field: Field, value: String) {
        if matches!(field, Field::Size | Field::Fps | Field::VideoRate)
            && self.value(field) != value
        {
            self.preset = Preset::Custom;
        }
        self.values.insert(field, value);
    }

    pub fn toggle(&mut self, flag: Flag, enabled: bool) {
        if enabled == flag.initial() {
            self.toggles.remove(&flag);
        } else {
            self.toggles.insert(flag);
        }
    }

    pub fn crop(&self) -> [&str; 4] {
        let mut parts = self.value(Field::Crop).split(':');
        std::array::from_fn(|_| parts.next().unwrap_or_default())
    }

    pub fn set_crop(&mut self, index: usize, value: String) {
        let mut fields = self.crop().map(str::to_owned);
        if let Some(field) = fields.get_mut(index) {
            *field = value;
        }
        let result = if fields.iter().all(String::is_empty) {
            String::new()
        } else {
            fields.join(":")
        };
        self.set(Field::Crop, result);
    }

    pub fn mouse_bindings(&self) -> [char; 8] {
        let (first, modified) = self
            .value(Field::MouseBind)
            .split_once(':')
            .unwrap_or((self.value(Field::MouseBind), "++++"));
        let mut first = first.chars();
        let mut modified = modified.chars();
        std::array::from_fn(|index| {
            if index < 4 {
                first.next()
            } else {
                modified.next()
            }
            .unwrap_or('+')
        })
    }

    pub fn set_mouse_binding(&mut self, index: usize, value: char) {
        let mut bindings = self.mouse_bindings();
        if let Some(binding) = bindings.get_mut(index) {
            *binding = value;
        }
        let plain: String = bindings[..4].iter().collect();
        let modified: String = bindings[4..].iter().collect();
        self.set(Field::MouseBind, format!("{plain}:{modified}"));
    }

    pub fn shortcuts(&self) -> Vec<Vec<String>> {
        self.value(Field::Shortcuts)
            .split(',')
            .map(|group| {
                group
                    .split('+')
                    .map(|key| key.trim().to_ascii_lowercase())
                    .collect()
            })
            .collect()
    }

    pub fn set_shortcuts(&mut self, groups: Vec<Vec<String>>) {
        let expression = groups
            .into_iter()
            .map(|group| group.join("+"))
            .collect::<Vec<_>>()
            .join(",");
        self.set(Field::Shortcuts, expression);
    }

    fn recording_directory(&self) -> Result<PathBuf, String> {
        let directory = self
            .filled(Field::RecordDir)
            .map(PathBuf::from)
            .or_else(|| user_home().map(|home| home.join("Videos")))
            .ok_or(tr("ui.enter.a.recording.destination"))?;
        if !directory.is_dir() {
            return Err(tr("ui.choose.an.existing.recording.folder").into());
        }
        Ok(directory)
    }

    pub fn generated_name(&self) -> Result<String, String> {
        let directory = self.recording_directory()?;
        let format = self.value(Field::RecordFormat);
        (1..=99999)
            .map(|number| format!("Miravryn-{number:03}"))
            .find(|name| !directory.join(format!("{name}.{format}")).exists())
            .ok_or_else(|| tr("ui.enter.a.new.recording.filename").into())
    }

    pub fn apply(&mut self, preset: Preset) {
        let (size, fps, rate) = match preset {
            Preset::Performance => ("720", "30", "3M"),
            Preset::Balanced => ("1080", "60", "8M"),
            Preset::Quality => ("", "", "16M"),
            Preset::Custom => return,
        };
        for (field, value) in [
            (Field::Size, size),
            (Field::Fps, fps),
            (Field::VideoRate, rate),
        ] {
            self.values.insert(field, value.to_owned());
        }
        self.preset = preset;
    }

    pub fn record_path(&self) -> Result<Option<PathBuf>, String> {
        if !self.flag(Flag::Record) {
            return Ok(None);
        }
        let name = self
            .filled(Field::RecordName)
            .ok_or(tr("ui.enter.a.recording.filename"))?;
        if name.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|'])
            || name == "."
            || name == ".."
            || name.ends_with('.')
        {
            return Err("Enter a filename without a path or reserved characters.".into());
        }
        let directory = self.recording_directory()?;
        let format = self.value(Field::RecordFormat);
        let filename = if Path::new(name)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case(format))
        {
            name.to_owned()
        } else {
            format!("{name}.{format}")
        };
        Ok(Some(directory.join(filename)))
    }

    pub fn session(&self, serial: String, app: Option<String>) -> Result<ValidatedConfig, String> {
        use Field as F;
        use Flag as T;
        let mut config = SessionConfig {
            serial: Some(serial),
            ..SessionConfig::default()
        };
        config.video = self.source != Source::AudioOnly;
        config.video_playback = config.video;
        config.no_window = !config.video;
        let flex = self.source == Source::Virtual && self.flag(T::Flex);
        config.display_id = if self.source == Source::Physical {
            self.number(F::Display, "display ID")?
        } else {
            None
        };
        let explicit_camera_size =
            self.source == Source::Camera && self.filled(F::CameraSize).is_some();
        config.max_size = if config.video && !flex && !explicit_camera_size {
            self.number(F::Size, tr("ui.maximum.dimension"))?
        } else {
            None
        };
        config.max_fps = self.number(F::Fps, tr("ui.frame.rate.2"))?;
        config.video_bit_rate = self
            .filled(F::VideoRate)
            .map(|value| ui_rate(value, " Mbps", 1_000_000.0, parse_video_bitrate))
            .transpose()?;
        config.video_codec = VideoCodec::parse_cli(self.value(F::VideoCodec))
            .ok_or(tr("ui.choose.a.video.codec"))?;
        config.video_encoder = self.filled(F::VideoEncoder).map(str::to_owned);
        config.hwdec =
            HwDecMode::parse(self.value(F::Decoder)).map_err(|error| error.to_string())?;
        config.video_buffer_ms = self
            .number(F::VideoBuffer, tr("ui.video.buffer"))?
            .unwrap_or_default();
        config.runtime.display_orientation = DisplayOrientation::parse(self.value(F::Rotation))?;
        config.render_fit = if flex {
            RenderFit::Stretched
        } else {
            RenderFit::parse(self.value(F::Fit))?
        };
        config.runtime.disable_screensaver = self.flag(T::DisableScreensaver);
        config.window_title = self.filled(F::Title).map(str::to_owned);
        config.window_width = self.number(F::WindowWidth, tr("ui.window.width"))?;
        config.window_height = self.number(F::WindowHeight, tr("ui.window.height"))?;
        config.window_x = self.number(F::WindowX, tr("ui.horizontal.window.position"))?;
        config.window_y = self.number(F::WindowY, tr("ui.vertical.window.position"))?;
        config.fullscreen = self.flag(T::Fullscreen);
        config.always_on_top = self.flag(T::Topmost);
        config.window_borderless = self.flag(T::Borderless);
        config.window_aspect_ratio_lock = self.flag(T::AspectLock) && !flex;

        config.audio.enabled = self.flag(T::ViewAudio);
        config.audio.playback = self.flag(T::PlayAudio);
        config.audio.required = self.flag(T::AudioRequired);
        config.audio.duplicate = self.flag(T::AudioDuplicate);
        config.audio.source =
            (self.value(F::AudioSource) != "auto").then(|| self.value(F::AudioSource).to_owned());
        config.audio.codec = AudioCodec::parse_cli(self.value(F::AudioCodec))
            .ok_or(tr("ui.choose.an.audio.codec"))?;
        config.audio.encoder = self.filled(F::AudioEncoder).map(str::to_owned);
        config.audio.bit_rate = self
            .filled(F::AudioRate)
            .map(|value| ui_rate(value, " kbps", 1_000.0, parse_audio_bitrate))
            .transpose()?;
        config.audio.buffer_ms = self.number(F::AudioBuffer, tr("ui.audio.buffer"))?;
        config.audio.output_buffer_ms = self
            .number(F::OutputBuffer, tr("ui.output.buffer"))?
            .unwrap_or(10);

        config.control = self.source.display() && self.flag(T::Control);
        if config.control {
            config.keyboard_mode = self.value(F::Keyboard).to_owned();
            config.mouse_mode = self.value(F::Mouse).to_owned();
            config.advanced.gamepad = self.value(F::Gamepad).to_owned();
            config.shortcut_mods = self.value(F::Shortcuts).to_owned();
            config.mouse_bind = self.value(F::MouseBind).to_owned();
        } else {
            config.keyboard_mode = "disabled".into();
            config.mouse_mode = "disabled".into();
        }
        config.clipboard_autosync = config.control && self.flag(T::Clipboard);
        config.volume_sync = config.control && self.flag(T::VolumeSync);
        config.brightness_sync = config.control && self.flag(T::BrightnessSync);
        config.power_on = config.control && self.flag(T::PowerOn);
        config.turn_screen_off = config.control && self.flag(T::ScreenOff);
        config.power_off_on_close = config.control && self.flag(T::PowerOff);
        config.stay_awake = config.control && self.flag(T::StayAwake);
        config.show_touches = config.control && self.flag(T::ShowTouches);
        config.keep_active = config.control && self.flag(T::KeepActive);
        config.screen_off_timeout = match self
            .filled(F::ScreenTimeout)
            .and_then(|v| v.strip_suffix('s'))
        {
            Some(seconds) => {
                Some(
                    scale_number(seconds, 1_000.0, i64::MAX as f64, tr("ui.screen.timeout"))?
                        as i64,
                )
            }
            None => self.number(F::ScreenTimeout, tr("ui.screen.timeout"))?,
        };
        config.runtime.no_key_repeat = self.flag(T::NoRepeat);
        config.runtime.prefer_text = self.flag(T::PreferText);
        config.runtime.raw_key_events = self.flag(T::RawKey);
        config.runtime.no_mouse_hover = self.flag(T::NoHover);
        config.push_target = self.value(F::PushTarget).to_owned();

        let mut args = Vec::new();
        if self.source.display() {
            let orient = self.value(F::CaptureRotation);
            if orient != "auto" {
                if orient != "@" {
                    DisplayOrientation::parse(orient.trim_start_matches('@'))?;
                }
                args.push(format!("capture_orientation={orient}"));
            }
            if let Some(crop) = self.filled(F::Crop) {
                if flex {
                    return Err(tr("ui.clear.crop.in.video.display.before.using.flex").into());
                }
                let parts = crop
                    .split(':')
                    .enumerate()
                    .map(|(index, value)| {
                        if index >= 2 && value.is_empty() {
                            Ok(0)
                        } else {
                            value.parse::<u32>()
                        }
                    })
                    .collect::<Result<Vec<_>, _>>();
                match parts.as_deref() {
                    Ok([w, h, x, y])
                        if *w > 0
                            && *h > 0
                            && w.checked_add(*x).is_some_and(|v| v <= i32::MAX as u32)
                            && h.checked_add(*y).is_some_and(|v| v <= i32::MAX as u32) =>
                    {
                        args.push(format!("crop={w}:{h}:{x}:{y}"));
                    }
                    _ => {
                        return Err(tr("ui.enter.a.positive.crop.width.and.height.and").into());
                    }
                }
            }
        }
        if self.source == Source::Virtual {
            let size = self.filled(F::VirtualSize).unwrap_or_default();
            if !size.is_empty() {
                validate_size(size)?;
            }
            let dpi: Option<u16> = self.number(F::Dpi, tr("ui.display.dpi"))?;
            if dpi == Some(0) {
                return Err(tr("ui.display.dpi.must.be.positive").into());
            }
            let density = dpi.map_or_else(String::new, |value| format!("/{value}"));
            args.push(format!("new_display={size}{density}"));
            if flex {
                if !config.control {
                    return Err(tr("ui.flex.resize.requires.device.control").into());
                }
                args.push("flex_display=true".into());
                config.advanced.flex_display = true;
            }
        }
        if self.source == Source::Camera {
            config.advanced.camera = true;
            args.push("video_source=camera".into());
            let selection = self.filled(F::CameraId).map_or_else(
                || format!("camera_facing={}", self.value(F::CameraFacing)),
                |id| format!("camera_id={id}"),
            );
            args.push(selection);
            if let Some(size) = self.filled(F::CameraSize) {
                validate_size(size)?;
                if self.filled(F::CameraAspect).is_some() {
                    return Err(tr("ui.use.a.camera.resolution.or.an.aspect.ratio").into());
                }
                args.push(format!("camera_size={size}"));
            }
            let fps: Option<u16> = self.number(F::CameraFps, tr("ui.camera.frame.rate"))?;
            if let Some(fps) = fps {
                if fps == 0 {
                    return Err(tr("ui.camera.frame.rate.must.be.positive").into());
                }
                args.push(format!("camera_fps={fps}"));
            }
            if self.flag(T::HighSpeed) {
                if fps.is_none() {
                    return Err(tr("ui.enter.a.camera.frame.rate.for.high.speed").into());
                }
                args.push("camera_high_speed=true".into());
            }
            if self.flag(T::Torch) {
                args.push("camera_torch=true".into());
            }
            for (field, key) in [
                (F::CameraZoom, "camera_zoom"),
                (F::CameraAspect, "camera_ar"),
            ] {
                if let Some(value) = self.filled(field) {
                    args.push(format!("{key}={value}"));
                }
            }
        }
        if let Some(app) = app {
            if !config.control || app.len() > miravryn_core::START_APP_NAME_MAX_LEN {
                return Err(tr("ui.launching.an.app.requires.a.valid.package.and").into());
            }
            config.advanced.start_app = Some(app);
        }
        config.advanced.server_args = args;
        config.record_path = self.record_path()?;
        if config.record_path.is_some() {
            config.record_format = Some(
                RecordFormat::parse(self.value(F::RecordFormat))
                    .ok_or(tr("ui.choose.a.supported.recording.format"))?,
            );
        }
        config
            .validate()
            .map_err(|error| message("ui.session_error", &[("error", &error.to_string())]))
    }
}

fn scale_number(raw: &str, factor: f64, upper: f64, label: &str) -> Result<u64, String> {
    raw.trim()
        .parse::<f64>()
        .ok()
        .map(|value| (value * factor).round())
        .filter(|value| value.is_finite() && *value >= 0.0 && *value <= upper)
        .map(|value| value as u64)
        .ok_or_else(|| message("ui.enter.a.valid.value.for.label", &[("label", label)]))
}

fn ui_rate(
    value: &str,
    suffix: &str,
    scale: f64,
    legacy: fn(&str) -> Result<u32, miravryn_core::MiravrynError>,
) -> Result<u32, String> {
    if let Some(raw) = value.strip_suffix(suffix) {
        return scale_number(raw, scale, i32::MAX as f64, "bitrate").map(|rate| rate as u32);
    }
    legacy(value).map_err(|error| error.to_string())
}

fn validate_size(value: &str) -> Result<(), String> {
    if value.split_once('x').is_some_and(|(w, h)| {
        [w, h]
            .into_iter()
            .all(|side| side.parse::<u16>().is_ok_and(|v| v > 0))
    }) {
        Ok(())
    } else {
        Err(tr("ui.enter.a.resolution.as.widthxheight.for.example.1080x1920").into())
    }
}

fn user_home() -> Option<PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Recent {
    pub label: String,
    pub draft: Draft,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<RecentApp>,
}

impl Recent {
    pub fn legacy_app_name(&self) -> Option<&str> {
        let (name, source) = self.label.rsplit_once(" · ")?;
        (source == english(self.draft.source.label_id())).then_some(name)
    }

    pub fn display_label(&self) -> String {
        let id = self.draft.source.label_id();
        if let Some(app) = self.legacy_app_name() {
            format!("{app} · {}", tr(id))
        } else if let Some(device) = self
            .label
            .strip_prefix(english(id))
            .and_then(|rest| rest.strip_prefix(" · "))
        {
            let device = crate::app::Launcher::localized_device_label(device);
            format!("{} · {device}", tr(id))
        } else {
            self.label.clone()
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecentApp {
    pub package: String,
    pub icon_png: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub language: Language,
    pub appearance: Appearance,
    pub reduced_effects: bool,
    pub refresh_on_open: bool,
    pub restore_setup: bool,
    pub serial: Option<String>,
    pub setup: Draft,
    pub recent: Vec<Recent>,
    pub connections: crate::connectivity::SavedConnections,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            language: Language::System,
            appearance: Appearance::GlassDark,
            reduced_effects: false,
            refresh_on_open: true,
            restore_setup: true,
            serial: None,
            setup: Draft::default(),
            recent: Vec::new(),
            connections: Default::default(),
        }
    }
}

impl Preferences {
    fn path() -> Result<PathBuf, String> {
        let base = if cfg!(windows) {
            std::env::var_os("APPDATA").map(PathBuf::from)
        } else if cfg!(target_os = "macos") {
            user_home().map(|home| home.join("Library/Application Support"))
        } else {
            std::env::var_os("XDG_CONFIG_HOME")
                .map(PathBuf::from)
                .or_else(|| user_home().map(|home| home.join(".config")))
        };
        Ok(base
            .ok_or(tr("ui.your.system.configuration.directory.is.unavailable"))?
            .join("Miravryn")
            .join("preferences.json"))
    }

    pub fn load() -> Result<Self, String> {
        match std::fs::read(Self::path()?) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|error| error.to_string()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error.to_string()),
        }
    }

    pub fn save(&self) -> Result<(), String> {
        let path = Self::path()?;
        let directory = path.parent().expect("preferences path has a parent");
        std::fs::create_dir_all(directory).map_err(|error| error.to_string())?;
        let file = tempfile::NamedTempFile::new_in(directory).map_err(|error| error.to_string())?;
        serde_json::to_writer_pretty(file.as_file(), self).map_err(|error| error.to_string())?;
        file.as_file()
            .sync_all()
            .map_err(|error| error.to_string())?;
        file.persist(path).map_err(|error| error.to_string())?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn language_preference_round_trips_with_existing_settings() {
        let mut old: Preferences = serde_json::from_str(
            r#"{"appearance":"GlassLight","reduced_effects":true,"refresh_on_open":false}"#,
        )
        .unwrap();
        assert_eq!(old.language, Language::System);
        for language in Language::ALL {
            old.language = language;
            let read: Preferences =
                serde_json::from_slice(&serde_json::to_vec(&old).unwrap()).unwrap();
            assert_eq!(read.language, language);
            assert_eq!(read.appearance, Appearance::GlassLight);
            assert!(read.reduced_effects);
            assert!(!read.refresh_on_open);
        }
    }

    #[test]
    fn legacy_recents_distinguish_app_names_from_device_names() {
        let draft = Draft {
            source: Source::Virtual,
            ..Default::default()
        };
        let mut recent = Recent {
            label: "Brave · Virtual display".into(),
            draft,
            app: None,
        };
        assert_eq!(recent.legacy_app_name(), Some("Brave"));
        recent.label = "Virtual display · Android".into();
        assert_eq!(recent.legacy_app_name(), None);
        let mut serialized = serde_json::to_value(&recent).unwrap();
        assert!(serialized.get("app").is_none());
        serialized["app"] = serde_json::json!({"package": "example.app", "icon_png": null});
        assert_eq!(
            serde_json::from_value::<Recent>(serialized)
                .unwrap()
                .app
                .unwrap()
                .package,
            "example.app"
        );
    }

    #[test]
    fn gui_units_crop_and_mouse_actions_keep_core_semantics() {
        let mut draft = Draft::default();
        draft.set(Field::VideoRate, "2.5 Mbps".to_owned());
        draft.set(Field::AudioRate, "96.5 kbps".to_owned());
        draft.set(Field::ScreenTimeout, "2.5s".to_owned());
        draft.set_crop(0, "800".to_owned());
        draft.set_crop(1, "600".to_owned());
        draft.set_crop(3, "18".to_owned());
        draft.set_mouse_binding(6, 'b');
        assert_eq!(draft.value(Field::MouseBind), "bhsn:++b+");
        let config = draft.session("test".into(), None).unwrap();
        assert_eq!(config.video_bit_rate, Some(2_500_000));
        assert_eq!(config.audio.bit_rate, Some(96_500));
        assert!(
            config
                .advanced
                .server_args
                .iter()
                .any(|arg| arg == "crop=800:600:0:18")
        );
    }

    #[test]
    fn generated_recording_name_skips_existing_files() {
        let directory = tempfile::tempdir().unwrap();
        std::fs::write(directory.path().join("Miravryn-001.mkv"), "existing").unwrap();
        let mut draft = Draft::default();
        draft.set(
            Field::RecordDir,
            directory.path().to_string_lossy().into_owned(),
        );
        assert_eq!(draft.generated_name().unwrap(), "Miravryn-002");
    }

    #[test]
    fn flex_preserves_virtual_resolution_and_uses_stretched_output() {
        let mut d = Draft {
            source: Source::Virtual,
            ..Draft::default()
        };
        d.toggle(Flag::Flex, true);
        let cfg = d
            .session("test".into(), Some("com.android.settings".into()))
            .unwrap();
        assert!(cfg.advanced.flex_display);
        assert!(
            cfg.advanced
                .server_args
                .iter()
                .any(|arg| arg == "new_display=1080x1920")
        );
        assert!(cfg.max_size.is_none());
        assert_eq!(cfg.render_fit, RenderFit::Stretched);
        assert!(!cfg.window_aspect_ratio_lock);
    }

    #[test]
    fn saved_setup_round_trips_and_camera_keeps_automatic_orientation() {
        let mut p = Preferences::default();
        p.setup.source = Source::Camera;
        p.setup.set(Field::CameraFacing, "front".into());
        p.setup.set(Field::CameraSize, "1280x720".into());
        let p: Preferences = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
        let cfg = p.setup.session("test".into(), None).unwrap();
        assert!(cfg.advanced.camera);
        assert!(!cfg.control);
        assert!(cfg.max_size.is_none());
        assert!(
            cfg.advanced
                .server_args
                .iter()
                .any(|arg| arg == "camera_facing=front")
        );
        assert!(
            !cfg.advanced
                .server_args
                .iter()
                .any(|arg| arg.starts_with("capture_orientation"))
        );
    }
}
