use iced::{
    Background, Border, Color, Element, Font, Gradient, Shadow, Theme, Vector, border, color,
    font::{Family, Weight},
    gradient,
    theme::Palette,
    widget::{
        button, container, overlay::menu, pick_list, scrollable, slider, svg, text, text_input,
        toggler,
    },
};

use crate::app::Message;

pub type View<'a> = Element<'a, Message>;

pub const REGULAR: Font = Font {
    family: Family::Name("Segoe UI"),
    ..Font::DEFAULT
};
pub const SEMIBOLD: Font = Font {
    weight: Weight::Semibold,
    ..REGULAR
};
pub const BOLD: Font = Font {
    weight: Weight::Bold,
    ..REGULAR
};

pub fn ui_font(font: Font) -> Font {
    if cfg!(windows) && miravryn_i18n::locale() == miravryn_i18n::Locale::Chinese {
        Font {
            family: Family::Name("Microsoft YaHei UI"),
            ..font
        }
    } else {
        font
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Colors {
    pub glass: bool,
    pub reduced: bool,
    pub dark: bool,
    pub bg: Color,
    pub rail: Color,
    pub tile: Color,
    pub field: Color,
    pub line: Color,
    pub ink: Color,
    pub muted: Color,
    pub accent: Color,
    pub action: Color,
    pub on_action: Color,
    pub tint: Color,
    pub hover: Color,
    pub success: Color,
    pub danger: Color,
    pub art: Color,
}

impl Colors {
    pub fn new(dark: bool, glass: bool) -> Self {
        if dark && glass {
            Self {
                glass,
                reduced: false,
                dark,
                bg: color!(0x101d43),
                rail: color!(0x1b2b56),
                tile: color!(0x273765),
                field: color!(0x1c2a53),
                line: color!(0x536891),
                ink: color!(0xf6f9ff),
                muted: color!(0xc9d6f2),
                accent: color!(0xc0d6ff),
                action: color!(0x5355cb),
                on_action: Color::WHITE,
                tint: color!(0x424383),
                hover: color!(0x435686),
                success: color!(0x83f0c8),
                danger: color!(0xffb8c6),
                art: color!(0x213c74),
            }
        } else if glass {
            Self {
                glass,
                reduced: false,
                dark,
                bg: color!(0xe6eeff),
                rail: color!(0xf1f5ff),
                tile: color!(0xf7faff),
                field: color!(0xf7faff),
                line: color!(0xa7bbdf),
                ink: color!(0x162547),
                muted: color!(0x43567d),
                accent: color!(0x393aa0),
                action: color!(0x423cad),
                on_action: Color::WHITE,
                tint: color!(0xdce4ff),
                hover: color!(0xd8e3ff),
                success: color!(0x136246),
                danger: color!(0x962544),
                art: color!(0xdceaff),
            }
        } else if dark {
            Self {
                glass,
                reduced: false,
                dark,
                bg: color!(0x0f1729),
                rail: color!(0x172138),
                tile: color!(0x1e2b45),
                field: color!(0x182238),
                line: color!(0x30374b),
                ink: color!(0xf1f3fb),
                muted: color!(0xa5afc4),
                accent: color!(0xb0b8ff),
                action: color!(0xa5afff),
                on_action: color!(0x171b3a),
                tint: color!(0x2a3050),
                hover: color!(0x252b3d),
                success: color!(0x87d6b0),
                danger: color!(0xffa1a7),
                art: color!(0x13192d),
            }
        } else {
            Self {
                glass,
                reduced: false,
                dark,
                bg: color!(0xf6f7fb),
                rail: color!(0xeef0f7),
                tile: color!(0xffffff),
                field: color!(0xffffff),
                line: color!(0xcdd3e3),
                ink: color!(0x1b223a),
                muted: color!(0x53607a),
                accent: color!(0x3e4aae),
                action: color!(0x424ec0),
                on_action: color!(0xffffff),
                tint: color!(0xe5e9ff),
                hover: color!(0xe8ebf6),
                success: color!(0x176947),
                danger: color!(0xa22640),
                art: color!(0xe8ecfc),
            }
        }
    }

    pub fn with_reduced(mut self, reduced: bool) -> Self {
        self.reduced = reduced;
        self
    }

    pub fn glint_cool(self) -> Color {
        if self.dark {
            color!(0xc4eaff)
        } else {
            color!(0xf9fdff)
        }
    }

    pub fn glint_warm(self) -> Color {
        if self.dark {
            color!(0xa891ee)
        } else {
            color!(0xc0b2ee)
        }
    }

    pub fn theme(self) -> Theme {
        Theme::custom(
            "Miravryn",
            Palette {
                background: self.bg,
                text: self.ink,
                primary: self.action,
                success: self.success,
                danger: self.danger,
                warning: color!(0xd8ae71),
            },
        )
    }
}

fn gradient(angle: f32, stops: &[(f32, Color)]) -> Background {
    let fill = stops
        .iter()
        .fold(gradient::Linear::new(angle), |fill, &(offset, color)| {
            fill.add_stop(offset, color)
        });
    Background::Gradient(Gradient::Linear(fill))
}

#[derive(Debug, Clone, Copy)]
pub enum Material {
    Rail,
    Hero,
    Sheet,
    Status,
}

pub fn surface(c: Colors, material: Material) -> container::Style {
    let (base, radius) = match material {
        Material::Rail => (c.rail, 19.0),
        Material::Hero => (c.art, 22.0),
        Material::Sheet => (c.tile, 13.0),
        Material::Status => (c.field, 11.0),
    };
    if !c.glass {
        return panel(base, c.line, radius);
    }
    let (opacity, edge) = match material {
        Material::Hero => (0.65, 0.48),
        Material::Rail => (0.64, 0.32),
        Material::Sheet => (0.83, 0.16),
        Material::Status => (0.77, 0.12),
    };
    panel(
        base.scale_alpha(opacity),
        mix(c.line, c.glint_cool(), edge),
        radius,
    )
}

pub fn menu_style(c: Colors) -> menu::Style {
    menu::Style {
        background: c.field.into(),
        border: Border {
            color: c.line,
            width: 1.0,
            radius: 11.0.into(),
        },
        text_color: c.ink,
        selected_text_color: c.ink,
        selected_background: c.tint.into(),
        shadow: Shadow {
            color: color!(0x111a37).scale_alpha(if c.dark { 0.52 } else { 0.21 }),
            offset: Vector::new(0.0, 6.0),
            blur_radius: 15.0,
        },
    }
}

pub fn scrollbar() -> scrollable::Direction {
    scrollable::Direction::Vertical(
        scrollable::Scrollbar::new()
            .width(6)
            .scroller_width(3)
            .margin(3),
    )
}

pub fn scroll_style(c: Colors, theme: &Theme, status: scrollable::Status) -> scrollable::Style {
    let mut style = scrollable::default(theme, status);
    style.vertical_rail.background = None;
    style.vertical_rail.scroller.background = c.accent.scale_alpha(0.43).into();
    style.vertical_rail.scroller.border = border::rounded(4);
    style
}

pub fn typeface<'a>(value: impl text::IntoFragment<'a>, size: u32, color: Color) -> text::Text<'a> {
    text(value)
        .size(size)
        .color(color)
        .shaping(text::Shaping::Advanced)
        .font(ui_font(REGULAR))
}

