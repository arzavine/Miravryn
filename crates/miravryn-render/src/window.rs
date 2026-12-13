use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

fn profile_enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("MIRAVRYN_PROFILE").is_some())
}

fn percentile_ms(sorted_us: &[u64], pct: f64) -> f64 {
    if sorted_us.is_empty() {
        return 0.0;
    }
    let idx = (((sorted_us.len() - 1) as f64) * pct).round() as usize;
    sorted_us[idx.min(sorted_us.len() - 1)] as f64 / 1000.0
}

use miravryn_media::{DecodedFrame, FrameSlot, WakeCallback};
#[cfg(windows)]
use miravryn_media::{SharedD3d11Device, SharedD3d12Device};
use tracing::{debug, error, info, warn};
#[cfg(windows)]
use windows::Win32::UI::WindowsAndMessaging::WINDOWPLACEMENT;
use winit::application::ApplicationHandler;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::{
    DeviceEvent, DeviceId, ElementState, KeyEvent, MouseButton, MouseScrollDelta, WindowEvent,
};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::ModifiersState;
use winit::window::{
    CursorGrabMode, Fullscreen, Icon, Window, WindowAttributes, WindowId, WindowLevel,
};

#[cfg(windows)]
use crate::d3d11_presenter::D3d11Presenter;
use crate::layout::{
    DisplayOrientation, RenderFit, WorkArea, compute_centered_window_position,
    compute_initial_window_size, compute_recentered_window_position, compute_resized_window_size,
};
use crate::transfer_overlay::TransferUiHooks;
#[cfg(windows)]
use crate::transfer_overlay::Win32TransferOverlay;
use crate::wgpu_presenter::{PresenterConfig, PresenterTelemetry, RenderDriverPref, WgpuPresenter};
use crate::{RenderError, VideoSurfacePresenter};

#[derive(Debug)]
pub enum RenderEvent {
    WindowAction(
        WindowControlAction,
        std::sync::mpsc::Sender<WindowPresentation>,
    ),
    NewFrame,
    Shutdown,
    ProcessHookEvents,
    PinchIdleCheck,
    TransferUpdate,
}

#[derive(Debug)]
pub struct WindowPresentation {
    pub fullscreen: bool,
    pub topmost: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PinchPhase {
    Begin,
    Delta,
    End,
}

/// Actions requested by `InputManager` (desktop shortcuts) to manipulate the native mirroring window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowControlAction {
    ToggleAlwaysOnTop,
    ToggleFullscreen,
    ResizeOneToOne,
    RemoveBlackBorders,
    TogglePrintFps,
    CloseWindow,
    SetPointerCapture(bool),
    RotateDisplay(i8),
    FlipDisplay(bool),
    PauseDisplay(bool),
}

/// Non-blocking desktop window input and geometry events dispatched to the Phase 04 control engine.
#[derive(Debug, Clone)]
pub enum WindowInputEvent {
    GeometryChanged {
        surface: (u32, u32),
        video: (u32, u32),
    },
    WindowResized {
        width: u32,
        height: u32,
    },
    RawMouseMotion {
        dx: f64,
        dy: f64,
    },
    PointerCaptureChanged(bool),
    DisplayOrientationChanged(DisplayOrientation),
    CursorMoved {
        x: f64,
        y: f64,
    },
    MouseInput {
        state: ElementState,
        button: MouseButton,
    },
    MouseWheel {
        delta: MouseScrollDelta,
    },
    KeyboardInput {
        event: KeyEvent,
    },
    ModifiersChanged {
        state: ModifiersState,
    },
    Focused(bool),
    DroppedFile(PathBuf),
    PinchGesture {
        phase: PinchPhase,
        scale_delta: f64,
        x: f64,
        y: f64,
    },
    PinchTick,
    CloseRequested,
}

/// Callback invoked synchronously on the window thread without blocking GPU frame presentation.
pub type InputEventCallback = Box<dyn FnMut(WindowInputEvent) -> Vec<WindowControlAction>>;

#[derive(Debug, Clone)]
pub struct WindowConfig {
    pub title: String,
    pub x: Option<i32>,
    pub y: Option<i32>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub borderless: bool,
    pub always_on_top: bool,
    pub fullscreen: bool,
    pub aspect_ratio_lock: bool,
    pub flex_display: bool,
    pub initial_video_size: (u32, u32),
    pub presenter: PresenterConfig,
    pub print_fps: bool,
    pub transfer_ui: Option<TransferUiHooks>,
}

#[derive(Debug, Clone)]
pub struct WindowRunSummary {
    pub first_present_at: Option<Instant>,
    pub telemetry: Option<PresenterTelemetry>,
    pub fps_samples: Vec<f64>,
    pub error: Option<String>,
}

/// Callback invoked once GPU presenter & adapter are ready inside `resumed()` (while window is still hidden).
pub type OnGpuReadyFn = Box<dyn FnOnce(Option<SharedDeviceArg>, EventLoopProxy<RenderEvent>)>;

#[cfg(windows)]
#[derive(Debug, Clone)]
pub enum SharedDeviceArg {
    D3d11(Arc<dyn SharedD3d11Device>),
    D3d12(Arc<dyn SharedD3d12Device>),
}
#[cfg(not(windows))]
pub type SharedDeviceArg = ();

enum ActivePresenter {
    #[cfg(windows)]
    D3d11(Box<D3d11Presenter>),
    Wgpu(Box<WgpuPresenter>),
}

impl ActivePresenter {
    fn telemetry(&self) -> PresenterTelemetry {
        match self {
            #[cfg(windows)]
            Self::D3d11(p) => p.telemetry(),
            Self::Wgpu(p) => p.telemetry(),
        }
    }

    fn present_frame(&mut self, frame: DecodedFrame) -> Result<(), RenderError> {
        match self {
            #[cfg(windows)]
            Self::D3d11(p) => p.present_frame(frame),
            Self::Wgpu(p) => p.present_frame(frame),
        }
    }

    fn redraw_last(&mut self) -> Result<(), RenderError> {
        match self {
            #[cfg(windows)]
            Self::D3d11(p) => p.redraw_last(),
            Self::Wgpu(p) => p.redraw_last(),
        }
    }
}

impl VideoSurfacePresenter for ActivePresenter {
    fn reconfigure(&mut self, width: u32, height: u32) -> Result<(), RenderError> {
        match self {
            #[cfg(windows)]
            Self::D3d11(p) => p.reconfigure(width, height),
            Self::Wgpu(p) => p.reconfigure(width, height),
        }
    }

    fn set_render_fit(&mut self, fit: RenderFit) {
        match self {
            #[cfg(windows)]
            Self::D3d11(p) => p.set_render_fit(fit),
            Self::Wgpu(p) => p.set_render_fit(fit),
        }
    }
}

struct MirroringApp {
    config: WindowConfig,
    frame_slot: Arc<FrameSlot>,
    stop_flag: Arc<AtomicBool>,
    proxy: EventLoopProxy<RenderEvent>,
    on_gpu_ready: Option<OnGpuReadyFn>,
    input_callback: Option<InputEventCallback>,
    window: Option<Arc<Window>>,
    presenter: Option<ActivePresenter>,
    window_visible: bool,
    video_size: (u32, u32),
    surface_size: (u32, u32),
    work_area: (u32, u32),
    first_present_at: Option<Instant>,
    fps_window_start: Instant,
    fps_window_frames: u64,
    fps_samples: Vec<f64>,
    last_telemetry: Option<PresenterTelemetry>,
    last_error: Option<String>,
    prof_queue_wait_us: Vec<u64>,
    prof_present_us: Vec<u64>,
    prof_intervals_us: Vec<u64>,
    prof_last_present: Option<Instant>,
    last_modifiers: ModifiersState,
    window_focused: bool,
    cursor_in_client: bool,
    pointer_captured: bool,
    paused: bool,
    #[cfg(windows)]
    windowed_placement: Option<WINDOWPLACEMENT>,
    raw_middle_down: bool,
    raw_middle_scrolled: bool,
    last_win_mbutton_at: Option<Instant>,
    #[cfg(windows)]
    win_hook: Option<win_hook::WinHookHandle>,
    #[cfg(windows)]
    transfer_overlay: Option<Win32TransferOverlay>,
    #[cfg(windows)]
    overlay_timer_active: bool,
}

