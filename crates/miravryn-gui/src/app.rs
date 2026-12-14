use miravryn_i18n::{Language, count, english, locale, message as trf, set_locale, tr};

use std::time::{Duration, Instant};

use crate::connectivity::{Connectivity, ManualCode, PairMethod, PairState, WirelessMessage};
use iced::{
    Subscription, Task, Theme, keyboard, theme,
    widget::{image, svg},
    window,
};
use miravryn_adb::{AdbDeviceInfo, AdbDeviceState, AdbTransportKind};

use crate::{
    backend::{self, Action, AndroidApp, CameraMode, Capabilities, Event, Launch, Live},
    profile::{Appearance, Draft, Field, Flag, Preferences, Preset, Recent, RecentApp, Source},
    style::{self, Colors, Icon},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Home,
    Devices,
    Apps,
    Video,
    Audio,
    Controls,
    Virtual,
    Camera,
    Recording,
    Settings,
    About,
}

impl Page {
    pub const ROW: f32 = 32.0;
    pub const ROW_GAP: f32 = 2.0;
    pub const GROUP_LABEL: f32 = 18.0;
    pub const GROUP_GAP: f32 = 9.0;
    pub const WORKSPACE: [Self; 3] = [Self::Home, Self::Devices, Self::Apps];
    pub const SETUP: [Self; 6] = [
        Self::Video,
        Self::Audio,
        Self::Controls,
        Self::Virtual,
        Self::Camera,
        Self::Recording,
    ];
    pub const SYSTEM: [Self; 2] = [Self::Settings, Self::About];

    pub fn rail_y(self) -> f32 {
        let index = self as usize;
        let preceding_groups = usize::from(index >= Self::WORKSPACE.len())
            + usize::from(index >= Self::WORKSPACE.len() + Self::SETUP.len());
        Self::GROUP_LABEL
            + index as f32 * (Self::ROW + Self::ROW_GAP)
            + preceding_groups as f32 * (Self::GROUP_LABEL + Self::GROUP_GAP - Self::ROW_GAP)
    }

    pub fn title(self) -> &'static str {
        use Page::*;
        match self {
            Home => tr("ui.overview"),
            Devices => tr("ui.devices"),
            Apps => tr("ui.applications"),
            Video => tr("ui.video.display"),
            Audio => tr("ui.audio"),
            Controls => tr("ui.controls"),
            Virtual => tr("ui.virtual.display"),
            Camera => tr("ui.camera"),
            Recording => tr("ui.recording"),
            Settings => tr("ui.settings"),
            About => tr("ui.about"),
        }
    }

    pub fn icon(self) -> Icon {
        use Page::*;
        match self {
            Home => Icon::Home,
            Devices => Icon::Devices,
            Apps => Icon::Apps,
            Video => Icon::Video,
            Audio => Icon::Audio,
            Controls => Icon::Controls,
            Virtual => Icon::Display,
            Camera => Icon::Camera,
            Recording => Icon::Record,
            Settings => Icon::Settings,
            About => Icon::About,
        }
    }
}

#[derive(Debug)]
pub struct NavLens {
    pub y: f32,
    velocity: f32,
    target: f32,
    time: Option<Instant>,
}

impl NavLens {
    fn new(page: Page) -> Self {
        let y = page.rail_y();
        Self {
            y,
            velocity: 0.0,
            target: y,
            time: None,
        }
    }

    fn follow(&mut self, page: Page, now: Instant) {
        self.step(now);
        self.target = page.rail_y();
        self.time = Some(now);
    }

    fn step(&mut self, now: Instant) {
        let Some(previous) = self.time else { return };
        let elapsed = now.saturating_duration_since(previous).as_secs_f32();
        if elapsed == 0.0 {
            return;
        }
        // Critically damped spring. Retargeting keeps position and velocity continuous.
        let frequency = 18.0;
        let displacement = self.y - self.target;
        let slope = self.velocity + frequency * displacement;
        let decay = (-frequency * elapsed).exp();
        self.y = self.target + (displacement + slope * elapsed) * decay;
        self.velocity = (self.velocity - frequency * slope * elapsed) * decay;
        self.time = Some(now);
        if (self.y - self.target).abs() < 0.20 && self.velocity.abs() < 4.0 {
            self.time = None;
            self.y = self.target;
            self.velocity = 0.0;
        }
    }

    pub fn stretch(&self) -> f32 {
        (self.velocity / 125.0).clamp(-10.0, 10.0)
    }
}

#[cfg(test)]
#[test]
fn liquid_lens_preserves_momentum_on_retarget_and_settles() {
    let start = Instant::now();
    let mut lens = NavLens::new(Page::Home);
    lens.follow(Page::Camera, start);
    let middle = start + Duration::from_millis(86);
    lens.step(middle);
    assert!(lens.y > Page::Home.rail_y() && lens.y < Page::Camera.rail_y());
    let (position, velocity) = (lens.y, lens.velocity);
    lens.follow(Page::Apps, middle);
    assert_eq!((lens.y, lens.velocity), (position, velocity));
    lens.step(start + Duration::from_secs(1));
    assert_eq!(lens.y, Page::Apps.rail_y());
    assert!(lens.time.is_none());
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Method {
    #[default]
    Usb,
    Wifi,
    Wireless,
}

impl Method {
    pub const ALL: [Self; 3] = [Self::Usb, Self::Wifi, Self::Wireless];
    pub fn label(self) -> &'static str {
        match self {
            Self::Usb => "USB",
            Self::Wifi => "Wi-Fi",
            Self::Wireless => tr("ui.wireless.pairing"),
        }
    }
}