pub fn strong<'a>(value: impl text::IntoFragment<'a>, size: u32, color: Color) -> text::Text<'a> {
    typeface(value, size, color).font(ui_font(SEMIBOLD))
}

pub fn panel(background: Color, line: Color, radius: f32) -> container::Style {
    container::Style {
        background: Some(Background::Color(background)),
        border: Border {
            color: line,
            width: 1.0,
            radius: border::Radius::from(radius),
        },
        ..container::Style::default()
    }
}

pub fn caption(c: Colors) -> container::Style {
    let background = if c.glass {
        c.bg.scale_alpha(0.44)
    } else {
        c.rail
    };
    container::Style::default().background(background)
}

pub fn caption_button(c: Colors, close: bool, state: button::Status) -> button::Style {
    let color = match state {
        button::Status::Hovered if close => c.danger.scale_alpha(0.21),
        button::Status::Pressed if close => c.danger.scale_alpha(0.34),
        button::Status::Hovered => c.glint_cool().scale_alpha(if c.dark { 0.16 } else { 0.43 }),
        button::Status::Pressed => c.tint,
        _ => Color::TRANSPARENT,
    };
    button::Style {
        background: Some(color.into()),
        text_color: c.ink,
        ..Default::default()
    }
}

#[derive(Debug, Clone, Copy)]
pub enum ButtonStyle {
    Primary,
    Quiet,
    Navigation(bool),
    LensRow,
    Choice(bool),
    Alert,
}