impl MirroringApp {
    fn dispatch_input(&mut self, ev: WindowInputEvent, event_loop: &ActiveEventLoop) {
        let Some(cb) = self.input_callback.as_mut() else {
            return;
        };
        let actions = cb(ev);
        for action in actions {
            self.apply_window_action(action, event_loop);
        }
    }

    fn apply_window_action(&mut self, action: WindowControlAction, event_loop: &ActiveEventLoop) {
        match action {
            WindowControlAction::ToggleAlwaysOnTop => {
                if let Some(window) = &self.window {
                    self.config.always_on_top = !self.config.always_on_top;
                    window.set_window_level(if self.config.always_on_top {
                        WindowLevel::AlwaysOnTop
                    } else {
                        WindowLevel::Normal
                    });
                }
            }
            WindowControlAction::RotateDisplay(turns) => {
                self.set_orientation(self.config.presenter.orientation.rotate(turns), event_loop);
            }
            WindowControlAction::FlipDisplay(vertical) => {
                self.set_orientation(self.config.presenter.orientation.flip(vertical), event_loop);
            }
            WindowControlAction::PauseDisplay(pause) => {
                self.paused = false;
                self.process_pending_frames(event_loop);
                self.paused = pause;
            }
            WindowControlAction::SetPointerCapture(capture) => {
                if let Some(window) = self.window.as_ref() {
                    self.pointer_captured = if capture {
                        window
                            .set_cursor_grab(CursorGrabMode::Locked)
                            .or_else(|_| window.set_cursor_grab(CursorGrabMode::Confined))
                            .is_ok()
                    } else {
                        let _ = window.set_cursor_grab(CursorGrabMode::None);
                        false
                    };
                    window.set_cursor_visible(!self.pointer_captured);
                    self.dispatch_input(
                        WindowInputEvent::PointerCaptureChanged(self.pointer_captured),
                        event_loop,
                    );
                }
            }

            WindowControlAction::TogglePrintFps => {
                self.config.print_fps = !self.config.print_fps;
                info!(
                    "FPS logging {}",
                    if self.config.print_fps {
                        "enabled"
                    } else {
                        "disabled"
                    }
                );
            }
            WindowControlAction::CloseWindow => {
                self.shutdown_and_exit(event_loop);
            }
            WindowControlAction::ToggleFullscreen => {
                if let Some(win) = self.window.as_ref() {
                    let is_fs = self.config.fullscreen || win.fullscreen().is_some();
                    if is_fs {
                        self.config.fullscreen = false;
                        win.set_fullscreen(None);
                        #[cfg(windows)]
                        if let Some(placement) = self.windowed_placement.take() {
                            restore_window_placement(win, &placement);
                        }
                    } else {
                        #[cfg(windows)]
                        {
                            self.windowed_placement = read_window_placement(win);
                        }
                        self.config.fullscreen = true;
                        let mon = win.current_monitor();
                        win.set_fullscreen(Some(Fullscreen::Borderless(mon)));
                    }
                }
            }
            WindowControlAction::ResizeOneToOne | WindowControlAction::RemoveBlackBorders => {
                let Some(win) = self.window.as_ref() else {
                    return;
                };
                if win.is_maximized()
                    || self.config.fullscreen
                    || win.fullscreen().is_some()
                    || win.is_minimized().unwrap_or(false)
                {
                    return;
                }
                let work = query_window_work_area(win).unwrap_or(WorkArea {
                    x: 0,
                    y: 0,
                    width: self.work_area.0,
                    height: self.work_area.1,
                });
                let Some(WindowRects {
                    outer: (ox, oy, ow, oh),
                    inner: (iw, ih),
                }) = query_window_outer_and_inner_rects(win)
                else {
                    return;
                };
                let deco_w = ow.saturating_sub(iw);
                let deco_h = oh.saturating_sub(ih);
                let max_inner_w = work.width.saturating_sub(deco_w).max(240);
                let max_inner_h = work.height.saturating_sub(deco_h).max(240);
                let (vw, vh) = self
                    .config
                    .presenter
                    .orientation
                    .dimensions(self.video_size);
                let (vw, vh) = (vw.max(1), vh.max(1));

                let (new_w, new_h) = if matches!(action, WindowControlAction::ResizeOneToOne) {
                    let scale = (f64::from(max_inner_w) / f64::from(vw))
                        .min(f64::from(max_inner_h) / f64::from(vh))
                        .min(1.0);
                    (
                        (f64::from(vw) * scale).round().max(1.0) as u32,
                        (f64::from(vh) * scale).round().max(1.0) as u32,
                    )
                } else {
                    let s_ar = f64::from(iw) / f64::from(ih.max(1));
                    let v_ar = f64::from(vw) / f64::from(vh);
                    if s_ar > v_ar {
                        let w = (f64::from(ih) * v_ar).round().max(1.0) as u32;
                        (w.min(max_inner_w), ih.min(max_inner_h))
                    } else {
                        let h = (f64::from(iw) / v_ar).round().max(1.0) as u32;
                        (iw.min(max_inner_w), h.min(max_inner_h))
                    }
                };

                let new_ow = new_w.saturating_add(deco_w);
                let new_oh = new_h.saturating_add(deco_h);
                let cx = ox.saturating_add((ow / 2) as i32);
                let cy = oy.saturating_add((oh / 2) as i32);
                let (nx, ny) = compute_recentered_window_position(cx, cy, new_ow, new_oh, work);
                set_window_outer_rect(win, nx, ny, new_ow, new_oh);
                let actual = win.inner_size();
                if actual.width > 0
                    && actual.height > 0
                    && (actual.width, actual.height) != self.surface_size
                {
                    if let Some(pres) = self.presenter.as_mut() {
                        let _ = pres.reconfigure(actual.width, actual.height);
                        let _ = pres.redraw_last();
                    }
                    self.surface_size = (actual.width, actual.height);
                    let geom = WindowInputEvent::GeometryChanged {
                        surface: self.surface_size,
                        video: self.video_size,
                    };
                    if let Some(cb) = self.input_callback.as_mut() {
                        let _ = cb(geom);
                    }
                }
            }
        }
    }

    fn drain_win_hook_events(&mut self, event_loop: &ActiveEventLoop) {
        #[cfg(windows)]
        if let Some(ref hook) = self.win_hook {
            for ev in hook.drain_events() {
                self.dispatch_input(ev, event_loop);
            }
        }
        #[cfg(not(windows))]
        let _ = event_loop;
    }

    fn sync_live_modifiers(&mut self, event_loop: &ActiveEventLoop) {
        if let Some(live) = query_live_modifiers_win32(self.last_modifiers) {
            self.last_modifiers = live;
            self.dispatch_input(
                WindowInputEvent::ModifiersChanged { state: live },
                event_loop,
            );
        }
    }

    fn refresh_transfer_overlay(&mut self) {
        #[cfg(windows)]
        if let Some(ref ov) = self.transfer_overlay {
            let has_items = ov.refresh();
            if has_items != self.overlay_timer_active
                && let Some(ref hook) = self.win_hook
            {
                hook.set_overlay_timer(has_items);
                self.overlay_timer_active = has_items;
            }
        }
    }

    fn shutdown_and_exit(&mut self, event_loop: &ActiveEventLoop) {
        if profile_enabled() && !self.prof_present_us.is_empty() {
            let mut qw = std::mem::take(&mut self.prof_queue_wait_us);
            let mut pr = std::mem::take(&mut self.prof_present_us);
            let mut iv = std::mem::take(&mut self.prof_intervals_us);
            qw.sort_unstable();
            pr.sort_unstable();
            iv.sort_unstable();
            info!(
                "[PROFILE-RENDER] frames={} queue_wait_p50_ms={:.3} present_p50_ms={:.3} present_p95_ms={:.3} interval_p50_ms={:.2} interval_p95_ms={:.2} interval_p99_ms={:.2} interval_max_ms={:.2}",
                pr.len(),
                percentile_ms(&qw, 0.50),
                percentile_ms(&pr, 0.50),
                percentile_ms(&pr, 0.95),
                percentile_ms(&iv, 0.50),
                percentile_ms(&iv, 0.95),
                percentile_ms(&iv, 0.99),
                percentile_ms(&iv, 1.00),
            );
        }
        self.stop_flag.store(true, Ordering::Release);
        if let Some(hooks) = self.config.transfer_ui.as_ref() {
            (hooks.set_wake_callback)(None);
        }
        #[cfg(windows)]
        {
            if let Some(ref hook) = self.win_hook {
                hook.set_overlay_timer(false);
            }
            self.overlay_timer_active = false;
            self.transfer_overlay = None;
            self.win_hook = None;
        }
        if let Some(pres) = self.presenter.as_ref() {
            self.last_telemetry = Some(pres.telemetry());
        }
        self.presenter = None;
        self.frame_slot.clear();
        self.window = None;
        event_loop.exit();
    }

