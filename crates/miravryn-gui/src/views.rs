use iced::{
    Alignment, Color, ContentFit,
    Length::{Fill, FillPortion},
    Padding,
    widget::{
        Column, Row, column, container, image, pick_list, row, rule, scrollable, slider, space,
        stack, svg, tooltip,
    },
};

use crate::{
    app::{Launcher, LiveState, Message, Method, Page, Work},
    backend::Action,
    optics::{self, Shape},
    profile::{Appearance, Field as F, Flag as T, Preset, Source},
    style::{
        self, ButtonStyle as B, Colors, Icon, Material, View, action, glyph, strong, typeface,
    },
};

const SIDEBAR_WIDTH: f32 = 192.0;
const PAGE_WIDTH: f32 = 1130.0;
const PAGE_GUTTER: f32 = 26.0;
const CAPTURE_ORIENTATION: &[(&str, &str)] = &[
    ("auto", "Follow device"),
    ("0", "0°"),
    ("90", "90°"),
    ("180", "180°"),
    ("270", "270°"),
    ("@", "Lock at start"),
    ("@0", "Lock at 0°"),
    ("@90", "Lock at 90°"),
    ("@180", "Lock at 180°"),
    ("@270", "Lock at 270°"),
    ("flip0", "Flip horizontally"),
    ("flip90", "Flip and rotate 90°"),
    ("flip180", "Flip and rotate 180°"),
    ("flip270", "Flip and rotate 270°"),
    ("@flip0", "Lock flipped 0°"),
    ("@flip90", "Lock flipped 90°"),
    ("@flip180", "Lock flipped 180°"),
    ("@flip270", "Lock flipped 270°"),
];
const VIEWER_ORIENTATION: &[(&str, &str)] = &[
    ("0", "0°"),
    ("90", "90°"),
    ("180", "180°"),
    ("270", "270°"),
    ("flip0", "Flip horizontally"),
    ("flip90", "Flip and rotate 90°"),
    ("flip180", "Flip and rotate 180°"),
    ("flip270", "Flip and rotate 270°"),
];
const AUDIO_SOURCES: &[(&str, &str)] = &[
    ("auto", "Automatic"),
    ("output", "Device output"),
    ("playback", "App playback"),
    ("mic", "Microphone"),
    ("mic-unprocessed", "Unprocessed microphone"),
    ("mic-camcorder", "Camera microphone"),
    ("mic-voice-recognition", "Voice recognition microphone"),
    ("mic-voice-communication", "Voice communication microphone"),
    ("voice-call", "Call audio"),
    ("voice-call-uplink", "Call microphone"),
    ("voice-call-downlink", "Call speaker"),
    ("voice-performance", "Live performance"),
];

#[derive(Debug, Clone, PartialEq, Eq)]
struct OptionLabel {
    key: String,
    label: String,
}

impl std::fmt::Display for OptionLabel {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.label)
    }
}

fn options<'a>(
    items: &[(&str, &str)],
    selected: &str,
    callback: impl Fn(String) -> Message + 'a,
    c: Colors,
) -> View<'a> {
    let items: Vec<_> = items
        .iter()
        .map(|&(key, label)| OptionLabel {
            key: key.to_owned(),
            label: label.to_owned(),
        })
        .collect();
    let selected = items.iter().find(|item| item.key == selected).cloned();
    pick_list(items, selected, move |item| callback(item.key))
        .placeholder("Choose an option")
        .padding([8, 11])
        .text_size(14)
        .width(Fill)
        .style(move |_, status| style::pick_style(c, status))
        .menu_style(move |_| style::menu_style(c))
        .into()
}

fn audio_source_detail(source: &str) -> &'static str {
    match source {
        "auto" | "output" => {
            "Capture device-wide output. Choose app playback to also keep sound on Android where supported."
        }
        "playback" => {
            "Capture supported Android apps. Turn on Keep playback on Android to hear them on the phone."
        }
        source if source.starts_with("mic") => {
            "Capture the phone’s microphone using the chosen Android mode."
        }
        _ => "This source depends on Android permissions and device support.",
    }
}

fn recording_time(started: Option<std::time::Instant>) -> String {
    let seconds = started.map_or(0, |time| time.elapsed().as_secs());
    if seconds >= 3600 {
        format!(
            "{}:{:02}:{:02}",
            seconds / 3600,
            seconds / 60 % 60,
            seconds % 60
        )
    } else {
        format!("{:02}:{:02}", seconds / 60, seconds % 60)
    }
}

fn attribution(name: &'static str, description: &'static str, c: Colors) -> View<'static> {
    row![strong(name, 14, c.ink).width(85), detail(description, c)]
        .spacing(10)
        .align_y(Alignment::Center)
        .into()
}

