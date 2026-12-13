use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::{Sender, TrySendError};
use miravryn_protocol::{
    ControlMsg, CopyKey, TouchPosition,
    control::{POINTER_ID_GENERIC_FINGER, POINTER_ID_MOUSE, POINTER_ID_VIRTUAL_FINGER},
};
use miravryn_render::{
    PinchPhase, RenderFit, WindowControlAction, WindowInputEvent,
    layout::{
        DisplayOrientation, compute_virtual_finger_point, map_client_point_clamped,
        map_client_point_to_video,
    },
};
use tracing::{debug, warn};
use winit::event::{ElementState, MouseButton, MouseScrollDelta};
use winit::keyboard::{Key, KeyCode, ModifiersState, NamedKey, PhysicalKey};

use super::brightness::BrightnessKeyDedup;
use super::channel::ControlSender;
use super::clipboard::ClipboardManager;
use super::hid::{self, HidSink};
use super::keycodes::{
    AKEY_EVENT_ACTION_DOWN, AKEY_EVENT_ACTION_UP, AKEYCODE_APP_SWITCH, AKEYCODE_BRIGHTNESS_DOWN,
    AKEYCODE_BRIGHTNESS_UP, AKEYCODE_DEL, AKEYCODE_HOME, AKEYCODE_MENU, AKEYCODE_POWER,
    AKEYCODE_VOLUME_DOWN, AKEYCODE_VOLUME_UP, KeyboardTranslator,
};

// Android MotionEvent actions (`android/view/MotionEvent.java`).
pub const AMOTION_EVENT_ACTION_DOWN: u8 = 0;
pub const AMOTION_EVENT_ACTION_UP: u8 = 1;
pub const AMOTION_EVENT_ACTION_MOVE: u8 = 2;
pub const AMOTION_EVENT_ACTION_CANCEL: u8 = 3;
pub const AMOTION_EVENT_ACTION_HOVER_MOVE: u8 = 7;

// Android MotionEvent button masks.
pub const AMOTION_EVENT_BUTTON_PRIMARY: u32 = 1 << 0;
pub const AMOTION_EVENT_BUTTON_SECONDARY: u32 = 1 << 1;
pub const AMOTION_EVENT_BUTTON_TERTIARY: u32 = 1 << 2;
pub const AMOTION_EVENT_BUTTON_BACK: u32 = 1 << 3;
pub const AMOTION_EVENT_BUTTON_FORWARD: u32 = 1 << 4;

const DOUBLE_CLICK_WINDOW: Duration = Duration::from_millis(450);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum KeyboardMode {
    #[default]
    Sdk,
    Uhid,
    Aoa,
    Disabled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MouseMode {
    #[default]
    Sdk,
    Uhid,
    Aoa,
    Disabled,
}

pub fn parse_keyboard_mode(raw: &str) -> Result<KeyboardMode, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "sdk" => Ok(KeyboardMode::Sdk),
        "disabled" => Ok(KeyboardMode::Disabled),
        "uhid" => Ok(KeyboardMode::Uhid),
        "aoa" => Ok(KeyboardMode::Aoa),
        other => Err(format!(
            "invalid keyboard mode '{other}' (expected sdk, disabled, uhid or aoa)"
        )),
    }
}