    fn set_orientation(&mut self, orientation: DisplayOrientation, event_loop: &ActiveEventLoop) {
        let old_size = self
            .config
            .presenter
            .orientation
            .dimensions(self.video_size);
        self.config.presenter.orientation = orientation;
        if let Some(presenter) = &mut self.presenter {
            match presenter {
                #[cfg(windows)]
                ActivePresenter::D3d11(presenter) => presenter.set_display_orientation(orientation),
                ActivePresenter::Wgpu(presenter) => presenter.set_display_orientation(orientation),
            }
            let _ = presenter.redraw_last();
        }
        let new_size = orientation.dimensions(self.video_size);
        if old_size != new_size
            && !self.config.flex_display
            && let Some(window) = &self.window
            && !window.is_maximized()
            && window.fullscreen().is_none()
        {
            let (width, height) = compute_resized_window_size(
                self.surface_size.1,
                self.surface_size.0,
                new_size.0,
                new_size.1,
                self.work_area.0,
                self.work_area.1,
            );
            let _ = window.request_inner_size(PhysicalSize::new(width, height));
        }
        self.dispatch_input(
            WindowInputEvent::DisplayOrientationChanged(orientation),
            event_loop,
        );
    }

    fn process_pending_frames(&mut self, event_loop: &ActiveEventLoop) {
        if self.paused {
            return;
        }
        let Some(frame) = self.frame_slot.take() else {
            return;
        };

        let mut video_or_surface_changed = false;
        let fw = frame.width;
        let fh = frame.height;
        if (fw, fh) != self.video_size {
            let old = self.video_size;
            self.video_size = (fw, fh);
            video_or_surface_changed = true;
            let (fw, fh) = self.config.presenter.orientation.dimensions((fw, fh));
            if !self.config.flex_display
                && let Some(win) = self.window.as_ref()
            {
                let is_maximized = win.is_maximized();
                let is_fullscreen = self.config.fullscreen || win.fullscreen().is_some();
                let is_minimized = win.is_minimized().unwrap_or(false)
                    || self.surface_size.0 == 0
                    || self.surface_size.1 == 0;

                if is_maximized || is_fullscreen || is_minimized {
                    debug!(
                        "Video geometry changed {}x{} -> {}x{} while maximized/fullscreen/minimized; preserving window state",
                        old.0, old.1, fw, fh
                    );
                } else {
                    let work = query_window_work_area(win).unwrap_or(WorkArea {
                        x: 0,
                        y: 0,
                        width: self.work_area.0,
                        height: self.work_area.1,
                    });
                    self.work_area = (work.width.max(240), work.height.max(240));

                    if let Some(WindowRects {
                        outer: (ox, oy, ow, oh),
                        inner: (iw, ih),
                    }) = query_window_outer_and_inner_rects(win)
                    {
                        let deco_w = ow.saturating_sub(iw);
                        let deco_h = oh.saturating_sub(ih);
                        let max_inner_w = work.width.saturating_sub(deco_w).max(240);
                        let max_inner_h = work.height.saturating_sub(deco_h).max(240);
                        let (new_w, new_h) = compute_resized_window_size(
                            iw.max(1),
                            ih.max(1),
                            fw,
                            fh,
                            max_inner_w,
                            max_inner_h,
                        );
                        let new_outer_w = new_w.saturating_add(deco_w);
                        let new_outer_h = new_h.saturating_add(deco_h);
                        let center_x = ox.saturating_add((ow / 2) as i32);
                        let center_y = oy.saturating_add((oh / 2) as i32);
                        let (new_x, new_y) = compute_recentered_window_position(
                            center_x,
                            center_y,
                            new_outer_w,
                            new_outer_h,
                            work,
                        );
                        debug!(
                            "Video geometry changed {}x{} -> {}x{}, resizing normal window {}x{} -> {}x{} at ({}, {})",
                            old.0, old.1, fw, fh, iw, ih, new_w, new_h, new_x, new_y
                        );
                        set_window_outer_rect(win, new_x, new_y, new_outer_w, new_outer_h);
                        let actual = win.inner_size();
                        if actual.width > 0
                            && actual.height > 0
                            && (actual.width, actual.height) != self.surface_size
                        {
                            if let Some(pres) = self.presenter.as_mut() {
                                let _ = pres.reconfigure(actual.width, actual.height);
                            }
                            self.surface_size = (actual.width, actual.height);
                        }
                    } else {
                        let (new_w, new_h) = compute_resized_window_size(
                            self.surface_size.0,
                            self.surface_size.1,
                            fw,
                            fh,
                            self.work_area.0,
                            self.work_area.1,
                        );
                        debug!(
                            "Video geometry changed {}x{} -> {}x{}, requesting window {}x{}",
                            old.0, old.1, fw, fh, new_w, new_h
                        );
                        let _ = win.request_inner_size(PhysicalSize::new(new_w, new_h));
                        if let Some(pres) = self.presenter.as_mut()
                            && (new_w, new_h) != self.surface_size
                        {
                            let _ = pres.reconfigure(new_w, new_h);
                            self.surface_size = (new_w, new_h);
                        }
                    }
                }
            }
        }

        if video_or_surface_changed {
            self.dispatch_input(
                WindowInputEvent::GeometryChanged {
                    surface: self.surface_size,
                    video: self.video_size,
                },
                event_loop,
            );
        }

        let Some(pres) = self.presenter.as_mut() else {
            return;
        };

        let t_pres_start = if profile_enabled() {
            let qw = Instant::now()
                .saturating_duration_since(frame.decode_done_at)
                .as_micros() as u64;
            self.prof_queue_wait_us.push(qw);
            Some(Instant::now())
        } else {
            None
        };

        if let Err(err) = pres.present_frame(frame) {
            error!("GPU frame presentation failed: {err}");
            self.last_error = Some(err.to_string());
            self.shutdown_and_exit(event_loop);
            return;
        }
        if let Some(ts) = t_pres_start {
            let now = Instant::now();
            self.prof_present_us
                .push(now.saturating_duration_since(ts).as_micros() as u64);
            if let Some(prev) = self.prof_last_present {
                self.prof_intervals_us
                    .push(now.saturating_duration_since(prev).as_micros() as u64);
            }
            self.prof_last_present = Some(now);
        }

        if !self.window_visible {
            self.window_visible = true;
            self.first_present_at = Some(Instant::now());
            self.fps_window_start = Instant::now();
            if let Some(win) = self.window.as_ref() {
                win.set_visible(true);
            }
            let tel = pres.telemetry();
            info!(
                "Live window visible | adapter='{}' backend={} present={} tier={}",
                tel.adapter_name,
                tel.backend_name,
                tel.present_mode,
                tel.active_tier.map_or("unknown", |t| t.as_str())
            );
        }

        self.fps_window_frames += 1;
        let elapsed = self.fps_window_start.elapsed();
        if elapsed >= Duration::from_secs(1) {
            let fps = self.fps_window_frames as f64 / elapsed.as_secs_f64();
            self.fps_samples.push(fps);
            if self.config.print_fps {
                let stats = self.frame_slot.stats();
                info!(
                    "FPS: {:.1} (presented={}, skipped={})",
                    fps,
                    pres.telemetry().frames_presented,
                    stats.skipped_frames
                );
            }
            self.fps_window_frames = 0;
            self.fps_window_start = Instant::now();
        }
    }
}