impl Launcher {
    pub fn view(&self) -> View<'_> {
        let c = self.colors();
        let header = row![
            typeface(self.page.title(), 34, c.ink).font(style::BOLD),
            space::horizontal(),
            if self.page == Page::Home {
                icon_button(
                    "Refresh",
                    Icon::Refresh,
                    self.busy.is_none().then_some(Message::Refresh),
                    c,
                    B::Quiet,
                )
            } else if self.page == Page::Apps {
                icon_button(
                    if self.app_in_live_target() {
                        "Open in session"
                    } else {
                        "Launch app"
                    },
                    Icon::Play,
                    self.can_open_app().then_some(Message::OpenApp),
                    c,
                    B::Primary,
                )
            } else if matches!(
                self.page,
                Page::Devices | Page::Apps | Page::Settings | Page::About
            ) {
                space::horizontal().width(0).into()
            } else {
                let (label, source) = match self.page {
                    Page::Virtual => ("Start virtual display", Some(Source::Virtual)),
                    Page::Camera => ("Start camera", Some(Source::Camera)),
                    _ => ("Start session", None),
                };
                icon_button(
                    label,
                    Icon::Play,
                    self.can_start()
                        .then_some(source.map_or(Message::Start, Message::StartAs)),
                    c,
                    B::Primary,
                )
            },
        ]
        .align_y(Alignment::Center)
        .width(Fill);
        let content = match self.page {
            Page::Home => self.home(c),
            Page::Devices => self.devices(c),
            Page::Apps => self.applications(c),
            Page::Video => self.video(c),
            Page::Audio => self.audio(c),
            Page::Controls => self.controls(c),
            Page::Virtual => self.virtual_display(c),
            Page::Camera => self.camera(c),
            Page::Recording => self.recording(c),
            Page::Settings => self.settings(c),
            Page::About => self.about(c),
        };
        let mut body = Column::new().spacing(15).width(Fill);
        if let Some(notice) = &self.notice {
            let color = if notice.error { c.danger } else { c.accent };
            body = body.push(
                container(
                    row![
                        glyph(
                            if notice.error {
                                Icon::About
                            } else {
                                Icon::Check
                            },
                            17.0,
                            color
                        ),
                        typeface(&notice.label, 14, c.ink).width(Fill),
                        action(
                            typeface("Dismiss", 13, c.muted),
                            Some(Message::Dismiss),
                            c,
                            B::Navigation(false)
                        ),
                    ]
                    .spacing(10)
                    .align_y(Alignment::Center),
                )
                .padding([8, 11])
                .style(move |_| style::panel(c.field, color, 10.0)),
            );
        }
        body = body.push(content);
        let page = scrollable(
            container(body)
                .width(Fill)
                .max_width(PAGE_WIDTH)
                .padding(Padding {
                    top: 6.0,
                    bottom: 22.0,
                    left: PAGE_GUTTER,
                    right: PAGE_GUTTER,
                }),
        )
        .width(Fill)
        .height(Fill)
        .direction(style::scrollbar())
        .style(move |theme, status| style::scroll_style(c, theme, status))
        .id(format!("page-{:?}", self.page));
        let header = container(header)
            .width(Fill)
            .max_width(PAGE_WIDTH)
            .padding(Padding {
                top: 15.0,
                bottom: 9.0,
                left: PAGE_GUTTER,
                right: PAGE_GUTTER,
            });
        let mut main = column![header, page].width(Fill).height(Fill);
        if self.live.is_some() {
            main = main.push(self.companion_bar(c));
        }
        let workspace = row![
            container(self.rail(c))
                .padding(Padding {
                    top: 9.0,
                    bottom: 9.0,
                    left: 9.0,
                    right: 0.0
                })
                .width(SIDEBAR_WIDTH)
                .height(Fill),
            main
        ]
        .width(Fill)
        .height(Fill);
        let chrome = if self.custom_chrome {
            column![self.title_bar(c), workspace]
        } else {
            column![workspace]
        }
        .width(Fill)
        .height(Fill);
        if c.glass {
            let backdrop = self.aurora().handle.clone();
            let attenuation = if self.page == Page::Home {
                if c.dark { 0.08 } else { 0.20 }
            } else if c.dark {
                0.44
            } else {
                0.46
            };
            stack![
                image(backdrop)
                    .width(Fill)
                    .height(Fill)
                    .content_fit(ContentFit::Cover),
                container(space::vertical())
                    .width(Fill)
                    .height(Fill)
                    .style(move |_| container::Style {
                        background: Some(c.bg.scale_alpha(attenuation).into()),
                        ..Default::default()
                    }),
                chrome
            ]
            .width(Fill)
            .height(Fill)
            .into()
        } else {
            chrome.into()
        }
    }

    fn title_bar(&self, c: Colors) -> View<'_> {
        let middle = if self.maximized {
            (Icon::Restore, "Restore down")
        } else {
            (Icon::Maximize, "Maximize")
        };
        let controls = [
            (Icon::Minimize, "Minimize", Message::WindowMinimize),
            (middle.0, middle.1, Message::WindowToggleMax),
            (Icon::Close, "Close", Message::WindowClose),
        ];
        let mut bar = row![
            container(
                row![self.brand(20), strong("Miravryn", 13, c.ink)]
                    .spacing(8)
                    .align_y(Alignment::Center)
            )
            .padding([0, 12]),
            space::horizontal(),
        ]
        .align_y(Alignment::Center)
        .width(Fill)
        .height(crate::chrome::HEIGHT);
        for (icon, label, message) in controls {
            let danger = matches!(icon, Icon::Close);
            let button = iced::widget::button(container(glyph(icon, 15.0, c.ink)).center(Fill))
                .width(crate::chrome::BUTTON)
                .height(crate::chrome::HEIGHT)
                .padding(0)
                .on_press(message)
                .style(move |_, state| style::caption_button(c, danger, state));
            let hint = container(typeface(label, 12, c.ink))
                .padding([5, 8])
                .style(move |_| style::panel(c.field, c.line, 8.0));
            bar = bar.push(tooltip(button, hint, tooltip::Position::Bottom).gap(3));
        }
        container(bar)
            .width(Fill)
            .style(move |_| style::caption(c))
            .into()
    }

    fn rail(&self, c: Colors) -> View<'_> {
        let brand = row![
            self.brand(43),
            column![
                strong("Miravryn", 21, c.ink),
                typeface("Beyond Mirroring.", 11, c.muted)
            ]
            .spacing(0),
        ]
        .spacing(10)
        .align_y(Alignment::Center);
        let mut navigation = Column::new().spacing(Page::GROUP_GAP).width(Fill);
        for (label, pages) in [
            ("Workspace", &Page::WORKSPACE[..]),
            ("Session setup", &Page::SETUP[..]),
            ("Preferences", &Page::SYSTEM[..]),
        ] {
            let mut group = Column::new().spacing(Page::ROW_GAP);
            for &page in pages {
                let selected = self.page == page;
                let magnification = if self.full_glass() {
                    (1.0 - (self.lens.y - page.rail_y()).abs() / Page::ROW)
                        .max(0.0)
                        .powi(2)
                } else {
                    0.0
                };
                let ink = if selected || magnification > 0.27 {
                    c.ink
                } else {
                    c.muted
                };
                let body = row![glyph(page.icon(), 17.0, ink), strong(page.title(), 14, ink)]
                    .align_y(Alignment::Center)
                    .spacing(10);
                group = group.push(
                    action(
                        optics::magnified(body.into(), magnification),
                        Some(Message::Go(page)),
                        c,
                        if c.glass {
                            B::LensRow
                        } else {
                            B::Navigation(selected)
                        },
                    )
                    .padding([4, 11])
                    .height(Page::ROW)
                    .width(Fill),
                );
            }
            navigation = navigation.push(column![
                container(strong(label, 11, c.muted))
                    .padding([0, 9])
                    .height(Page::GROUP_LABEL),
                group
            ]);
        }
        let mut navigation = stack![navigation].width(Fill);
        if self.full_glass() {
            navigation = navigation.push_under(optics::glass(
                self.aurora(),
                self.window_size,
                c,
                Shape::Lens {
                    y: self.lens.y,
                    stretch: self.lens.stretch(),
                },
            ));
        } else if c.glass {
            navigation = navigation.push_under(
                column![
                    space::vertical().height(self.page.rail_y()),
                    container(space::vertical())
                        .height(Page::ROW)
                        .width(Fill)
                        .style(move |_| style::panel(
                            c.tint.scale_alpha(0.82),
                            c.glint_cool().scale_alpha(0.58),
                            13.0
                        ))
                ]
                .width(Fill),
            );
        }
        let label = self
            .ready()
            .map_or("No device ready", |_| "Android device ready");
        let status = row![
            status_dot(if self.ready().is_some() {
                c.success
            } else {
                c.muted
            }),
            typeface(label, 12, c.muted)
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        let rail = container(
            column![
                container(brand).padding([3, 3]),
                divider(c),
                scrollable(navigation)
                    .height(Fill)
                    .width(Fill)
                    .direction(style::scrollbar())
                    .style(move |theme, status| style::scroll_style(c, theme, status)),
                container(status)
                    .padding([8, 9])
                    .width(Fill)
                    .style(move |_| style::surface(c, Material::Status)),
            ]
            .spacing(8)
            .height(Fill),
        )
        .padding([12, 10])
        .width(Fill)
        .height(Fill);
        if self.full_glass() {
            stack![rail]
                .width(Fill)
                .height(Fill)
                .push_under(optics::glass(
                    self.aurora(),
                    self.window_size,
                    c,
                    Shape::Rail,
                ))
                .into()
        } else {
            rail.style(move |_| style::surface(c, Material::Rail))
                .into()
        }
    }

    fn brand(&self, size: u32) -> View<'_> {
        self.logo.as_ref().map_or_else(
            || glyph(Icon::Monitor, size as f32, self.colors().accent).into(),
            |logo| {
                image(logo.clone())
                    .width(size)
                    .height(size)
                    .content_fit(ContentFit::Contain)
                    .into()
            },
        )
    }

    fn home(&self, c: Colors) -> View<'_> {
        let device = self.selected();
        let ready = self.ready();
        let spinner = self.busy == Some(Work::Refresh);
        let caption = if spinner {
            "Looking for Android devices…"
        } else if ready.is_some() {
            "Ready to mirror"
        } else if let Some(device) = device {
            Self::state_label(device)
        } else {
            "No device connected"
        };
        let status_color = if ready.is_some() { c.success } else { c.muted };
        let title = device.map(Self::device_label).unwrap_or_else(|| {
            if self.width < 920.0 {
                "Connect your phone"
            } else {
                "Connect an Android device"
            }
            .into()
        });
        let detail = if let Some(device) = ready {
            format!("Connected via {}", Self::transport(device))
        } else if let Some(device) = device {
            format!(
                "{} detected. Check the device connection.",
                Self::transport(device)
            )
        } else {
            "Use a USB cable or connect over your local network.".into()
        };
        let controls = if ready.is_some() {
            row![
                icon_button(
                    "Start session",
                    Icon::Play,
                    self.can_start().then_some(Message::Start),
                    c,
                    B::Primary
                ),
                label_button(
                    "Switch device",
                    Some(Message::Go(Page::Devices)),
                    c,
                    B::Quiet
                ),
            ]
            .spacing(9)
        } else {
            row![icon_button(
                "Open Devices",
                Icon::Arrow,
                Some(Message::Go(Page::Devices)),
                c,
                B::Primary
            )]
        };
        let hero_left = column![
            row![status_dot(status_color), strong(caption, 13, status_color)]
                .spacing(8)
                .align_y(Alignment::Center),
            row![
                glyph(Icon::Devices, 28.0, c.accent),
                typeface(title, 30, c.ink).font(style::BOLD)
            ]
            .spacing(9)
            .align_y(Alignment::Center),
            typeface(detail, 14, c.muted),
            space::vertical().height(2),
            controls,
        ]
        .spacing(8)
        .width(Fill);
        let art_width = if self.width < 920.0 { 165.0 } else { 288.0 };
        let art: View<'_> = if let Some(art) = &self.device_art {
            image(art.clone())
                .width(art_width)
                .height(if self.width < 920.0 { 146 } else { 166 })
                .content_fit(ContentFit::Contain)
                .into()
        } else {
            svg(if self.dark() {
                self.dark_art.clone()
            } else {
                self.light_art.clone()
            })
            .width(art_width)
            .height(145)
            .into()
        };
        let hero = container(
            row![hero_left, art]
                .spacing(14)
                .align_y(Alignment::Center)
                .width(Fill),
        )
        .padding([17, 26])
        .width(Fill);
        let hero: View<'_> = if self.full_glass() {
            stack![hero]
                .width(Fill)
                .push_under(optics::glass(
                    self.aurora(),
                    self.window_size,
                    c,
                    Shape::Hero,
                ))
                .into()
        } else {
            hero.style(move |_| style::surface(c, Material::Hero))
                .into()
        };

        let mut presets = Row::new().spacing(10);
        for preset in Preset::CHOICES {
            let selected = self.draft.preset == preset;
            let heading = row![
                strong(preset.to_string(), 15, c.ink),
                space::horizontal(),
                if selected {
                    View::from(glyph(Icon::Check, 15.0, c.accent))
                } else {
                    space::horizontal().width(15).into()
                }
            ];
            presets = presets.push(
                action(
                    row![
                        glyph(
                            match preset {
                                Preset::Performance => Icon::Speed,
                                Preset::Balanced => Icon::Balance,
                                _ => Icon::Quality,
                            },
                            if self.width < 900.0 { 19.0 } else { 25.0 },
                            c.accent
                        ),
                        column![
                            heading,
                            typeface(
                                preset.description().replace(" Mbps", "\u{a0}Mbps"),
                                12,
                                c.muted
                            )
                        ]
                        .spacing(5)
                        .width(Fill)
                    ]
                    .spacing(10)
                    .align_y(Alignment::Center),
                    Some(Message::Preset(preset)),
                    c,
                    B::Choice(selected),
                )
                .padding([12, 13])
                .width(FillPortion(1)),
            );
        }
        let source = pick_list(Source::ALL, Some(self.draft.source), Message::Source)
            .padding([8, 10])
            .text_size(14)
            .style(move |_, status| style::pick_style(c, status))
            .menu_style(move |_| style::menu_style(c))
            .width(160);
        let setup = column![
            row![
                glyph(Icon::Layers, 20.0, c.accent),
                heading("Session preset", c),
                space::horizontal(),
                source
            ]
            .spacing(8)
            .align_y(Alignment::Center),
            presets,
        ]
        .spacing(12);

        let mut recent = column![
            row![
                glyph(Icon::Clock, 20.0, c.accent),
                heading("Recent configurations", c)
            ]
            .spacing(8)
            .align_y(Alignment::Center)
        ]
        .spacing(9);
        if self.preferences.recent.is_empty() {
            recent = recent.push(
                container(
                    row![
                        glyph(Icon::Clock, 18.0, c.muted),
                        typeface("Your session configurations will appear here.", 14, c.muted)
                    ]
                    .spacing(10)
                    .align_y(Alignment::Center),
                )
                .padding([14, 15])
                .width(Fill)
                .style(move |_| style::surface(c, Material::Status)),
            );
        }
        for (index, item) in self.preferences.recent.iter().enumerate() {
            let application = item.app.is_some() || item.legacy_app_name().is_some();
            let icon: View<'_> = match self.recent_icons.get(index).and_then(Option::as_ref) {
                Some(icon) => image(icon.clone())
                    .width(27)
                    .height(27)
                    .content_fit(ContentFit::Contain)
                    .into(),
                None => glyph(
                    if application {
                        Icon::Apps
                    } else if item.draft.source.display() {
                        Icon::Display
                    } else {
                        Icon::Clock
                    },
                    17.0,
                    c.accent,
                )
                .into(),
            };
            recent = recent.push(
                action(
                    row![
                        container(icon).center(29),
                        typeface(&item.label, 14, c.ink).width(Fill),
                        typeface("Load setup", 13, c.accent),
                        glyph(Icon::Arrow, 14.0, c.accent)
                    ]
                    .align_y(Alignment::Center)
                    .spacing(9),
                    Some(Message::Restore(index)),
                    c,
                    B::Choice(false),
                )
                .padding([5, 12])
                .width(Fill),
            );
        }
        column![hero, setup, divider(c), recent].spacing(17).into()
    }

    fn devices(&self, c: Colors) -> View<'_> {
        let mut devices = column![
            row![
                heading("ADB devices", c),
                space::horizontal(),
                icon_button(
                    "Refresh devices",
                    Icon::Refresh,
                    self.busy.is_none().then_some(Message::Refresh),
                    c,
                    B::Quiet
                )
            ]
            .align_y(Alignment::Center)
        ]
        .spacing(9);
        if self.devices.is_empty() {
            devices = devices.push(empty(
                Icon::Devices,
                if self.busy == Some(Work::Refresh) {
                    "Looking for devices…"
                } else {
                    "No devices found"
                },
                "Enable USB debugging on Android, then connect and refresh.",
                c,
            ));
        }
        for device in &self.devices {
            let selected = self.serial.as_ref() == Some(&device.serial);
            let state = Self::state_label(device);
            let status = if state == "Ready" { c.success } else { c.muted };
            devices = devices.push(
                action(
                    row![
                        glyph(
                            Icon::Devices,
                            21.0,
                            if selected { c.accent } else { c.muted }
                        ),
                        column![
                            strong(Self::device_label(device), 15, c.ink),
                            typeface(
                                format!("{}  ·  {}", Self::transport(device), device.serial),
                                12,
                                c.muted
                            )
                        ]
                        .spacing(3)
                        .width(Fill),
                        status_dot(status),
                        typeface(state, 13, status),
                        if selected {
                            View::from(glyph(Icon::Check, 15.0, c.accent))
                        } else {
                            space::horizontal().width(15).into()
                        }
                    ]
                    .spacing(11)
                    .align_y(Alignment::Center),
                    self.busy
                        .is_none()
                        .then(|| Message::SelectDevice(device.serial.clone())),
                    c,
                    B::Choice(selected),
                )
                .padding([11, 13])
                .width(Fill),
            );
        }
        let methods = Row::with_children(Method::ALL.into_iter().map(|method| {
            icon_button(
                method.label(),
                match method {
                    Method::Usb => Icon::Usb,
                    Method::Wifi => Icon::Wifi,
                    Method::Wireless => Icon::Pair,
                },
                Some(Message::Method(method)),
                c,
                B::Choice(self.method == method),
            )
        }))
        .spacing(8);
        let allow = self.busy.is_none();
        let network = match self.method {
            Method::Usb => column![
                heading("Connect with a cable", c),
                detail("Unlock your device, switch on USB debugging in Developer options, and approve the Android authorization prompt. Then refresh the device list.", c),
            ].spacing(6),
            Method::Wifi => column![
                heading("Set up over USB or connect directly", c),
                detail("To enable classic Wi-Fi ADB, select an authorized USB device on the same network. You can also connect to a device already listening for ADB.", c),
                label_button("Enable Wi-Fi on selected USB device", (allow && self.live.is_none() && self.ready().is_some_and(|device|
                    device.transport_kind == miravryn_adb::AdbTransportKind::Usb)).then_some(Message::EnableWifi), c, B::Quiet),
                row![
                    form("Device IP or hostname", style::input("192.168.1.20", &self.host, c).on_input(Message::Host).into(), c),
                    form("Connection port", style::input("5555", &self.port, c).on_input(Message::Port).into(), c),
                ].spacing(12),
                icon_button("Connect", Icon::Link, allow.then_some(Message::Connect), c, B::Primary),
            ].spacing(11),
            Method::Wireless => column![
                heading("Pair with Android 11 or later", c),
                detail("Open Developer options → Wireless debugging → Pair device with pairing code. Enter the address, pairing port and code Android displays.", c),
                row![
                    form("Android IP or hostname", style::input("192.168.1.20", &self.host, c).on_input(Message::Host).into(), c),
                    form("Pairing port", style::input("Port in pairing dialog", &self.pair_port, c).on_input(Message::PairPort).into(), c),
                    form("Pairing code", style::input("6 digits", &self.code, c).secure(true).on_input(Message::Code).into(), c),
                ].spacing(12),
                icon_button("Pair device", Icon::Link, allow.then_some(Message::Pair), c, B::Primary),
                divider(c),
                detail("After pairing, use the separate connection port from the main Wireless debugging screen.", c),
                row![
                    form("Connection port", style::input("Port on main screen", &self.wireless_port, c).on_input(Message::WirelessPort).into(), c),
                    label_button("Connect", allow.then_some(Message::Connect), c, B::Quiet),
                ].spacing(12).align_y(Alignment::End),
            ].spacing(11),
        };
        let mut view = column![devices, divider(c), methods, network].spacing(17);
        if let Some(work @ (Work::Refresh | Work::Connect | Work::Pair)) = self.busy {
            view = view.push(strong(work.description(), 14, c.accent));
        }
        view.into()
    }

    fn applications(&self, c: Colors) -> View<'_> {
        let target = pick_list(
            [Source::Physical, Source::Virtual],
            Some(self.app_target),
            Message::AppTarget,
        )
        .padding([8, 10])
        .width(150)
        .text_size(14)
        .style(move |_, status| style::pick_style(c, status))
        .menu_style(move |_| style::menu_style(c));
        let can_load = self.ready().is_some()
            && self.busy.is_none()
            && !self
                .live
                .as_ref()
                .is_some_and(|live| live.state == LiveState::Starting);
        let mut controls = column![
            row![
                form("Launch target", target.into(), c),
                icon_button(
                    "Refresh apps",
                    Icon::Refresh,
                    can_load.then_some(Message::LoadApps),
                    c,
                    B::Quiet
                ),
            ]
            .align_y(Alignment::End)
            .spacing(9),
            detail(
                if self.live.is_some() && !self.app_in_live_target() {
                    "To launch here, choose the active display or end the current session."
                } else if self.app_target == Source::Virtual {
                    "Uses the resolution and scaling set in Virtual display."
                } else {
                    "Opens on the selected Android display."
                },
                c
            ),
        ]
        .spacing(9);
        if let Some(selected) = self.selected_app.as_ref().and_then(|pkg| {
            self.apps
                .as_ref()
                .and_then(|apps| apps.iter().find(|app| &app.package == pkg))
        }) {
            controls = controls.push(strong(
                format!("Selected  ·  {}", selected.name),
                13,
                c.accent,
            ));
        }
        if self.busy == Some(Work::Apps) {
            return column![
                controls,
                empty(
                    Icon::Apps,
                    "Reading applications…",
                    "Miravryn is retrieving names and icons from Android.",
                    c
                )
            ]
            .spacing(17)
            .into();
        }
        let Some(apps) = &self.apps else {
            return column![
                controls,
                empty(
                    Icon::Apps,
                    "App catalog unavailable",
                    if self.ready().is_some() {
                        "Refresh apps to read the selected device."
                    } else {
                        "Connect an authorized device to browse installed applications."
                    },
                    c
                )
            ]
            .spacing(17)
            .into();
        };
        let query = self.search.trim().to_lowercase();
        let filtered: Vec<_> = apps
            .iter()
            .filter(|app| app.name.to_lowercase().contains(&query) || app.package.contains(&query))
            .collect();
        let total = filtered.len();
        let area = (self.width - SIDEBAR_WIDTH).min(PAGE_WIDTH) - PAGE_GUTTER * 2.0;
        let (columns, per_page) = catalog_layout(area);
        let pages = total.div_ceil(per_page);
        let search = row![
            glyph(Icon::Search, 18.0, c.muted),
            style::input("Search by app name or package", &self.search, c)
                .on_input(Message::Search)
                .on_submit_maybe(
                    (total == 1).then(|| Message::SelectApp(filtered[0].package.clone()))
                )
                .width(Fill),
            typeface(
                if total == 1 {
                    "1 app".to_owned()
                } else {
                    format!("{total} apps")
                },
                13,
                c.muted
            ),
        ]
        .spacing(10)
        .align_y(Alignment::Center);
        let current = self.app_page.min(pages.saturating_sub(1));
        let first = current * per_page;
        let entries = &filtered[first..total.min(first + per_page)];
        let mut tiles = Column::new().spacing(8);
        for entries in entries.chunks(columns) {
            let mut line = Row::new().spacing(8).width(Fill);
            for app in entries {
                let icon: View<'_> = if let Some(icon) = &app.icon {
                    image(icon.clone())
                        .width(35)
                        .height(35)
                        .content_fit(ContentFit::Contain)
                        .into()
                } else {
                    glyph(Icon::Apps, 21.0, c.accent).into()
                };
                let frame = container(icon)
                    .center_x(40)
                    .center_y(40)
                    .style(move |_| style::surface(c, Material::Status));
                let selected = self.selected_app.as_ref() == Some(&app.package);
                let cell_width = (area - (columns - 1) as f32 * 8.0) / columns as f32 - 70.0;
                let name = clip_line(&app.name, cell_width / 7.7);
                let package = clip_line(&app.package, cell_width / 6.15);
                let tile = action(
                    row![
                        frame,
                        column![
                            strong(name, 14, c.ink).wrapping(iced::widget::text::Wrapping::None),
                            typeface(package, 11, c.muted)
                                .wrapping(iced::widget::text::Wrapping::None)
                        ]
                        .spacing(3)
                        .width(Fill),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                    Some(Message::SelectApp(app.package.clone())),
                    c,
                    B::Choice(selected),
                )
                .padding([9, 10])
                .width(FillPortion(1))
                .height(61);
                line = line.push(
                    tooltip(
                        tile,
                        container(
                            column![
                                strong(&app.name, 13, c.ink),
                                typeface(&app.package, 11, c.muted)
                            ]
                            .spacing(3),
                        )
                        .padding([5, 7])
                        .max_width(320),
                        tooltip::Position::Top,
                    )
                    .style(move |_| style::panel(c.field, c.line, 9.0))
                    .gap(4),
                );
            }
            for _ in entries.len()..columns {
                line = line.push(space::horizontal().width(FillPortion(1)));
            }
            tiles = tiles.push(line);
        }
        let mut listing = column![controls, divider(c), search].spacing(13);
        if total == 0 {
            listing = listing.push(empty(
                Icon::Search,
                "No matching apps",
                "Search for a different name or package.",
                c,
            ));
        } else {
            listing = listing.push(tiles);
        }
        if pages > 1 {
            listing = listing.push(
                row![
                    label_button(
                        "Previous",
                        (current > 0).then(|| Message::AppPage(current - 1)),
                        c,
                        B::Quiet
                    ),
                    typeface(format!("Page {} of {pages}", current + 1), 13, c.muted),
                    label_button(
                        "Next",
                        (current + 1 < pages).then_some(Message::AppPage(current + 1)),
                        c,
                        B::Quiet
                    ),
                ]
                .spacing(10)
                .align_y(Alignment::Center),
            );
        }
        listing.into()
    }

    fn video(&self, c: Colors) -> View<'_> {
        let decoders: &[&str] = if cfg!(windows) {
            &["auto", "disabled", "d3d11va", "d3d12va"]
        } else if cfg!(target_os = "macos") {
            &["auto", "disabled", "videotoolbox"]
        } else {
            &["auto", "disabled", "vaapi"]
        };
        let capabilities = self.capabilities.as_ref();
        let encoders = capabilities
            .into_iter()
            .flat_map(|list| &list.video)
            .filter(|(codec, _)| codec == self.draft.value(F::VideoCodec))
            .map(|(_, encoder)| (encoder.as_str(), encoder.as_str()))
            .collect::<Vec<_>>();
        let displays = capabilities
            .into_iter()
            .flat_map(|list| &list.displays)
            .map(|(id, label)| (id.as_str(), label.as_str()))
            .collect::<Vec<_>>();
        let resolution = [
            ("", "Device resolution"),
            ("720", "720 px max"),
            ("1080", "1080 px max"),
            ("1440", "1440 px max"),
            ("2160", "2160 px max"),
        ];
        let framerate = [
            ("", "Uncapped"),
            ("24", "24 fps"),
            ("30", "30 fps"),
            ("60", "60 fps"),
            ("90", "90 fps"),
            ("120", "120 fps"),
        ];
        let mut window_settings = column![self.checks(
            &[
                ("Start fullscreen", T::Fullscreen),
                ("Always on top", T::Topmost),
                ("Borderless", T::Borderless),
                ("Lock aspect ratio", T::AspectLock)
            ],
            c
        ),]
        .spacing(10);
        if self.advanced {
            window_settings = window_settings
                .push(self.fields(
                    self.field("Window title", "Device name", F::Title, c),
                    self.checks(&[("Prevent desktop sleep", T::DisableScreensaver)], c),
                ))
                .push(self.fields(
                    self.field("Window width (px)", "Automatic", F::WindowWidth, c),
                    self.field("Window height (px)", "Automatic", F::WindowHeight, c),
                ))
                .push(self.fields(
                    self.field("Window X", "Centered", F::WindowX, c),
                    self.field("Window Y", "Centered", F::WindowY, c),
                ));
        }
        column![
            section(
                "Picture quality",
                "Choose the capture size and frame rate for this session.",
                c,
                column![
                    self.fields(
                        self.preset_field(
                            "Resolution",
                            F::Size,
                            &resolution,
                            "Maximum edge (px)",
                            c
                        ),
                        self.preset_field("Frame rate", F::Fps, &framerate, "Frames per second", c)
                    ),
                    self.fields(
                        self.units(
                            "Video bitrate (Mbps)",
                            "Encoder default",
                            F::VideoRate,
                            " Mbps",
                            1_000_000.0,
                            c
                        ),
                        self.named(
                            "Video codec",
                            F::VideoCodec,
                            &[
                                ("h264", "H.264 / AVC"),
                                ("h265", "H.265 / HEVC"),
                                ("av1", "AV1"),
                                ("vp8", "VP8"),
                                ("vp9", "VP9")
                            ],
                            c
                        )
                    ),
                ]
                .spacing(12)
                .into()
            ),
            divider(c),
            section(
                "Viewer window",
                "Position and size are automatic unless you set them under Advanced.",
                c,
                window_settings.into()
            ),
            divider(c),
            self.disclosure("Advanced video settings", c),
            if self.advanced {
                let crop = self.draft.crop();
                let crop_fields =
                    Row::with_children(["Width", "Height", "X", "Y"].into_iter().enumerate().map(
                        |(index, label)| {
                            form(
                                label,
                                style::input(if index < 2 { "px" } else { "0" }, crop[index], c)
                                    .on_input(move |value| Message::Crop(index, value))
                                    .into(),
                                c,
                            )
                        },
                    ))
                    .spacing(10)
                    .width(Fill);
                let mut encoder_options = vec![("", "Automatic")];
                encoder_options.extend(encoders);
                let mut display_options = vec![("", "Primary display")];
                display_options.extend(displays);
                column![
                    self.capability_button(c),
                    self.fields(
                        self.preset_field(
                            "Android encoder",
                            F::VideoEncoder,
                            &encoder_options,
                            "Encoder name",
                            c
                        ),
                        self.select_value("Desktop decoder", F::Decoder, decoders, c)
                    ),
                    self.fields(
                        self.preset_field(
                            "Capture display",
                            F::Display,
                            &display_options,
                            "Display ID",
                            c
                        ),
                        self.field("Video buffer (ms)", "0", F::VideoBuffer, c)
                    ),
                    self.fields(
                        self.named(
                            "Capture orientation",
                            F::CaptureRotation,
                            CAPTURE_ORIENTATION,
                            c
                        ),
                        self.named("Viewer orientation", F::Rotation, VIEWER_ORIENTATION, c)
                    ),
                    detail(
                        "Crop coordinates refer to the device's natural orientation.",
                        c
                    ),
                    crop_fields,
                    self.named(
                        "Fit to window",
                        F::Fit,
                        &[
                            ("letterbox", "Keep proportions"),
                            ("stretched", "Fill window"),
                            ("unscaled", "Actual pixels")
                        ],
                        c
                    ),
                ]
                .spacing(11)
                .into()
            } else {
                View::from(space::vertical().height(0))
            },
        ]
        .spacing(15)
        .into()
    }

    fn audio(&self, c: Colors) -> View<'_> {
        let enabled = self.draft.flag(T::ViewAudio);
        let source = self.draft.value(F::AudioSource);
        let advanced_encoders = self
            .capabilities
            .as_ref()
            .into_iter()
            .flat_map(|list| &list.audio)
            .filter(|(codec, _)| codec == self.draft.value(F::AudioCodec))
            .map(|(_, name)| (name.as_str(), name.as_str()));
        let mut encoders = vec![("", "Automatic")];
        encoders.extend(advanced_encoders);
        column![
            section(
                "Forward audio",
                "Listen to the device's audio on this computer.",
                c,
                column![
                    style::check(
                        "Forward Android audio",
                        enabled,
                        c,
                        |value| Message::Toggle(T::ViewAudio, value)
                    ),
                    row![
                        style::switch(
                            "Play on this computer",
                            self.draft.flag(T::PlayAudio),
                            enabled,
                            c,
                            |value| Message::Toggle(T::PlayAudio, value)
                        )
                        .width(Fill),
                        style::switch(
                            "Require audio when starting",
                            self.draft.flag(T::AudioRequired),
                            enabled,
                            c,
                            |value| Message::Toggle(T::AudioRequired, value)
                        )
                        .width(Fill),
                    ]
                    .spacing(12),
                    if enabled {
                        column![
                            self.fields(
                                self.named("Audio source", F::AudioSource, AUDIO_SOURCES, c),
                                self.named(
                                    "Audio codec",
                                    F::AudioCodec,
                                    &[
                                        ("opus", "Opus"),
                                        ("aac", "AAC"),
                                        ("flac", "FLAC"),
                                        ("raw", "Raw PCM")
                                    ],
                                    c
                                )
                            ),
                            detail(audio_source_detail(source), c),
                            style::switch(
                                "Keep playback on Android",
                                self.draft.flag(T::AudioDuplicate),
                                matches!(source, "auto" | "playback"),
                                c,
                                |value| Message::Toggle(T::AudioDuplicate, value)
                            ),
                        ]
                        .spacing(9)
                        .into()
                    } else {
                        detail(
                            "Enable forwarding to configure the source, codec, and playback.",
                            c,
                        )
                    },
                ]
                .spacing(10)
                .into()
            ),
            container(
                row![
                    glyph(Icon::Audio, 27.0, c.accent),
                    column![
                        heading("Audio only", c),
                        detail("Listen with the video window closed.", c)
                    ]
                    .spacing(4)
                    .width(Fill),
                    icon_button(
                        "Start audio only",
                        Icon::Play,
                        (enabled && self.can_start())
                            .then_some(Message::StartAs(Source::AudioOnly)),
                        c,
                        B::Primary
                    ),
                ]
                .spacing(13)
                .align_y(Alignment::Center)
            )
            .width(Fill)
            .padding(14)
            .style(move |_| style::surface(c, Material::Sheet)),
            self.disclosure("Advanced audio settings", c),
            if self.advanced && enabled {
                column![
                    self.capability_button(c),
                    self.fields(
                        self.preset_field(
                            "Android encoder",
                            F::AudioEncoder,
                            &encoders,
                            "Encoder name",
                            c
                        ),
                        self.units(
                            "Audio bitrate (kbps)",
                            "Encoder default",
                            F::AudioRate,
                            " kbps",
                            1_000.0,
                            c
                        )
                    ),
                    self.fields(
                        self.field("Audio buffer (ms)", "Automatic", F::AudioBuffer, c),
                        self.field("Playback buffer (ms)", "10", F::OutputBuffer, c)
                    ),
                ]
                .spacing(11)
                .into()
            } else {
                View::from(space::vertical().height(0))
            },
        ]
        .spacing(16)
        .into()
    }

    fn controls(&self, c: Colors) -> View<'_> {
        let modes = [
            ("sdk", "SDK"),
            ("uhid", "UHID"),
            ("aoa", "AOA over USB"),
            ("disabled", "Off"),
        ];
        column![
            section("Mouse, keyboard and gamepad", "SDK sends Android input events. UHID emulates a connected device. AOA uses compatible USB access.", c, column![
                self.checks(&[("Control Android", T::Control), ("Sync clipboard", T::Clipboard)], c),
                self.fields(self.named("Keyboard", F::Keyboard, &modes, c), self.named("Mouse", F::Mouse, &modes, c)),
                self.named("Gamepad", F::Gamepad, &[("disabled","Off"),("uhid","UHID"),("aoa","AOA over USB")], c),
            ].spacing(11).into()),
            divider(c),
            section("Device and power", "Manage the Android screen and synchronize levels while a session is active.", c, column![
                self.checks(&[("Wake on connection", T::PowerOn), ("Turn screen off on start", T::ScreenOff),
                    ("Turn screen off on close", T::PowerOff), ("Stay awake", T::StayAwake),
                    ("Sync volume", T::VolumeSync), ("Sync brightness", T::BrightnessSync)], c),
                self.units("Screen timeout (seconds)", "Android default", F::ScreenTimeout, "s", 1000.0, c),
            ].spacing(12).into()),
            self.disclosure("Advanced input and shortcuts", c),
            if self.advanced {
                column![
                    detail("Left Alt still captures or releases the mouse. Choose which modifier activates viewer shortcuts.", c),
                    self.shortcut_editor(c),
                    heading("Mouse actions", c),
                    self.mouse_mappings(c, false),
                    self.mouse_mappings(c, true),
                    self.checks(&[("Suppress key repeats", T::NoRepeat), ("Prefer text input", T::PreferText),
                        ("Send raw key events", T::RawKey), ("Disable mouse hover", T::NoHover),
                        ("Show touches", T::ShowTouches), ("Keep Android active", T::KeepActive)], c),
                    self.field("Android file-drop folder", "/sdcard/Download/", F::PushTarget, c),
                ].spacing(12).into()
            } else { View::from(space::vertical().height(0)) },
        ].spacing(15).into()
    }

    fn virtual_display(&self, c: Colors) -> View<'_> {
        let flex = self.draft.flag(T::Flex);
        let size = self.draft.value(F::VirtualSize);
        let (width, height) = size
            .split_once('x')
            .and_then(|(w, h)| Some((w.parse::<f32>().ok()?, h.parse::<f32>().ok()?)))
            .filter(|(w, h)| *w > 0.0 && *h > 0.0)
            .unwrap_or((1080.0, 1920.0));
        let scale = 82.0 / width.max(height);
        let silhouette = container(glyph(Icon::Display, 23.0, c.accent))
            .center_x((width * scale).max(32.0))
            .center_y((height * scale).max(32.0))
            .style(move |_| style::panel(c.tint, c.accent, 7.0));
        let geometry = column![
            self.fields(
                self.preset_field(
                    "Resolution",
                    F::VirtualSize,
                    &[
                        ("1080x1920", "Portrait 1080 × 1920"),
                        ("1920x1080", "Landscape 1920 × 1080"),
                        ("720x1280", "Portrait 720 × 1280"),
                        ("1280x720", "Landscape 1280 × 720"),
                        ("", "Match the device")
                    ],
                    "Width × height (px)",
                    c
                ),
                self.preset_field(
                    "Display density",
                    F::Dpi,
                    &[
                        ("", "Device density"),
                        ("160", "160 dpi"),
                        ("240", "240 dpi"),
                        ("320", "320 dpi"),
                        ("480", "480 dpi")
                    ],
                    "Density (dpi)",
                    c
                )
            ),
            detail("Higher density makes Android text and controls larger.", c),
        ]
        .spacing(10)
        .width(Fill);
        column![
            section(
                "Display geometry",
                "Create a second Android display for a separate workspace.",
                c,
                row![geometry, container(silhouette).center_x(105).center_y(106)]
                    .spacing(14)
                    .align_y(Alignment::Center)
                    .into()
            ),
            divider(c),
            section(
                "Window resizing",
                if flex {
                    "Android resizes its virtual display as you adjust the desktop window."
                } else {
                    "Android keeps the chosen resolution as you adjust the desktop window."
                },
                c,
                self.checks(&[("Resize display with window", T::Flex)], c)
            ),
            container(
                row![
                    glyph(Icon::Apps, 23.0, c.accent),
                    column![
                        heading("Launch an app", c),
                        detail("Open an Android app directly on this virtual display.", c)
                    ]
                    .spacing(4)
                    .width(Fill),
                    icon_button(
                        "Choose an application",
                        Icon::Apps,
                        Some(Message::VirtualApps),
                        c,
                        B::Primary
                    ),
                ]
                .spacing(12)
                .align_y(Alignment::Center)
            )
            .padding(14)
            .width(Fill)
            .style(move |_| style::surface(c, Material::Sheet)),
            self.disclosure("Advanced orientation", c),
            if self.advanced {
                self.fields(
                    self.named(
                        "Capture orientation",
                        F::CaptureRotation,
                        CAPTURE_ORIENTATION,
                        c,
                    ),
                    self.named("Viewer orientation", F::Rotation, VIEWER_ORIENTATION, c),
                )
            } else {
                space::vertical().height(0).into()
            },
        ]
        .spacing(15)
        .into()
    }

    fn camera(&self, c: Colors) -> View<'_> {
        let facing = self.draft.value(F::CameraFacing);
        let id = self.draft.value(F::CameraId);
        let reported = self.cameras.as_ref().and_then(|modes| {
            modes.iter().find(|mode| {
                if id.is_empty() {
                    mode.description.split(',').next() == Some(facing)
                } else {
                    mode.id == id
                }
            })
        });
        let high = self.draft.flag(T::HighSpeed);
        let fast_available = reported.is_none_or(|camera| !camera.fast_sizes.is_empty());
        let capture_modes = row![
            icon_button(
                "Rear camera",
                Icon::Camera,
                Some(Message::Field(F::CameraFacing, "back".into())),
                c,
                B::Choice(facing == "back" && id.is_empty())
            ),
            icon_button(
                "Front camera",
                Icon::Devices,
                Some(Message::Field(F::CameraFacing, "front".into())),
                c,
                B::Choice(facing == "front" && id.is_empty())
            ),
            icon_button(
                if self.busy == Some(Work::Cameras) {
                    "Reading cameras…"
                } else {
                    "Read camera capabilities"
                },
                Icon::Refresh,
                (self.ready().is_some() && self.busy.is_none() && self.live.is_none())
                    .then_some(Message::LoadCameras),
                c,
                B::Quiet
            ),
        ]
        .spacing(8)
        .wrap()
        .vertical_spacing(8);
        let mut resolutions = vec![("", "Automatic")];
        let mut fps = vec![("", "Camera default")];
        if let Some(mode) = reported {
            let sizes = if high { &mode.fast_sizes } else { &mode.sizes };
            let rates = if high { &mode.fast_fps } else { &mode.fps };
            resolutions.extend(sizes.iter().map(|size| (size.as_str(), size.as_str())));
            fps.extend(rates.iter().map(|value| (value.as_str(), value.as_str())));
        }
        let zoom = self
            .draft
            .value(F::CameraZoom)
            .parse::<f32>()
            .ok()
            .unwrap_or(1.0);
        let zoom_control = if let Some((min, max)) = reported.and_then(|mode| mode.zoom_range)
            && min.is_finite()
            && max.is_finite()
            && min > 0.0
            && max > min
        {
            row![
                strong(format!("Zoom  {zoom:.1}×"), 13, c.ink).width(100),
                slider(min..=max, zoom.clamp(min, max), |value| Message::Field(
                    F::CameraZoom,
                    format!("{value:.1}")
                ))
                .step(0.1_f32)
                .width(Fill)
                .style(move |_, status| style::slider_style(c, status))
            ]
            .align_y(Alignment::Center)
            .spacing(10)
            .into()
        } else {
            self.field("Magnification (×)", "1.0", F::CameraZoom, c)
        };
        column![
            section("Camera selection", "Orientation follows the handset. Android camera permissions and privacy settings apply.", c,
                column![capture_modes, if let Some(camera) = reported {
                    detail(&camera.description, c)
                } else if self.cameras.is_some() {
                    detail("This selection was not reported by Android. Choose another lens or an available camera ID.", c)
                } else { detail("Read the device to populate available sizes and frame rates.", c) }].spacing(9).into()),
            divider(c),
            section("Capture format", "Set a resolution or an aspect ratio. Automatic capture uses Android’s available modes.", c, column![
                self.fields(self.preset_field("Resolution", F::CameraSize, &resolutions, "Width × height (px)", c),
                    self.preset_field("Frame rate", F::CameraFps, &fps, "Frames per second", c)),
                self.fields(self.preset_field("Aspect ratio", F::CameraAspect, &[("","Automatic"),("16:9","16:9 wide"),("4:3","4:3 classic"),
                    ("1:1","Square 1:1"),("sensor","Match sensor")], "Aspect ratio", c), zoom_control),
                row![
                    style::switch("High-speed capture", high, fast_available, c, |value| Message::Toggle(T::HighSpeed,value)).width(Fill),
                    style::check("Enable torch", self.draft.flag(T::Torch), c, |value| Message::Toggle(T::Torch,value)).width(Fill),
                ].spacing(12),
                detail(if !fast_available { "This camera reported no high-speed sizes. Android checks torch support at launch." }
                    else { "High-speed capture needs an explicit frame rate. Android checks torch support at launch." }, c),
            ].spacing(11).into()),
            self.disclosure("Advanced camera selection", c),
            if self.advanced {
                column![
                    self.field("Camera ID override", "Use the selected lens", F::CameraId, c),
                    if let Some(modes) = &self.cameras {
                        Row::with_children(modes.iter().map(|mode|
                            label_button(format!("{} · {}", mode.id, mode.description.split(',').next().unwrap_or("Camera")),
                                Some(Message::ChooseCamera(mode.id.clone())), c, B::Choice(id == mode.id)))).spacing(8).wrap().into()
                    } else { View::from(space::vertical().height(0)) },
                ].spacing(9).into()
            } else { View::from(space::vertical().height(0)) },
        ].spacing(15).into()
    }

    fn recording(&self, c: Colors) -> View<'_> {
        let (title, description, tone) = if let Some(live) = &self.live {
            if let Some(path) = &live.record_path {
                let title = match live.state {
                    LiveState::Stopping => "Finalizing recording".into(),
                    _ if live.recording_since.is_some() => {
                        format!("Recording   {}", recording_time(live.recording_since))
                    }
                    _ => "Preparing recording".into(),
                };
                (title, path.display().to_string(), c.accent)
            } else {
                (
                    "Recording off for this session".into(),
                    "You can prepare the next session below.".into(),
                    c.muted,
                )
            }
        } else if let Some(result) = &self.record_result {
            (
                if result.error {
                    "Recording error"
                } else {
                    "Recording saved"
                }
                .into(),
                result.label.clone(),
                if result.error { c.danger } else { c.success },
            )
        } else if self.draft.flag(T::Record) {
            (
                "Ready to record".into(),
                "Recording begins when the next session’s streams are ready.".into(),
                c.accent,
            )
        } else {
            (
                "Recording off".into(),
                "Arm the next session to save its streams to a file.".into(),
                c.muted,
            )
        };
        column![
            container(row![glyph(Icon::Record, 27.0, tone),
                column![strong(title, 17, c.ink), typeface(description, 13, c.muted)].spacing(4).width(Fill)]
                .spacing(12).align_y(Alignment::Center)).padding(15).width(Fill)
                .style(move |_| style::surface(c, Material::Hero)),
            section("Recording destination", "Miravryn protects existing recordings. Disconnect when you’re ready to finalize the file.", c, column![
                self.checks(&[("Record the next session", T::Record)], c),
                row![self.field("Destination folder", "Videos folder", F::RecordDir, c),
                    icon_button(if self.choosing_folder { "Choosing folder…" } else { "Choose folder" }, Icon::Folder,
                        (!self.choosing_folder).then_some(Message::PickFolder), c, B::Quiet),
                ].spacing(9).align_y(Alignment::End),
                self.fields(self.field("Filename", "Generate automatically on start", F::RecordName, c),
                    self.named("Recording format", F::RecordFormat, &[("mkv","Matroska (.mkv)"),("mp4","MPEG-4 (.mp4)"),
                    ("mka","Matroska audio (.mka)"),("m4a","MPEG-4 audio (.m4a)"),("opus","Ogg Opus (.opus)"),
                    ("aac","AAC audio (.aac)"),("flac","Lossless FLAC (.flac)"),("wav","WAV audio (.wav)")], c)),
                label_button("Generate filename", Some(Message::GenerateName), c, B::Quiet),
            ].spacing(11).into()),
        ].spacing(16).into()
    }

    fn settings(&self, c: Colors) -> View<'_> {
        let mut themes = Row::new().spacing(8);
        let slots = if self.width < 980.0 { 3.0 } else { 5.0 };
        let available = (self.width - SIDEBAR_WIDTH).min(PAGE_WIDTH) - 2.0 * PAGE_GUTTER - 18.0;
        let theme_width = (available - (slots - 1.0) * 8.0) / slots;
        for mode in Appearance::ALL {
            let selected = self.preferences.appearance == mode;
            let preview = match mode {
                Appearance::Light => Colors::new(false, false),
                Appearance::Dark => Colors::new(true, false),
                Appearance::GlassLight => Colors::new(false, true),
                Appearance::GlassDark => Colors::new(true, true),
                Appearance::System => {
                    Colors::new(self.system_theme != iced::theme::Mode::Light, false)
                }
            };
            let furniture = container(
                row![
                    container(space::vertical().height(25))
                        .width(16)
                        .style(move |_| style::surface(preview, Material::Rail)),
                    column![
                        container(space::vertical().height(13))
                            .width(Fill)
                            .style(move |_| style::surface(preview, Material::Hero)),
                        row![
                            container(space::vertical().height(8))
                                .width(Fill)
                                .style(move |_| style::surface(preview, Material::Status)),
                            container(space::vertical().height(8))
                                .width(Fill)
                                .style(move |_| style::surface(preview, Material::Status)),
                        ]
                        .spacing(3)
                    ]
                    .spacing(3)
                    .width(Fill),
                ]
                .spacing(5),
            )
            .padding(7)
            .width(Fill);
            let sample_back: View<'_> = match mode {
                Appearance::GlassLight | Appearance::GlassDark => {
                    image(self.aurora_for(preview.dark).handle.clone())
                        .width(Fill)
                        .height(Fill)
                        .content_fit(ContentFit::Fill)
                        .into()
                }
                Appearance::System => {
                    let light = Colors::new(false, false);
                    let dark = Colors::new(true, false);
                    row![
                        container(space::vertical())
                            .width(Fill)
                            .height(Fill)
                            .style(move |_| style::panel(light.bg, light.bg, 0.0)),
                        container(space::vertical())
                            .width(Fill)
                            .height(Fill)
                            .style(move |_| style::panel(dark.bg, dark.bg, 0.0))
                    ]
                    .into()
                }
                _ => container(space::vertical())
                    .width(Fill)
                    .height(Fill)
                    .style(move |_| style::panel(preview.bg, preview.bg, 0.0))
                    .into(),
            };
            let sample = container(stack![sample_back, furniture].width(Fill).height(45))
                .style(move |_| style::panel(preview.bg, preview.line, 7.0))
                .clip(true)
                .width(Fill);
            themes = themes.push(
                action(
                    column![
                        sample,
                        row![
                            strong(mode.to_string(), 12, c.ink).width(Fill),
                            if selected {
                                View::from(glyph(Icon::Check, 13.0, c.accent))
                            } else {
                                space::horizontal().width(0).into()
                            }
                        ]
                        .align_y(Alignment::Center)
                    ]
                    .spacing(7),
                    Some(Message::Appearance(mode)),
                    c,
                    B::Choice(selected),
                )
                .width(theme_width)
                .padding([8, 9]),
            );
        }
        let preference_controls = column![
            style::check("Refresh devices on launch", self.preferences.refresh_on_open, c, Message::RefreshOnOpen),
            style::check("Restore the last session setup", self.preferences.restore_setup, c, Message::RestoreSetup),
            if self.reset_pending {
                container(column![
                    strong("Reset the current session setup?", 14, c.ink),
                    detail("Video, audio, input and recording options will return to their defaults.", c),
                    row![
                        label_button("Cancel", Some(Message::CancelReset), c, B::Quiet),
                        label_button("Reset session setup", Some(Message::Reset), c, B::Alert),
                    ].spacing(8)
                ].spacing(8)).width(Fill).padding(12).style(move |_| style::surface(c, Material::Status)).into()
            } else {
                View::from(row![label_button("Save preferences", Some(Message::Save), c, B::Primary),
                    label_button("Reset session setup", Some(Message::ConfirmReset), c, B::Quiet)].spacing(8))
            },
        ].spacing(10);
        column![
            section(
                "Appearance",
                "System follows the desktop’s light or dark setting.",
                c,
                column![
                    themes.wrap().vertical_spacing(8),
                    style::check(
                        "Reduce visual effects",
                        self.preferences.reduced_effects,
                        c,
                        Message::ReducedEffects
                    ),
                    detail("Keep the selected theme and aurora with still glass surfaces and simpler highlights.", c),
                ]
                .spacing(11)
                .into()
            ),
            divider(c),
            section(
                "Startup and preferences",
                "Miravryn saves appearance changes immediately and session preferences on close.",
                c,
                preference_controls.into()
            ),
            divider(c),
            section(
                "Desktop shortcuts",
                "Change the Live Surface shortcut modifiers in Controls.",
                c,
                column![
                    shortcut("F5", "Refresh devices", c),
                    shortcut("F6", "Show or hide live controls", c),
                    shortcut(
                        "Left Alt",
                        "Capture or release the mouse in Live Surface",
                        c
                    ),
                ]
                .spacing(7)
                .into()
            ),
        ]
        .spacing(15)
        .into()
    }

    fn about(&self, c: Colors) -> View<'_> {
        // Buttons exist only for documents that are really on disk.
        let open = |label: &'static str, icon: Icon, packaged: &str, source: &str| {
            crate::folder::license_document(packaged, source).map(|path| {
                icon_button(label, icon, Some(Message::OpenDocument(path)), c, B::Quiet)
            })
        };
        let actions = row![]
            .extend(open("View license", Icon::About, "GPL-3.0.txt", "LICENSE"))
            .push(icon_button(
                if self.show_licenses {
                    "Hide third-party licenses"
                } else {
                    "Third-party licenses"
                },
                Icon::Layers,
                Some(Message::ToggleLicenses),
                c,
                B::Quiet,
            ))
            .spacing(7);
        let mut page = column![
            container(row![
                self.brand(95),
                column![typeface("Miravryn", 36, c.ink).font(style::BOLD), strong("Beyond Mirroring.", 16, c.accent),
                    typeface(format!("Version {}", env!("CARGO_PKG_VERSION")), 13, c.muted),
                    detail("A native Android mirroring and control application.", c)].spacing(5)
            ].align_y(Alignment::Center).spacing(22)).padding([22, 25]).width(Fill)
                .style(move |_| style::surface(c, Material::Hero)),
            section(
                "License",
                concat!(
                    "Licensed under GNU General Public License v3.0 (",
                    env!("CARGO_PKG_LICENSE"),
                    ")."
                ),
                c,
                column![
                    detail("Copyright © 2026 Miravryn Contributors. This program comes without any warranty.", c),
                    actions,
                ]
                .spacing(10)
                .into(),
            ),
        ]
        .spacing(16);
        if self.show_licenses {
            let documents = row![]
                .extend(open("Open full notices", Icon::About, "THIRD_PARTY_NOTICES.md", "THIRD_PARTY_NOTICES.md"))
                .extend(open("Open licenses folder", Icon::Folder, "", "packaging/licenses"))
                .spacing(7);
            page = page.push(divider(c)).push(section(
                "Third-party licenses",
                "Miravryn includes the work of other projects. Their licenses and copyright notices apply to their parts.",
                c,
                column![
                    attribution("scrcpy", "Adapted source code, protocol reference · Genymobile and Romain Vimont · Apache-2.0", c),
                    attribution("FFmpeg", "Media libraries · LGPL-3.0-or-later", c),
                    attribution("ADB", "Android Debug Bridge · Apache-2.0, with libusb under LGPL-2.1", c),
                    attribution("iced", "Desktop interface · MIT", c),
                    attribution("Libraries", "Rust crates under their own open-source licenses", c),
                    documents,
                ]
                .spacing(7)
                .into(),
            ));
        }
        page.into()
    }

    fn companion_bar(&self, c: Colors) -> View<'_> {
        let Some(live) = &self.live else {
            return space::vertical().height(0).into();
        };
        let active = live.state == LiveState::Active;
        let controls = active && live.controls;
        let label = match live.state {
            LiveState::Starting => "Starting session…",
            LiveState::Active => "Live session",
            LiveState::Stopping => "Disconnecting…",
        };
        let record: View<'_> = if live.record_path.is_some() {
            let text = if live.state == LiveState::Stopping {
                "Finalizing".into()
            } else if live.recording_since.is_some() {
                recording_time(live.recording_since)
            } else {
                "Preparing recording".into()
            };
            action(
                row![glyph(Icon::Record, 15.0, c.danger), strong(text, 12, c.ink)]
                    .spacing(5)
                    .align_y(Alignment::Center),
                Some(Message::Go(Page::Recording)),
                c,
                B::Quiet,
            )
            .padding([6, 8])
            .into()
        } else {
            space::horizontal().width(0).into()
        };
        let info = row![
            status_dot(if active { c.success } else { c.muted }),
            column![
                strong(label, 14, c.ink),
                typeface(live.source.to_string(), 12, c.muted)
            ]
            .spacing(1),
            record,
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        let heading = row![
            info,
            space::horizontal(),
            icon_button(
                if self.companion {
                    "Hide controls"
                } else {
                    "Show controls"
                },
                Icon::Layout,
                Some(Message::Companion),
                c,
                B::Quiet
            ),
            icon_button(
                "Disconnect",
                Icon::Stop,
                (live.state != LiveState::Stopping).then_some(Message::Live(Action::Stop)),
                c,
                B::Alert
            ),
        ]
        .spacing(7)
        .align_y(Alignment::Center);
        let mut area = column![heading].spacing(9);
        if self.companion && active {
            let has_video = live.source != Source::AudioOnly;
            let mut buttons = Row::new().spacing(5);
            for (label, icon, action, enabled) in [
                (
                    if live.fullscreen {
                        "Exit fullscreen"
                    } else {
                        "Fullscreen"
                    },
                    Icon::Expand,
                    Action::Fullscreen,
                    has_video,
                ),
                ("Rotate viewer", Icon::Refresh, Action::Rotate, has_video),
                ("Always on top", Icon::Pin, Action::Topmost, has_video),
                ("Back", Icon::Back, Action::Key(4), controls),
                ("Home", Icon::Home, Action::Key(3), controls),
                ("Recents", Icon::Layers, Action::Key(187), controls),
                ("Wake", Icon::Power, Action::DisplayPower(true), controls),
                (
                    "Screen off",
                    Icon::Monitor,
                    Action::DisplayPower(false),
                    controls,
                ),
            ] {
                if enabled {
                    let kind = if matches!(action, Action::Topmost) && live.topmost
                        || matches!(action, Action::Fullscreen) && live.fullscreen
                    {
                        B::Choice(true)
                    } else {
                        B::Quiet
                    };
                    buttons =
                        buttons.push(compact_button(label, icon, Message::Live(action), c, kind));
                }
            }
            if controls {
                buttons = buttons.push(compact_button(
                    "Applications",
                    Icon::Apps,
                    Message::Go(Page::Apps),
                    c,
                    B::Quiet,
                ));
            }
            area = area
                .push(divider(c))
                .push(buttons.wrap().vertical_spacing(6));
            if controls {
                area = area.push(
                    row![
                        level("Volume", Icon::Audio, self.volume, Message::Volume, c),
                        level(
                            "Brightness",
                            Icon::Sun,
                            self.brightness,
                            Message::Brightness,
                            c
                        ),
                    ]
                    .spacing(16)
                    .align_y(Alignment::Center),
                );
            }
        }
        container(
            container(area)
                .padding([9, 12])
                .width(Fill)
                .style(move |_| style::surface(c, Material::Rail)),
        )
        .padding(Padding {
            top: 3.0,
            bottom: 9.0,
            left: 14.0,
            right: 14.0,
        })
        .width(Fill)
        .into()
    }

    fn field<'a>(&'a self, label: &'a str, placeholder: &str, field: F, c: Colors) -> View<'a> {
        form(
            label,
            style::input(placeholder, self.draft.value(field), c)
                .on_input(move |value| Message::Field(field, value))
                .into(),
            c,
        )
    }

    fn named<'a>(&self, label: &'a str, field: F, choices: &[(&str, &str)], c: Colors) -> View<'a> {
        form(
            label,
            options(
                choices,
                self.draft.value(field),
                move |key| Message::Field(field, key),
                c,
            ),
            c,
        )
    }

    fn preset_field<'a>(
        &'a self,
        label: &'a str,
        field: F,
        choices: &[(&str, &str)],
        custom_label: &'a str,
        c: Colors,
    ) -> View<'a> {
        const CUSTOM: &str = "\u{0}custom";
        let current = self.draft.value(field);
        let custom =
            self.custom_fields.contains(&field) || choices.iter().all(|&(key, _)| key != current);
        let mut choices = choices.to_vec();
        choices.push((CUSTOM, "Custom…"));
        let selected = if custom { CUSTOM } else { current };
        let choose = move |key: String| {
            if key == CUSTOM {
                Message::Custom(field)
            } else {
                Message::PickField(field, key)
            }
        };
        let selector = if choices.len() > 9 {
            // Keep long hardware capability lists inside a bounded, clipped native view.
            let caption = choices
                .iter()
                .find(|(key, _)| *key == selected)
                .map_or("Choose an option", |(_, label)| *label)
                .to_owned();
            let trigger = action(
                row![
                    typeface(caption, 14, c.ink).width(Fill),
                    glyph(Icon::Down, 15.0, c.accent)
                ]
                .align_y(Alignment::Center),
                Some(Message::ShowChoices(field)),
                c,
                B::Quiet,
            )
            .width(Fill);
            let mut content = column![trigger].spacing(5).width(Fill);
            if self.expanded_choices == Some(field) {
                let items = Column::with_children(choices.iter().map(|&(key, label)| {
                    action(
                        typeface(label.to_owned(), 13, c.ink),
                        Some(choose(key.to_owned())),
                        c,
                        B::Navigation(key == selected),
                    )
                    .width(Fill)
                    .padding([6, 9])
                    .into()
                }))
                .spacing(3);
                content = content.push(
                    container(
                        scrollable(items)
                            .height(194)
                            .direction(style::scrollbar())
                            .style(move |theme, status| style::scroll_style(c, theme, status)),
                    )
                    .width(Fill)
                    .padding(4)
                    .clip(true)
                    .style(move |_| style::panel(c.field, c.line, 9.0)),
                );
            }
            content.into()
        } else {
            options(&choices, selected, choose, c)
        };
        let pick = form(label, selector, c);
        if custom {
            column![pick, self.field(custom_label, "", field, c)]
                .spacing(7)
                .width(FillPortion(1))
                .into()
        } else {
            pick
        }
    }

    fn units<'a>(
        &self,
        label: &'a str,
        placeholder: &str,
        field: F,
        suffix: &'static str,
        scale: f64,
        c: Colors,
    ) -> View<'a> {
        let raw = self.draft.value(field);
        let value = if let Some(value) = raw.strip_suffix(suffix) {
            value.to_owned()
        } else {
            let parsed = match field {
                F::VideoRate => miravryn_core::parse_video_bitrate(raw).ok().map(f64::from),
                F::AudioRate => miravryn_core::parse_audio_bitrate(raw).ok().map(f64::from),
                _ => raw.parse::<f64>().ok(),
            };
            parsed.map_or_else(|| raw.to_owned(), |value| (value / scale).to_string())
        };
        form(
            label,
            style::input(placeholder, &value, c)
                .on_input(move |value| {
                    Message::Field(
                        field,
                        if value.trim().is_empty() {
                            String::new()
                        } else {
                            format!("{value}{suffix}")
                        },
                    )
                })
                .into(),
            c,
        )
    }

    fn disclosure(&self, label: &'static str, c: Colors) -> View<'static> {
        action(
            row![
                glyph(Icon::Settings, 16.0, c.accent),
                strong(label, 14, c.ink),
                space::horizontal(),
                glyph(
                    if self.advanced {
                        Icon::Check
                    } else {
                        Icon::Down
                    },
                    15.0,
                    c.accent
                )
            ]
            .spacing(9)
            .align_y(Alignment::Center),
            Some(Message::Advanced),
            c,
            B::Quiet,
        )
        .width(Fill)
        .into()
    }

    fn capability_button(&self, c: Colors) -> View<'static> {
        icon_button(
            if self.busy == Some(Work::Capabilities) {
                "Reading capabilities…"
            } else {
                "Read device capabilities"
            },
            Icon::Refresh,
            (self.ready().is_some() && self.live.is_none() && self.busy.is_none())
                .then_some(Message::LoadCapabilities),
            c,
            B::Quiet,
        )
    }

    fn mouse_mappings(&self, c: Colors, modified: bool) -> View<'static> {
        let bindings = self.draft.mouse_bindings();
        let choices = [
            ("+", "Android click"),
            ("-", "Ignore"),
            ("b", "Back"),
            ("h", "Home"),
            ("s", "Recent apps"),
            ("n", "Notifications"),
        ];
        let inputs = Row::with_children(
            ["Right", "Middle", "Side 1", "Side 2"]
                .into_iter()
                .enumerate()
                .map(|(index, label)| {
                    let index = index + if modified { 4 } else { 0 };
                    form(
                        label,
                        options(
                            &choices,
                            &bindings[index].to_string(),
                            move |value| {
                                Message::MouseMapping(index, value.chars().next().unwrap_or('+'))
                            },
                            c,
                        ),
                        c,
                    )
                }),
        )
        .spacing(8);
        column![
            detail(
                if modified {
                    "With Shift held"
                } else {
                    "Normal click"
                },
                c
            ),
            inputs
        ]
        .spacing(6)
        .into()
    }

    fn shortcut_editor(&self, c: Colors) -> View<'static> {
        let groups = self.draft.shortcuts();
        let mut out = column![
            heading("Shortcut modifiers", c),
            detail(
                "Keys in one row act together. Alternative rows can trigger the same shortcut.",
                c
            ),
        ]
        .spacing(7);
        for (index, group) in groups.iter().enumerate() {
            let mut keys = Row::new().spacing(5);
            for (key, name) in [
                ("lalt", "Left Alt"),
                ("ralt", "Right Alt"),
                ("lctrl", "Left Ctrl"),
                ("rctrl", "Right Ctrl"),
                ("lsuper", "Left Super"),
                ("rsuper", "Right Super"),
            ] {
                let selected = group.iter().any(|value| value == key);
                keys = keys.push(label_button(
                    name,
                    (group.len() > 1 || !selected)
                        .then_some(Message::ShortcutKey(index, key, !selected)),
                    c,
                    B::Choice(selected),
                ));
            }
            if groups.len() > 1 {
                keys = keys.push(label_button(
                    "Remove row",
                    Some(Message::RemoveShortcut(index)),
                    c,
                    B::Quiet,
                ));
            }
            out = out.push(keys.wrap().vertical_spacing(5));
        }
        out.push(label_button(
            "Add alternative",
            Some(Message::AddShortcut),
            c,
            B::Quiet,
        ))
        .into()
    }

    fn select_value<'a>(
        &self,
        label: &'a str,
        field: F,
        options: &[&'static str],
        c: Colors,
    ) -> View<'a> {
        let value = options
            .iter()
            .copied()
            .find(|option| *option == self.draft.value(field));
        form(
            label,
            pick_list(options.to_vec(), value, move |value| {
                Message::Field(field, value.to_owned())
            })
            .padding([9, 11])
            .text_size(14)
            .width(Fill)
            .style(move |_, status| style::pick_style(c, status))
            .menu_style(move |_| style::menu_style(c))
            .into(),
            c,
        )
    }

    fn fields<'a>(&self, first: View<'a>, second: View<'a>) -> View<'a> {
        row![first, second].spacing(12).width(Fill).into()
    }

    fn checks<'a>(&self, entries: &[(&'static str, T)], c: Colors) -> View<'a> {
        let mut checks = Column::new().spacing(9);
        for pair in entries.chunks(2) {
            let mut line = Row::new().spacing(12);
            for &(label, flag) in pair {
                line = line.push(
                    style::check(label, self.draft.flag(flag), c, move |checked| {
                        Message::Toggle(flag, checked)
                    })
                    .width(FillPortion(1)),
                );
            }
            checks = checks.push(line.width(Fill));
        }
        checks.into()
    }
}