pub fn action<'a>(
    content: impl Into<View<'a>>,
    msg: Option<Message>,
    colors: Colors,
    kind: ButtonStyle,
) -> button::Button<'a, Message> {
    button(content)
        .on_press_maybe(msg)
        .clip(true)
        .padding([9, 13])
        .style(move |_, state| {
            use button::Status::*;
            let (mut bg, mut fg, mut line, radius) = match kind {
                ButtonStyle::Primary => (colors.action, colors.on_action, colors.action, 8.0),
                ButtonStyle::Quiet => (colors.field, colors.ink, colors.line, 8.0),
                ButtonStyle::Navigation(true) => (colors.tint, colors.accent, colors.tint, 7.0),
                ButtonStyle::Navigation(false) => {
                    (Color::TRANSPARENT, colors.muted, Color::TRANSPARENT, 7.0)
                }
                ButtonStyle::LensRow => (Color::TRANSPARENT, colors.ink, Color::TRANSPARENT, 12.0),
                ButtonStyle::Choice(true) => (colors.tint, colors.ink, colors.accent, 10.0),
                ButtonStyle::Choice(false) => (colors.tile, colors.ink, colors.line, 10.0),
                ButtonStyle::Alert => (colors.field, colors.danger, colors.line, 8.0),
            };
            match state {
                Hovered | Pressed => {
                    if matches!(kind, ButtonStyle::Primary) {
                        bg = if matches!(state, Pressed) {
                            mix(colors.action, colors.on_action, 0.15)
                        } else {
                            mix(colors.action, colors.on_action, 0.08)
                        };
                    } else if matches!(kind, ButtonStyle::LensRow) {
                        bg = colors
                            .glint_cool()
                            .scale_alpha(if matches!(state, Pressed) { 0.17 } else { 0.09 });
                    } else {
                        bg = if matches!(state, Pressed) {
                            colors.tint
                        } else {
                            colors.hover
                        };
                        line = colors.accent;
                    }
                }
                Disabled => {
                    bg = colors.rail;
                    fg = colors.muted;
                    line = colors.line;
                }
                Active => {}
            }
            let enabled = !matches!(state, Disabled);
            let mut background = bg.into();
            let mut radius = radius;
            if colors.glass
                && !colors.reduced
                && enabled
                && matches!(kind, ButtonStyle::Primary | ButtonStyle::Choice(true))
            {
                let high = colors.glint_cool();
                line = mix(line, high, 0.34);
                radius = if matches!(kind, ButtonStyle::Choice(_)) {
                    12.0
                } else {
                    10.0
                };
                background = gradient(
                    2.36,
                    &[
                        (0.0, mix(bg, high, if colors.dark { 0.19 } else { 0.09 })),
                        (0.55, bg),
                        (1.0, mix(bg, colors.bg, 0.21)),
                    ],
                );
            } else if colors.glass
                && enabled
                && matches!(kind, ButtonStyle::Quiet | ButtonStyle::Choice(false))
            {
                background = bg.scale_alpha(if colors.dark { 0.76 } else { 0.85 }).into();
            }
            button::Style {
                background: Some(background),
                text_color: fg,
                border: Border {
                    radius: radius.into(),
                    color: line,
                    width: 1.0,
                },
                snap: true,
                ..button::Style::default()
            }
        })
}