pub fn parse_mouse_mode(raw: &str) -> Result<MouseMode, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "sdk" => Ok(MouseMode::Sdk),
        "disabled" => Ok(MouseMode::Disabled),
        "uhid" => Ok(MouseMode::Uhid),
        "aoa" => Ok(MouseMode::Aoa),
        other => Err(format!(
            "invalid mouse mode '{other}' (expected sdk, disabled, uhid or aoa)"
        )),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseBinding {
    Disabled,
    Click,
    Back,
    Home,
    AppSwitch,
    ExpandNotificationPanel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MouseBindingSet {
    pub right_click: MouseBinding,
    pub middle_click: MouseBinding,
    pub click4: MouseBinding,
    pub click5: MouseBinding,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MouseBindings {
    pub pri: MouseBindingSet,
    pub sec: MouseBindingSet,
}

impl Default for MouseBindings {
    fn default() -> Self {
        Self {
            // Default `bhsn:++++`
            pri: MouseBindingSet {
                right_click: MouseBinding::Back,
                middle_click: MouseBinding::Home,
                click4: MouseBinding::AppSwitch,
                click5: MouseBinding::ExpandNotificationPanel,
            },
            sec: MouseBindingSet {
                right_click: MouseBinding::Click,
                middle_click: MouseBinding::Click,
                click4: MouseBinding::Click,
                click5: MouseBinding::Click,
            },
        }
    }
}

fn parse_mouse_binding_char(c: char) -> Result<MouseBinding, String> {
    match c {
        '+' => Ok(MouseBinding::Click),
        '-' => Ok(MouseBinding::Disabled),
        'b' => Ok(MouseBinding::Back),
        'h' => Ok(MouseBinding::Home),
        's' => Ok(MouseBinding::AppSwitch),
        'n' => Ok(MouseBinding::ExpandNotificationPanel),
        other => Err(format!(
            "invalid mouse binding character '{other}' (expected +, -, b, h, s, or n)"
        )),
    }
}

fn parse_mouse_binding_set(s: &str) -> Result<MouseBindingSet, String> {
    let chars: Vec<char> = s.chars().collect();
    if chars.len() != 4 {
        return Err(format!(
            "mouse binding specification '{s}' must contain exactly 4 characters (right, middle, X1, X2)"
        ));
    }
    Ok(MouseBindingSet {
        right_click: parse_mouse_binding_char(chars[0])?,
        middle_click: parse_mouse_binding_char(chars[1])?,
        click4: parse_mouse_binding_char(chars[2])?,
        click5: parse_mouse_binding_char(chars[3])?,
    })
}

pub fn parse_mouse_bind(raw: &str) -> Result<MouseBindings, String> {
    let trimmed = raw.trim();
    if let Some((pri, sec)) = trimmed.split_once(':') {
        if sec.contains(':') {
            return Err("invalid mouse-bind format (at most one ':' separator)".to_owned());
        }
        Ok(MouseBindings {
            pri: parse_mouse_binding_set(pri)?,
            sec: parse_mouse_binding_set(sec)?,
        })
    } else {
        Ok(MouseBindings {
            pri: parse_mouse_binding_set(trimmed)?,
            sec: MouseBindings::default().sec,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ShortcutModCombo {
    pub lalt: bool,
    pub ralt: bool,
    pub lctrl: bool,
    pub rctrl: bool,
    pub lsuper: bool,
    pub rsuper: bool,
}

impl ShortcutModCombo {
    fn matches(&self, mods: ModifiersState, phys_held: &HashSet<KeyCode>) -> bool {
        let has_lalt = phys_held.contains(&KeyCode::AltLeft);
        let has_ralt = phys_held.contains(&KeyCode::AltRight);
        let has_lctrl = phys_held.contains(&KeyCode::ControlLeft);
        let has_rctrl = phys_held.contains(&KeyCode::ControlRight);
        let has_lsuper = phys_held.contains(&KeyCode::SuperLeft);
        let has_rsuper = phys_held.contains(&KeyCode::SuperRight);

        // Fallback to ModifiersState when side-specific physical keys weren't observed (e.g. unit tests or synthetic events).
        let alt = mods.alt_key();
        let ctrl = mods.control_key();
        let sup = mods.super_key();

        let ok_lalt = !self.lalt || has_lalt || (alt && !has_ralt);
        let ok_ralt = !self.ralt || has_ralt || (alt && !has_lalt);
        let ok_lctrl = !self.lctrl || has_lctrl || (ctrl && !has_rctrl);
        let ok_rctrl = !self.rctrl || has_rctrl || (ctrl && !has_lctrl);
        let ok_lsuper = !self.lsuper || has_lsuper || (sup && !has_rsuper);
        let ok_rsuper = !self.rsuper || has_rsuper || (sup && !has_lsuper);

        ok_lalt && ok_ralt && ok_lctrl && ok_rctrl && ok_lsuper && ok_rsuper
    }

    fn includes_key(&self, code: KeyCode) -> bool {
        (self.lalt && code == KeyCode::AltLeft)
            || (self.ralt && code == KeyCode::AltRight)
            || (self.lctrl && code == KeyCode::ControlLeft)
            || (self.rctrl && code == KeyCode::ControlRight)
            || (self.lsuper && code == KeyCode::SuperLeft)
            || (self.rsuper && code == KeyCode::SuperRight)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShortcutMods {
    pub combos: Vec<ShortcutModCombo>,
}

impl Default for ShortcutMods {
    fn default() -> Self {
        parse_shortcut_mods("lalt,lsuper").expect("default shortcut_mods valid")
    }
}

impl ShortcutMods {
    pub fn is_active(&self, mods: ModifiersState, phys_held: &HashSet<KeyCode>) -> bool {
        self.combos.iter().any(|c| c.matches(mods, phys_held))
    }

    pub fn is_shortcut_modifier_key(&self, phys: Option<KeyCode>) -> bool {
        let Some(code) = phys else {
            return false;
        };
        self.combos.iter().any(|c| c.includes_key(code))
    }
}

pub fn parse_shortcut_mods(raw: &str) -> Result<ShortcutMods, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("--shortcut-mod cannot be empty".to_owned());
    }
    let mut combos = Vec::new();
    for group in trimmed.split(',') {
        let g = group.trim();
        if g.is_empty() {
            return Err(format!("empty shortcut modifier entry in '{raw}'"));
        }
        let mut combo = ShortcutModCombo::default();
        for part in g.split('+') {
            match part.trim().to_ascii_lowercase().as_str() {
                "lalt" => combo.lalt = true,
                "ralt" => combo.ralt = true,
                "lctrl" => combo.lctrl = true,
                "rctrl" => combo.rctrl = true,
                "lsuper" => combo.lsuper = true,
                "rsuper" => combo.rsuper = true,
                other => {
                    return Err(format!(
                        "unsupported shortcut modifier '{other}' (expected lalt, ralt, lctrl, rctrl, lsuper, rsuper)"
                    ));
                }
            }
        }
        combos.push(combo);
    }
    Ok(ShortcutMods { combos })
}

#[derive(Debug, Clone)]
pub struct InputConfig {
    pub control_enabled: bool,
    pub keyboard_mode: KeyboardMode,
    pub mouse_mode: MouseMode,
    pub shortcut_mods: ShortcutMods,
    pub mouse_bindings: MouseBindings,
    pub render_fit: RenderFit,
}

#[derive(Debug, Default)]
struct ActiveVirtualFinger {
    down: bool,
    invert_x: bool,
    invert_y: bool,
    last_point: (i32, i32),
}

const SCROLL_GESTURE_IDLE: Duration = Duration::from_millis(150);
const SCROLL_FIRST_NOTCH_THRESHOLD: f32 = 0.45;
const SCROLL_REPEAT_NOTCH_THRESHOLD: f32 = 1.25;
const SCROLL_INERTIA_MIN_PEAK: f32 = 0.15;

#[derive(Debug, Default)]
struct ScrollAxisFilter {
    accum: f32,
    last_sign: i8,
    emitted_in_gesture: bool,
    peak_abs: f32,
    prev_abs: f32,
    in_inertia: bool,
    last_event_at: Option<Instant>,
}

impl ScrollAxisFilter {
    fn reset(&mut self) {
        *self = Self::default();
    }

    fn feed_fractional(&mut self, val: f32, now: Instant) -> f32 {
        if !val.is_finite() || val == 0.0 {
            return 0.0;
        }
        if let Some(last) = self.last_event_at
            && now.duration_since(last) >= SCROLL_GESTURE_IDLE
        {
            self.reset();
        }
        self.last_event_at = Some(now);

        let sign: i8 = if val > 0.0 { 1 } else { -1 };
        if self.last_sign != 0 && sign != self.last_sign {
            self.reset();
            self.last_event_at = Some(now);
        }
        self.last_sign = sign;

        let val_abs = val.abs();
        if self.in_inertia {
            // Re-engage only if user actively accelerates fingers again (inertia monotonically decays).
            if val_abs >= self.peak_abs * 0.70 && val_abs > self.prev_abs + 0.015 {
                self.in_inertia = false;
            } else {
                self.prev_abs = val_abs;
                return 0.0;
            }
        } else if self.emitted_in_gesture
            && self.peak_abs >= SCROLL_INERTIA_MIN_PEAK
            && val_abs < self.peak_abs * 0.50
        {
            self.in_inertia = true;
            self.prev_abs = val_abs;
            return 0.0;
        }

        self.peak_abs = self.peak_abs.max(val_abs);
        self.prev_abs = val_abs;
        self.accum += val;

        let threshold = if self.emitted_in_gesture {
            SCROLL_REPEAT_NOTCH_THRESHOLD
        } else {
            SCROLL_FIRST_NOTCH_THRESHOLD
        };
        if self.accum.abs() >= threshold {
            let out = if self.accum > 0.0 { 1.0 } else { -1.0 };
            self.accum = 0.0;
            self.emitted_in_gesture = true;
            out
        } else {
            0.0
        }
    }
}

/// Filters Precision Touchpad fractional scroll bursts and inertia tails while passing discrete
/// mouse wheel notches through immediately.
#[derive(Debug, Default)]
pub struct TouchpadScrollState {
    h_filter: ScrollAxisFilter,
    v_filter: ScrollAxisFilter,
}

impl TouchpadScrollState {
    pub fn reset(&mut self) {
        self.h_filter.reset();
        self.v_filter.reset();
    }

    pub fn feed_delta_at(&mut self, delta: MouseScrollDelta, now: Instant) -> (f32, f32) {
        match delta {
            MouseScrollDelta::LineDelta(x, y) => {
                // Standard notched mouse wheels send `|delta| >= 1.0` per click; pass through directly.
                if x.abs() >= 1.0 || y.abs() >= 1.0 {
                    self.reset();
                    return (x.clamp(-16.0, 16.0), y.clamp(-16.0, 16.0));
                }
                let hx = self.h_filter.feed_fractional(x, now);
                let vy = self.v_filter.feed_fractional(y, now);
                (hx, vy)
            }
            MouseScrollDelta::PixelDelta(pos) => {
                let x = (pos.x as f32 / 40.0).clamp(-16.0, 16.0);
                let y = (pos.y as f32 / 40.0).clamp(-16.0, 16.0);
                if x.abs() >= 1.0 || y.abs() >= 1.0 {
                    self.reset();
                    return (x, y);
                }
                let hx = self.h_filter.feed_fractional(x, now);
                let vy = self.v_filter.feed_fractional(y, now);
                (hx, vy)
            }
        }
    }
}

#[derive(Debug)]
struct PinchZoomState {
    active: bool,
    anchor: (f64, f64),
    half_span: f64,
    p1: (i32, i32),
    p2: (i32, i32),
    last_activity: Option<Instant>,
}

impl Default for PinchZoomState {
    fn default() -> Self {
        Self {
            active: false,
            anchor: (0.0, 0.0),
            half_span: 0.0,
            p1: (0, 0),
            p2: (0, 0),
            last_activity: None,
        }
    }
}

pub struct InputManager {
    cfg: InputConfig,
    sender: Option<ControlSender>,
    clipboard: Option<Arc<ClipboardManager>>,
    file_drop_tx: Option<Sender<PathBuf>>,
    file_drop_enqueue: Option<Arc<dyn Fn(PathBuf) + Send + Sync>>,
    brightness_dedup: Option<Arc<BrightnessKeyDedup>>,
    key_translator: KeyboardTranslator,
    surface_size: (u32, u32),
    video_size: (u32, u32),
    cursor_pos: (f64, f64),
    modifiers: ModifiersState,
    held_modifier_keys: HashSet<KeyCode>,
    mouse_buttons_mask: u32,
    active_primary_pointer: Option<(u64, (i32, i32))>,
    vfinger: ActiveVirtualFinger,
    pinch_zoom: PinchZoomState,
    scroll_state: TouchpadScrollState,
    last_click_at: Option<(MouseButton, Instant)>,
    last_action_keycode: Option<u32>,
    action_repeat_count: u32,
    hid_keyboard: hid::Keyboard,
    hid_mouse: hid::Mouse,
    keyboard_sink: Option<HidSink>,
    mouse_sink: Option<HidSink>,
    pointer_captured: bool,
    capture_key: Option<KeyCode>,
    flex_display: bool,
    camera: bool,
    orientation: DisplayOrientation,
    no_mouse_hover: bool,
    no_key_repeat: bool,
}

impl std::fmt::Debug for InputManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("InputManager")
            .field("control_enabled", &self.cfg.control_enabled)
            .field("surface_size", &self.surface_size)
            .field("video_size", &self.video_size)
            .field("vfinger_down", &self.vfinger.down)
            .finish()
    }
}

impl InputManager {
    pub fn new(
        cfg: InputConfig,
        initial_video_size: (u32, u32),
        sender: Option<ControlSender>,
        clipboard: Option<Arc<ClipboardManager>>,
        file_drop_tx: Option<Sender<PathBuf>>,
    ) -> Self {
        Self {
            cfg,
            sender,
            clipboard,
            file_drop_tx,
            file_drop_enqueue: None,
            brightness_dedup: None,
            key_translator: KeyboardTranslator::new(),
            surface_size: initial_video_size,
            video_size: initial_video_size,
            cursor_pos: (0.0, 0.0),
            modifiers: ModifiersState::empty(),
            held_modifier_keys: HashSet::new(),
            mouse_buttons_mask: 0,
            active_primary_pointer: None,
            vfinger: ActiveVirtualFinger::default(),
            pinch_zoom: PinchZoomState::default(),
            scroll_state: TouchpadScrollState::default(),
            last_click_at: None,
            last_action_keycode: None,
            action_repeat_count: 0,
            hid_keyboard: hid::Keyboard::default(),
            hid_mouse: hid::Mouse::default(),
            keyboard_sink: None,
            mouse_sink: None,
            pointer_captured: false,
            capture_key: None,
            flex_display: false,
            camera: false,
            orientation: DisplayOrientation::default(),
            no_mouse_hover: false,
            no_key_repeat: false,
        }
    }

    pub(crate) fn set_capture_options(&mut self, flex_display: bool, camera: bool) {
        self.flex_display = flex_display;
        self.camera = camera;
    }

    pub(crate) fn set_hid_sinks(&mut self, keyboard: Option<HidSink>, mouse: Option<HidSink>) {
        self.keyboard_sink = keyboard;
        self.mouse_sink = mouse;
    }

    pub(crate) fn set_runtime_input_options(&mut self, options: &crate::RuntimeConfig) {
        self.orientation = options.display_orientation;
        self.no_mouse_hover = options.no_mouse_hover;
        self.no_key_repeat = options.no_key_repeat;
        self.key_translator
            .set_text_mode(options.prefer_text, options.raw_key_events);
    }

    fn map_pointer(&self, x: f64, y: f64, clamp: bool) -> Option<(i32, i32)> {
        let (width, height) = self.orientation.dimensions(self.video_size);
        let map = if clamp {
            map_client_point_clamped
        } else {
            map_client_point_to_video
        };
        map(
            x,
            y,
            self.surface_size.0,
            self.surface_size.1,
            width,
            height,
            self.cfg.render_fit,
        )
        .map(|point| self.orientation.to_source(point, self.video_size))
    }

    pub fn set_file_drop_enqueue(&mut self, cb: Option<Arc<dyn Fn(PathBuf) + Send + Sync>>) {
        self.file_drop_enqueue = cb;
    }

    pub fn set_brightness_dedup(&mut self, dedup: Option<Arc<BrightnessKeyDedup>>) {
        self.brightness_dedup = dedup;
    }

    pub fn update_geometry(&mut self, surface: (u32, u32), video: (u32, u32)) {
        let video_changed = self.video_size != video;
        self.surface_size = surface;
        self.video_size = video;
        if video_changed {
            // Do not allow held gestures built under old video/orientation bounds to fire stale coordinates.
            self.cancel_active_pointers();
        }
    }

    pub fn handle_event(&mut self, ev: WindowInputEvent) -> Option<WindowControlAction> {
        match ev {
            WindowInputEvent::GeometryChanged { surface, video } => {
                self.update_geometry(surface, video);
                None
            }
            WindowInputEvent::WindowResized { width, height } => {
                let (width, height) = self.orientation.dimensions((width, height));
                if self.flex_display
                    && (width, height) != self.video_size
                    && let (Ok(width), Ok(height), Some(sender)) =
                        (u16::try_from(width), u16::try_from(height), &self.sender)
                    && width > 0
                    && height > 0
                {
                    sender.send(ControlMsg::ResizeDisplay { width, height });
                }
                None
            }
            WindowInputEvent::RawMouseMotion { dx, dy } => {
                if self.pointer_captured
                    && let Some(sink) = &self.mouse_sink
                {
                    self.hid_mouse.move_by(dx, dy, sink);
                }
                None
            }
            WindowInputEvent::PointerCaptureChanged(captured) => {
                self.pointer_captured = captured;
                if !captured
                    && self.hid_mouse.reset()
                    && let Some(sink) = &self.mouse_sink
                {
                    sink(hid::input(hid::MOUSE_ID, &[0; 5]));
                }
                None
            }
            WindowInputEvent::DisplayOrientationChanged(orientation) => {
                self.cancel_active_pointers();
                self.orientation = orientation;
                None
            }
            WindowInputEvent::CursorMoved { x, y } => {
                self.cursor_pos = (x, y);
                self.process_mouse_motion(x, y);
                None
            }
            WindowInputEvent::MouseInput { state, button } => {
                if self.mouse_sink.is_some() && !self.pointer_captured {
                    return (button == MouseButton::Left && state == ElementState::Released)
                        .then_some(WindowControlAction::SetPointerCapture(true));
                }
                self.process_mouse_button(button, state)
            }
            WindowInputEvent::MouseWheel { delta } => {
                if let Some(sink) = &self.mouse_sink {
                    if self.pointer_captured {
                        let (x, y) = match delta {
                            MouseScrollDelta::LineDelta(x, y) => (f64::from(x), f64::from(y)),
                            MouseScrollDelta::PixelDelta(p) => (p.x / 40.0, p.y / 40.0),
                        };
                        self.hid_mouse.scroll_by(x, y, sink);
                    }
                } else {
                    self.process_mouse_wheel(delta);
                }
                None
            }
            WindowInputEvent::ModifiersChanged { state } => {
                self.modifiers = state;
                None
            }
            WindowInputEvent::KeyboardInput { event } => self.process_key_event(
                event.physical_key,
                &event.logical_key,
                event.text.as_deref(),
                event.state,
                event.repeat,
            ),
            WindowInputEvent::Focused(focused) => {
                if !focused {
                    self.release_all_active_inputs();
                    if self.pointer_captured {
                        return Some(WindowControlAction::SetPointerCapture(false));
                    }
                }
                None
            }
            WindowInputEvent::DroppedFile(path) => {
                self.process_dropped_file(path);
                None
            }
            WindowInputEvent::PinchGesture {
                phase,
                scale_delta,
                x,
                y,
            } => {
                self.process_pinch_gesture(phase, scale_delta, x, y);
                None
            }
            WindowInputEvent::PinchTick => {
                if self.pinch_zoom.active
                    && self
                        .pinch_zoom
                        .last_activity
                        .is_some_and(|t| t.elapsed() >= Duration::from_millis(200))
                {
                    self.end_pinch_gesture(true);
                }
                None
            }
            WindowInputEvent::CloseRequested => {
                self.release_all_active_inputs();
                Some(WindowControlAction::CloseWindow)
            }
        }
    }

    pub fn release_all_active_inputs(&mut self) {
        self.capture_key = None;
        if let (Some(sink), Some(report)) = (&self.keyboard_sink, self.hid_keyboard.reset()) {
            sink(hid::input(hid::KEYBOARD_ID, &report));
        }
        if self.hid_mouse.reset()
            && let Some(sink) = &self.mouse_sink
        {
            sink(hid::input(hid::MOUSE_ID, &[0; 5]));
        }
        self.cancel_active_pointers();
        self.scroll_state.reset();
        self.held_modifier_keys.clear();
        self.modifiers = ModifiersState::empty();
        if let Some(ref sender) = self.sender {
            for msg in self.key_translator.release_all() {
                let _ = sender.send_priority(msg);
            }
        } else {
            let _ = self.key_translator.release_all();
        }
    }

    fn cancel_active_pointers(&mut self) {
        self.end_pinch_gesture(true);
        let (vw, vh) = self.video_size;
        if let Some(ref sender) = self.sender {
            if self.vfinger.down {
                let _ = sender.send_priority(ControlMsg::InjectTouchEvent {
                    action: AMOTION_EVENT_ACTION_CANCEL,
                    pointer_id: POINTER_ID_VIRTUAL_FINGER,
                    position: make_touch_pos(self.vfinger.last_point, vw, vh),
                    pressure: 0.0,
                    action_button: 0,
                    buttons: 0,
                });
            }
            if let Some((pid, pos)) = self.active_primary_pointer.take() {
                let _ = sender.send_priority(ControlMsg::InjectTouchEvent {
                    action: AMOTION_EVENT_ACTION_CANCEL,
                    pointer_id: pid,
                    position: make_touch_pos(pos, vw, vh),
                    pressure: 0.0,
                    action_button: 0,
                    buttons: 0,
                });
            }
        } else {
            self.active_primary_pointer = None;
        }
        self.vfinger = ActiveVirtualFinger::default();
        self.mouse_buttons_mask = 0;
    }

    fn process_dropped_file(&self, path: PathBuf) {
        if let Some(ref cb) = self.file_drop_enqueue {
            cb(path);
            return;
        }
        if let Some(ref tx) = self.file_drop_tx {
            match tx.try_send(path) {
                Ok(()) => {}
                Err(TrySendError::Full(_)) => {
                    warn!("File drop queue full; ignoring dropped path");
                }
                Err(TrySendError::Disconnected(_)) => {
                    warn!("File drop worker already stopped");
                }
            }
        } else {
            warn!("File dropped onto window while file transfer worker is unavailable");
        }
    }

    fn process_mouse_motion(&mut self, x: f64, y: f64) {
        if !self.cfg.control_enabled || self.cfg.mouse_mode != MouseMode::Sdk {
            return;
        }
        let Some(ref sender) = self.sender else {
            return;
        };

        let any_down = self.mouse_buttons_mask != 0;
        let mapped = if any_down {
            self.map_pointer(x, y, true)
        } else {
            self.map_pointer(x, y, false)
        };
        let Some(pt) = mapped else {
            return;
        };

        let (vw, vh) = self.video_size;
        if any_down {
            let pid = if self.vfinger.down {
                POINTER_ID_GENERIC_FINGER
            } else {
                POINTER_ID_MOUSE
            };
            self.active_primary_pointer = Some((pid, pt));
            let _ = sender.send(ControlMsg::InjectTouchEvent {
                action: AMOTION_EVENT_ACTION_MOVE,
                pointer_id: pid,
                position: make_touch_pos(pt, vw, vh),
                pressure: 1.0,
                action_button: 0,
                buttons: self.mouse_buttons_mask,
            });
            if self.vfinger.down {
                let vpt = compute_virtual_finger_point(
                    pt.0,
                    pt.1,
                    self.video_size.0,
                    self.video_size.1,
                    self.vfinger.invert_x,
                    self.vfinger.invert_y,
                );
                self.vfinger.last_point = vpt;
                let _ = sender.send(ControlMsg::InjectTouchEvent {
                    action: AMOTION_EVENT_ACTION_MOVE,
                    pointer_id: POINTER_ID_VIRTUAL_FINGER,
                    position: make_touch_pos(vpt, vw, vh),
                    pressure: 1.0,
                    action_button: 0,
                    buttons: 0,
                });
            }
        } else if !self.pinch_zoom.active && !self.no_mouse_hover {
            // Hover move (when inside video rect with no buttons pressed or pinch active).
            let _ = sender.send(ControlMsg::InjectTouchEvent {
                action: AMOTION_EVENT_ACTION_HOVER_MOVE,
                pointer_id: POINTER_ID_MOUSE,
                position: make_touch_pos(pt, vw, vh),
                pressure: 1.0,
                action_button: 0,
                buttons: 0,
            });
        }
    }

    fn compute_pinch_pair(&self, anchor: (f64, f64), half_span: f64) -> ((i32, i32), (i32, i32)) {
        let (vw, vh) = self.video_size;
        let vw_f = vw.max(1) as f64;
        let vh_f = vh.max(1) as f64;
        let diag = vw_f.hypot(vh_f).max(1.0);
        let ux = vw_f / diag;
        let uy = vh_f / diag;
        let max_x = vw.saturating_sub(1) as f64;
        let max_y = vh.saturating_sub(1) as f64;
        let dx = half_span * ux;
        let dy = half_span * uy;
        let p1 = (
            (anchor.0 - dx).round().clamp(0.0, max_x) as i32,
            (anchor.1 - dy).round().clamp(0.0, max_y) as i32,
        );
        let p2 = (
            (anchor.0 + dx).round().clamp(0.0, max_x) as i32,
            (anchor.1 + dy).round().clamp(0.0, max_y) as i32,
        );
        (p1, p2)
    }

    fn emit_pinch_down(&self, p1: (i32, i32), p2: (i32, i32)) {
        let Some(ref sender) = self.sender else {
            return;
        };
        let (vw, vh) = self.video_size;
        let _ = sender.send_priority(ControlMsg::InjectTouchEvent {
            action: AMOTION_EVENT_ACTION_DOWN,
            pointer_id: POINTER_ID_GENERIC_FINGER,
            position: make_touch_pos(p1, vw, vh),
            pressure: 1.0,
            action_button: 0,
            buttons: 0,
        });
        let _ = sender.send_priority(ControlMsg::InjectTouchEvent {
            action: AMOTION_EVENT_ACTION_DOWN,
            pointer_id: POINTER_ID_VIRTUAL_FINGER,
            position: make_touch_pos(p2, vw, vh),
            pressure: 1.0,
            action_button: 0,
            buttons: 0,
        });
    }

    fn end_pinch_gesture(&mut self, cancel: bool) {
        if !self.pinch_zoom.active {
            return;
        }
        let p1 = self.pinch_zoom.p1;
        let p2 = self.pinch_zoom.p2;
        self.pinch_zoom = PinchZoomState::default();
        if let Some(ref sender) = self.sender {
            let (vw, vh) = self.video_size;
            let action = if cancel {
                AMOTION_EVENT_ACTION_CANCEL
            } else {
                AMOTION_EVENT_ACTION_UP
            };
            let _ = sender.send_priority(ControlMsg::InjectTouchEvent {
                action,
                pointer_id: POINTER_ID_VIRTUAL_FINGER,
                position: make_touch_pos(p2, vw, vh),
                pressure: 0.0,
                action_button: 0,
                buttons: 0,
            });
            let _ = sender.send_priority(ControlMsg::InjectTouchEvent {
                action,
                pointer_id: POINTER_ID_GENERIC_FINGER,
                position: make_touch_pos(p1, vw, vh),
                pressure: 0.0,
                action_button: 0,
                buttons: 0,
            });
        }
    }

    fn release_held_modifiers(&mut self) {
        if let Some(ref sender) = self.sender {
            for msg in self.key_translator.release_modifiers() {
                let _ = sender.send_priority(msg);
            }
        }
    }

    fn process_pinch_gesture(&mut self, phase: PinchPhase, scale_delta: f64, x: f64, y: f64) {
        if !self.cfg.control_enabled || self.cfg.mouse_mode != MouseMode::Sdk {
            return;
        }
        if self.sender.is_none() {
            return;
        }
        // Coexistence: do not hijack an active mouse click or Ctrl+Drag multitouch gesture.
        if self.mouse_buttons_mask != 0 || self.vfinger.down {
            if self.pinch_zoom.active {
                self.end_pinch_gesture(true);
            }
            return;
        }

        let (vw, vh) = self.video_size;
        let vw_f = vw.max(1) as f64;
        let vh_f = vh.max(1) as f64;
        let diag = vw_f.hypot(vh_f).max(1.0);
        // Full span >= 2 * 0.13 * diag (~684 px on 1080x2400) stays safely above Android's
        // high-DPI ScaleGestureDetector.mMinSpan (~510 px at 480 dpi) during pinch-in gestures.
        let initial_half_span = diag * 0.25;
        let min_half_span = diag * 0.13;
        let max_half_span = diag * 0.42;

        match phase {
            PinchPhase::Begin => {
                if self.pinch_zoom.active {
                    self.end_pinch_gesture(false);
                }
                self.release_held_modifiers();
                let (ax, ay) = self
                    .map_pointer(x, y, true)
                    .unwrap_or(((vw / 2) as i32, (vh / 2) as i32));
                let margin_x = vw_f * 0.28;
                let margin_y = vh_f * 0.28;
                let anchor = (
                    (ax as f64).clamp(margin_x, (vw_f - margin_x).max(margin_x)),
                    (ay as f64).clamp(margin_y, (vh_f - margin_y).max(margin_y)),
                );
                let (p1, p2) = self.compute_pinch_pair(anchor, initial_half_span);
                self.pinch_zoom = PinchZoomState {
                    active: true,
                    anchor,
                    half_span: initial_half_span,
                    p1,
                    p2,
                    last_activity: Some(Instant::now()),
                };
                self.emit_pinch_down(p1, p2);
            }
            PinchPhase::Delta => {
                if !self.pinch_zoom.active {
                    self.process_pinch_gesture(PinchPhase::Begin, 1.0, x, y);
                }
                if !self.pinch_zoom.active {
                    return;
                }
                let factor = if scale_delta.is_finite() && scale_delta > 0.0 {
                    scale_delta.clamp(0.5, 2.0)
                } else {
                    1.0
                };
                let mut next_span = self.pinch_zoom.half_span * factor;
                if next_span > max_half_span || next_span < min_half_span {
                    // Lift and re-anchor smoothly so continuous zooming never clamps permanently.
                    let anchor = self.pinch_zoom.anchor;
                    self.end_pinch_gesture(false);
                    let restart_span = if factor >= 1.0 {
                        diag * 0.18
                    } else {
                        diag * 0.34
                    };
                    let (p1, p2) = self.compute_pinch_pair(anchor, restart_span);
                    self.pinch_zoom = PinchZoomState {
                        active: true,
                        anchor,
                        half_span: restart_span,
                        p1,
                        p2,
                        last_activity: Some(Instant::now()),
                    };
                    self.emit_pinch_down(p1, p2);
                    next_span = (restart_span * factor).clamp(min_half_span, max_half_span);
                }
                self.pinch_zoom.half_span = next_span;
                self.pinch_zoom.last_activity = Some(Instant::now());
                let (p1, p2) = self.compute_pinch_pair(self.pinch_zoom.anchor, next_span);
                self.pinch_zoom.p1 = p1;
                self.pinch_zoom.p2 = p2;
                if let Some(ref sender) = self.sender {
                    let _ = sender.send(ControlMsg::InjectTouchEvent {
                        action: AMOTION_EVENT_ACTION_MOVE,
                        pointer_id: POINTER_ID_GENERIC_FINGER,
                        position: make_touch_pos(p1, vw, vh),
                        pressure: 1.0,
                        action_button: 0,
                        buttons: 0,
                    });
                    let _ = sender.send(ControlMsg::InjectTouchEvent {
                        action: AMOTION_EVENT_ACTION_MOVE,
                        pointer_id: POINTER_ID_VIRTUAL_FINGER,
                        position: make_touch_pos(p2, vw, vh),
                        pressure: 1.0,
                        action_button: 0,
                        buttons: 0,
                    });
                }
            }
            PinchPhase::End => {
                self.end_pinch_gesture(false);
            }
        }
    }

    fn process_mouse_button(
        &mut self,
        button: MouseButton,
        state: ElementState,
    ) -> Option<WindowControlAction> {
        let down = state == ElementState::Pressed;
        let btn_mask = mouse_button_mask(button)?;

        let clicks = if down {
            let now = Instant::now();
            let double = self
                .last_click_at
                .is_some_and(|(b, t)| b == button && now.duration_since(t) <= DOUBLE_CLICK_WINDOW);
            self.last_click_at = if double { None } else { Some((button, now)) };
            if double { 2 } else { 1 }
        } else {
            self.mouse_buttons_mask &= !btn_mask;
            1
        };

        let eff = self.effective_modifiers();
        let shift_pressed = eff.shift_key();
        let ctrl_pressed = eff.control_key();

        if !down && let Some(sink) = &self.mouse_sink {
            if self.hid_mouse.is_pressed(btn_mask as u8) {
                let report = self.hid_mouse.click(btn_mask as u8, false);
                sink(hid::input(hid::MOUSE_ID, &report));
                return None;
            }
        }

        if self.cfg.control_enabled
            && let Some(ref sender) = self.sender
        {
            let bindings = if !shift_pressed {
                &self.cfg.mouse_bindings.pri
            } else {
                &self.cfg.mouse_bindings.sec
            };
            let binding = match button {
                MouseButton::Left => MouseBinding::Click,
                MouseButton::Right => bindings.right_click,
                MouseButton::Middle => bindings.middle_click,
                MouseButton::Back => bindings.click4,
                MouseButton::Forward => bindings.click5,
                MouseButton::Other(_) => MouseBinding::Disabled,
            };

            let action = if down {
                AKEY_EVENT_ACTION_DOWN
            } else {
                AKEY_EVENT_ACTION_UP
            };
            match binding {
                MouseBinding::Disabled => return None,
                MouseBinding::Back => {
                    if self.cfg.keyboard_mode != KeyboardMode::Disabled {
                        let _ = sender.send_priority(ControlMsg::BackOrScreenOn { action });
                    }
                    return None;
                }
                MouseBinding::Home => {
                    if self.cfg.keyboard_mode != KeyboardMode::Disabled {
                        let _ = sender.send_priority(ControlMsg::InjectKeycode {
                            action,
                            keycode: AKEYCODE_HOME,
                            repeat: 0,
                            metastate: 0,
                        });
                    }
                    return None;
                }
                MouseBinding::AppSwitch => {
                    if self.cfg.keyboard_mode != KeyboardMode::Disabled {
                        let _ = sender.send_priority(ControlMsg::InjectKeycode {
                            action,
                            keycode: AKEYCODE_APP_SWITCH,
                            repeat: 0,
                            metastate: 0,
                        });
                    }
                    return None;
                }
                MouseBinding::ExpandNotificationPanel => {
                    if down {
                        let msg = if clicks < 2 {
                            ControlMsg::ExpandNotificationPanel
                        } else {
                            ControlMsg::ExpandSettingsPanel
                        };
                        let _ = sender.send_priority(msg);
                    }
                    return None;
                }
                MouseBinding::Click => {}
            }
        }

        if let Some(sink) = &self.mouse_sink {
            if down {
                let report = self.hid_mouse.click(btn_mask as u8, true);
                sink(hid::input(hid::MOUSE_ID, &report));
            }
            return None;
        }

        // Double-click on letterbox black borders removes black borders (`scrcpy` parity).
        let (cx, cy) = self.cursor_pos;
        if button == MouseButton::Left
            && down
            && clicks == 2
            && self.map_pointer(cx, cy, false).is_none()
        {
            return Some(WindowControlAction::RemoveBlackBorders);
        }

        if !self.cfg.control_enabled || self.cfg.mouse_mode != MouseMode::Sdk {
            return None;
        }
        let sender_present = self.sender.is_some();
        if !sender_present {
            return None;
        }

        if down && button == MouseButton::Left && self.pinch_zoom.active {
            self.end_pinch_gesture(false);
        }

        let pt_opt = if down {
            // Single click on letterbox border must NOT generate an Android touch.
            self.map_pointer(cx, cy, false)
        } else if self.active_primary_pointer.is_some() {
            self.map_pointer(cx, cy, true)
        } else {
            None
        };
        let pt = pt_opt?;

        if down {
            self.mouse_buttons_mask |= btn_mask;
        }

        let change_vfinger = button == MouseButton::Left
            && ((down && !self.vfinger.down && (ctrl_pressed || shift_pressed))
                || (!down && self.vfinger.down));
        if change_vfinger && down {
            // Release any held Ctrl/Shift keycodes on Android before injecting two-finger pinch,
            // so apps using ScaleGestureDetector never misinterpret the gesture as a Ctrl+Click.
            self.release_held_modifiers();
        }
        let sender = self.sender.as_ref()?;
        let use_finger = self.vfinger.down || change_vfinger;
        let pointer_id = if use_finger {
            POINTER_ID_GENERIC_FINGER
        } else {
            POINTER_ID_MOUSE
        };

        let (vw, vh) = self.video_size;
        if down {
            self.active_primary_pointer = Some((pointer_id, pt));
        } else if self.mouse_buttons_mask == 0 {
            self.active_primary_pointer = None;
        }

        let _ = sender.send_priority(ControlMsg::InjectTouchEvent {
            action: if down {
                AMOTION_EVENT_ACTION_DOWN
            } else {
                AMOTION_EVENT_ACTION_UP
            },
            pointer_id,
            position: make_touch_pos(pt, vw, vh),
            pressure: if down { 1.0 } else { 0.0 },
            action_button: btn_mask,
            buttons: self.mouse_buttons_mask,
        });

        if change_vfinger {
            if down {
                self.vfinger.invert_x = ctrl_pressed ^ shift_pressed;
                self.vfinger.invert_y = ctrl_pressed;
            }
            let vpt = compute_virtual_finger_point(
                pt.0,
                pt.1,
                self.video_size.0,
                self.video_size.1,
                self.vfinger.invert_x,
                self.vfinger.invert_y,
            );
            self.vfinger.last_point = vpt;
            let _ = sender.send_priority(ControlMsg::InjectTouchEvent {
                action: if down {
                    AMOTION_EVENT_ACTION_DOWN
                } else {
                    AMOTION_EVENT_ACTION_UP
                },
                pointer_id: POINTER_ID_VIRTUAL_FINGER,
                position: make_touch_pos(vpt, vw, vh),
                pressure: if down { 1.0 } else { 0.0 },
                action_button: 0,
                buttons: 0,
            });
            self.vfinger.down = down;
        }

        None
    }

    fn process_mouse_wheel(&mut self, delta: MouseScrollDelta) {
        if !self.cfg.control_enabled || self.cfg.mouse_mode != MouseMode::Sdk {
            return;
        }
        let Some(ref sender) = self.sender else {
            return;
        };
        let (cx, cy) = self.cursor_pos;
        let Some(pt) = self.map_pointer(cx, cy, false) else {
            return;
        };
        let (hscroll, vscroll) = self.scroll_state.feed_delta_at(delta, Instant::now());
        if hscroll == 0.0 && vscroll == 0.0 {
            return;
        }
        let (vw, vh) = self.video_size;
        let _ = sender.send(ControlMsg::InjectScrollEvent {
            position: make_touch_pos(pt, vw, vh),
            hscroll,
            vscroll,
            buttons: self.mouse_buttons_mask,
        });
    }

    pub fn process_key_event(
        &mut self,
        physical_key: PhysicalKey,
        logical_key: &Key,
        text: Option<&str>,
        state: ElementState,
        repeat: bool,
    ) -> Option<WindowControlAction> {
        let down = state == ElementState::Pressed;
        let phys_code = match physical_key {
            PhysicalKey::Code(c) => Some(c),
            PhysicalKey::Unidentified(_) => None,
        };

        if let Some(c) = phys_code
            && matches!(
                c,
                KeyCode::AltLeft
                    | KeyCode::AltRight
                    | KeyCode::ControlLeft
                    | KeyCode::ControlRight
                    | KeyCode::ShiftLeft
                    | KeyCode::ShiftRight
                    | KeyCode::SuperLeft
                    | KeyCode::SuperRight
            )
        {
            if down {
                self.held_modifier_keys.insert(c);
            } else {
                self.held_modifier_keys.remove(&c);
            }
        }

        if self.mouse_sink.is_some() && !repeat {
            let was_candidate = self.capture_key.take();
            if down
                && matches!(
                    phys_code,
                    Some(KeyCode::AltLeft | KeyCode::SuperLeft | KeyCode::SuperRight)
                )
                && self.held_modifier_keys.len() == 1
            {
                self.capture_key = phys_code;
            } else if !down && phys_code.is_some() && was_candidate == phys_code {
                return Some(WindowControlAction::SetPointerCapture(
                    !self.pointer_captured,
                ));
            }
        }

        // Track consecutive non-repeat shortcut presses (e.g. double MOD+N -> settings panel).
        if down
            && !repeat
            && let Some(kc) = super::keycodes::map_key_to_android_keycode(phys_code, logical_key)
        {
            if self.last_action_keycode == Some(kc) {
                self.action_repeat_count = self.action_repeat_count.saturating_add(1);
            } else {
                self.last_action_keycode = Some(kc);
                self.action_repeat_count = 0;
            }
        }

        let eff = self.effective_modifiers();
        let shift = eff.shift_key();
        let ctrl = eff.control_key();
        let alt = eff.alt_key();
        let sup = eff.super_key();

        // F11 toggles fullscreen without MOD key.
        if matches!(logical_key, Key::Named(NamedKey::F11)) || phys_code == Some(KeyCode::F11) {
            if down && !repeat && !ctrl && !shift && !alt && !sup {
                return Some(WindowControlAction::ToggleFullscreen);
            }
            return None;
        }

        let is_shortcut = self
            .cfg
            .shortcut_mods
            .is_active(eff, &self.held_modifier_keys)
            || self.cfg.shortcut_mods.is_shortcut_modifier_key(phys_code);

        if is_shortcut {
            // Window-only shortcuts work even with `--no-control`.
            if let Some(act) = handle_window_shortcut(phys_code, logical_key, down, repeat, shift) {
                return Some(act);
            }
            if !self.cfg.control_enabled {
                return None;
            }
            if let Some(ref sender) = self.sender {
                if self.camera {
                    let message = match phys_code {
                        Some(KeyCode::KeyT) if down && !repeat => {
                            Some(ControlMsg::CameraSetTorch { on: !shift })
                        }
                        Some(KeyCode::ArrowUp) if down && !shift => Some(ControlMsg::CameraZoomIn),
                        Some(KeyCode::ArrowDown) if down && !shift => {
                            Some(ControlMsg::CameraZoomOut)
                        }
                        _ => None,
                    };
                    if let Some(message) = message {
                        sender.send_priority(message);
                    }
                    return None;
                }
                if phys_code == Some(KeyCode::KeyK) && self.cfg.keyboard_mode == KeyboardMode::Uhid
                {
                    if down && !repeat && !shift {
                        sender.send_priority(ControlMsg::OpenHardKeyboardSettings);
                    }
                    return None;
                }
                self.handle_control_shortcut(sender, phys_code, logical_key, down, repeat, shift);
            }
            return None;
        }

        if let (Some(sink), Some(key)) = (&self.keyboard_sink, phys_code) {
            if down
                && !repeat
                && key == KeyCode::KeyV
                && ctrl
                && !shift
                && !alt
                && !sup
                && let (Some(cb), Some(sender)) = (&self.clipboard, &self.sender)
                && cb.autosync_enabled()
                && let Some(seq) = cb.push_desktop_clipboard(sender, false, true, false)
                && !cb.wait_for_ack(seq, Duration::from_millis(500))
            {
                debug!("Skipping HID paste after clipboard acknowledgment timeout");
                return None;
            }
            if !repeat && let Some(report) = self.hid_keyboard.update(key, down) {
                sink(hid::input(hid::KEYBOARD_ID, &report));
            }
            return None;
        }

        if !self.cfg.control_enabled || self.cfg.keyboard_mode != KeyboardMode::Sdk {
            return None;
        }
        if repeat && self.no_key_repeat {
            return None;
        }
        let sender = self.sender.as_ref()?;

        // Ctrl+V automatic desktop-to-Android clipboard synchronization before forwarding Ctrl+V.
        let is_v_key = phys_code == Some(KeyCode::KeyV)
            || matches!(logical_key, Key::Character(c) if c.eq_ignore_ascii_case("v"));
        if down
            && !repeat
            && ctrl
            && !shift
            && !alt
            && !sup
            && is_v_key
            && let Some(ref cb) = self.clipboard
            && cb.autosync_enabled()
        {
            if cb.legacy_paste_enabled() {
                let _ = cb.paste_legacy_text(sender);
                return None;
            }
            if let Some(seq) = cb.push_desktop_clipboard(sender, false, true, false) {
                let acked = cb.wait_for_ack(seq, Duration::from_millis(500));
                if !acked {
                    debug!("Proceeding with Ctrl+V after clipboard sync ack wait timeout");
                }
            }
        }

        let msgs = self.key_translator.translate_key_event(
            physical_key,
            logical_key,
            text,
            state,
            repeat,
            eff,
        );
        for m in msgs {
            if matches!(
                m,
                ControlMsg::InjectKeycode {
                    keycode: AKEYCODE_BRIGHTNESS_DOWN | AKEYCODE_BRIGHTNESS_UP,
                    ..
                }
            ) && let Some(ref dedup) = self.brightness_dedup
            {
                dedup.mark_key_event();
            }
            let _ = sender.send_priority(m);
        }
        None
    }

    fn effective_modifiers(&self) -> ModifiersState {
        let mut m = self.modifiers;
        if self.held_modifier_keys.contains(&KeyCode::ShiftLeft)
            || self.held_modifier_keys.contains(&KeyCode::ShiftRight)
        {
            m.insert(ModifiersState::SHIFT);
        }
        if self.held_modifier_keys.contains(&KeyCode::ControlLeft)
            || self.held_modifier_keys.contains(&KeyCode::ControlRight)
        {
            m.insert(ModifiersState::CONTROL);
        }
        if self.held_modifier_keys.contains(&KeyCode::AltLeft)
            || self.held_modifier_keys.contains(&KeyCode::AltRight)
        {
            m.insert(ModifiersState::ALT);
        }
        if self.held_modifier_keys.contains(&KeyCode::SuperLeft)
            || self.held_modifier_keys.contains(&KeyCode::SuperRight)
        {
            m.insert(ModifiersState::SUPER);
        }
        m
    }

    fn handle_control_shortcut(
        &self,
        sender: &ControlSender,
        phys_code: Option<KeyCode>,
        logical_key: &Key,
        down: bool,
        repeat: bool,
        shift: bool,
    ) {
        let action = if down {
            AKEY_EVENT_ACTION_DOWN
        } else {
            AKEY_EVENT_ACTION_UP
        };

        let letter = match (phys_code, logical_key) {
            (Some(KeyCode::KeyH), _) => Some('h'),
            (Some(KeyCode::KeyB), _) => Some('b'),
            (Some(KeyCode::KeyS), _) => Some('s'),
            (Some(KeyCode::KeyM), _) => Some('m'),
            (Some(KeyCode::KeyP), _) => Some('p'),
            (Some(KeyCode::KeyO), _) => Some('o'),
            (Some(KeyCode::KeyC), _) => Some('c'),
            (Some(KeyCode::KeyX), _) => Some('x'),
            (Some(KeyCode::KeyV), _) => Some('v'),
            (Some(KeyCode::KeyN), _) => Some('n'),
            (Some(KeyCode::KeyR), _) => Some('r'),
            (_, Key::Character(c)) if c.len() == 1 => {
                c.chars().next().map(|ch| ch.to_ascii_lowercase())
            }
            _ => None,
        };

        if matches!(logical_key, Key::Named(NamedKey::Backspace))
            || phys_code == Some(KeyCode::Backspace)
        {
            if !shift && !repeat {
                let _ = sender.send_priority(ControlMsg::BackOrScreenOn { action });
            }
            return;
        }
        if matches!(logical_key, Key::Named(NamedKey::ArrowUp))
            || phys_code == Some(KeyCode::ArrowUp)
        {
            if !shift {
                let _ = sender.send_priority(ControlMsg::InjectKeycode {
                    action,
                    keycode: AKEYCODE_VOLUME_UP,
                    repeat: u32::from(repeat),
                    metastate: 0,
                });
            }
            return;
        }
        if matches!(logical_key, Key::Named(NamedKey::ArrowDown))
            || phys_code == Some(KeyCode::ArrowDown)
        {
            if !shift {
                let _ = sender.send_priority(ControlMsg::InjectKeycode {
                    action,
                    keycode: AKEYCODE_VOLUME_DOWN,
                    repeat: u32::from(repeat),
                    metastate: 0,
                });
            }
            return;
        }

        match letter {
            Some('h') => {
                if !shift && !repeat {
                    let _ = sender.send_priority(ControlMsg::InjectKeycode {
                        action,
                        keycode: AKEYCODE_HOME,
                        repeat: 0,
                        metastate: 0,
                    });
                }
            }
            Some('b') => {
                if !shift && !repeat {
                    let _ = sender.send_priority(ControlMsg::BackOrScreenOn { action });
                }
            }
            Some('s') => {
                if !shift && !repeat {
                    let _ = sender.send_priority(ControlMsg::InjectKeycode {
                        action,
                        keycode: AKEYCODE_APP_SWITCH,
                        repeat: 0,
                        metastate: 0,
                    });
                }
            }
            Some('m') => {
                if !shift && !repeat {
                    let _ = sender.send_priority(ControlMsg::InjectKeycode {
                        action,
                        keycode: AKEYCODE_MENU,
                        repeat: 0,
                        metastate: 0,
                    });
                }
            }
            Some('p') => {
                if !shift && !repeat {
                    let _ = sender.send_priority(ControlMsg::InjectKeycode {
                        action,
                        keycode: AKEYCODE_POWER,
                        repeat: 0,
                        metastate: 0,
                    });
                }
            }
            Some('o') => {
                if down && !repeat {
                    let _ = sender.send_priority(ControlMsg::SetDisplayPower { on: shift });
                }
            }
            Some('c') => {
                if down && !shift && !repeat {
                    if let Some(ref cb) = self.clipboard {
                        cb.request_device_clipboard(sender, CopyKey::Copy);
                    } else {
                        let _ = sender.send_priority(ControlMsg::GetClipboard {
                            copy_key: CopyKey::Copy,
                        });
                    }
                }
            }
            Some('x') => {
                if down && !shift && !repeat {
                    if let Some(ref cb) = self.clipboard {
                        cb.request_device_clipboard(sender, CopyKey::Cut);
                    } else {
                        let _ = sender.send_priority(ControlMsg::GetClipboard {
                            copy_key: CopyKey::Cut,
                        });
                    }
                }
            }
            Some('v') => {
                if down
                    && !repeat
                    && let Some(ref cb) = self.clipboard
                {
                    if shift || cb.legacy_paste_enabled() {
                        let _ = cb.paste_legacy_text(sender);
                    } else {
                        let _ = cb.push_desktop_clipboard(sender, true, false, true);
                    }
                }
            }
            Some('n') => {
                if down && !repeat {
                    if shift {
                        let _ = sender.send_priority(ControlMsg::CollapsePanels);
                    } else if self.action_repeat_count > 0 {
                        let _ = sender.send_priority(ControlMsg::ExpandSettingsPanel);
                    } else {
                        let _ = sender.send_priority(ControlMsg::ExpandNotificationPanel);
                    }
                }
            }
            Some('r') => {
                if down && !repeat {
                    if shift {
                        let _ = sender.send_priority(ControlMsg::ResetVideo);
                    } else {
                        let _ = sender.send_priority(ControlMsg::RotateDevice);
                    }
                }
            }
            _ => {
                let _ = AKEYCODE_DEL;
            }
        }
    }
}

fn handle_window_shortcut(
    phys_code: Option<KeyCode>,
    logical_key: &Key,
    down: bool,
    repeat: bool,
    shift: bool,
) -> Option<WindowControlAction> {
    if !down || repeat {
        return None;
    }
    match phys_code {
        Some(KeyCode::ArrowLeft | KeyCode::ArrowRight) if shift => {
            return Some(WindowControlAction::FlipDisplay(false));
        }
        Some(KeyCode::ArrowUp | KeyCode::ArrowDown) if shift => {
            return Some(WindowControlAction::FlipDisplay(true));
        }
        Some(KeyCode::ArrowLeft) => return Some(WindowControlAction::RotateDisplay(-1)),
        Some(KeyCode::ArrowRight) => return Some(WindowControlAction::RotateDisplay(1)),
        Some(KeyCode::KeyZ) => return Some(WindowControlAction::PauseDisplay(!shift)),
        _ => {}
    }
    if shift {
        return None;
    }
    let ch = match (phys_code, logical_key) {
        (Some(KeyCode::KeyF), _) => Some('f'),
        (Some(KeyCode::KeyW), _) => Some('w'),
        (Some(KeyCode::KeyG), _) => Some('g'),
        (Some(KeyCode::KeyI), _) => Some('i'),
        (Some(KeyCode::KeyQ), _) => Some('q'),
        (_, Key::Character(c)) if c.len() == 1 => c.chars().next().map(|k| k.to_ascii_lowercase()),
        _ => None,
    };
    match ch {
        Some('f') => Some(WindowControlAction::ToggleFullscreen),
        Some('w') => Some(WindowControlAction::RemoveBlackBorders),
        Some('g') => Some(WindowControlAction::ResizeOneToOne),
        Some('i') => Some(WindowControlAction::TogglePrintFps),
        Some('q') => Some(WindowControlAction::CloseWindow),
        _ => None,
    }
}

fn make_touch_pos(pt: (i32, i32), vw: u32, vh: u32) -> TouchPosition {
    TouchPosition {
        x: pt.0,
        y: pt.1,
        screen_width: vw.min(u16::MAX as u32) as u16,
        screen_height: vh.min(u16::MAX as u32) as u16,
    }
}

fn mouse_button_mask(button: MouseButton) -> Option<u32> {
    match button {
        MouseButton::Left => Some(AMOTION_EVENT_BUTTON_PRIMARY),
        MouseButton::Right => Some(AMOTION_EVENT_BUTTON_SECONDARY),
        MouseButton::Middle => Some(AMOTION_EVENT_BUTTON_TERTIARY),
        MouseButton::Back => Some(AMOTION_EVENT_BUTTON_BACK),
        MouseButton::Forward => Some(AMOTION_EVENT_BUTTON_FORWARD),
        MouseButton::Other(_) => None,
    }
}