impl ApplicationHandler<RenderEvent> for MirroringApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }

        let monitor = event_loop
            .primary_monitor()
            .or_else(|| event_loop.available_monitors().next());
        let initial_work = query_initial_work_area(monitor.as_ref());
        let fit_w = ((f64::from(initial_work.width) * 0.85) as u32).max(240);
        let fit_h = ((f64::from(initial_work.height) * 0.85) as u32).max(240);
        self.work_area = (initial_work.width.max(240), initial_work.height.max(240));

        let (video_w, video_h) = self
            .config
            .presenter
            .orientation
            .dimensions(self.video_size);
        let (mut init_w, mut init_h) = compute_initial_window_size(
            video_w,
            video_h,
            self.config.width,
            self.config.height,
            fit_w,
            fit_h,
        );

        let mut attrs = WindowAttributes::default()
            .with_title(self.config.title.clone())
            .with_inner_size(PhysicalSize::new(init_w, init_h))
            .with_visible(false)
            .with_decorations(!self.config.borderless);

        if let (Some(x), Some(y)) = (self.config.x, self.config.y) {
            attrs = attrs.with_position(PhysicalPosition::new(x, y));
        }
        if self.config.always_on_top {
            attrs = attrs.with_window_level(WindowLevel::AlwaysOnTop);
        }
        if self.config.fullscreen && !cfg!(windows) {
            attrs = attrs.with_fullscreen(Some(Fullscreen::Borderless(monitor.clone())));
        }
        if let Some(icon) = load_window_icon() {
            attrs = attrs.with_window_icon(Some(icon));
        }

        let window = match event_loop.create_window(attrs) {
            Ok(w) => Arc::new(w),
            Err(e) => {
                self.last_error = Some(format!("failed creating mirroring window: {e}"));
                if let Some(cb) = self.on_gpu_ready.take() {
                    cb(None, self.proxy.clone());
                }
                self.shutdown_and_exit(event_loop);
                return;
            }
        };

        if !self.config.fullscreen || cfg!(windows) {
            let work = query_window_work_area(&window).unwrap_or(initial_work);
            self.work_area = (work.width.max(240), work.height.max(240));
            if let Some(WindowRects {
                outer: (_ox, _oy, ow, oh),
                inner: (iw, ih),
            }) = query_window_outer_and_inner_rects(&window)
            {
                let deco_w = ow.saturating_sub(iw);
                let deco_h = oh.saturating_sub(ih);
                if self.config.width.is_none()
                    && self.config.height.is_none()
                    && (ow > work.width || oh > work.height)
                {
                    let max_inner_w = work.width.saturating_sub(deco_w).max(240);
                    let max_inner_h = work.height.saturating_sub(deco_h).max(240);
                    let (clamped_w, clamped_h) = compute_initial_window_size(
                        self.video_size.0,
                        self.video_size.1,
                        None,
                        None,
                        max_inner_w,
                        max_inner_h,
                    );
                    init_w = clamped_w;
                    init_h = clamped_h;
                } else {
                    init_w = iw.max(1);
                    init_h = ih.max(1);
                }
                let target_outer_w = init_w.saturating_add(deco_w);
                let target_outer_h = init_h.saturating_add(deco_h);
                let (pos_x, pos_y) = compute_centered_window_position(
                    target_outer_w,
                    target_outer_h,
                    work,
                    self.config.x,
                    self.config.y,
                );
                set_window_outer_rect(&window, pos_x, pos_y, target_outer_w, target_outer_h);
            } else {
                let (pos_x, pos_y) = compute_centered_window_position(
                    init_w,
                    init_h,
                    work,
                    self.config.x,
                    self.config.y,
                );
                window.set_outer_position(PhysicalPosition::new(pos_x, pos_y));
            }
        }
        #[cfg(windows)]
        if self.config.fullscreen {
            use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
            self.windowed_placement = read_window_placement(&window).map(|mut placement| {
                placement.showCmd = SW_SHOWNORMAL.0 as u32;
                placement
            });
            window.set_fullscreen(Some(Fullscreen::Borderless(monitor)));
        }
        let actual_inner = window.inner_size();
        if actual_inner.width > 0 && actual_inner.height > 0 {
            init_w = actual_inner.width;
            init_h = actual_inner.height;
        }
        self.surface_size = (init_w, init_h);

        #[cfg(windows)]
        let (presenter_res, shared) = match self.config.presenter.driver {
            RenderDriverPref::D3d11 => {
                match D3d11Presenter::new_windowed(
                    Arc::clone(&window),
                    init_w,
                    init_h,
                    self.config.presenter.clone(),
                ) {
                    Ok(p) => {
                        let s = SharedDeviceArg::D3d11(p.shared_d3d11_device());
                        (Ok(ActivePresenter::D3d11(Box::new(p))), Some(s))
                    }
                    Err(e) => (Err(e), None),
                }
            }
            RenderDriverPref::Auto => {
                match D3d11Presenter::new_windowed(
                    Arc::clone(&window),
                    init_w,
                    init_h,
                    self.config.presenter.clone(),
                ) {
                    Ok(p) => {
                        let s = SharedDeviceArg::D3d11(p.shared_d3d11_device());
                        (Ok(ActivePresenter::D3d11(Box::new(p))), Some(s))
                    }
                    Err(d11_err) => {
                        warn!("D3D11 presenter init skipped ({d11_err}); falling back to wgpu");
                        match WgpuPresenter::new_windowed(
                            Arc::clone(&window),
                            init_w,
                            init_h,
                            self.config.presenter.clone(),
                        ) {
                            Ok(p) => {
                                let s = p.shared_d3d12_device().map(SharedDeviceArg::D3d12);
                                (Ok(ActivePresenter::Wgpu(Box::new(p))), s)
                            }
                            Err(e) => (Err(e), None),
                        }
                    }
                }
            }
            RenderDriverPref::Dx12
            | RenderDriverPref::Vulkan
            | RenderDriverPref::Gl
            | RenderDriverPref::Metal => {
                match WgpuPresenter::new_windowed(
                    Arc::clone(&window),
                    init_w,
                    init_h,
                    self.config.presenter.clone(),
                ) {
                    Ok(p) => {
                        let s = p.shared_d3d12_device().map(SharedDeviceArg::D3d12);
                        (Ok(ActivePresenter::Wgpu(Box::new(p))), s)
                    }
                    Err(e) => (Err(e), None),
                }
            }
        };

        #[cfg(not(windows))]
        let (presenter_res, shared): (
            Result<ActivePresenter, RenderError>,
            Option<SharedDeviceArg>,
        ) = match WgpuPresenter::new_windowed(
            Arc::clone(&window),
            init_w,
            init_h,
            self.config.presenter.clone(),
        ) {
            Ok(p) => (Ok(ActivePresenter::Wgpu(Box::new(p))), None),
            Err(e) => (Err(e), None),
        };

        let presenter = match presenter_res {
            Ok(p) => p,
            Err(e) => {
                self.last_error = Some(format!("failed initializing GPU presenter: {e}"));
                if let Some(cb) = self.on_gpu_ready.take() {
                    cb(None, self.proxy.clone());
                }
                self.shutdown_and_exit(event_loop);
                return;
            }
        };

        #[cfg(windows)]
        if let Some(hwnd) = extract_window_hwnd(&window) {
            self.win_hook = win_hook::WinHookHandle::install(hwnd, self.proxy.clone());
            if let Some(hooks) = self.config.transfer_ui.clone() {
                let wake_proxy = self.proxy.clone();
                (hooks.set_wake_callback)(Some(Arc::new(move || {
                    let _ = wake_proxy.send_event(RenderEvent::TransferUpdate);
                })));
                self.transfer_overlay = Win32TransferOverlay::new(hwnd, hooks);
            }
        }

        self.window = Some(window);
        self.presenter = Some(presenter);
        self.refresh_transfer_overlay();

        self.dispatch_input(
            WindowInputEvent::GeometryChanged {
                surface: self.surface_size,
                video: self.video_size,
            },
            event_loop,
        );

        if let Some(cb) = self.on_gpu_ready.take() {
            cb(shared, self.proxy.clone());
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: RenderEvent) {
        match event {
            RenderEvent::WindowAction(action, done) => {
                let reveal = matches!(
                    action,
                    WindowControlAction::ToggleFullscreen | WindowControlAction::RotateDisplay(_)
                );
                if reveal && let Some(window) = &self.window {
                    if window.is_minimized().unwrap_or(false) {
                        window.set_minimized(false);
                    }
                    activate_viewer(window);
                }
                self.apply_window_action(action, event_loop);
                if let Some(window) = &self.window {
                    if reveal {
                        activate_viewer(window);
                    }
                    let _ = done.send(WindowPresentation {
                        fullscreen: window.fullscreen().is_some(),
                        topmost: self.config.always_on_top,
                    });
                }
            }
            RenderEvent::NewFrame => {
                if self.stop_flag.load(Ordering::Acquire) {
                    self.shutdown_and_exit(event_loop);
                    return;
                }
                self.process_pending_frames(event_loop);
            }
            RenderEvent::Shutdown => {
                self.shutdown_and_exit(event_loop);
            }
            RenderEvent::ProcessHookEvents => {
                self.drain_win_hook_events(event_loop);
            }
            RenderEvent::PinchIdleCheck => {
                self.dispatch_input(WindowInputEvent::PinchTick, event_loop);
            }
            RenderEvent::TransferUpdate => {
                self.refresh_transfer_overlay();
            }
        }
    }

    fn device_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _device_id: DeviceId,
        event: DeviceEvent,
    ) {
        if self.pointer_captured {
            if let DeviceEvent::MouseMotion { delta: (dx, dy) } = event {
                self.dispatch_input(WindowInputEvent::RawMouseMotion { dx, dy }, event_loop);
            }
            return;
        }
        match event {
            DeviceEvent::MouseWheel { .. } => {
                if self.raw_middle_down {
                    self.raw_middle_scrolled = true;
                }
            }
            DeviceEvent::Button { button: 2, state } => match state {
                ElementState::Pressed => {
                    let inside_client = self.cursor_in_client
                        || self
                            .window
                            .as_ref()
                            .is_some_and(|w| win_is_cursor_inside_client(w));
                    if self.window_focused && inside_client {
                        self.raw_middle_down = true;
                        self.raw_middle_scrolled = false;
                    }
                }
                ElementState::Released => {
                    if self.raw_middle_down {
                        let scrolled = self.raw_middle_scrolled;
                        self.raw_middle_down = false;
                        self.raw_middle_scrolled = false;
                        let inside_client = self.cursor_in_client
                            || self
                                .window
                                .as_ref()
                                .is_some_and(|w| win_is_cursor_inside_client(w));
                        let recent_win_mbutton = self
                            .last_win_mbutton_at
                            .is_some_and(|t| t.elapsed() < Duration::from_millis(120));
                        #[cfg(windows)]
                        let recent_sub_mbutton = self
                            .win_hook
                            .as_ref()
                            .is_some_and(|h| h.recent_wm_mbutton(Duration::from_millis(120)));
                        #[cfg(not(windows))]
                        let recent_sub_mbutton = false;

                        if !scrolled
                            && self.window_focused
                            && inside_client
                            && !recent_win_mbutton
                            && !recent_sub_mbutton
                        {
                            self.dispatch_input(
                                WindowInputEvent::MouseInput {
                                    state: ElementState::Pressed,
                                    button: MouseButton::Middle,
                                },
                                event_loop,
                            );
                            self.dispatch_input(
                                WindowInputEvent::MouseInput {
                                    state: ElementState::Released,
                                    button: MouseButton::Middle,
                                },
                                event_loop,
                            );
                        }
                    }
                }
            },
            _ => {}
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        self.drain_win_hook_events(event_loop);
        match event {
            WindowEvent::CloseRequested => {
                info!("Mirroring window closed by user");
                self.dispatch_input(WindowInputEvent::CloseRequested, event_loop);
                self.shutdown_and_exit(event_loop);
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor_in_client = true;
                self.dispatch_input(
                    WindowInputEvent::CursorMoved {
                        x: position.x,
                        y: position.y,
                    },
                    event_loop,
                );
            }
            WindowEvent::CursorEntered { .. } => {
                self.cursor_in_client = true;
            }
            WindowEvent::CursorLeft { .. } => {
                self.cursor_in_client = false;
            }
            WindowEvent::MouseInput { state, button, .. } => {
                if button == MouseButton::Middle {
                    self.last_win_mbutton_at = Some(Instant::now());
                    self.raw_middle_down = false;
                    self.raw_middle_scrolled = false;
                }
                self.sync_live_modifiers(event_loop);
                self.dispatch_input(WindowInputEvent::MouseInput { state, button }, event_loop);
            }
            WindowEvent::MouseWheel { delta, .. } => {
                if self.raw_middle_down {
                    self.raw_middle_scrolled = true;
                }
                self.dispatch_input(WindowInputEvent::MouseWheel { delta }, event_loop);
            }
            WindowEvent::KeyboardInput { event, .. } => {
                self.dispatch_input(WindowInputEvent::KeyboardInput { event }, event_loop);
            }
            WindowEvent::ModifiersChanged(modifiers) => {
                let st = modifiers.state();
                self.last_modifiers = st;
                self.dispatch_input(WindowInputEvent::ModifiersChanged { state: st }, event_loop);
            }
            WindowEvent::Focused(focused) => {
                self.window_focused = focused;
                if !focused {
                    self.raw_middle_down = false;
                    self.raw_middle_scrolled = false;
                    self.last_modifiers = ModifiersState::empty();
                }
                self.dispatch_input(WindowInputEvent::Focused(focused), event_loop);
                if focused {
                    self.sync_live_modifiers(event_loop);
                }
                #[cfg(windows)]
                if let Some(ref ov) = self.transfer_overlay {
                    ov.reposition_and_redraw();
                }
            }
            WindowEvent::Moved(_) =>
            {
                #[cfg(windows)]
                if let Some(ref ov) = self.transfer_overlay {
                    ov.reposition_and_redraw();
                }
            }
            WindowEvent::DroppedFile(path) => {
                self.dispatch_input(WindowInputEvent::DroppedFile(path), event_loop);
            }
            WindowEvent::Resized(size) => {
                if (size.width, size.height) != self.surface_size {
                    self.dispatch_input(
                        WindowInputEvent::WindowResized {
                            width: size.width,
                            height: size.height,
                        },
                        event_loop,
                    );
                }
                if (size.width, size.height) != self.surface_size {
                    self.surface_size = (size.width, size.height);
                    if let Some(pres) = self.presenter.as_mut() {
                        if let Err(e) = pres.reconfigure(size.width, size.height) {
                            warn!("Surface reconfigure warning: {e}");
                        } else if size.width > 0 && size.height > 0 {
                            let _ = pres.redraw_last();
                        }
                    }
                    self.dispatch_input(
                        WindowInputEvent::GeometryChanged {
                            surface: self.surface_size,
                            video: self.video_size,
                        },
                        event_loop,
                    );
                }
                #[cfg(windows)]
                if let Some(ref ov) = self.transfer_overlay {
                    ov.reposition_and_redraw();
                }
            }
            WindowEvent::RedrawRequested => {
                if self.frame_slot.take().is_some() {
                    // Notice: if a frame slipped in concurrently, prefer latest; redraw below if already drawn
                }
                if let Some(pres) = self.presenter.as_mut()
                    && self.surface_size.0 > 0
                    && self.surface_size.1 > 0
                {
                    let _ = pres.redraw_last();
                }
            }
            _ => {}
        }
    }
}

