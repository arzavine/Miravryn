use miravryn_i18n::{Language, count, decimal, message as trf, tr};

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
    ("auto", "@ui.follow.device"),
    ("0", "0°"),
    ("90", "90°"),
    ("180", "180°"),
    ("270", "270°"),
    ("@", "@ui.lock.at.start"),
    ("@0", "@ui.lock.at.0"),
    ("@90", "@ui.lock.at.90"),
    ("@180", "@ui.lock.at.180"),
    ("@270", "@ui.lock.at.270"),
    ("flip0", "@ui.flip.horizontally"),
    ("flip90", "@ui.flip.and.rotate.90"),
    ("flip180", "@ui.flip.and.rotate.180"),
    ("flip270", "@ui.flip.and.rotate.270"),
    ("@flip0", "@ui.lock.flipped.0"),
    ("@flip90", "@ui.lock.flipped.90"),
    ("@flip180", "@ui.lock.flipped.180"),
    ("@flip270", "@ui.lock.flipped.270"),
];
const VIEWER_ORIENTATION: &[(&str, &str)] = &[
    ("0", "0°"),
    ("90", "90°"),
    ("180", "180°"),
    ("270", "270°"),
    ("flip0", "@ui.flip.horizontally"),
    ("flip90", "@ui.flip.and.rotate.90"),
    ("flip180", "@ui.flip.and.rotate.180"),
    ("flip270", "@ui.flip.and.rotate.270"),
];
const AUDIO_SOURCES: &[(&str, &str)] = &[
    ("auto", "@ui.automatic"),
    ("output", "@ui.device.output"),
    ("playback", "@ui.app.playback"),
    ("mic", "@ui.microphone"),
    ("mic-unprocessed", "@ui.unprocessed.microphone"),
    ("mic-camcorder", "@ui.camera.microphone"),
    ("mic-voice-recognition", "@ui.voice.recognition.microphone"),
    (
        "mic-voice-communication",
        "@ui.voice.communication.microphone",
    ),
    ("voice-call", "@ui.call.audio"),
    ("voice-call-uplink", "@ui.call.microphone"),
    ("voice-call-downlink", "@ui.call.speaker"),
    ("voice-performance", "@ui.live.performance"),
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
            label: label
                .strip_prefix('@')
                .map_or_else(|| label.to_owned(), |id| tr(id).to_owned()),
        })
        .collect();
    let selected = items.iter().find(|item| item.key == selected).cloned();
    pick_list(items, selected, move |item| callback(item.key))
        .placeholder(tr("ui.choose.an.option"))
        .padding([8, 11])
        .text_size(14)
        .font(style::ui_font(style::REGULAR))
        .text_shaping(iced::widget::text::Shaping::Advanced)
        .width(Fill)
        .style(move |_, status| style::pick_style(c, status))
        .menu_style(move |_| style::menu_style(c))
        .into()
}