fn mix(a: Color, b: Color, v: f32) -> Color {
    Color::from_rgb(
        a.r + (b.r - a.r) * v,
        a.g + (b.g - a.g) * v,
        a.b + (b.b - a.b) * v,
    )
}

pub fn input<'a>(
    placeholder: &str,
    value: &str,
    colors: Colors,
) -> text_input::TextInput<'a, Message> {
    text_input(placeholder, value)
        .font(ui_font(REGULAR))
        .padding([9, 12])
        .size(14)
        .style(move |_, state| {
            use text_input::Status::*;
            text_input::Style {
                background: colors.field.into(),
                border: Border {
                    color: match state {
                        Focused { .. } => colors.accent,
                        Hovered => colors.muted,
                        _ => colors.line,
                    },
                    width: if matches!(state, Focused { .. }) {
                        2.0
                    } else {
                        1.0
                    },
                    radius: 9.0.into(),
                },
                icon: colors.muted,
                value: colors.ink,
                placeholder: colors.muted,
                selection: colors.tint,
            }
        })
}

pub fn pick_style(c: Colors, state: pick_list::Status) -> pick_list::Style {
    pick_list::Style {
        text_color: c.ink,
        placeholder_color: c.muted,
        handle_color: c.muted,
        background: c.field.into(),
        border: Border {
            color: if matches!(state, pick_list::Status::Active) {
                c.line
            } else {
                c.accent
            },
            radius: 9.0.into(),
            width: 1.0,
        },
    }
}

pub fn check<'a>(
    label: &'a str,
    enabled: bool,
    colors: Colors,
    callback: impl Fn(bool) -> Message + 'a,
) -> toggler::Toggler<'a, Message> {
    switch(label, enabled, true, colors, callback)
}

pub fn switch<'a>(
    label: &'a str,
    checked: bool,
    enabled: bool,
    colors: Colors,
    callback: impl Fn(bool) -> Message + 'a,
) -> toggler::Toggler<'a, Message> {
    toggler(checked)
        .label(label)
        .font(ui_font(REGULAR))
        .text_shaping(text::Shaping::Advanced)
        .on_toggle_maybe(enabled.then_some(callback))
        .size(17)
        .text_size(14)
        .spacing(9)
        .style(move |theme, status| {
            let mut style = toggler::default(theme, status);
            let checked = match status {
                toggler::Status::Active { is_toggled }
                | toggler::Status::Hovered { is_toggled }
                | toggler::Status::Disabled { is_toggled } => is_toggled,
            };
            let disabled = matches!(status, toggler::Status::Disabled { .. });
            style.background = if checked { colors.action } else { colors.rail }.into();
            style.foreground = if checked { Color::WHITE } else { colors.muted }.into();
            if colors.glass && !colors.reduced && !disabled {
                style.foreground = gradient(
                    2.2,
                    &[
                        (0.0, colors.glint_cool()),
                        (0.48, Color::WHITE),
                        (1.0, mix(colors.glint_warm(), colors.glint_cool(), 0.38)),
                    ],
                );
            }
            style.text_color = Some(if disabled { colors.muted } else { colors.ink });
            style.background_border_width = 1.0;
            style.background_border_color =
                if checked || matches!(status, toggler::Status::Hovered { .. }) {
                    colors.accent
                } else {
                    colors.line
                };
            style.padding_ratio = 0.15;
            style
        })
}