fn catalog_layout(width: f32) -> (usize, usize) {
    let columns = ((width / 178.0).floor() as usize).clamp(1, 5);
    (columns, columns * 3)
}

#[cfg(test)]
mod catalog_tests {
    use super::catalog_layout;

    #[test]
    fn pages_always_hold_three_complete_rows() {
        assert_eq!(catalog_layout(960.0), (5, 15));
        assert_eq!(catalog_layout(810.0), (4, 12));
        assert_eq!(catalog_layout(550.0), (3, 9));
    }
}

fn clip_line(value: &str, limit: f32) -> String {
    let advance = |ch: char| match ch {
        'i' | 'l' | '.' | ':' | ' ' => 0.55,
        'M' | 'W' | 'm' | 'w' => 1.4,
        ch if ch.is_ascii() => 1.0,
        _ => 1.6,
    };
    if value.chars().map(advance).sum::<f32>() <= limit {
        return value.to_owned();
    }
    let mut width = 1.0;
    let mut trimmed: String = value
        .chars()
        .take_while(|&ch| {
            width += advance(ch);
            width <= limit
        })
        .collect();
    trimmed.push('…');
    trimmed
}

fn heading<'a>(label: &'a str, c: Colors) -> View<'a> {
    strong(label, 18, c.ink).into()
}
fn detail<'a>(label: &'a str, c: Colors) -> View<'a> {
    typeface(label, 14, c.muted).into()
}