/// Runs the native `D3D11`/`wgpu` live mirroring window on the calling (main) thread until
/// closed cleanly by user, `Ctrl+C`, timeout, or stream termination.
fn activate_viewer(window: &Window) {
    #[cfg(windows)]
    {
        use windows::Win32::UI::WindowsAndMessaging::SetForegroundWindow;
        if let Some(hwnd) = extract_window_hwnd(window) {
            // The foreground Launcher grants this worker permission for the user's action.
            let _ = unsafe { SetForegroundWindow(hwnd) };
        }
    }
    #[cfg(not(windows))]
    window.focus_window();
}

pub fn run_mirroring_window(
    config: WindowConfig,
    frame_slot: Arc<FrameSlot>,
    stop_flag: Arc<AtomicBool>,
    on_gpu_ready: OnGpuReadyFn,
) -> Result<WindowRunSummary, RenderError> {
    run_mirroring_window_with_input(config, frame_slot, stop_flag, on_gpu_ready, None)
}

/// Runs the native mirroring window with an optional Phase 04 non-blocking input/shortcut callback.
pub fn run_mirroring_window_with_input(
    config: WindowConfig,
    frame_slot: Arc<FrameSlot>,
    stop_flag: Arc<AtomicBool>,
    on_gpu_ready: OnGpuReadyFn,
    input_callback: Option<InputEventCallback>,
) -> Result<WindowRunSummary, RenderError> {
    let event_loop = EventLoop::<RenderEvent>::with_user_event()
        .build()
        .map_err(|e| RenderError::Window(format!("EventLoop build failed: {e}")))?;
    event_loop.set_control_flow(ControlFlow::Wait);

    let proxy = event_loop.create_proxy();
    let wake_proxy = proxy.clone();
    let wake_cb: WakeCallback = Arc::new(move || {
        let _ = wake_proxy.send_event(RenderEvent::NewFrame);
    });
    frame_slot.set_wake_callback(wake_cb);

    let initial_video_size = config.initial_video_size;
    let mut app = MirroringApp {
        config,
        frame_slot,
        stop_flag,
        proxy,
        on_gpu_ready: Some(on_gpu_ready),
        input_callback,
        window: None,
        presenter: None,
        window_visible: false,
        video_size: initial_video_size,
        surface_size: initial_video_size,
        work_area: (1600, 900),
        first_present_at: None,
        fps_window_start: Instant::now(),
        fps_window_frames: 0,
        fps_samples: Vec::new(),
        last_telemetry: None,
        last_error: None,
        prof_queue_wait_us: Vec::new(),
        prof_present_us: Vec::new(),
        prof_intervals_us: Vec::new(),
        prof_last_present: None,
        last_modifiers: ModifiersState::empty(),
        window_focused: true,
        cursor_in_client: false,
        pointer_captured: false,
        paused: false,
        #[cfg(windows)]
        windowed_placement: None,
        raw_middle_down: false,
        raw_middle_scrolled: false,
        last_win_mbutton_at: None,
        #[cfg(windows)]
        win_hook: None,
        #[cfg(windows)]
        transfer_overlay: None,
        #[cfg(windows)]
        overlay_timer_active: false,
    };

    event_loop
        .run_app(&mut app)
        .map_err(|e| RenderError::Window(format!("EventLoop error: {e}")))?;

    let telemetry = app
        .presenter
        .as_ref()
        .map(|p| p.telemetry())
        .or(app.last_telemetry.take());
    app.presenter = None;

    Ok(WindowRunSummary {
        first_present_at: app.first_present_at,
        telemetry,
        fps_samples: app.fps_samples,
        error: app.last_error,
    })
}