pub fn slider_style(c: Colors, state: slider::Status) -> slider::Style {
    slider::Style {
        rail: slider::Rail {
            backgrounds: (c.action.into(), c.line.into()),
            width: 4.0,
            border: border::rounded(3),
        },
        handle: slider::Handle {
            shape: slider::HandleShape::Circle { radius: 7.0 },
            background: if c.glass && !c.reduced {
                gradient(
                    2.4,
                    &[(0.0, c.glint_cool()), (0.37, c.accent), (1.0, c.action)],
                )
            } else if matches!(state, slider::Status::Active) {
                c.ink.into()
            } else {
                c.action.into()
            },
            border_color: if c.glass { c.line } else { c.rail },
            border_width: 1.0,
        },
    }
}

#[derive(Debug, Clone, Copy)]
pub enum Icon {
    Home,
    Devices,
    Apps,
    Video,
    Audio,
    Controls,
    Display,
    Camera,
    Record,
    Settings,
    About,
    Play,
    Refresh,
    Arrow,
    Link,
    Search,
    Stop,
    Clock,
    Check,
    Monitor,
    Layout,
    Speed,
    Balance,
    Quality,
    Layers,
    Usb,
    Wifi,
    Pair,
    Expand,
    Pin,
    Folder,
    Sun,
    Power,
    Back,
    Down,
    Minimize,
    Maximize,
    Restore,
    Close,
}