#[derive(Debug, Clone)]
pub enum Message {
    Go(Page),
    NavFrame(Instant),
    Resize(iced::Size),
    WindowOpened(window::Id),
    ChromeReady(bool),
    WindowMaximized(bool),
    WindowMinimize,
    WindowToggleMax,
    WindowClose,
    VirtualApps,
    Field(Field, String),
    PickField(Field, String),
    ShowChoices(Field),
    Toggle(Flag, bool),
    Source(Source),
    Preset(Preset),
    Restore(usize),
    Appearance(Appearance),
    Language(Language),
    ReducedEffects(bool),
    Advanced,
    Custom(Field),
    ConfirmReset,
    CancelReset,
    PickFolder,
    FolderPicked(Result<Option<String>, String>),
    GenerateName,
    Tick,
    LoadCapabilities,
    Capabilities(Result<Capabilities, String>),
    Crop(usize, String),
    MouseMapping(usize, char),
    ShortcutKey(usize, &'static str, bool),
    AddShortcut,
    RemoveShortcut(usize),
    RefreshOnOpen(bool),
    RestoreSetup(bool),
    Save,
    Reset,
    SystemTheme(theme::Mode),
    Close(window::Id),
    SelectDevice(String),
    Refresh,
    Devices(Result<Vec<AdbDeviceInfo>, String>, bool),
    Method(Method),
    Host(String),
    Port(String),
    WirelessHost(String),
    WirelessPort(String),
    PairAddress(String),
    Code(ManualCode),
    Connect,
    Wireless(WirelessMessage),
    EnableWifi,
    LoadApps,
    Apps(Result<Vec<AndroidApp>, String>, bool),
    Search(String),
    AppPage(usize),
    AppTarget(Source),
    SelectApp(String),
    OpenApp,
    LoadCameras,
    Cameras(Result<Vec<CameraMode>, String>),
    ChooseCamera(String),
    Start,
    StartAs(Source),
    Event(Event),
    Live(Action),
    Companion,
    ToggleLicenses,
    OpenDocument(std::path::PathBuf),
    Dismiss,
    Volume(u16),
    Brightness(u16),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Work {
    Refresh,
    Apps,
    Cameras,
    Capabilities,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LiveState {
    Starting,
    Active,
    Stopping,
}

pub struct Running {
    handle: Live,
    pub state: LiveState,
    pub source: Source,
    pub serial: String,
    pub controls: bool,
    pub record_path: Option<std::path::PathBuf>,
    pub recording_since: Option<Instant>,
    pub topmost: bool,
    pub fullscreen: bool,
}

#[derive(Debug, Clone)]
pub struct Notice {
    pub label: String,
    pub error: bool,
}

pub enum RecordResult {
    Saved(std::path::PathBuf),
    Missing,
    Failed(String),
}

impl RecordResult {
    pub fn error(&self) -> bool {
        !matches!(self, Self::Saved(_))
    }

    pub fn description(&self) -> String {
        match self {
            Self::Saved(path) => trf("ui.saved.to.path", &[("path", &path.display().to_string())]),
            Self::Missing => tr("ui.session.ended.before.a.recording.was.saved").into(),
            Self::Failed(error) => trf("ui.session_error", &[("error", error)]),
        }
    }
}

pub struct Launcher {
    pub page: Page,
    pub width: f32,
    pub window_size: iced::Size,
    pub custom_chrome: bool,
    pub maximized: bool,
    window_id: Option<window::Id>,
    pub lens: NavLens,
    pub preferences: Preferences,
    pub draft: Draft,
    pub logo: Option<image::Handle>,
    pub dark_art: svg::Handle,
    pub light_art: svg::Handle,
    pub device_art: Option<image::Handle>,
    pub recent_icons: Vec<Option<image::Handle>>,
    dark_aurora: std::cell::OnceCell<crate::artwork::Aurora>,
    light_aurora: std::cell::OnceCell<crate::artwork::Aurora>,
    pub advanced: bool,
    pub custom_fields: std::collections::BTreeSet<Field>,
    pub expanded_choices: Option<Field>,
    pub show_licenses: bool,
    pub reset_pending: bool,
    pub choosing_folder: bool,
    pub record_result: Option<RecordResult>,
    pub system_theme: theme::Mode,
    pub devices: Vec<AdbDeviceInfo>,
    pub serial: Option<String>,
    pub busy: Option<Work>,
    pub notice: Option<Notice>,
    pub method: Method,
    pub wireless: Connectivity,
    pub host: String,
    pub port: String,
    pub wireless_host: String,
    pub wireless_port: String,
    pub pair_address: String,
    pub code: String,
    pub apps: Option<Vec<AndroidApp>>,
    pub search: String,
    pub app_page: usize,
    pub app_target: Source,
    pub selected_app: Option<String>,
    pub cameras: Option<Vec<CameraMode>>,
    pub capabilities: Option<Capabilities>,
    pub live: Option<Running>,
    pub companion: bool,
    pub volume: Option<u16>,
    pub brightness: Option<u16>,
    pub(crate) exit: Option<window::Id>,
}

impl Launcher {
    pub fn boot() -> (Self, Task<Message>) {
        let (preferences, preference_error) = match Preferences::load() {
            Ok(preferences) => (preferences, None),
            Err(error) => (Preferences::default(), Some(error)),
        };
        set_locale(preferences.language.resolve());
        let notice = preference_error.map(|error| Notice {
            label: trf(
                "ui.could.not.load.preferences.using.defaults.error",
                &[("error", &error)],
            ),
            error: true,
        });
        let draft = if preferences.restore_setup {
            preferences.setup.clone()
        } else {
            Draft::default()
        };
        let mut state = Self {
            page: Page::Home,
            width: crate::LAUNCHER_SIZE.width,
            window_size: crate::LAUNCHER_SIZE,
            custom_chrome: false,
            maximized: false,
            window_id: None,
            lens: NavLens::new(Page::Home),
            draft,
            serial: preferences.serial.clone(),
            preferences,
            logo: backend::image_handle(include_bytes!("../../../logo.png")),
            dark_art: style::illustration(true),
            light_art: style::illustration(false),
            device_art: backend::image_handle(include_bytes!("../assets/session-devices.png")),
            recent_icons: Vec::new(),
            dark_aurora: Default::default(),
            light_aurora: Default::default(),
            advanced: false,
            custom_fields: Default::default(),
            expanded_choices: None,
            show_licenses: false,
            reset_pending: false,
            choosing_folder: false,
            record_result: None,
            system_theme: theme::Mode::Dark,
            devices: Vec::new(),
            busy: None,
            notice,
            method: Method::Usb,
            wireless: Connectivity::default(),
            host: String::new(),
            port: "5555".into(),
            wireless_host: String::new(),
            wireless_port: String::new(),
            pair_address: String::new(),
            code: String::new(),
            apps: None,
            search: String::new(),
            app_page: 0,
            app_target: Source::Physical,
            selected_app: None,
            cameras: None,
            capabilities: None,
            live: None,
            companion: true,
            volume: None,
            brightness: None,
            exit: None,
        };
        state.update_recent_icons();
        let refresh = if state.preferences.refresh_on_open {
            state.refresh()
        } else {
            Task::none()
        };
        (
            state,
            Task::batch([refresh, iced::system::theme().map(Message::SystemTheme)]),
        )
    }

    pub fn title(&self) -> String {
        if self.live.is_some() {
            tr("ui.miravryn.live.session").into()
        } else {
            "Miravryn".into()
        }
    }

    pub fn subscription(&self) -> Subscription<Message> {
        Subscription::batch([
            self.wireless_subscription(),
            if self.lens.time.is_some() && self.full_glass() {
                iced::time::every(Duration::from_millis(16)).map(Message::NavFrame)
            } else {
                Subscription::none()
            },
            if self.live.as_ref().is_some_and(|live| {
                live.state == LiveState::Active && live.recording_since.is_some()
            }) && (self.page == Page::Recording || self.companion)
            {
                iced::time::every(Duration::from_secs(1)).map(|_| Message::Tick)
            } else {
                Subscription::none()
            },
            window::resize_events().map(|(_, size)| Message::Resize(size)),
            window::open_events().map(Message::WindowOpened),
            window::close_requests().map(Message::Close),
            iced::system::theme_changes().map(Message::SystemTheme),
            keyboard::listen().filter_map(|event| match event {
                keyboard::Event::KeyPressed {
                    key: keyboard::Key::Named(keyboard::key::Named::F5),
                    ..
                } => Some(Message::Refresh),
                keyboard::Event::KeyPressed {
                    key: keyboard::Key::Named(keyboard::key::Named::F6),
                    ..
                } => Some(Message::Companion),
                _ => None,
            }),
        ])
    }

    pub fn dark(&self) -> bool {
        match self.preferences.appearance {
            Appearance::Dark | Appearance::GlassDark => true,
            Appearance::Light | Appearance::GlassLight => false,
            Appearance::System => self.system_theme != theme::Mode::Light,
        }
    }

    pub fn colors(&self) -> Colors {
        Colors::new(self.dark(), self.preferences.appearance.glass())
            .with_reduced(self.preferences.reduced_effects)
    }

    pub fn full_glass(&self) -> bool {
        self.preferences.appearance.glass() && !self.preferences.reduced_effects
    }

    pub fn aurora(&self) -> &crate::artwork::Aurora {
        self.aurora_for(self.dark())
    }

    pub fn aurora_for(&self, dark: bool) -> &crate::artwork::Aurora {
        let scene = if dark {
            &self.dark_aurora
        } else {
            &self.light_aurora
        };
        scene.get_or_init(|| crate::artwork::Aurora::new(dark))
    }
    pub fn theme(&self) -> Theme {
        self.colors().theme()
    }

    pub fn window_style(&self, theme: &Theme) -> theme::Style {
        let mut style = theme::default(theme);
        // Tiny-skia invalidates the whole buffer when the background changes.
        // Give each page a distinct float value with the same visible 8-bit color.
        let red = &mut style.background_color.r;
        *red = f32::from_bits(red.to_bits() + self.page as u32);
        style
    }

    pub fn selected(&self) -> Option<&AdbDeviceInfo> {
        self.devices
            .iter()
            .find(|device| Some(&device.serial) == self.serial.as_ref())
    }

    pub fn ready(&self) -> Option<&AdbDeviceInfo> {
        self.selected()
            .filter(|device| device.state == AdbDeviceState::Device)
    }

    pub fn can_start(&self) -> bool {
        self.ready().is_some()
            && self.live.is_none()
            && self.busy.is_none()
            && !self.wireless.busy()
    }

    pub fn device_label(device: &AdbDeviceInfo) -> String {
        let label = Self::device_label_for_storage(device);
        Self::localized_device_label(&label).to_owned()
    }

    pub(crate) fn device_label_for_storage(device: &AdbDeviceInfo) -> String {
        device
            .model
            .as_deref()
            .or(device.device.as_deref())
            .unwrap_or(english("ui.android.device"))
            .replace('_', " ")
    }

    pub(crate) fn localized_device_label(label: &str) -> &str {
        if label == english("ui.android.device") {
            tr("ui.android.device")
        } else {
            label
        }
    }

    pub fn transport(device: &AdbDeviceInfo) -> &'static str {
        match device.transport_kind {
            AdbTransportKind::Usb => "USB",
            AdbTransportKind::TcpIp => "Wi-Fi (ADB)",
            _ => "ADB",
        }
    }

    pub fn state_label(device: &AdbDeviceInfo) -> &'static str {
        match device.state {
            AdbDeviceState::Device => tr("ui.ready"),
            AdbDeviceState::Unauthorized => tr("ui.authorize.on.android"),
            AdbDeviceState::Offline => tr("ui.offline"),
            _ => tr("ui.unavailable"),
        }
    }

    pub(crate) fn refresh(&mut self) -> Task<Message> {
        if self.busy.is_some() || self.wireless.busy() {
            return Task::none();
        }
        self.busy = Some(Work::Refresh);
        backend::background(backend::devices, |result| Message::Devices(result, false))
    }

    fn select(&mut self, serial: Option<String>) {
        if self.serial != serial {
            self.serial = serial;
            self.apps = None;
            self.selected_app = None;
            self.app_page = 0;
            self.cameras = None;
            self.capabilities = None;
        }
    }

    pub(crate) fn set_devices(&mut self, devices: Vec<AdbDeviceInfo>, connected: bool) {
        let still_selected = self
            .serial
            .as_ref()
            .filter(|serial| devices.iter().any(|device| &device.serial == *serial))
            .cloned();
        let serial = if connected {
            devices.first().map(|d| d.serial.clone())
        } else {
            still_selected.or_else(|| {
                devices
                    .iter()
                    .find(|d| d.state == AdbDeviceState::Device)
                    .or_else(|| devices.first())
                    .map(|d| d.serial.clone())
            })
        };
        self.wireless.update_verified(&devices);
        self.devices = devices;
        self.select(serial);
    }

    pub(crate) fn notice(&mut self, label: impl Into<String>, error: bool) {
        self.notice = Some(Notice {
            label: label.into(),
            error,
        });
    }

    pub(crate) fn save(&mut self) -> Result<(), String> {
        self.preferences.serial = self.serial.clone();
        if self.preferences.restore_setup {
            self.preferences.setup = self.draft.clone();
        }
        self.preferences.save()
    }

    fn update_recent_icons(&mut self) {
        self.recent_icons = self
            .preferences
            .recent
            .iter()
            .map(|recent| {
                let app = recent.app.as_ref()?;
                self.apps
                    .as_ref()
                    .and_then(|catalog| {
                        catalog
                            .iter()
                            .find(|entry| entry.package == app.package)?
                            .icon
                            .clone()
                    })
                    .or_else(|| backend::app_icon(app.icon_png.as_deref()?))
            })
            .collect();
    }

    fn fill_recent_metadata(&mut self, apps: &[AndroidApp]) -> bool {
        let mut changed = false;
        for recent in &mut self.preferences.recent {
            if recent
                .app
                .as_ref()
                .is_some_and(|app| app.icon_png.is_some())
            {
                continue;
            }
            let found = if let Some(app) = &recent.app {
                apps.iter().find(|entry| entry.package == app.package)
            } else if let Some(name) = recent.legacy_app_name() {
                let mut matches = apps.iter().filter(|entry| entry.name == name);
                matches.next().filter(|_| matches.next().is_none())
            } else {
                None
            };
            if let Some(entry) = found {
                let metadata = RecentApp {
                    package: entry.package.clone(),
                    icon_png: entry.icon_png.clone(),
                };
                if recent.app.as_ref() != Some(&metadata) {
                    recent.app = Some(metadata);
                    changed = true;
                }
            }
        }
        changed
    }

    fn load_apps(&mut self, silent: bool) -> Task<Message> {
        if let Some(serial) = self.ready().map(|device| device.serial.clone()) {
            self.busy = Some(Work::Apps);
            backend::background(
                move || backend::apps(serial),
                move |result| Message::Apps(result, silent),
            )
        } else {
            Task::none()
        }
    }

    fn start(&mut self, source: Source, app: Option<String>) -> Task<Message> {
        if !self.can_start() {
            return Task::none();
        }
        let device = self.ready().expect("ready already checked");
        let label = Self::device_label_for_storage(device);
        let serial = device.serial.clone();
        let mut draft = self.draft.clone();
        draft.source = source;
        let mut launch_setup = draft.clone();
        if launch_setup.flag(Flag::Record)
            && launch_setup.value(Field::RecordName).trim().is_empty()
        {
            match launch_setup.generated_name() {
                Ok(name) => launch_setup.set(Field::RecordName, name),
                Err(error) => {
                    self.notice(error, true);
                    return Task::none();
                }
            }
        }
        if let Err(error) = launch_setup.session(serial.clone(), app.clone()) {
            self.notice(error, true);
            return Task::none();
        }
        let record_path = launch_setup.record_path().ok().flatten();
        let target_app = app.as_ref().and_then(|package| {
            self.apps
                .as_ref()
                .and_then(|apps| apps.iter().find(|app| &app.package == package))
        });
        let heading = target_app.map_or_else(
            || format!("{} · {label}", english(source.label_id())),
            |entry| format!("{} · {}", entry.name, english(source.label_id())),
        );
        let recent_app = app.as_ref().map(|package| RecentApp {
            package: package.clone(),
            icon_png: target_app.and_then(|entry| entry.icon_png.clone()),
        });
        match Live::start(&Launch {
            device: serial.clone(),
            setup: launch_setup,
            app,
            locale: locale(),
        }) {
            Ok((handle, events)) => {
                self.volume = None;
                self.brightness = None;
                self.record_result = None;
                self.live = Some(Running {
                    handle,
                    state: LiveState::Starting,
                    source,
                    serial,
                    controls: false,
                    record_path,
                    recording_since: None,
                    topmost: draft.flag(Flag::Topmost),
                    fullscreen: draft.flag(Flag::Fullscreen),
                });
                self.companion = true;
                self.notice = None;
                self.draft.source = source;
                self.preferences
                    .recent
                    .retain(|recent| recent.label != heading);
                self.preferences.recent.insert(
                    0,
                    Recent {
                        label: heading,
                        draft,
                        app: recent_app,
                    },
                );
                self.preferences.recent.truncate(4);
                self.update_recent_icons();
                if let Err(error) = self.save() {
                    self.notice(
                        trf("ui.could.not.save.preferences.error", &[("error", &error)]),
                        true,
                    );
                }
                Task::run(events, Message::Event)
            }
            Err(error) => {
                self.notice(error, true);
                Task::none()
            }
        }
    }

    pub fn app_in_live_target(&self) -> bool {
        self.live.as_ref().is_some_and(|live| {
            live.state == LiveState::Active
                && live.controls
                && live.source == self.app_target
                && Some(&live.serial) == self.serial.as_ref()
        })
    }

    pub fn can_open_app(&self) -> bool {
        self.selected_app.is_some()
            && (self.app_in_live_target() || self.can_start() && self.draft.flag(Flag::Control))
    }

    fn live_action(&mut self, action: Action) {
        if let Some(live) = &mut self.live {
            let stopping = matches!(action, Action::Stop);
            if (stopping || live.state == LiveState::Active) && live.state != LiveState::Stopping {
                match live.handle.send(action) {
                    Ok(()) if stopping => {
                        live.state = LiveState::Stopping;
                    }
                    Ok(()) => {}
                    Err(error) => self.notice(
                        trf(
                            "ui.could.not.reach.the.live.surface.error",
                            &[("error", &error)],
                        ),
                        true,
                    ),
                }
            }
        }
    }

    pub(crate) fn scroll_top(page: Page) -> Task<Message> {
        iced::widget::operation::scroll_to(
            format!("page-{page:?}"),
            iced::widget::scrollable::AbsoluteOffset { x: 0.0, y: 0.0 },
        )
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        use Message::*;
        match message {
            Wireless(message) => return self.update_wireless(message),
            Resize(size) => {
                self.width = size.width;
                self.window_size = size;
                if let Some(id) = self.window_id.filter(|_| self.custom_chrome) {
                    return window::is_maximized(id).map(WindowMaximized);
                }
            }
            WindowOpened(id) => {
                self.window_id = Some(id);
                #[cfg(windows)]
                return window::run(id, crate::chrome::install).map(ChromeReady);
            }
            ChromeReady(value) => self.custom_chrome = value,
            WindowMaximized(value) => self.maximized = value,
            WindowMinimize => {
                if let Some(id) = self.window_id {
                    return window::minimize(id, true);
                }
            }
            WindowToggleMax => {
                if let Some(id) = self.window_id {
                    return window::toggle_maximize(id);
                }
            }
            WindowClose => {
                if let Some(id) = self.window_id {
                    return self.update(Close(id));
                }
            }
            NavFrame(now) => self.lens.step(now),
            Go(page) => {
                self.expanded_choices = None;
                let changed = self.page != page;
                if changed && self.page == Page::Devices {
                    self.stop_wireless_page();
                }
                if self.page != page {
                    self.advanced = false;
                    self.reset_pending = false;
                    if self.full_glass() {
                        self.lens.follow(page, Instant::now());
                    } else {
                        self.lens = NavLens::new(page);
                    }
                }
                self.page = page;
                self.notice = None;
                let top = if changed {
                    Self::scroll_top(page)
                } else {
                    Task::none()
                };
                if page == Page::Apps && self.apps.is_none() {
                    return Task::batch([top, self.update(LoadApps)]);
                }
                if page == Page::Devices
                    && self.method == crate::app::Method::Wireless
                    && self.wireless.mode == PairMethod::Qr
                    && matches!(self.wireless.state, PairState::Idle | PairState::Cancelled)
                {
                    return Task::batch([top, self.update_wireless(WirelessMessage::Generate)]);
                }
                return top;
            }
            VirtualApps => {
                self.app_target = crate::profile::Source::Virtual;
                return self.update(Go(Page::Apps));
            }
            Field(field, value) => {
                let changed = self.draft.value(field) != value;
                if field == crate::profile::Field::CameraFacing
                    && (changed || !self.draft.value(crate::profile::Field::CameraId).is_empty())
                {
                    for key in [
                        crate::profile::Field::CameraId,
                        crate::profile::Field::CameraSize,
                        crate::profile::Field::CameraFps,
                    ] {
                        self.draft.set(key, String::new());
                    }
                    self.draft.toggle(Flag::HighSpeed, false);
                }
                if field == crate::profile::Field::AudioSource
                    && !matches!(value.as_str(), "auto" | "playback")
                {
                    self.draft.toggle(Flag::AudioDuplicate, false);
                }
                if changed {
                    let dependent = match field {
                        crate::profile::Field::VideoCodec => {
                            Some(crate::profile::Field::VideoEncoder)
                        }
                        crate::profile::Field::AudioCodec => {
                            Some(crate::profile::Field::AudioEncoder)
                        }
                        crate::profile::Field::CameraSize if !value.is_empty() => {
                            Some(crate::profile::Field::CameraAspect)
                        }
                        crate::profile::Field::CameraAspect if !value.is_empty() => {
                            Some(crate::profile::Field::CameraSize)
                        }
                        _ => None,
                    };
                    if let Some(dependent) = dependent {
                        self.draft.set(dependent, String::new());
                        self.custom_fields.remove(&dependent);
                    }
                }
                self.draft.set(field, value);
            }
            PickField(field, value) => {
                self.expanded_choices = None;
                self.custom_fields.remove(&field);
                return self.update(Field(field, value));
            }
            ShowChoices(field) => {
                self.expanded_choices = (self.expanded_choices != Some(field)).then_some(field);
            }
            Toggle(flag, value) => {
                self.draft.toggle(flag, value);
                if flag == Flag::ViewAudio && !value {
                    self.draft.toggle(Flag::AudioRequired, false);
                    self.draft.toggle(Flag::AudioDuplicate, false);
                }
                if flag == Flag::AudioDuplicate && value {
                    self.draft
                        .set(crate::profile::Field::AudioSource, "playback".into());
                }
            }
            Source(source) => self.draft.source = source,
            Preset(preset) => self.draft.apply(preset),
            Restore(index) => {
                if let Some(recent) = self.preferences.recent.get(index) {
                    self.draft = recent.draft.clone();
                    self.notice(tr("ui.recent.configuration.loaded"), false);
                }
            }
            Appearance(value) => {
                self.preferences.appearance = value;
                self.lens = NavLens::new(self.page);
                if let Err(error) = self.save() {
                    self.notice(error, true);
                }
            }
            Language(value) => {
                self.preferences.language = value;
                let locale = value.resolve();
                set_locale(locale);
                self.notice = None;
                if matches!(self.wireless.state, PairState::Error(_)) {
                    self.wireless.state = PairState::Idle;
                }
                if let Some(live) = &mut self.live {
                    if let Err(error) = live.handle.send(Action::Locale(locale)) {
                        self.notice(
                            trf(
                                "ui.could.not.reach.the.live.surface.error",
                                &[("error", &error)],
                            ),
                            true,
                        );
                    }
                }
                if let Err(error) = self.save() {
                    self.notice(error, true);
                }
            }
            ReducedEffects(value) => {
                self.preferences.reduced_effects = value;
                self.lens = NavLens::new(self.page);
                if let Err(error) = self.save() {
                    self.notice(error, true);
                }
            }
            Advanced => self.advanced = !self.advanced,
            Custom(field) => {
                self.expanded_choices = None;
                self.custom_fields.insert(field);
            }
            ToggleLicenses => self.show_licenses = !self.show_licenses,
            OpenDocument(path) => {
                if let Err(error) = crate::folder::open_document(&path) {
                    self.notice(
                        trf(
                            "ui.could.not.open.path.error",
                            &[("path", &path.display().to_string()), ("error", &error)],
                        ),
                        true,
                    );
                }
            }
            ConfirmReset => self.reset_pending = true,
            CancelReset => self.reset_pending = false,
            PickFolder if !self.choosing_folder => {
                self.choosing_folder = true;
                return backend::background(crate::folder::choose_folder, FolderPicked);
            }
            FolderPicked(result) => {
                self.choosing_folder = false;
                match result {
                    Ok(Some(folder)) => self.draft.set(crate::profile::Field::RecordDir, folder),
                    Ok(None) => {}
                    Err(error) => self.notice(error, true),
                }
            }
            GenerateName => match self.draft.generated_name() {
                Ok(name) => self.draft.set(crate::profile::Field::RecordName, name),
                Err(error) => self.notice(error, true),
            },
            Tick => {}
            Crop(index, value) => self.draft.set_crop(index, value),
            MouseMapping(index, value) => self.draft.set_mouse_binding(index, value),
            ShortcutKey(index, key, selected) => {
                let mut groups = self.draft.shortcuts();
                if let Some(group) = groups.get_mut(index) {
                    if selected && group.iter().all(|value| value != key) {
                        group.push(key.into());
                    } else if !selected && group.len() > 1 {
                        group.retain(|value| value != key);
                    }
                }
                self.draft.set_shortcuts(groups);
            }
            AddShortcut => {
                let mut groups = self.draft.shortcuts();
                groups.push(vec!["lalt".into()]);
                self.draft.set_shortcuts(groups);
            }
            RemoveShortcut(index) => {
                let mut groups = self.draft.shortcuts();
                if groups.len() > 1 && index < groups.len() {
                    groups.remove(index);
                }
                self.draft.set_shortcuts(groups);
            }
            LoadCapabilities if self.busy.is_none() && self.live.is_none() => {
                if let Some(serial) = self.ready().map(|device| device.serial.clone()) {
                    self.busy = Some(Work::Capabilities);
                    return backend::background(
                        move || backend::capabilities(serial),
                        Capabilities,
                    );
                }
            }
            Capabilities(result) => {
                self.busy = None;
                match result {
                    Ok(value) => self.capabilities = Some(value),
                    Err(error) => self.notice(error, true),
                }
            }
            SystemTheme(mode) => self.system_theme = mode,
            RefreshOnOpen(value) => self.preferences.refresh_on_open = value,
            RestoreSetup(value) => self.preferences.restore_setup = value,
            Save => match self.save() {
                Ok(()) => self.notice(tr("ui.preferences.saved"), false),
                Err(error) => self.notice(
                    trf("ui.could.not.save.preferences.error", &[("error", &error)]),
                    true,
                ),
            },
            Reset if self.reset_pending => {
                self.reset_pending = false;
                self.draft = Draft::default();
                self.notice(tr("ui.session.options.reset.to.balanced.defaults"), false);
            }
            Close(id) => {
                self.wireless.cancel_all();
                let _ = self.save();
                if self.live.is_none() && !self.wireless.busy() {
                    return window::close(id);
                }
                self.exit = Some(id);
                if self.live.is_some() {
                    self.live_action(Action::Stop);
                }
            }
            Refresh => {
                self.notice = None;
                self.wireless.discovery_error = false;
                return self.refresh();
            }
            SelectDevice(serial) => {
                if self.busy.is_none() {
                    self.select(Some(serial));
                    if self.page == Page::Apps {
                        return self.update(LoadApps);
                    }
                }
            }
            Devices(result, connected) => {
                self.busy = None;
                match result {
                    Ok(devices) => {
                        self.set_devices(devices, connected);
                        if connected {
                            self.notice(tr("ui.android.connection.ready"), false);
                        }
                        if self.page == Page::Apps && self.apps.is_none() {
                            return self.update(LoadApps);
                        }
                        if self.page == Page::Home
                            && self.apps.is_none()
                            && self.preferences.recent.iter().any(|recent| {
                                recent.app.as_ref().map_or_else(
                                    || recent.legacy_app_name().is_some(),
                                    |app| app.icon_png.is_none(),
                                )
                            })
                        {
                            return self.load_apps(true);
                        }
                    }
                    Err(error) => self.notice(error, true),
                }
            }
            Method(method) => {
                if method != crate::app::Method::Wireless {
                    self.wireless.cancel_pairing();
                    self.code.clear();
                }
                self.method = method;
                self.notice = None;
                if method == crate::app::Method::Wireless
                    && self.wireless.mode == PairMethod::Qr
                    && matches!(self.wireless.state, PairState::Idle | PairState::Cancelled)
                {
                    return Task::batch([
                        Self::scroll_top(Page::Devices),
                        self.update_wireless(WirelessMessage::Generate),
                    ]);
                }
                return Self::scroll_top(Page::Devices);
            }
            Host(value) => self.host = value,
            Port(value) => self.port = value,
            WirelessHost(value) => self.wireless_host = value,
            WirelessPort(value) => self.wireless_port = value,
            PairAddress(value) => self.pair_address = value,
            Code(value) => self.code = value.0,
            Connect if self.busy.is_none() => match backend::endpoint(
                if self.method == crate::app::Method::Wireless {
                    &self.wireless_host
                } else {
                    &self.host
                },
                if self.method == crate::app::Method::Wireless {
                    &self.wireless_port
                } else {
                    &self.port
                },
            ) {
                Ok(address) => {
                    return self.update_wireless(WirelessMessage::ConnectManual(address));
                }
                Err(error) => self.notice(error, true),
            },
            EnableWifi if self.busy.is_none() && self.live.is_none() => {
                if let Some(serial) = self
                    .ready()
                    .filter(|d| d.transport_kind == AdbTransportKind::Usb)
                    .map(|d| d.serial.clone())
                {
                    return self.update_wireless(WirelessMessage::EnableClassic(serial));
                }
            }
            LoadApps
                if self.busy.is_none()
                    && !self
                        .live
                        .as_ref()
                        .is_some_and(|live| live.state == LiveState::Starting) =>
            {
                return self.load_apps(false);
            }
            Apps(result, silent) => {
                self.busy = None;
                match result {
                    Ok(apps) => {
                        let migrated = self.fill_recent_metadata(&apps);
                        if self
                            .selected_app
                            .as_ref()
                            .is_some_and(|pkg| apps.iter().all(|app| &app.package != pkg))
                        {
                            self.selected_app = None;
                        }
                        self.apps = Some(apps);
                        self.update_recent_icons();
                        if migrated && let Err(error) = self.preferences.save() {
                            self.notice(error, true);
                        }
                        self.app_page = 0;
                    }
                    Err(error) if !silent || self.page == Page::Apps => self.notice(error, true),
                    Err(_) => {}
                }
            }
            Search(query) => {
                self.search = query;
                self.app_page = 0;
                let query = self.search.trim().to_lowercase();
                if self.selected_app.as_ref().is_some_and(|id| {
                    self.apps.as_ref().is_some_and(|items| {
                        items.iter().any(|app| {
                            &app.package == id
                                && !app.package.contains(&query)
                                && !app.name.to_lowercase().contains(&query)
                        })
                    })
                }) {
                    self.selected_app = None;
                }
            }
            AppPage(index) => {
                self.app_page = index;
                return Self::scroll_top(Page::Apps);
            }
            AppTarget(source) => self.app_target = source,
            SelectApp(package) => self.selected_app = Some(package),
            OpenApp if self.can_open_app() => {
                if let Some(package) = self.selected_app.clone() {
                    if self.app_in_live_target() {
                        self.live_action(Action::Open(package));
                    } else {
                        return self.start(self.app_target, Some(package));
                    }
                }
            }
            LoadCameras if self.busy.is_none() && self.live.is_none() => {
                if let Some(serial) = self.ready().map(|device| device.serial.clone()) {
                    self.busy = Some(Work::Cameras);
                    return backend::background(move || backend::cameras(serial), Cameras);
                }
            }
            Cameras(result) => {
                self.busy = None;
                match result {
                    Ok(modes) => self.cameras = Some(modes),
                    Err(error) => self.notice(error, true),
                }
            }
            ChooseCamera(id) => {
                if self.draft.value(crate::profile::Field::CameraId) != id {
                    self.draft
                        .set(crate::profile::Field::CameraSize, String::new());
                }
                self.draft.set(crate::profile::Field::CameraId, id);
            }
            Start => return self.start(self.draft.source, None),
            StartAs(source) => return self.start(source, None),
            Event(backend::Event::Connected { controls }) => {
                if let Some(live) = &mut self.live {
                    if live.state != LiveState::Stopping {
                        live.state = LiveState::Active;
                        live.controls = controls;
                        if self.page == Page::Apps && self.apps.is_none() {
                            return self.update(LoadApps);
                        }
                    }
                }
            }
            Event(backend::Event::RecordingStarted) => {
                if let Some(live) = &mut self.live {
                    live.recording_since = Some(Instant::now());
                }
            }
            Event(backend::Event::Viewer {
                fullscreen,
                topmost,
            }) => {
                if let Some(live) = &mut self.live {
                    live.fullscreen = fullscreen;
                    live.topmost = topmost;
                }
            }
            Event(backend::Event::Finished {
                frames,
                tier,
                audio,
            }) => {
                let recording = self.live.take().and_then(|live| live.record_path);
                if let Some(id) = self.exit.take() {
                    return window::close(id);
                }
                let mut details = Vec::new();
                if frames > 0 {
                    details.push(count("session.frame", "ui.count.frames", frames));
                }
                if !tier.is_empty() {
                    details.push(tier);
                }
                if audio {
                    details.push(tr("ui.audio.received").into());
                }
                let detail = if details.is_empty() {
                    String::new()
                } else {
                    format!(" · {}", details.join(" · "))
                };
                if let Some(path) = recording {
                    if path.is_file() {
                        self.notice(
                            trf(
                                "ui.recording.saved.to.path.detail",
                                &[("path", &path.display().to_string()), ("detail", &detail)],
                            ),
                            false,
                        );
                        self.record_result = Some(RecordResult::Saved(path));
                    } else {
                        self.record_result = Some(RecordResult::Missing);
                        self.notice(tr("ui.session.ended.before.a.recording.was.saved"), true);
                    }
                } else {
                    self.notice(
                        trf("ui.session.ended.detail", &[("detail", &detail)]),
                        false,
                    );
                }
                return self.refresh();
            }
            Event(backend::Event::Failed(error)) => {
                if self
                    .live
                    .take()
                    .is_some_and(|live| live.record_path.is_some())
                {
                    self.record_result = Some(RecordResult::Failed(error.clone()));
                }
                if let Some(id) = self.exit.take() {
                    return window::close(id);
                }
                self.notice(trf("ui.session_error", &[("error", &error)]), true);
                // The device may be what failed; do not keep showing it as ready.
                return self.refresh();
            }
            Event(backend::Event::Notice(note)) => self.notice(note, true),
            Event(backend::Event::Volume(value)) => self.volume = Some(value.min(1000)),
            Event(backend::Event::Brightness(value)) => self.brightness = Some(value.min(1000)),
            Live(action) => self.live_action(action),
            Companion => self.companion = !self.companion,
            Volume(value) => {
                self.volume = Some(value);
                self.live_action(Action::Volume(value));
            }
            Brightness(value) => {
                self.brightness = Some(value);
                self.live_action(Action::Brightness(value));
            }
            Dismiss => self.notice = None,
            _ => {}
        }
        Task::none()
    }
}