fn divider<'a>(c: Colors) -> rule::Rule<'a, iced::Theme> {
    rule::horizontal(1).style(move |_| rule::Style {
        color: c.line,
        radius: 0.0.into(),
        fill_mode: rule::FillMode::Full,
        snap: true,
    })
}

fn section<'a>(name: &'a str, description: &'a str, c: Colors, content: View<'a>) -> View<'a> {
    column![
        heading(name, c),
        detail(description, c),
        space::vertical().height(3),
        content
    ]
    .spacing(6)
    .width(Fill)
    .into()
}

fn form<'a>(label: &'a str, control: View<'a>, c: Colors) -> View<'a> {
    column![strong(label, 13, c.ink), control]
        .spacing(5)
        .width(FillPortion(1))
        .into()
}

fn label_button<'a>(
    label: impl iced::widget::text::IntoFragment<'a>,
    msg: Option<Message>,
    c: Colors,
    kind: B,
) -> View<'a> {
    action(
        iced::widget::text(label).font(style::SEMIBOLD).size(14),
        msg,
        c,
        kind,
    )
    .into()
}

fn icon_button<'a>(
    label: &'a str,
    icon: Icon,
    msg: Option<Message>,
    c: Colors,
    kind: B,
) -> View<'a> {
    let icon_color = if msg.is_none() {
        c.muted
    } else {
        match kind {
            B::Primary => c.on_action,
            B::Alert => c.danger,
            _ => c.accent,
        }
    };
    action(
        row![
            glyph(icon, 16.0, icon_color),
            iced::widget::text(label).font(style::SEMIBOLD).size(14)
        ]
        .spacing(7)
        .align_y(Alignment::Center),
        msg,
        c,
        kind,
    )
    .into()
}