impl Icon {
    fn path(self) -> &'static str {
        match self {
            Self::Home => {
                "M3.5 10.2 10 4.7a3 3 0 0 1 4 0l6.5 5.5V19c0 1-.7 1.7-1.7 1.7H5.2c-1 0-1.7-.7-1.7-1.7zM8.5 15l3.5-3 3.5 3-3.5 3z"
            }
            Self::Devices => {
                "M8.5 3h7l2.5 2.5V19a2 2 0 0 1-2 2H8a2 2 0 0 1-2-2V5.5A2.5 2.5 0 0 1 8.5 3ZM10.5 17.5h3M15.5 3v2.5H18"
            }
            Self::Apps => {
                "M5.5 4H9l1 1v4l-1 1H5.5A1.5 1.5 0 0 1 4 8.5v-3A1.5 1.5 0 0 1 5.5 4zm9.5 0h3.5A1.5 1.5 0 0 1 20 5.5v3a1.5 1.5 0 0 1-1.5 1.5H15l-1-1V5zm-9.5 10H9l1 1v4l-1 1H5.5A1.5 1.5 0 0 1 4 18.5v-3A1.5 1.5 0 0 1 5.5 14zm9.5 0h3.5a1.5 1.5 0 0 1 1.5 1.5v3a1.5 1.5 0 0 1-1.5 1.5H15l-1-1v-4z"
            }
            Self::Video => {
                "M5 4h14l2 2v9a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1V6zm3 16h8m-4-4v4M6 12l3-3 3 3 4-4 2 2"
            }
            Self::Audio => {
                "M3 10a1 1 0 0 1 1-1h3l4.5-4v14L7 15H4a1 1 0 0 1-1-1zm12-1c1 .7 1.5 1.8 1.5 3s-.5 2.3-1.5 3m2.7-8.6a7.7 7.7 0 0 1 0 11.2"
            }
            Self::Controls => {
                "M8 7h8a4 4 0 0 1 4 3l1 5a2 2 0 0 1-3 2l-3-2H9l-3 2a2 2 0 0 1-3-2l1-5a4 4 0 0 1 4-3zm-2 5h4m-2-2v4m7-2h.01m3 0h.01"
            }
            Self::Display => {
                "M4.5 4h10L17 6.5v8A1.5 1.5 0 0 1 15.5 16h-11A1.5 1.5 0 0 1 3 14.5v-9A1.5 1.5 0 0 1 4.5 4ZM7 20h12a2 2 0 0 0 2-2v-7M8 10h4m-2-2v4"
            }
            Self::Camera => {
                "M5 7h3l2-2h4l2 2h3a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V9a2 2 0 0 1 2-2zm4 4 3-1.5 3 1.5v4l-3 1.5-3-1.5z"
            }
            Self::Record => {
                "M21 12a9 9 0 1 1-18 0 9 9 0 0 1 18 0zm-5 0a4 4 0 1 1-8 0 4 4 0 0 1 8 0z"
            }
            Self::Settings => {
                "M4 6h3m4 0h9M4 12h9m4 0h3m-16 6h5m4 0h7M7 6l2-2 2 2-2 2zm6 6 2-2 2 2-2 2zm-4 6 2-2 2 2-2 2z"
            }
            Self::About => "M21 12a9 9 0 1 1-18 0 9 9 0 0 1 18 0zm-9-1v6m0-10h.01",
            Self::Play => "m8 5 11 7-11 7z",
            Self::Refresh => "M20 8V4m0 4h-4a7 7 0 0 0-12 4m0 4v4m0-4h4a7 7 0 0 0 12-4",
            Self::Arrow => "M4 12h15m-6-6 6 6-6 6",
            Self::Link => "m9 15 6-6m-8 4-2 2a3 3 0 0 0 4 4l4-4m-2-6 4-4a3 3 0 0 1 4 4l-2 2",
            Self::Search => "M15 10a5 5 0 1 1-10 0 5 5 0 0 1 10 0zm-1 4 5 5",
            Self::Stop => "M6 6h12v12H6z",
            Self::Clock => "M21 12a9 9 0 1 1-18 0 9 9 0 0 1 18 0zm-9-5v5l3 2",
            Self::Check => "m5 12 4 4 10-10",
            Self::Monitor => "M3 5h18v12H3zm5 16h8m-4-4v4",
            Self::Layout => "M3 5h18v14H3zm5 0v14",
            Self::Speed => "M4 17a9 9 0 1 1 16 0M12 13l4-5m-4 5h.01M6 18h12",
            Self::Balance => "M12 3v17m-5 1h10M4 6h16M6 6l-3 7h6zm12 0-3 7h6z",
            Self::Quality => "M6 5h12l4 5-10 10L2 10zm0 0 3 5 3 10 3-10 3-5M2 10h20",
            Self::Layers => "m12 3 9 5-9 5-9-5zm-9 9 9 5 9-5M3 16l9 5 9-5",
            Self::Usb => "M12 21V3m-3 3 3-3 3 3M12 17l-6-5V9m6 5 6-4V7m-1-1h2v2h-2zM5 8h2v2H5z",
            Self::Wifi => "M3 9a15 15 0 0 1 18 0M6 12a10 10 0 0 1 12 0m-9 3a5 5 0 0 1 6 0m-3 3h.01",
            Self::Pair => {
                "M6 6h4v12H6a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2zm8 0h4a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2h-4m-4-6h4"
            }
            Self::Expand => "M9 4H4v5m11-5h5v5M4 15v5h5m11-5v5h-5",
            Self::Pin => "m9 3 8 8-3 2-4 1-4 4m2-5 1-4 2-3m-5 8 4 4",
            Self::Folder => "M3 7V5h6l2 2h10v12H3z",
            Self::Sun => {
                "M12 2v3m0 14v3M2 12h3m14 0h3M5 5l2 2m10 10 2 2M5 19l2-2M17 7l2-2m-3 5a4 4 0 1 1-8 0 4 4 0 0 1 8 0z"
            }
            Self::Power => "M12 3v9m5-6a8 8 0 1 1-10 0",
            Self::Back => "M20 12H5m6-6-6 6 6 6",
            Self::Down => "m6 9 6 6 6-6",
            Self::Minimize => "M5 16h14",
            Self::Maximize => {
                "M6 5.5h12a.5.5 0 0 1 .5.5v12a.5.5 0 0 1-.5.5H6a.5.5 0 0 1-.5-.5V6a.5.5 0 0 1 .5-.5z"
            }
            Self::Restore => "M8 6V4.5h11.5V16H18M4.5 8.5H15v11H4.5z",
            Self::Close => "m6 6 12 12M18 6 6 18",
        }
    }
}