fn audio_source_detail(source: &str) -> &'static str {
    match source {
        "auto" | "output" => tr("ui.capture.device.wide.output.choose.app.playback.to"),
        "playback" => tr("ui.capture.supported.android.apps.turn.on.keep.playback"),
        source if source.starts_with("mic") => {
            tr("ui.capture.the.phone.s.microphone.using.the.chosen")
        }
        _ => tr("ui.this.source.depends.on.android.permissions.and.device"),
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
            typeface(self.page.title(), 34, c.ink).font(style::ui_font(style::BOLD)),
            space::horizontal(),
            if self.page == Page::Home {
                icon_button(
                    tr("ui.refresh"),
                    Icon::Refresh,
                    self.busy.is_none().then_some(Message::Refresh),
                    c,
                    B::Quiet,
                )
            } else if self.page == Page::Apps {
                icon_button(
                    if self.app_in_live_target() {
                        tr("ui.open.in.session")
                    } else {
                        tr("ui.launch.app")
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
                    Page::Virtual => (tr("ui.start.virtual.display"), Some(Source::Virtual)),
                    Page::Camera => (tr("ui.start.camera"), Some(Source::Camera)),
                    _ => (tr("ui.start.session"), None),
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
                            typeface(tr("ui.dismiss"), 13, c.muted),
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
            (Icon::Restore, tr("ui.restore.down"))
        } else {
            (Icon::Maximize, tr("ui.maximize"))
        };
        let controls = [
            (Icon::Minimize, tr("ui.minimize"), Message::WindowMinimize),
            (middle.0, middle.1, Message::WindowToggleMax),
            (Icon::Close, tr("ui.close"), Message::WindowClose),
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
            (tr("ui.workspace"), &Page::WORKSPACE[..]),
            (tr("ui.session.setup"), &Page::SETUP[..]),
            (tr("ui.preferences"), &Page::SYSTEM[..]),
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
            .map_or(tr("ui.no.device.ready"), |_| tr("ui.android.device.ready"));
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
            tr("ui.looking.for.android.devices")
        } else if ready.is_some() {
            tr("ui.ready.to.mirror")
        } else if let Some(device) = device {
            Self::state_label(device)
        } else {
            tr("ui.no.device.connected")
        };
        let status_color = if ready.is_some() { c.success } else { c.muted };
        let title = device.map(Self::device_label).unwrap_or_else(|| {
            if self.width < 920.0 {
                tr("ui.connect.your.phone")
            } else {
                tr("ui.connect.an.android.device")
            }
            .into()
        });
        let detail = if let Some(device) = ready {
            trf(
                "ui.connected.via.transport",
                &[("transport", Self::transport(device))],
            )
        } else if let Some(device) = device {
            trf(
                "ui.device.detected.check.the.device.connection",
                &[("device", Self::transport(device))],
            )
        } else {
            tr("ui.use.a.usb.cable.or.connect.over.your").into()
        };
        let controls = if ready.is_some() {
            row![
                icon_button(
                    tr("ui.start.session"),
                    Icon::Play,
                    self.can_start().then_some(Message::Start),
                    c,
                    B::Primary
                ),
                label_button(
                    tr("ui.switch.device"),
                    Some(Message::Go(Page::Devices)),
                    c,
                    B::Quiet
                ),
            ]
            .spacing(9)
        } else {
            row![icon_button(
                tr("ui.open.devices"),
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
                typeface(title, 30, c.ink).font(style::ui_font(style::BOLD))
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
            .font(style::ui_font(style::REGULAR))
            .text_shaping(iced::widget::text::Shaping::Advanced)
            .style(move |_, status| style::pick_style(c, status))
            .menu_style(move |_| style::menu_style(c))
            .width(160);
        let setup = column![
            row![
                glyph(Icon::Layers, 20.0, c.accent),
                heading(tr("ui.session.preset"), c),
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
                heading(tr("ui.recent.configurations"), c)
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
                        typeface(
                            tr("ui.your.session.configurations.will.appear.here"),
                            14,
                            c.muted
                        )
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
                        typeface(item.display_label(), 14, c.ink).width(Fill),
                        typeface(tr("ui.load.setup"), 13, c.accent),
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
        use crate::connectivity::{DeviceIdentity, WirelessMessage as W};
        use miravryn_adb::{
            AdbDeviceState, AdbTransportKind,
            wireless::{ServiceKind, unique_endpoint},
        };

        let idle = self.busy.is_none() && !self.wireless.busy() && self.live.is_none();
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
        .spacing(8)
        .wrap()
        .vertical_spacing(8);

        let network: View<'_> = match self.method {
            Method::Usb => column![
                heading(tr("ui.connect.with.a.usb.cable"), c),
                detail(
                    tr("ui.unlock.android.enable.usb.debugging.in.developer.options"),
                    c
                ),
            ]
            .spacing(6)
            .into(),
            Method::Wifi => column![
                heading(tr("ui.classic.wi.fi.adb"), c),
                detail(
                    tr("ui.use.an.android.device.already.listening.for.classic"),
                    c
                ),
                row![
                    form(
                        tr("ui.device.ip.or.hostname"),
                        style::input(tr("ui.address.shown.by.android"), &self.host, c)
                            .on_input(Message::Host)
                            .into(),
                        c
                    ),
                    form(
                        tr("ui.connection.port"),
                        style::input("5555", &self.port, c)
                            .on_input(Message::Port)
                            .into(),
                        c
                    ),
                ]
                .spacing(12),
                row![
                    icon_button(
                        tr("ui.connect"),
                        Icon::Link,
                        idle.then_some(Message::Connect),
                        c,
                        B::Primary
                    ),
                    label_button(
                        tr("ui.enable.wi.fi.on.usb.device"),
                        (idle
                            && self.ready().is_some_and(
                                |device| device.transport_kind == AdbTransportKind::Usb
                            ))
                        .then_some(Message::EnableWifi),
                        c,
                        B::Quiet
                    ),
                ]
                .spacing(8)
                .wrap()
                .vertical_spacing(7),
            ]
            .spacing(10)
            .into(),
            Method::Wireless => self.wireless_pairing(c, idle),
        };
        let mut list = column![
            row![
                heading(tr("ui.connected.devices"), c),
                space::horizontal(),
                label_button(
                    if self.wireless.details {
                        tr("ui.hide.details")
                    } else {
                        tr("ui.details")
                    },
                    Some(Message::Wireless(W::ToggleDetails)),
                    c,
                    B::Quiet
                ),
                icon_button(
                    tr("ui.refresh"),
                    Icon::Refresh,
                    (self.busy.is_none() && !self.wireless.busy()).then_some(Message::Refresh),
                    c,
                    B::Quiet
                ),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        ]
        .spacing(8);
        if self.devices.is_empty() {
            list = list.push(detail(
                tr("ui.connected.devices.will.appear.here.after.android.authorizes"),
                c,
            ));
        }
        for device in &self.devices {
            let selected = self.serial.as_ref() == Some(&device.serial);
            let authorized = device.state == AdbDeviceState::Device;
            let status = if authorized { c.success } else { c.muted };
            let wireless = device.transport_kind == AdbTransportKind::TcpIp
                && !device.serial.starts_with("emulator-");
            let identity = self.wireless.identity(&device.serial);
            let secure = matches!(&identity, Some(DeviceIdentity::Wireless(_)));
            let transport = if secure {
                tr("ui.wireless.debugging")
            } else if wireless {
                tr("ui.wi.fi.adb")
            } else {
                Self::transport(device)
            };
            let description = if self.wireless.details {
                format!("{transport}  ·  {}", device.serial)
            } else {
                transport.to_owned()
            };
            let card = action(
                row![
                    glyph(
                        if wireless { Icon::Wifi } else { Icon::Usb },
                        20.0,
                        c.accent
                    ),
                    column![
                        strong(Self::device_label(device), 15, c.ink),
                        typeface(description, 13, c.muted)
                    ]
                    .width(Fill)
                    .spacing(2),
                    typeface(Self::state_label(device), 13, status),
                    if selected {
                        View::from(glyph(Icon::Check, 15.0, c.accent))
                    } else {
                        space::horizontal().width(15).into()
                    },
                ]
                .spacing(9)
                .align_y(Alignment::Center),
                (self.busy.is_none() && !self.wireless.busy())
                    .then(|| Message::SelectDevice(device.serial.clone())),
                c,
                B::Choice(selected),
            )
            .width(Fill)
            .padding([9, 12]);
            let mut line = row![card].align_y(Alignment::Center).spacing(7);
            if wireless {
                line = line.push(label_button(
                    tr("ui.disconnect"),
                    idle.then(|| Message::Wireless(W::Disconnect(device.serial.clone()))),
                    c,
                    B::Quiet,
                ));
            }
            if let Some(identity) = identity.filter(|identity| {
                authorized
                    && self
                        .preferences
                        .connections
                        .remembered
                        .iter()
                        .any(|entry| &entry.identity == identity)
            }) {
                line = line.push(label_button(
                    tr("ui.forget"),
                    Some(Message::Wireless(W::Forget(identity))),
                    c,
                    B::Quiet,
                ));
            }
            list = list.push(line);
        }

        let mut saved = column![
            heading(tr("ui.remembered.devices"), c),
            style::check(
                tr("ui.automatically.reconnect.to.the.last.wireless.device"),
                self.preferences.connections.auto_reconnect,
                c,
                |enabled| Message::Wireless(W::AutoReconnect(enabled))
            ),
            detail(
                tr("ui.reconnection.restores.access.to.a.known.device.start"),
                c
            ),
        ]
        .spacing(8);
        if self.preferences.connections.remembered.is_empty() {
            saved = saved.push(detail(
                tr("ui.authorized.wireless.devices.you.connect.here.will.be"),
                c,
            ));
        }
        for entry in &self.preferences.connections.remembered {
            let connected = self.devices.iter().any(|device| {
                device.state == AdbDeviceState::Device
                    && self.wireless.identity(&device.serial).as_ref() == Some(&entry.identity)
            });
            if connected {
                continue;
            }
            let available = entry.available(&self.wireless.services);
            let legacy = matches!(entry.identity, DeviceIdentity::Hardware(_));
            let status = if available.is_some() {
                tr("ui.available")
            } else if legacy {
                tr("ui.saved.address")
            } else {
                tr("ui.offline")
            };
            let mut info = column![
                strong(Self::localized_device_label(&entry.label), 14, c.ink),
                typeface(status, 12, c.muted)
            ]
            .spacing(3)
            .width(Fill);
            if self.wireless.details {
                info = info.push(typeface(
                    available.map_or_else(
                        || entry.last_endpoint.clone(),
                        |address| address.to_string(),
                    ),
                    13,
                    c.muted,
                ));
            }
            let actions = row![
                label_button(
                    if available.is_some() || legacy {
                        tr("ui.connect")
                    } else {
                        tr("ui.enter.address")
                    },
                    idle.then(|| Message::Wireless(W::ConnectKnown(entry.identity.clone()))),
                    c,
                    B::Quiet
                ),
                label_button(
                    tr("ui.forget"),
                    Some(Message::Wireless(W::Forget(entry.identity.clone()))),
                    c,
                    B::Quiet
                ),
            ]
            .spacing(5);
            saved = saved.push(
                container(
                    row![glyph(Icon::Clock, 18.0, c.accent), info, actions]
                        .align_y(Alignment::Center)
                        .spacing(9),
                )
                .width(Fill)
                .padding([7, 11])
                .style(move |_| style::surface(c, Material::Status)),
            );
        }

        let mut nearby = column![heading(tr("ui.discovered.on.this.network"), c)].spacing(8);
        let mut services: Vec<_> = self.wireless.services.iter().filter(|service| {
            service.kind != ServiceKind::Pairing
                && !self.preferences.connections.remembered.iter().any(|entry| matches!(&entry.identity, DeviceIdentity::Wireless(guid) if service.kind == ServiceKind::Tls && guid.eq_ignore_ascii_case(&service.instance)))
                && !self.devices.iter().any(|device| {
                    service.endpoints.iter().any(|address| device.serial == address.to_string()) ||
                    matches!(self.wireless.identity(&device.serial), Some(DeviceIdentity::Wireless(guid)) if service.kind == ServiceKind::Tls && guid.eq_ignore_ascii_case(&service.instance))
                })
        }).collect();
        services.sort_by(|a, b| (a.kind, &a.instance).cmp(&(b.kind, &b.instance)));
        if services.is_empty() {
            nearby = nearby.push(detail(
                if self.wireless.discovery_error {
                    tr("ui.local.discovery.is.unavailable.use.the.manual.address")
                } else {
                    tr("ui.no.wireless.devices.are.visible.use.manual.setup")
                },
                c,
            ));
        }
        for (i, service) in services.into_iter().enumerate() {
            let endpoint =
                unique_endpoint(&self.wireless.services, service.kind, &service.instance);
            let tls = service.kind == ServiceKind::Tls;
            let description = match (self.wireless.details, endpoint) {
                (_, None) => tr("ui.multiple.addresses.enter.the.address.shown.on.android").into(),
                (true, Some(address)) => address.to_string(),
                (false, Some(_)) if tls => tr("ui.wireless.debugging").into(),
                _ => tr("ui.classic.wi.fi.adb").into(),
            };
            nearby = nearby.push(
                container(
                    row![
                        glyph(if tls { Icon::Pair } else { Icon::Wifi }, 18.0, c.accent),
                        column![
                            strong(
                                trf(
                                    "ui.nearby.android.number",
                                    &[("number", &(i + 1).to_string())]
                                ),
                                14,
                                c.ink
                            ),
                            typeface(description, 13, c.muted)
                        ]
                        .width(Fill)
                        .spacing(2),
                        label_button(
                            if tls {
                                tr("ui.pair.device")
                            } else {
                                tr("ui.connect")
                            },
                            (idle && (tls || endpoint.is_some())).then(|| {
                                if tls {
                                    Message::Method(Method::Wireless)
                                } else {
                                    Message::Wireless(W::ConnectDiscovered(
                                        service.instance.clone(),
                                    ))
                                }
                            }),
                            c,
                            B::Quiet
                        )
                    ]
                    .align_y(Alignment::Center)
                    .spacing(10),
                )
                .width(Fill)
                .padding([7, 11])
                .style(move |_| style::surface(c, Material::Status)),
            );
        }
        if !self.preferences.connections.remembered.is_empty() {
            saved = saved.push(detail(
                tr("ui.forget.removes.the.saved.device.here.to.revoke"),
                c,
            ));
        }
        let mut body = column![methods, network];
        if self.wireless.busy() && self.method != Method::Wireless {
            body = body.push(detail(tr("ui.working.with.android"), c));
        }
        if self.wireless.state.shows_connection_form() && self.method != Method::Wireless {
            body = body.push(label_button(
                tr("ui.finish.wireless.setup"),
                Some(Message::Method(Method::Wireless)),
                c,
                B::Quiet,
            ));
        }
        body.push(divider(c))
            .push(list)
            .push(divider(c))
            .push(saved)
            .push(divider(c))
            .push(nearby)
            .spacing(13)
            .into()
    }

    fn wireless_pairing(&self, c: Colors, idle: bool) -> View<'_> {
        use crate::connectivity::{PairMethod, PairState, WirelessMessage as W};
        let mode = self.wireless.mode;
        let state = &self.wireless.state;
        let selector = row![
            icon_button(
                tr("ui.scan.qr.code"),
                Icon::Pair,
                Some(Message::Wireless(W::Mode(PairMethod::Qr))),
                c,
                B::Choice(mode == PairMethod::Qr)
            ),
            label_button(
                tr("ui.manual.pairing"),
                Some(Message::Wireless(W::Mode(PairMethod::Manual))),
                c,
                B::Choice(mode == PairMethod::Manual)
            ),
            icon_button(
                if self.wireless.show_pairing_help {
                    tr("ui.hide.pairing.guide")
                } else {
                    tr("ui.how.to.pair")
                },
                Icon::About,
                Some(Message::Wireless(W::TogglePairingHelp)),
                c,
                B::Quiet,
            ),
        ]
        .spacing(8)
        .wrap()
        .vertical_spacing(7);
        let tint = match state {
            PairState::Complete => c.success,
            PairState::Error(_) | PairState::Expired => c.danger,
            _ => c.accent,
        };
        let description = if mode == PairMethod::Manual && matches!(state, PairState::Idle) {
            tr("ui.waiting.for.a.pairing.code")
        } else {
            state.description()
        };
        let status = row![
            glyph(
                if matches!(state, PairState::Complete) {
                    Icon::Check
                } else {
                    Icon::Clock
                },
                17.0,
                tint
            ),
            strong(description, 14, c.ink).width(Fill),
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        let body: View<'_> = if state.shows_connection_form() {
            let host = form(
                tr("ui.ip.address.or.hostname"),
                style::input(tr("ui.address.on.main.screen"), &self.wireless_host, c)
                    .on_input(Message::WirelessHost)
                    .into(),
                c,
            );
            let port = container(form(
                tr("ui.connection.port"),
                style::input(tr("ui.enter.connection.port"), &self.wireless_port, c)
                    .on_input(Message::WirelessPort)
                    .into(),
                c,
            ))
            .width(192);
            let fields: View<'_> = if self.width < 850.0 {
                column![host, port].spacing(9).into()
            } else {
                row![host, port].spacing(10).into()
            };
            column![
                heading(tr("ui.finish.connecting"), c),
                detail(tr("ui.use.the.ip.address.and.connection.port.from"), c),
                container(fields).max_width(660),
                row![
                    icon_button(
                        tr("ui.connect"),
                        Icon::Link,
                        idle.then_some(Message::Connect),
                        c,
                        B::Primary
                    ),
                    label_button(
                        tr("ui.back.to.pairing"),
                        idle.then_some(Message::Wireless(W::ReturnToPairing)),
                        c,
                        B::Quiet
                    ),
                ]
                .spacing(8)
                .wrap()
                .vertical_spacing(7),
            ]
            .spacing(10)
            .into()
        } else if mode == PairMethod::Qr {
            let size = if self.width < 865.0 { 172 } else { 194 };
            let qr: View<'_> = if let PairState::Scan(invitation) = state {
                // Solid white quiet zone and nearest-neighbor resampling keep the QR scannable at fractional DPI.
                image(invitation.qr.clone())
                    .width(size)
                    .height(size)
                    .filter_method(iced::widget::image::FilterMethod::Nearest)
                    .content_fit(ContentFit::Contain)
                    .into()
            } else {
                container(glyph(Icon::Pair, 54.0, c.accent))
                    .center(size)
                    .style(move |_| style::surface(c, Material::Status))
                    .into()
            };
            let mut guide = column![
                heading(tr("ui.pair.from.your.android.phone"), c),
                detail(tr("ui.scan.with.pair.device.with.qr.code.in"), c),
                status,
            ]
            .spacing(8)
            .width(Fill);
            if let PairState::Scan(invitation) = state {
                guide = guide.push(typeface(
                    count(
                        "time.second",
                        "ui.expires.in.count.seconds",
                        invitation.seconds_left(),
                    ),
                    12,
                    c.muted,
                ));
                if !c.reduced {
                    guide = guide.push(
                        iced::widget::progress_bar(0.0..=100.0, invitation.seconds_left() as f32)
                            .girth(3)
                            .length(150),
                    );
                }
            }
            let active = state.is_pairing();
            let mut buttons = row![label_button(
                tr("ui.new.qr.code"),
                (self.live.is_none() && !self.wireless.busy())
                    .then_some(Message::Wireless(W::Generate)),
                c,
                if active { B::Quiet } else { B::Primary }
            ),]
            .spacing(7);
            if active {
                buttons = buttons.push(label_button(
                    tr("ui.cancel.pairing"),
                    Some(Message::Wireless(W::Cancel)),
                    c,
                    B::Quiet,
                ));
            }
            guide = guide.push(buttons.wrap().vertical_spacing(7));
            if self.wireless.discovery_error {
                guide = guide.push(detail(
                    tr("ui.local.discovery.is.unavailable.use.manual.pairing"),
                    c,
                ));
            }
            row![qr, guide].spacing(16).align_y(Alignment::Start).into()
        } else {
            let active = state.is_pairing();
            let pair = (idle && !active).then_some(Message::Wireless(W::PairManual));
            let mut address = style::input("192.0.2.10:12345", &self.pair_address, c)
                .on_input(Message::PairAddress);
            let mut code = style::input(tr("ui.enter.6.digit.code"), &self.code, c)
                .secure(true)
                .on_input(|code| Message::Code(crate::connectivity::ManualCode(code)));
            if let Some(submit) = pair.clone() {
                address = address.on_submit(submit.clone());
                code = code.on_submit(submit);
            }
            let address = form(tr("ui.ip.address.pairing.port"), address.into(), c);
            let code = container(form(tr("ui.pairing.code"), code.into(), c)).width(192);
            let fields: View<'_> = if self.width < 850.0 {
                column![address, code].spacing(9).into()
            } else {
                row![address, code].spacing(10).into()
            };
            let mut actions = row![icon_button(
                tr("ui.pair.device"),
                Icon::Link,
                pair,
                c,
                B::Primary
            )]
            .spacing(8);
            if active {
                actions = actions.push(label_button(
                    tr("ui.cancel.pairing"),
                    Some(Message::Wireless(W::Cancel)),
                    c,
                    B::Quiet,
                ));
            } else if !matches!(state, PairState::Complete) {
                actions = actions.push(label_button(
                    tr("ui.already.paired"),
                    idle.then_some(Message::Wireless(W::OpenConnectionForm)),
                    c,
                    B::Quiet,
                ));
            }
            column![
                heading(tr("ui.pair.using.a.six.digit.code"), c),
                detail(tr("ui.copy.both.values.from.android.s.pair.device"), c),
                container(fields).max_width(660),
                actions.wrap().vertical_spacing(7),
                status,
            ]
            .spacing(9)
            .into()
        };
        let mut panel = column![body].spacing(14);
        if self.wireless.show_pairing_help {
            panel = panel.push(divider(c)).push(self.pairing_guide(c));
        }
        column![
            selector,
            container(panel)
                .padding([15, 17])
                .width(Fill)
                .style(move |_| style::surface(c, Material::Sheet))
        ]
        .spacing(11)
        .into()
    }

    fn pairing_guide(&self, c: Colors) -> View<'_> {
        use crate::connectivity::PairMethod;
        let manual = self.wireless.mode == PairMethod::Manual;
        let prepare = [
            tr("ui.enable.developer.options.if.needed.in.android.settings"),
            tr("ui.open.developer.options.in.settings.and.turn.on"),
            tr("ui.connect.the.phone.and.computer.to.the.same"),
        ];
        let steps: &[&str] = if manual {
            &[
                tr("ui.open.pair.device.with.pairing.code.in.wireless"),
                tr("ui.find.ip.address.port.in.the.android.dialog"),
                tr("ui.find.the.six.digit.wi.fi.pairing.code"),
                tr("ui.enter.the.full.address.in.ip.address.pairing"),
                tr("ui.wait.for.ready.in.miravryn.if.prompted.for"),
            ]
        } else {
            &[
                tr("ui.open.pair.device.with.qr.code.in.wireless"),
                tr("ui.point.the.android.scanner.at.the.qr.code"),
                tr("ui.wait.for.miravryn.to.pair.and.connect.your"),
                tr("ui.if.android.does.not.offer.a.qr.scanner"),
            ]
        };
        let instructions = column![heading(tr("ui.pairing.guide"), c)]
            .spacing(8)
            .width(Fill)
            .extend(
                prepare
                    .into_iter()
                    .chain(steps.iter().copied())
                    .enumerate()
                    .map(|(i, step)| {
                        row![
                            typeface(format!("{}.", i + 1), 14, c.accent).width(24),
                            detail(step, c)
                        ]
                        .align_y(Alignment::Start)
                        .into()
                    }),
            );
        if !manual {
            return container(instructions).max_width(690).into();
        }
        let example = container(
            column![
                strong(tr("ui.android.dialog.example"), 13, c.accent),
                heading(tr("ui.pair.with.device"), c),
                divider(c),
                detail(tr("ui.ip.address.port"), c),
                strong("192.0.2.10:12345", 16, c.ink),
                detail(tr("ui.wi.fi.pairing.code"), c),
                strong("123456", 16, c.ink),
                typeface(tr("ui.fictional.values.for.illustration.only"), 12, c.muted),
            ]
            .spacing(7),
        )
        .padding([12, 14])
        .width(250)
        .style(move |_| style::surface(c, Material::Status));
        if self.width < 930.0 {
            column![instructions, example].spacing(14).into()
        } else {
            row![instructions, example]
                .spacing(18)
                .align_y(Alignment::Start)
                .into()
        }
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
        .font(style::ui_font(style::REGULAR))
        .text_shaping(iced::widget::text::Shaping::Advanced)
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
                form(tr("ui.launch.target"), target.into(), c),
                icon_button(
                    tr("ui.refresh.apps"),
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
                    tr("ui.to.launch.here.choose.the.active.display.or")
                } else if self.app_target == Source::Virtual {
                    tr("ui.uses.the.resolution.and.scaling.set.in.virtual")
                } else {
                    tr("ui.opens.on.the.selected.android.display")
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
                trf("ui.selected.app", &[("app", &selected.name)]),
                13,
                c.accent,
            ));
        }
        if self.busy == Some(Work::Apps) {
            return column![
                controls,
                empty(
                    Icon::Apps,
                    tr("ui.reading.applications"),
                    tr("ui.miravryn.is.retrieving.names.and.icons.from.android"),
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
                    tr("ui.app.catalog.unavailable"),
                    if self.ready().is_some() {
                        tr("ui.refresh.apps.to.read.the.selected.device")
                    } else {
                        tr("ui.connect.an.authorized.device.to.browse.installed.applications")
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
            style::input(tr("ui.search.by.app.name.or.package"), &self.search, c)
                .on_input(Message::Search)
                .on_submit_maybe(
                    (total == 1).then(|| Message::SelectApp(filtered[0].package.clone()))
                )
                .width(Fill),
            typeface(
                count("ui.count.app", "ui.count.apps", total as u64),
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
                tr("ui.no.matching.apps"),
                tr("ui.search.for.a.different.name.or.package"),
                c,
            ));
        } else {
            listing = listing.push(tiles);
        }
        if pages > 1 {
            listing = listing.push(
                row![
                    label_button(
                        tr("ui.previous"),
                        (current > 0).then(|| Message::AppPage(current - 1)),
                        c,
                        B::Quiet
                    ),
                    typeface(
                        trf(
                            "ui.page.page.of.pages",
                            &[
                                ("page", &(current + 1).to_string()),
                                ("pages", &pages.to_string())
                            ]
                        ),
                        13,
                        c.muted
                    ),
                    label_button(
                        tr("ui.next"),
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
            .map(|(id, detail)| {
                let name = if id == "0" {
                    tr("ui.primary_display").into()
                } else {
                    trf("ui.display.id.2", &[("id", id)])
                };
                (
                    id.as_str(),
                    if detail.is_empty() {
                        name
                    } else {
                        format!("{name} · {detail}")
                    },
                )
            })
            .collect::<Vec<_>>();
        let resolution = [
            ("", tr("ui.device.resolution")),
            ("720", tr("ui.720.px.max")),
            ("1080", tr("ui.1080.px.max")),
            ("1440", tr("ui.1440.px.max")),
            ("2160", tr("ui.2160.px.max")),
        ];
        let framerate = [
            ("", tr("ui.uncapped")),
            ("24", "24 fps"),
            ("30", "30 fps"),
            ("60", "60 fps"),
            ("90", "90 fps"),
            ("120", "120 fps"),
        ];
        let mut window_settings = column![self.checks(
            &[
                (tr("ui.start.fullscreen"), T::Fullscreen),
                (tr("ui.always.on.top"), T::Topmost),
                (tr("ui.borderless"), T::Borderless),
                (tr("ui.lock.aspect.ratio"), T::AspectLock)
            ],
            c
        ),]
        .spacing(10);
        if self.advanced {
            window_settings = window_settings
                .push(self.fields(
                    self.field(tr("ui.window.title"), tr("ui.device.name"), F::Title, c),
                    self.checks(
                        &[(tr("ui.prevent.desktop.sleep"), T::DisableScreensaver)],
                        c,
                    ),
                ))
                .push(self.fields(
                    self.field(
                        tr("ui.window.width.px"),
                        tr("ui.automatic"),
                        F::WindowWidth,
                        c,
                    ),
                    self.field(
                        tr("ui.window.height.px"),
                        tr("ui.automatic"),
                        F::WindowHeight,
                        c,
                    ),
                ))
                .push(self.fields(
                    self.field(tr("ui.window.x"), tr("ui.centered"), F::WindowX, c),
                    self.field(tr("ui.window.y"), tr("ui.centered"), F::WindowY, c),
                ));
        }
        column![
            section(
                tr("ui.picture.quality"),
                tr("ui.choose.the.capture.size.and.frame.rate.for"),
                c,
                column![
                    self.fields(
                        self.preset_field(
                            tr("ui.resolution"),
                            F::Size,
                            &resolution,
                            tr("ui.maximum.edge.px"),
                            c
                        ),
                        self.preset_field(
                            tr("ui.frame.rate"),
                            F::Fps,
                            &framerate,
                            tr("ui.frames.per.second"),
                            c
                        )
                    ),
                    self.fields(
                        self.units(
                            tr("ui.video.bitrate.mbps"),
                            tr("ui.encoder.default"),
                            F::VideoRate,
                            " Mbps",
                            1_000_000.0,
                            c
                        ),
                        self.named(
                            tr("ui.video.codec"),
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
                tr("ui.viewer.window"),
                tr("ui.position.and.size.are.automatic.unless.you.set"),
                c,
                window_settings.into()
            ),
            divider(c),
            self.disclosure(tr("ui.advanced.video.settings"), c),
            if self.advanced {
                let crop = self.draft.crop();
                let crop_fields = Row::with_children(
                    [tr("ui.width"), tr("ui.height"), "X", "Y"]
                        .into_iter()
                        .enumerate()
                        .map(|(index, label)| {
                            form(
                                label,
                                style::input(if index < 2 { "px" } else { "0" }, crop[index], c)
                                    .on_input(move |value| Message::Crop(index, value))
                                    .into(),
                                c,
                            )
                        }),
                )
                .spacing(10)
                .width(Fill);
                let mut encoder_options = vec![("", tr("ui.automatic"))];
                encoder_options.extend(encoders);
                let mut display_options = vec![("", tr("ui.primary_display"))];
                display_options.extend(displays.iter().map(|(id, label)| (*id, label.as_str())));
                column![
                    self.capability_button(c),
                    self.fields(
                        self.preset_field(
                            tr("ui.android.encoder"),
                            F::VideoEncoder,
                            &encoder_options,
                            tr("ui.encoder.name"),
                            c
                        ),
                        self.select_value(tr("ui.desktop.decoder"), F::Decoder, decoders, c)
                    ),
                    self.fields(
                        self.preset_field(
                            tr("ui.capture.display"),
                            F::Display,
                            &display_options,
                            tr("ui.display.id"),
                            c
                        ),
                        self.field(tr("ui.video.buffer.ms"), "0", F::VideoBuffer, c)
                    ),
                    self.fields(
                        self.named(
                            tr("ui.capture.orientation"),
                            F::CaptureRotation,
                            CAPTURE_ORIENTATION,
                            c
                        ),
                        self.named(
                            tr("ui.viewer.orientation"),
                            F::Rotation,
                            VIEWER_ORIENTATION,
                            c
                        )
                    ),
                    detail(tr("ui.crop.coordinates.refer.to.the.device.s.natural"), c),
                    crop_fields,
                    self.named(
                        tr("ui.fit.to.window"),
                        F::Fit,
                        &[
                            ("letterbox", tr("ui.keep.proportions")),
                            ("stretched", tr("ui.fill.window")),
                            ("unscaled", tr("ui.actual.pixels"))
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
        let mut encoders = vec![("", tr("ui.automatic"))];
        encoders.extend(advanced_encoders);
        column![
            section(
                tr("ui.forward.audio"),
                tr("ui.listen.to.the.device.s.audio.on.this"),
                c,
                column![
                    style::check(tr("ui.forward.android.audio"), enabled, c, |value| {
                        Message::Toggle(T::ViewAudio, value)
                    }),
                    row![
                        style::switch(
                            tr("ui.play.on.this.computer"),
                            self.draft.flag(T::PlayAudio),
                            enabled,
                            c,
                            |value| Message::Toggle(T::PlayAudio, value)
                        )
                        .width(Fill),
                        style::switch(
                            tr("ui.require.audio.when.starting"),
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
                                self.named(tr("ui.audio.source"), F::AudioSource, AUDIO_SOURCES, c),
                                self.named(
                                    tr("ui.audio.codec"),
                                    F::AudioCodec,
                                    &[
                                        ("opus", "Opus"),
                                        ("aac", "AAC"),
                                        ("flac", "FLAC"),
                                        ("raw", tr("ui.raw.pcm"))
                                    ],
                                    c
                                )
                            ),
                            detail(audio_source_detail(source), c),
                            style::switch(
                                tr("ui.keep.playback.on.android"),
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
                            tr("ui.enable.forwarding.to.configure.the.source.codec.and"),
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
                        heading(tr("ui.audio.only"), c),
                        detail(tr("ui.listen.with.the.video.window.closed"), c)
                    ]
                    .spacing(4)
                    .width(Fill),
                    icon_button(
                        tr("ui.start.audio.only"),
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
            self.disclosure(tr("ui.advanced.audio.settings"), c),
            if self.advanced && enabled {
                column![
                    self.capability_button(c),
                    self.fields(
                        self.preset_field(
                            tr("ui.android.encoder"),
                            F::AudioEncoder,
                            &encoders,
                            tr("ui.encoder.name"),
                            c
                        ),
                        self.units(
                            tr("ui.audio.bitrate.kbps"),
                            tr("ui.encoder.default"),
                            F::AudioRate,
                            " kbps",
                            1_000.0,
                            c
                        )
                    ),
                    self.fields(
                        self.field(
                            tr("ui.audio.buffer.ms"),
                            tr("ui.automatic"),
                            F::AudioBuffer,
                            c
                        ),
                        self.field(tr("ui.playback.buffer.ms"), "10", F::OutputBuffer, c)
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
            ("aoa", tr("ui.aoa.over.usb")),
            ("disabled", tr("ui.off")),
        ];
        column![
            section(
                tr("ui.mouse.keyboard.and.gamepad"),
                tr("ui.sdk.sends.android.input.events.uhid.emulates.a"),
                c,
                column![
                    self.checks(
                        &[
                            (tr("ui.control.android"), T::Control),
                            (tr("ui.sync.clipboard"), T::Clipboard)
                        ],
                        c
                    ),
                    self.fields(
                        self.named(tr("ui.keyboard"), F::Keyboard, &modes, c),
                        self.named(tr("ui.mouse"), F::Mouse, &modes, c)
                    ),
                    self.named(
                        tr("ui.gamepad"),
                        F::Gamepad,
                        &[
                            ("disabled", tr("ui.off")),
                            ("uhid", "UHID"),
                            ("aoa", tr("ui.aoa.over.usb"))
                        ],
                        c
                    ),
                ]
                .spacing(11)
                .into()
            ),
            divider(c),
            section(
                tr("ui.device.and.power"),
                tr("ui.manage.the.android.screen.and.synchronize.levels.while"),
                c,
                column![
                    self.checks(
                        &[
                            (tr("ui.wake.on.connection"), T::PowerOn),
                            (tr("ui.turn.screen.off.on.start"), T::ScreenOff),
                            (tr("ui.turn.screen.off.on.close"), T::PowerOff),
                            (tr("ui.stay.awake"), T::StayAwake),
                            (tr("ui.sync.volume"), T::VolumeSync),
                            (tr("ui.sync.brightness"), T::BrightnessSync)
                        ],
                        c
                    ),
                    self.units(
                        tr("ui.screen.timeout.seconds"),
                        tr("ui.android.default"),
                        F::ScreenTimeout,
                        "s",
                        1000.0,
                        c
                    ),
                ]
                .spacing(12)
                .into()
            ),
            self.disclosure(tr("ui.advanced.input.and.shortcuts"), c),
            if self.advanced {
                column![
                    detail(tr("ui.left.alt.still.captures.or.releases.the.mouse"), c),
                    self.shortcut_editor(c),
                    heading(tr("ui.mouse.actions"), c),
                    self.mouse_mappings(c, false),
                    self.mouse_mappings(c, true),
                    self.checks(
                        &[
                            (tr("ui.suppress.key.repeats"), T::NoRepeat),
                            (tr("ui.prefer.text.input"), T::PreferText),
                            (tr("ui.send.raw.key.events"), T::RawKey),
                            (tr("ui.disable.mouse.hover"), T::NoHover),
                            (tr("ui.show.touches"), T::ShowTouches),
                            (tr("ui.keep.android.active"), T::KeepActive)
                        ],
                        c
                    ),
                    self.field(
                        tr("ui.android.file.drop.folder"),
                        "/sdcard/Download/",
                        F::PushTarget,
                        c
                    ),
                ]
                .spacing(12)
                .into()
            } else {
                View::from(space::vertical().height(0))
            },
        ]
        .spacing(15)
        .into()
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
                    tr("ui.resolution"),
                    F::VirtualSize,
                    &[
                        ("1080x1920", tr("ui.portrait.1080.1920")),
                        ("1920x1080", tr("ui.landscape.1920.1080")),
                        ("720x1280", tr("ui.portrait.720.1280")),
                        ("1280x720", tr("ui.landscape.1280.720")),
                        ("", tr("ui.match.the.device"))
                    ],
                    tr("ui.width.height.px"),
                    c
                ),
                self.preset_field(
                    tr("ui.display.density"),
                    F::Dpi,
                    &[
                        ("", tr("ui.device.density")),
                        ("160", "160 dpi"),
                        ("240", "240 dpi"),
                        ("320", "320 dpi"),
                        ("480", "480 dpi")
                    ],
                    tr("ui.density.dpi"),
                    c
                )
            ),
            detail(
                tr("ui.higher.density.makes.android.text.and.controls.larger"),
                c
            ),
        ]
        .spacing(10)
        .width(Fill);
        column![
            section(
                tr("ui.display.geometry"),
                tr("ui.create.a.second.android.display.for.a.separate"),
                c,
                row![geometry, container(silhouette).center_x(105).center_y(106)]
                    .spacing(14)
                    .align_y(Alignment::Center)
                    .into()
            ),
            divider(c),
            section(
                tr("ui.window.resizing"),
                if flex {
                    tr("ui.android.resizes.its.virtual.display.as.you.adjust")
                } else {
                    tr("ui.android.keeps.the.chosen.resolution.as.you.adjust")
                },
                c,
                self.checks(&[(tr("ui.resize.display.with.window"), T::Flex)], c)
            ),
            container(
                row![
                    glyph(Icon::Apps, 23.0, c.accent),
                    column![
                        heading(tr("ui.launch.an.app"), c),
                        detail(tr("ui.open.an.android.app.directly.on.this.virtual"), c)
                    ]
                    .spacing(4)
                    .width(Fill),
                    icon_button(
                        tr("ui.choose.an.application"),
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
            self.disclosure(tr("ui.advanced.orientation"), c),
            if self.advanced {
                self.fields(
                    self.named(
                        tr("ui.capture.orientation"),
                        F::CaptureRotation,
                        CAPTURE_ORIENTATION,
                        c,
                    ),
                    self.named(
                        tr("ui.viewer.orientation"),
                        F::Rotation,
                        VIEWER_ORIENTATION,
                        c,
                    ),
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
                tr("ui.rear.camera"),
                Icon::Camera,
                Some(Message::Field(F::CameraFacing, "back".into())),
                c,
                B::Choice(facing == "back" && id.is_empty())
            ),
            icon_button(
                tr("ui.front.camera"),
                Icon::Devices,
                Some(Message::Field(F::CameraFacing, "front".into())),
                c,
                B::Choice(facing == "front" && id.is_empty())
            ),
            icon_button(
                if self.busy == Some(Work::Cameras) {
                    tr("ui.reading.cameras")
                } else {
                    tr("ui.read.camera.capabilities")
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
        let mut resolutions = vec![("", tr("ui.automatic"))];
        let mut fps = vec![("", tr("ui.camera.default"))];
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
                strong(
                    trf("ui.zoom.zoom", &[("zoom", &decimal(zoom as f64, 1))]),
                    13,
                    c.ink
                )
                .width(100),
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
            self.field(tr("ui.magnification"), "1.0", F::CameraZoom, c)
        };
        column![
            section(
                tr("ui.camera.selection"),
                tr("ui.orientation.follows.the.handset.android.camera.permissions.and"),
                c,
                column![
                    capture_modes,
                    if let Some(camera) = reported {
                        typeface(camera.display_description(), 14, c.muted).into()
                    } else if self.cameras.is_some() {
                        detail(
                            tr("ui.this.selection.was.not.reported.by.android.choose"),
                            c,
                        )
                    } else {
                        detail(tr("ui.read.the.device.to.populate.available.sizes.and"), c)
                    }
                ]
                .spacing(9)
                .into()
            ),
            divider(c),
            section(
                tr("ui.capture.format"),
                tr("ui.set.a.resolution.or.an.aspect.ratio.automatic"),
                c,
                column![
                    self.fields(
                        self.preset_field(
                            tr("ui.resolution"),
                            F::CameraSize,
                            &resolutions,
                            tr("ui.width.height.px"),
                            c
                        ),
                        self.preset_field(
                            tr("ui.frame.rate"),
                            F::CameraFps,
                            &fps,
                            tr("ui.frames.per.second"),
                            c
                        )
                    ),
                    self.fields(
                        self.preset_field(
                            tr("ui.aspect.ratio"),
                            F::CameraAspect,
                            &[
                                ("", tr("ui.automatic")),
                                ("16:9", tr("ui.16.9.wide")),
                                ("4:3", tr("ui.4.3.classic")),
                                ("1:1", tr("ui.square.1.1")),
                                ("sensor", tr("ui.match.sensor"))
                            ],
                            tr("ui.aspect.ratio"),
                            c
                        ),
                        zoom_control
                    ),
                    row![
                        style::switch(
                            tr("ui.high.speed.capture"),
                            high,
                            fast_available,
                            c,
                            |value| Message::Toggle(T::HighSpeed, value)
                        )
                        .width(Fill),
                        style::check(
                            tr("ui.enable.torch"),
                            self.draft.flag(T::Torch),
                            c,
                            |value| Message::Toggle(T::Torch, value)
                        )
                        .width(Fill),
                    ]
                    .spacing(12),
                    detail(
                        if !fast_available {
                            tr("ui.this.camera.reported.no.high.speed.sizes.android")
                        } else {
                            tr("ui.high.speed.capture.needs.an.explicit.frame.rate")
                        },
                        c
                    ),
                ]
                .spacing(11)
                .into()
            ),
            self.disclosure(tr("ui.advanced.camera.selection"), c),
            if self.advanced {
                column![
                    self.field(
                        tr("ui.camera.id.override"),
                        tr("ui.use.the.selected.lens"),
                        F::CameraId,
                        c
                    ),
                    if let Some(modes) = &self.cameras {
                        Row::with_children(modes.iter().map(|mode| {
                            label_button(
                                format!("{} · {}", mode.id, mode.label()),
                                Some(Message::ChooseCamera(mode.id.clone())),
                                c,
                                B::Choice(id == mode.id),
                            )
                        }))
                        .spacing(8)
                        .wrap()
                        .into()
                    } else {
                        View::from(space::vertical().height(0))
                    },
                ]
                .spacing(9)
                .into()
            } else {
                View::from(space::vertical().height(0))
            },
        ]
        .spacing(15)
        .into()
    }

    fn recording(&self, c: Colors) -> View<'_> {
        let (title, description, tone) = if let Some(live) = &self.live {
            if let Some(path) = &live.record_path {
                let title = match live.state {
                    LiveState::Stopping => tr("ui.finalizing.recording").into(),
                    _ if live.recording_since.is_some() => trf(
                        "ui.recording.duration",
                        &[("duration", &recording_time(live.recording_since))],
                    ),
                    _ => tr("ui.preparing.recording").into(),
                };
                (title, path.display().to_string(), c.accent)
            } else {
                (
                    tr("ui.recording.off.for.this.session").into(),
                    tr("ui.you.can.prepare.the.next.session.below").into(),
                    c.muted,
                )
            }
        } else if let Some(result) = &self.record_result {
            (
                if result.error() {
                    tr("ui.recording.error")
                } else {
                    tr("ui.recording.saved")
                }
                .into(),
                result.description(),
                if result.error() { c.danger } else { c.success },
            )
        } else if self.draft.flag(T::Record) {
            (
                tr("ui.ready.to.record").into(),
                tr("ui.recording.begins.when.the.next.session.s.streams").into(),
                c.accent,
            )
        } else {
            (
                tr("ui.recording.off").into(),
                tr("ui.arm.the.next.session.to.save.its.streams").into(),
                c.muted,
            )
        };
        column![
            container(
                row![
                    glyph(Icon::Record, 27.0, tone),
                    column![strong(title, 17, c.ink), typeface(description, 13, c.muted)]
                        .spacing(4)
                        .width(Fill)
                ]
                .spacing(12)
                .align_y(Alignment::Center)
            )
            .padding(15)
            .width(Fill)
            .style(move |_| style::surface(c, Material::Hero)),
            section(
                tr("ui.recording.destination"),
                tr("ui.miravryn.protects.existing.recordings.disconnect.when.you.re"),
                c,
                column![
                    self.checks(&[(tr("ui.record.the.next.session"), T::Record)], c),
                    row![
                        self.field(
                            tr("ui.destination.folder"),
                            tr("ui.videos.folder"),
                            F::RecordDir,
                            c
                        ),
                        icon_button(
                            if self.choosing_folder {
                                tr("ui.choosing.folder")
                            } else {
                                tr("ui.choose.folder")
                            },
                            Icon::Folder,
                            (!self.choosing_folder).then_some(Message::PickFolder),
                            c,
                            B::Quiet
                        ),
                    ]
                    .spacing(9)
                    .align_y(Alignment::End),
                    self.fields(
                        self.field(
                            tr("ui.filename"),
                            tr("ui.generate.automatically.on.start"),
                            F::RecordName,
                            c
                        ),
                        self.named(
                            tr("ui.recording.format"),
                            F::RecordFormat,
                            &[
                                ("mkv", "Matroska (.mkv)"),
                                ("mp4", tr("ui.mpeg.4.mp4")),
                                ("mka", tr("ui.matroska.audio.mka")),
                                ("m4a", tr("format.audio_mp4")),
                                ("opus", "Ogg Opus (.opus)"),
                                ("aac", tr("ui.aac.audio.aac")),
                                ("flac", tr("ui.lossless.flac.flac")),
                                ("wav", tr("ui.wav.audio.wav"))
                            ],
                            c
                        )
                    ),
                    label_button(
                        tr("ui.generate.filename"),
                        Some(Message::GenerateName),
                        c,
                        B::Quiet
                    ),
                ]
                .spacing(11)
                .into()
            ),
        ]
        .spacing(16)
        .into()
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
            style::check(
                tr("ui.refresh.devices.on.launch"),
                self.preferences.refresh_on_open,
                c,
                Message::RefreshOnOpen
            ),
            style::check(
                tr("ui.restore.the.last.session.setup"),
                self.preferences.restore_setup,
                c,
                Message::RestoreSetup
            ),
            if self.reset_pending {
                container(
                    column![
                        strong(tr("ui.reset.the.current.session.setup"), 14, c.ink),
                        detail(
                            tr("ui.video.audio.input.and.recording.options.will.return"),
                            c
                        ),
                        row![
                            label_button(tr("ui.cancel"), Some(Message::CancelReset), c, B::Quiet),
                            label_button(
                                tr("ui.reset.session.setup"),
                                Some(Message::Reset),
                                c,
                                B::Alert
                            ),
                        ]
                        .spacing(8)
                    ]
                    .spacing(8),
                )
                .width(Fill)
                .padding(12)
                .style(move |_| style::surface(c, Material::Status))
                .into()
            } else {
                View::from(
                    row![
                        label_button(
                            tr("ui.save.preferences"),
                            Some(Message::Save),
                            c,
                            B::Primary
                        ),
                        label_button(
                            tr("ui.reset.session.setup"),
                            Some(Message::ConfirmReset),
                            c,
                            B::Quiet
                        )
                    ]
                    .spacing(8),
                )
            },
        ]
        .spacing(10);
        column![
            section(
                tr("language.title"),
                tr("language.description"),
                c,
                pick_list(
                    Language::ALL,
                    Some(self.preferences.language),
                    Message::Language
                )
                .padding([8, 11])
                .width(242)
                .text_size(14)
                .font(style::ui_font(style::REGULAR))
                .text_shaping(iced::widget::text::Shaping::Advanced)
                .style(move |_, status| style::pick_style(c, status))
                .menu_style(move |_| style::menu_style(c))
                .into(),
            ),
            divider(c),
            section(
                tr("ui.appearance"),
                tr("ui.system.follows.the.desktop.s.light.or.dark"),
                c,
                column![
                    themes.wrap().vertical_spacing(8),
                    style::check(
                        tr("ui.reduce.visual.effects"),
                        self.preferences.reduced_effects,
                        c,
                        Message::ReducedEffects
                    ),
                    detail(tr("ui.keep.the.selected.theme.and.aurora.with.still"), c),
                ]
                .spacing(11)
                .into()
            ),
            divider(c),
            section(
                tr("ui.startup.and.preferences"),
                tr("ui.miravryn.saves.appearance.changes.immediately.and.session.preferences"),
                c,
                preference_controls.into()
            ),
            divider(c),
            section(
                tr("ui.desktop.shortcuts"),
                tr("ui.change.the.live.surface.shortcut.modifiers.in.controls"),
                c,
                column![
                    shortcut("F5", tr("ui.refresh.devices"), c),
                    shortcut("F6", tr("ui.show.or.hide.live.controls"), c),
                    shortcut(
                        "Left Alt",
                        tr("ui.capture.or.release.the.mouse.in.live.surface"),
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
            .extend(open(
                tr("ui.view.license"),
                Icon::About,
                "GPL-3.0.txt",
                "LICENSE",
            ))
            .push(icon_button(
                if self.show_licenses {
                    tr("ui.hide.third.party.licenses")
                } else {
                    tr("ui.third.party.licenses")
                },
                Icon::Layers,
                Some(Message::ToggleLicenses),
                c,
                B::Quiet,
            ))
            .spacing(7);
        let mut page = column![
            container(
                row![
                    self.brand(95),
                    column![
                        typeface("Miravryn", 36, c.ink).font(style::ui_font(style::BOLD)),
                        strong("Beyond Mirroring.", 16, c.accent),
                        typeface(
                            trf(
                                "ui.version.version",
                                &[("version", env!("CARGO_PKG_VERSION"))]
                            ),
                            13,
                            c.muted
                        ),
                        detail(
                            tr("ui.a.native.android.mirroring.and.control.application"),
                            c
                        )
                    ]
                    .spacing(5)
                ]
                .align_y(Alignment::Center)
                .spacing(22)
            )
            .padding([22, 25])
            .width(Fill)
            .style(move |_| style::surface(c, Material::Hero)),
            section(
                tr("ui.license"),
                trf(
                    "ui.licensed.under.gnu.general.public.license.v3.0",
                    &[("license", env!("CARGO_PKG_LICENSE"))]
                ),
                c,
                column![
                    detail(
                        tr("ui.copyright.2026.miravryn.contributors.this.program.comes.without"),
                        c
                    ),
                    actions,
                ]
                .spacing(10)
                .into(),
            ),
        ]
        .spacing(16);
        if self.show_licenses {
            let documents = row![]
                .extend(open(
                    tr("ui.open.full.notices"),
                    Icon::About,
                    "THIRD_PARTY_NOTICES.md",
                    "THIRD_PARTY_NOTICES.md",
                ))
                .extend(open(
                    tr("ui.open.licenses.folder"),
                    Icon::Folder,
                    "",
                    "packaging/licenses",
                ))
                .spacing(7);
            page = page.push(divider(c)).push(section(
                tr("ui.third.party.licenses"),
                tr("ui.miravryn.includes.the.work.of.other.projects.their"),
                c,
                column![
                    attribution(
                        "scrcpy",
                        tr("ui.adapted.source.code.protocol.reference.genymobile.and.romain"),
                        c
                    ),
                    attribution("FFmpeg", tr("ui.media.libraries.lgpl.3.0.or.later"), c),
                    attribution(
                        "ADB",
                        tr("ui.android.debug.bridge.apache.2.0.with.libusb"),
                        c
                    ),
                    attribution("iced", tr("ui.desktop.interface.mit"), c),
                    attribution(
                        tr("ui.libraries"),
                        tr("ui.rust.crates.under.their.own.open.source.licenses"),
                        c
                    ),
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
            LiveState::Starting => tr("ui.starting.session"),
            LiveState::Active => tr("ui.live.session"),
            LiveState::Stopping => tr("ui.disconnecting"),
        };
        let record: View<'_> = if live.record_path.is_some() {
            let text = if live.state == LiveState::Stopping {
                tr("ui.finalizing").into()
            } else if live.recording_since.is_some() {
                recording_time(live.recording_since)
            } else {
                tr("ui.preparing.recording").into()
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
                iced::widget::text(label)
                    .font(style::ui_font(style::SEMIBOLD))
                    .size(14)
                    .shaping(iced::widget::text::Shaping::Advanced),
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
                    tr("ui.hide.controls")
                } else {
                    tr("ui.show.controls")
                },
                Icon::Layout,
                Some(Message::Companion),
                c,
                B::Quiet
            ),
            icon_button(
                tr("ui.disconnect"),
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
                        tr("ui.exit.fullscreen")
                    } else {
                        tr("ui.fullscreen")
                    },
                    Icon::Expand,
                    Action::Fullscreen,
                    has_video,
                ),
                (
                    tr("ui.rotate.viewer"),
                    Icon::Refresh,
                    Action::Rotate,
                    has_video,
                ),
                (
                    tr("ui.always.on.top"),
                    Icon::Pin,
                    Action::Topmost,
                    has_video,
                ),
                (tr("ui.back"), Icon::Back, Action::Key(4), controls),
                (tr("ui.home"), Icon::Home, Action::Key(3), controls),
                (tr("ui.recents"), Icon::Layers, Action::Key(187), controls),
                (
                    tr("ui.wake"),
                    Icon::Power,
                    Action::DisplayPower(true),
                    controls,
                ),
                (
                    tr("ui.screen.off"),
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
                    tr("ui.applications"),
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
                        level(
                            tr("ui.volume"),
                            Icon::Audio,
                            self.volume,
                            Message::Volume,
                            c
                        ),
                        level(
                            tr("ui.brightness"),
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
        choices.push((CUSTOM, tr("ui.custom")));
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
                .map_or(tr("ui.choose.an.option"), |(_, label)| *label)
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
                iced::widget::text(label)
                    .font(style::ui_font(style::SEMIBOLD))
                    .size(14)
                    .shaping(iced::widget::text::Shaping::Advanced),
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
                tr("ui.reading.capabilities")
            } else {
                tr("ui.read.device.capabilities")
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
            ("+", tr("ui.android.click")),
            ("-", tr("ui.ignore")),
            ("b", tr("ui.back")),
            ("h", tr("ui.home")),
            ("s", tr("ui.recent.apps")),
            ("n", tr("ui.notifications")),
        ];
        let inputs = Row::with_children(
            [
                tr("ui.right"),
                tr("ui.middle"),
                tr("ui.side.1"),
                tr("ui.side.2"),
            ]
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
                    tr("ui.with.shift.held")
                } else {
                    tr("ui.normal.click")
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
            heading(tr("ui.shortcut.modifiers"), c),
            detail(tr("ui.keys.in.one.row.act.together.alternative.rows"), c),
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
                    tr("ui.remove.row"),
                    Some(Message::RemoveShortcut(index)),
                    c,
                    B::Quiet,
                ));
            }
            out = out.push(keys.wrap().vertical_spacing(5));
        }
        out.push(label_button(
            tr("ui.add.alternative"),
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
            .font(style::ui_font(style::REGULAR))
            .text_shaping(iced::widget::text::Shaping::Advanced)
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

fn section<'a>(
    name: &'a str,
    description: impl iced::widget::text::IntoFragment<'a>,
    c: Colors,
    content: View<'a>,
) -> View<'a> {
    column![
        heading(name, c),
        typeface(description, 14, c.muted),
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
        iced::widget::text(label)
            .font(style::ui_font(style::SEMIBOLD))
            .size(14)
            .shaping(iced::widget::text::Shaping::Advanced),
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
            iced::widget::text(label)
                .font(style::ui_font(style::SEMIBOLD))
                .size(14)
                .shaping(iced::widget::text::Shaping::Advanced)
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
        || trf("ui.set.name", &[("name", name)]),
        |value| {
            trf(
                "ui.level_value",
                &[("name", name), ("value", &(value / 10).to_string())],
            )
        },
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