fn find_logo_path() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    for env_key in ["MIRAVRYN_ICON_DIR", "SCRCPY_ICON_DIR"] {
        if let Ok(dir) = std::env::var(env_key) {
            candidates.push(Path::new(&dir).join("logo.png"));
            if env_key == "SCRCPY_ICON_DIR" {
                candidates.push(Path::new(&dir).join("icon.png"));
            }
        }
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        candidates.push(dir.join("logo.png"));
        if let Some(p1) = dir.parent()
            && let Some(p2) = p1.parent()
        {
            candidates.push(p2.join("logo.png"));
        }
    }
    candidates.push(PathBuf::from("logo.png"));
    candidates.into_iter().find(|p| p.is_file())
}

fn load_window_icon() -> Option<Icon> {
    let path = find_logo_path()?;
    let file = File::open(&path).ok()?;
    let decoder = png::Decoder::new(BufReader::new(file));
    let mut reader = decoder.read_info().ok()?;
    let buf_size = reader.output_buffer_size()?;
    let mut buf = vec![0u8; buf_size];
    let info = reader.next_frame(&mut buf).ok()?;
    let src_w = info.width as usize;
    let src_h = info.height as usize;
    if src_w == 0 || src_h == 0 {
        return None;
    }

    let bytes = &buf[..info.buffer_size()];
    let rgba: Vec<u8> = match info.color_type {
        png::ColorType::Rgba => bytes.to_vec(),
        png::ColorType::Rgb => {
            let mut out = Vec::with_capacity(src_w * src_h * 4);
            for &[r, g, b] in bytes.as_chunks::<3>().0 {
                out.extend_from_slice(&[r, g, b, 255]);
            }
            out
        }
        _ => return None,
    };

    // Downsample to crisp 64x64 taskbar/titlebar icon
    let dst_size = 64usize;
    let mut scaled = Vec::with_capacity(dst_size * dst_size * 4);
    for dy in 0..dst_size {
        let sy = (dy * src_h) / dst_size;
        for dx in 0..dst_size {
            let sx = (dx * src_w) / dst_size;
            let idx = (sy * src_w + sx) * 4;
            scaled.extend_from_slice(&rgba[idx..idx + 4]);
        }
    }
    Icon::from_rgba(scaled, dst_size as u32, dst_size as u32).ok()
}

fn query_initial_work_area(monitor: Option<&winit::monitor::MonitorHandle>) -> WorkArea {
    #[cfg(windows)]
    if let Some(work) = query_primary_work_area_win32() {
        return work;
    }
    if let Some(m) = monitor {
        let pos = m.position();
        let sz = m.size();
        return WorkArea {
            x: pos.x,
            y: pos.y,
            width: sz.width.max(240),
            height: sz.height.max(240),
        };
    }
    WorkArea {
        x: 0,
        y: 0,
        width: 1920,
        height: 1080,
    }
}

fn query_window_work_area(window: &Window) -> Option<WorkArea> {
    #[cfg(windows)]
    if let Some(work) = query_window_work_area_win32(window) {
        return Some(work);
    }
    let m = window.current_monitor()?;
    let pos = m.position();
    let sz = m.size();
    Some(WorkArea {
        x: pos.x,
        y: pos.y,
        width: sz.width.max(240),
        height: sz.height.max(240),
    })
}

#[derive(Clone, Copy)]
struct WindowRects {
    outer: (i32, i32, u32, u32),
    inner: (u32, u32),
}

fn query_window_outer_and_inner_rects(window: &Window) -> Option<WindowRects> {
    #[cfg(windows)]
    if let Some(rects) = query_window_rects_win32(window) {
        return Some(rects);
    }
    let pos = window.outer_position().ok()?;
    let outer = window.outer_size();
    let inner = window.inner_size();
    Some(WindowRects {
        outer: (pos.x, pos.y, outer.width.max(1), outer.height.max(1)),
        inner: (inner.width.max(1), inner.height.max(1)),
    })
}

fn set_window_outer_rect(window: &Window, x: i32, y: i32, outer_w: u32, outer_h: u32) {
    #[cfg(windows)]
    if set_window_outer_rect_win32(window, x, y, outer_w, outer_h) {
        return;
    }
    if let Some(WindowRects {
        outer: (_ox, _oy, ow, oh),
        inner: (iw, ih),
    }) = query_window_outer_and_inner_rects(window)
    {
        let target_iw = outer_w.saturating_sub(ow.saturating_sub(iw)).max(1);
        let target_ih = outer_h.saturating_sub(oh.saturating_sub(ih)).max(1);
        let _ = window.request_inner_size(PhysicalSize::new(target_iw, target_ih));
    }
    window.set_outer_position(PhysicalPosition::new(x, y));
}

#[cfg(windows)]
fn extract_window_hwnd(window: &Window) -> Option<windows::Win32::Foundation::HWND> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::ffi::c_void;
    use windows::Win32::Foundation::HWND;

    let handle = window.window_handle().ok()?;
    match handle.as_raw() {
        RawWindowHandle::Win32(h) => Some(HWND(h.hwnd.get() as *mut c_void)),
        _ => None,
    }
}

#[cfg(windows)]
fn monitor_work_area(hmon: windows::Win32::Graphics::Gdi::HMONITOR) -> Option<WorkArea> {
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITORINFO};

    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: Valid `HMONITOR` obtained from Win32 and properly initialized `MONITORINFO`.
    let ok = unsafe { GetMonitorInfoW(hmon, &mut mi).as_bool() };
    if !ok {
        return None;
    }
    let w = (mi.rcWork.right - mi.rcWork.left).max(240) as u32;
    let h = (mi.rcWork.bottom - mi.rcWork.top).max(240) as u32;
    Some(WorkArea {
        x: mi.rcWork.left,
        y: mi.rcWork.top,
        width: w,
        height: h,
    })
}

#[cfg(windows)]
fn query_primary_work_area_win32() -> Option<WorkArea> {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTOPRIMARY, MonitorFromPoint};

    // SAFETY: Standard Win32 query returning primary monitor handle.
    let hmon = unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) };
    monitor_work_area(hmon)
}

#[cfg(windows)]
fn query_window_work_area_win32(window: &Window) -> Option<WorkArea> {
    use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromWindow};

    let hwnd = extract_window_hwnd(window)?;
    // SAFETY: Valid `HWND` owned by `window`.
    let hmon = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    monitor_work_area(hmon)
}