pub fn glyph<'a>(icon: Icon, size: f32, color: Color) -> svg::Svg<'a> {
    use std::sync::OnceLock;
    // Handles carry the SVG cache key. Store the same small set once for all views.
    static ICONS: OnceLock<Vec<svg::Handle>> = OnceLock::new();
    let handles = ICONS.get_or_init(|| {
        [Icon::Home, Icon::Devices, Icon::Apps, Icon::Video, Icon::Audio, Icon::Controls, Icon::Display,
            Icon::Camera, Icon::Record, Icon::Settings, Icon::About, Icon::Play, Icon::Refresh, Icon::Arrow,
            Icon::Link, Icon::Search, Icon::Stop, Icon::Clock, Icon::Check, Icon::Monitor, Icon::Layout,
            Icon::Speed, Icon::Balance, Icon::Quality, Icon::Layers, Icon::Usb, Icon::Wifi, Icon::Pair,
            Icon::Expand, Icon::Pin, Icon::Folder, Icon::Sun, Icon::Power, Icon::Back, Icon::Down,
            Icon::Minimize, Icon::Maximize, Icon::Restore, Icon::Close]
            .iter().map(|icon| svg::Handle::from_memory(format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="{}" fill="none" stroke="white" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"/></svg>"#,
                icon.path()
            ).into_bytes())).collect()
    });
    svg(handles[icon as usize].clone())
        .width(size)
        .height(size)
        .style(move |_, _| svg::Style { color: Some(color) })
}

pub fn illustration(dark: bool) -> svg::Handle {
    let (frame, border, screen, light, detail, phone) = if dark {
        (
            "#171D33", "#616EB2", "#20294A", "#A0ADFF", "#465380", "#2A3860",
        )
    } else {
        (
            "#F5F6FF", "#687AC1", "#DDE5FF", "#566BC4", "#8F9ED0", "#C3CFF7",
        )
    };
    svg::Handle::from_memory(format!(r#"
        <svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 310 190">
          <ellipse cx="159" cy="153" rx="131" ry="23" fill="{detail}" opacity=".12"/>
          <g fill="none" stroke="{detail}" opacity=".37">
            <path d="M18 43h273M18 79h273M18 115h273M18 151h273M51 23v144M95 23v144M139 23v144M183 23v144M227 23v144M271 23v144" stroke-dasharray="2 8"/>
            <path d="M27 38v10m-5-5h10m236-13v12m-6-6h12m8 105v8m-4-4h8"/>
          </g>
          <rect x="53" y="36" width="184" height="113" rx="12" fill="{frame}" stroke="{border}" stroke-width="2"/>
          <rect x="62" y="45" width="166" height="90" rx="6" fill="{screen}"/>
          <path d="M62 111l43-46 31 35 29-21 63 43v13H62z" fill="{detail}" opacity=".55"/>
          <path d="M85 135l57-62 45 45 41-55v72z" fill="{light}" opacity=".23"/>
          <path d="M145 149v13m-23 1h46" stroke="{border}" stroke-width="3" stroke-linecap="round"/>
          <rect x="199" y="70" width="61" height="102" rx="12" fill="{frame}" stroke="{light}" stroke-width="2"/>
          <rect x="204" y="75" width="51" height="92" rx="8" fill="{phone}"/>
          <path d="M205 138l23-40 27 32v28a9 9 0 0 1-9 9h-32a9 9 0 0 1-9-9z" fill="{light}" opacity=".50"/>
          <path d="M205 157l32-42 18 24v19a9 9 0 0 1-9 9h-32a9 9 0 0 1-9-9z" fill="{light}" opacity=".40"/>
          <path d="M224 81h11m-14 81h17" stroke="{frame}" stroke-width="3" stroke-linecap="round"/>
        </svg>"#).into_bytes())
}