fn status_dot<'a>(color: Color) -> View<'a> {
    container(space::vertical().height(0))
        .width(7)
        .height(7)
        .style(move |_| container::Style {
            background: Some(color.into()),
            border: iced::border::rounded(5),
            ..Default::default()
        })
        .into()
}

fn empty<'a>(icon: Icon, title: &'a str, note: &'a str, c: Colors) -> View<'a> {
    container(
        row![
            container(glyph(icon, 21.0, c.accent))
                .center_x(42)
                .center_y(42)
                .style(move |_| style::panel(c.tint, c.line, 8.0)),
            column![strong(title, 15, c.ink), detail(note, c)].spacing(4)
        ]
        .spacing(12)
        .align_y(Alignment::Center),
    )
    .padding(14)
    .width(Fill)
    .style(move |_| style::panel(c.tile, c.line, 10.0))
    .into()
}

fn shortcut<'a>(key: &'a str, description: &'a str, c: Colors) -> View<'a> {
    row![
        container(strong(key, 12, c.accent))
            .width(71)
            .padding([5, 8])
            .style(move |_| style::panel(c.field, c.line, 6.0)),
        detail(description, c)
    ]
    .spacing(12)
    .align_y(Alignment::Center)
    .into()
}

fn level<'a>(
    name: &'a str,
    icon: Icon,
    value: Option<u16>,
    message: fn(u16) -> Message,
    c: Colors,
) -> View<'a> {
    let label = value.map_or_else(
        || format!("Set {name}"),
        |value| format!("{name} · {}%", value / 10),
    );
    row![
        glyph(icon, 14.0, c.accent),
        typeface(label, 12, c.muted).width(100),
        slider(0..=1000, value.unwrap_or_default(), message)
            .step(25u16)
            .width(Fill)
            .style(move |_, status| style::slider_style(c, status))
    ]
    .spacing(5)
    .align_y(Alignment::Center)
    .width(FillPortion(1))
    .into()
}

fn compact_button(
    label: &'static str,
    icon: Icon,
    message: Message,
    c: Colors,
    kind: B,
) -> View<'static> {
    let fullscreen = matches!(message, Message::Live(Action::Fullscreen));
    action(
        row![glyph(icon, 14.0, c.accent), strong(label, 12, c.ink)]
            .align_y(Alignment::Center)
            .spacing(5),
        Some(message),
        c,
        kind,
    )
    .padding([6, 7])
    .width(if fullscreen {
        iced::Length::Fixed(112.0)
    } else {
        iced::Length::Shrink
    })
    .into()
}