#[cfg(windows)]
fn query_window_rects_win32(window: &Window) -> Option<WindowRects> {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::UI::WindowsAndMessaging::{GetClientRect, GetWindowRect};

    let hwnd = extract_window_hwnd(window)?;
    let mut win_rc = RECT::default();
    let mut cli_rc = RECT::default();
    // SAFETY: Valid `HWND` and stack-allocated `RECT` buffers.
    unsafe {
        GetWindowRect(hwnd, &mut win_rc).ok()?;
        GetClientRect(hwnd, &mut cli_rc).ok()?;
    }
    let ow = (win_rc.right - win_rc.left).max(1) as u32;
    let oh = (win_rc.bottom - win_rc.top).max(1) as u32;
    let iw = (cli_rc.right - cli_rc.left).max(1) as u32;
    let ih = (cli_rc.bottom - cli_rc.top).max(1) as u32;
    Some(WindowRects {
        outer: (win_rc.left, win_rc.top, ow, oh),
        inner: (iw, ih),
    })
}

#[cfg(windows)]
fn read_window_placement(window: &Window) -> Option<WINDOWPLACEMENT> {
    use windows::Win32::UI::WindowsAndMessaging::GetWindowPlacement;

    let hwnd = extract_window_hwnd(window)?;
    let mut placement = WINDOWPLACEMENT {
        length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    // Get and SetWindowPlacement require the initialized structure length.
    unsafe { GetWindowPlacement(hwnd, &mut placement).ok()? };
    Some(placement)
}

#[cfg(windows)]
fn restore_window_placement(window: &Window, placement: &WINDOWPLACEMENT) {
    use windows::Win32::UI::WindowsAndMessaging::SetWindowPlacement;

    if let Some(hwnd) = extract_window_hwnd(window) {
        let _ = unsafe { SetWindowPlacement(hwnd, placement) };
    }
}

#[cfg(windows)]
fn set_window_outer_rect_win32(
    window: &Window,
    x: i32,
    y: i32,
    outer_w: u32,
    outer_h: u32,
) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{
        SWP_NOACTIVATE, SWP_NOOWNERZORDER, SWP_NOZORDER, SetWindowPos,
    };

    let Some(hwnd) = extract_window_hwnd(window) else {
        return false;
    };
    // SAFETY: Valid `HWND` moved and resized atomically without altering Z-order or focus.
    unsafe {
        SetWindowPos(
            hwnd,
            None,
            x,
            y,
            outer_w.max(1) as i32,
            outer_h.max(1) as i32,
            SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
        )
        .is_ok()
    }
}

fn query_live_modifiers_win32(prev: ModifiersState) -> Option<ModifiersState> {
    #[cfg(windows)]
    {
        use windows::Win32::UI::Input::KeyboardAndMouse::{
            GetKeyState, VK_CONTROL, VK_MENU, VK_SHIFT,
        };

        let mut next = prev;
        let down =
            |vk: u16| -> bool { unsafe { (GetKeyState(vk as i32) & (0x8000u16 as i16)) != 0 } };
        if down(VK_CONTROL.0) {
            next.insert(ModifiersState::CONTROL);
        } else {
            next.remove(ModifiersState::CONTROL);
        }
        if down(VK_SHIFT.0) {
            next.insert(ModifiersState::SHIFT);
        } else {
            next.remove(ModifiersState::SHIFT);
        }
        if down(VK_MENU.0) {
            next.insert(ModifiersState::ALT);
        } else {
            next.remove(ModifiersState::ALT);
        }
        (next != prev).then_some(next)
    }
    #[cfg(not(windows))]
    {
        let _ = prev;
        None
    }
}

fn win_is_cursor_inside_client(window: &Window) -> bool {
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::{POINT, RECT};
        use windows::Win32::Graphics::Gdi::ScreenToClient;
        use windows::Win32::UI::WindowsAndMessaging::{GetClientRect, GetCursorPos};

        let Some(hwnd) = extract_window_hwnd(window) else {
            return false;
        };
        let mut pt = POINT::default();
        let mut cli = RECT::default();
        unsafe {
            if GetCursorPos(&mut pt).is_err() {
                return false;
            }
            if !ScreenToClient(hwnd, &mut pt).as_bool() {
                return false;
            }
            if GetClientRect(hwnd, &mut cli).is_err() {
                return false;
            }
        }
        pt.x >= cli.left && pt.x < cli.right && pt.y >= cli.top && pt.y < cli.bottom
    }
    #[cfg(not(windows))]
    {
        let _ = window;
        false
    }
}

#[cfg(windows)]
mod win_hook {
    use std::collections::VecDeque;
    use std::mem::size_of;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
    use windows::Win32::Graphics::Gdi::ScreenToClient;
    use windows::Win32::UI::Input::Touch::{
        CloseGestureInfoHandle, GESTURECONFIG, GESTUREINFO, GID_PAN, GID_ZOOM, GetGestureInfo,
        HGESTUREINFO, SetGestureConfig,
    };
    use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
    use windows::Win32::UI::WindowsAndMessaging::{
        KillTimer, SetTimer, WM_GESTURE, WM_GESTURENOTIFY, WM_MBUTTONDBLCLK, WM_MBUTTONDOWN,
        WM_MBUTTONUP, WM_MOUSEWHEEL, WM_NCDESTROY, WM_TIMER,
    };
    use winit::event_loop::EventLoopProxy;

    use super::{PinchPhase, RenderEvent, WindowInputEvent};

    const SUBCLASS_ID: usize = 0x4D52_5634;
    const PINCH_IDLE_TIMER_ID: usize = 0x4D56_0001;
    const OVERLAY_REFRESH_TIMER_ID: usize = 0x4D56_0002;
    const MK_CONTROL_FLAG: usize = 0x0008;
    const GF_BEGIN_FLAG: u32 = 1;
    const GF_END_FLAG: u32 = 4;
    const GC_ALLGESTURES_FLAG: u32 = 1;
    const GC_PAN_FLAG: u32 = 1;

    struct SubclassShared {
        proxy: EventLoopProxy<RenderEvent>,
        events: VecDeque<WindowInputEvent>,
        zoom_active: bool,
        last_zoom_arg: u32,
        last_gid_zoom_at: Option<Instant>,
        wheel_pinch_active: bool,
        last_wheel_pinch_at: Option<Instant>,
        last_wheel_pos: (f64, f64),
        last_wm_mbutton_at: Option<Instant>,
    }

    impl SubclassShared {
        fn push_event(&mut self, ev: WindowInputEvent) {
            self.events.push_back(ev);
        }
    }

    pub(super) struct WinHookHandle {
        hwnd: HWND,
        shared: Arc<Mutex<SubclassShared>>,
        raw_ptr: *const Mutex<SubclassShared>,
        removed: bool,
    }

    impl WinHookHandle {
        pub(super) fn install(hwnd: HWND, proxy: EventLoopProxy<RenderEvent>) -> Option<Self> {
            let shared = Arc::new(Mutex::new(SubclassShared {
                proxy,
                events: VecDeque::new(),
                zoom_active: false,
                last_zoom_arg: 0,
                last_gid_zoom_at: None,
                wheel_pinch_active: false,
                last_wheel_pinch_at: None,
                last_wheel_pos: (0.0, 0.0),
                last_wm_mbutton_at: None,
            }));

            let raw_ptr = Arc::into_raw(Arc::clone(&shared));
            let ok = unsafe {
                SetWindowSubclass(hwnd, Some(subclass_proc), SUBCLASS_ID, raw_ptr as usize)
                    .as_bool()
            };
            if !ok {
                unsafe {
                    let _ = Arc::from_raw(raw_ptr);
                }
                return None;
            }
            unsafe {
                configure_gestures(hwnd);
            }
            Some(Self {
                hwnd,
                shared,
                raw_ptr,
                removed: false,
            })
        }

        pub(super) fn drain_events(&self) -> Vec<WindowInputEvent> {
            let Ok(mut st) = self.shared.lock() else {
                return Vec::new();
            };
            st.events.drain(..).collect()
        }

        pub(super) fn recent_wm_mbutton(&self, max_age: Duration) -> bool {
            let Ok(st) = self.shared.lock() else {
                return false;
            };
            st.last_wm_mbutton_at.is_some_and(|t| t.elapsed() < max_age)
        }

        pub(super) fn set_overlay_timer(&self, active: bool) {
            unsafe {
                if active {
                    let _ = SetTimer(self.hwnd, OVERLAY_REFRESH_TIMER_ID, 200, None);
                } else {
                    let _ = KillTimer(self.hwnd, OVERLAY_REFRESH_TIMER_ID);
                }
            }
        }
    }

    impl Drop for WinHookHandle {
        fn drop(&mut self) {
            if !self.removed {
                self.removed = true;
                unsafe {
                    let _ = KillTimer(self.hwnd, PINCH_IDLE_TIMER_ID);
                    let _ = KillTimer(self.hwnd, OVERLAY_REFRESH_TIMER_ID);
                    if RemoveWindowSubclass(self.hwnd, Some(subclass_proc), SUBCLASS_ID).as_bool() {
                        // Balance Arc::into_raw passed as dwRefData only when we removed it manually
                        // (if WM_NCDESTROY already ran, RemoveWindowSubclass returns FALSE).
                        let _ = Arc::from_raw(self.raw_ptr);
                    }
                }
            }
        }
    }

    unsafe fn configure_gestures(hwnd: HWND) {
        let gc = [
            GESTURECONFIG {
                dwID: GID_ZOOM,
                dwWant: GC_ALLGESTURES_FLAG,
                dwBlock: 0,
            },
            GESTURECONFIG {
                dwID: GID_PAN,
                dwWant: GC_PAN_FLAG,
                dwBlock: 0,
            },
        ];
        unsafe {
            let _ = SetGestureConfig(hwnd, 0, &gc, size_of::<GESTURECONFIG>() as u32);
        }
    }

    unsafe extern "system" fn subclass_proc(
        hwnd: HWND,
        umsg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        _uidsubclass: usize,
        dwrefdata: usize,
    ) -> LRESULT {
        unsafe {
            let ptr = dwrefdata as *const Mutex<SubclassShared>;
            if ptr.is_null() {
                return DefSubclassProc(hwnd, umsg, wparam, lparam);
            }

            if umsg == WM_NCDESTROY {
                if RemoveWindowSubclass(hwnd, Some(subclass_proc), SUBCLASS_ID).as_bool() {
                    let _ = Arc::from_raw(ptr);
                }
                return DefSubclassProc(hwnd, umsg, wparam, lparam);
            }

            let shared = &*ptr;

            match umsg {
                WM_GESTURENOTIFY => {
                    configure_gestures(hwnd);
                    DefSubclassProc(hwnd, umsg, wparam, lparam)
                }
                WM_MBUTTONDOWN | WM_MBUTTONUP | WM_MBUTTONDBLCLK => {
                    if let Ok(mut st) = shared.lock() {
                        st.last_wm_mbutton_at = Some(Instant::now());
                    }
                    DefSubclassProc(hwnd, umsg, wparam, lparam)
                }
                WM_GESTURE => {
                    let hgi = HGESTUREINFO(lparam.0 as *mut _);
                    let mut gi = GESTUREINFO {
                        cbSize: size_of::<GESTUREINFO>() as u32,
                        ..Default::default()
                    };
                    if GetGestureInfo(hgi, &mut gi).is_ok() {
                        if gi.dwID == GID_ZOOM.0 {
                            let mut pt = POINT {
                                x: gi.ptsLocation.x as i32,
                                y: gi.ptsLocation.y as i32,
                            };
                            let _ = ScreenToClient(hwnd, &mut pt);
                            let x = pt.x as f64;
                            let y = pt.y as f64;

                            if let Ok(mut st) = shared.lock() {
                                st.last_gid_zoom_at = Some(Instant::now());
                                if st.wheel_pinch_active {
                                    st.wheel_pinch_active = false;
                                    let _ = KillTimer(hwnd, PINCH_IDLE_TIMER_ID);
                                }
                                if (gi.dwFlags & GF_BEGIN_FLAG) != 0 {
                                    st.zoom_active = true;
                                    st.last_zoom_arg = (gi.ullArguments as u32).max(1);
                                    st.push_event(WindowInputEvent::PinchGesture {
                                        phase: PinchPhase::Begin,
                                        scale_delta: 1.0,
                                        x,
                                        y,
                                    });
                                    if (gi.dwFlags & GF_END_FLAG) != 0 {
                                        st.zoom_active = false;
                                        st.push_event(WindowInputEvent::PinchGesture {
                                            phase: PinchPhase::End,
                                            scale_delta: 1.0,
                                            x,
                                            y,
                                        });
                                    }
                                } else if (gi.dwFlags & GF_END_FLAG) != 0 {
                                    st.zoom_active = false;
                                    st.push_event(WindowInputEvent::PinchGesture {
                                        phase: PinchPhase::End,
                                        scale_delta: 1.0,
                                        x,
                                        y,
                                    });
                                } else if st.zoom_active {
                                    let cur = (gi.ullArguments as u32).max(1);
                                    let prev = st.last_zoom_arg.max(1);
                                    let scale_delta = (cur as f64 / prev as f64).clamp(0.75, 1.35);
                                    st.last_zoom_arg = cur;
                                    st.push_event(WindowInputEvent::PinchGesture {
                                        phase: PinchPhase::Delta,
                                        scale_delta,
                                        x,
                                        y,
                                    });
                                }
                                let _ = st.proxy.send_event(RenderEvent::ProcessHookEvents);
                            }
                            let _ = CloseGestureInfoHandle(hgi);
                            return LRESULT(0);
                        }
                        let _ = CloseGestureInfoHandle(hgi);
                    }
                    DefSubclassProc(hwnd, umsg, wparam, lparam)
                }
                WM_MOUSEWHEEL => {
                    let key_state = wparam.0 & 0xFFFF;
                    if (key_state & MK_CONTROL_FLAG) != 0 {
                        let delta_i16 = ((wparam.0 >> 16) & 0xFFFF) as i16;
                        let mut pt = POINT {
                            x: (lparam.0 & 0xFFFF) as i16 as i32,
                            y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
                        };
                        let _ = ScreenToClient(hwnd, &mut pt);
                        let x = pt.x as f64;
                        let y = pt.y as f64;

                        if let Ok(mut st) = shared.lock() {
                            // Deduplicate when Windows emits both WM_GESTURE(GID_ZOOM) and synthetic Ctrl+Wheel.
                            let gid_recent = st.zoom_active
                                || st
                                    .last_gid_zoom_at
                                    .is_some_and(|t| t.elapsed() < Duration::from_millis(250));
                            if gid_recent {
                                return LRESULT(0);
                            }

                            if delta_i16 != 0 {
                                let step = (delta_i16 as f64) / 120.0;
                                let scale_delta = (2.0_f64.powf(step * 0.18)).clamp(0.75, 1.35);
                                if !st.wheel_pinch_active {
                                    st.wheel_pinch_active = true;
                                    st.push_event(WindowInputEvent::PinchGesture {
                                        phase: PinchPhase::Begin,
                                        scale_delta: 1.0,
                                        x,
                                        y,
                                    });
                                }
                                st.last_wheel_pinch_at = Some(Instant::now());
                                st.last_wheel_pos = (x, y);
                                st.push_event(WindowInputEvent::PinchGesture {
                                    phase: PinchPhase::Delta,
                                    scale_delta,
                                    x,
                                    y,
                                });
                                let _ = st.proxy.send_event(RenderEvent::ProcessHookEvents);
                                let _ = SetTimer(hwnd, PINCH_IDLE_TIMER_ID, 180, None);
                            }
                        }
                        return LRESULT(0);
                    }
                    DefSubclassProc(hwnd, umsg, wparam, lparam)
                }
                WM_TIMER => {
                    if wparam.0 == PINCH_IDLE_TIMER_ID {
                        if let Ok(mut st) = shared.lock()
                            && st.wheel_pinch_active
                            && st
                                .last_wheel_pinch_at
                                .is_some_and(|t| t.elapsed() >= Duration::from_millis(160))
                        {
                            st.wheel_pinch_active = false;
                            let _ = KillTimer(hwnd, PINCH_IDLE_TIMER_ID);
                            let (x, y) = st.last_wheel_pos;
                            st.push_event(WindowInputEvent::PinchGesture {
                                phase: PinchPhase::End,
                                scale_delta: 1.0,
                                x,
                                y,
                            });
                            st.push_event(WindowInputEvent::PinchTick);
                            let _ = st.proxy.send_event(RenderEvent::ProcessHookEvents);
                        }
                        return LRESULT(0);
                    }
                    if wparam.0 == OVERLAY_REFRESH_TIMER_ID {
                        if let Ok(st) = shared.lock() {
                            let _ = st.proxy.send_event(RenderEvent::TransferUpdate);
                        }
                        return LRESULT(0);
                    }
                    DefSubclassProc(hwnd, umsg, wparam, lparam)
                }
                _ => DefSubclassProc(hwnd, umsg, wparam, lparam),
            }
        }
    }
}
