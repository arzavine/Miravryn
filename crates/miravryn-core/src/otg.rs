use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use miravryn_adb::DeviceSelector;
use miravryn_render::window::{WindowControlAction, WindowInputEvent};
use winit::{
    application::ApplicationHandler,
    dpi::LogicalSize,
    event::{DeviceEvent, DeviceId, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    window::{CursorGrabMode, Window, WindowId},
};

use crate::{
    MiravrynError, ValidatedConfig,
    aoa::AoaWorker,
    control::{InputConfig, InputManager, KeyboardMode, MouseMode, gamepad::GamepadWorker, hid},
};

pub(crate) fn run(cfg: &ValidatedConfig) -> Result<String, MiravrynError> {
    let serial = match &cfg.selector {
        DeviceSelector::Serial(serial) => Some(serial.as_str()),
        _ => None,
    };
    let keyboard = cfg.keyboard_mode == KeyboardMode::Aoa;
    let mouse = cfg.mouse_mode == MouseMode::Aoa;
    let mut devices = Vec::new();
    if keyboard {
        devices.push((hid::KEYBOARD_ID, hid::KEYBOARD_DESCRIPTOR));
    }
    if mouse {
        devices.push((hid::MOUSE_ID, hid::MOUSE_DESCRIPTOR));
    }
    let usb = AoaWorker::start(serial, &devices)?;
    let mut input = InputManager::new(
        InputConfig {
            control_enabled: false,
            keyboard_mode: cfg.keyboard_mode,
            mouse_mode: cfg.mouse_mode,
            shortcut_mods: cfg.shortcut_mods.clone(),
            mouse_bindings: cfg.mouse_bindings,
            render_fit: cfg.render_fit,
        },
        (320, 160),
        None,
        None,
        None,
    );
    input.set_hid_sinks(keyboard.then(|| usb.sink()), mouse.then(|| usb.sink()));
    let _gamepad = (cfg.advanced.gamepad == "aoa")
        .then(|| GamepadWorker::start(usb.sink()))
        .transpose()?;
    let event_loop = EventLoop::new().map_err(|error| MiravrynError::Usb(error.to_string()))?;
    let interrupted = Arc::new(AtomicBool::new(false));
    let stop = interrupted.clone();
    ctrlc::set_handler(move || stop.store(true, Ordering::Release))
        .map_err(|error| MiravrynError::Usb(error.to_string()))?;
    let mut app = OtgApp {
        input,
        usb: &usb,
        window: None,
        error: None,
        interrupted,
        deadline: cfg.time_limit.map(|duration| Instant::now() + duration),
    };
    event_loop
        .run_app(&mut app)
        .map_err(|error| MiravrynError::Usb(error.to_string()))?;
    if let Some(error) = app.error {
        return Err(MiravrynError::Usb(error));
    }
    if usb.disconnected() {
        return Err(MiravrynError::Disconnected);
    }
    Ok("OTG session closed cleanly".into())
}

struct OtgApp<'a> {
    input: InputManager,
    usb: &'a AoaWorker,
    window: Option<Window>,
    error: Option<String>,
    interrupted: Arc<AtomicBool>,
    deadline: Option<Instant>,
}

impl OtgApp<'_> {
    fn dispatch(&mut self, event: WindowInputEvent) {
        if let Some(WindowControlAction::SetPointerCapture(enable)) = self.input.handle_event(event)
            && let Some(window) = &self.window
        {
            let captured = if enable {
                window
                    .set_cursor_grab(CursorGrabMode::Locked)
                    .or_else(|_| window.set_cursor_grab(CursorGrabMode::Confined))
                    .is_ok()
            } else {
                let _ = window.set_cursor_grab(CursorGrabMode::None);
                false
            };
            window.set_cursor_visible(!captured);
            self.input
                .handle_event(WindowInputEvent::PointerCaptureChanged(captured));
        }
    }
}

impl ApplicationHandler for OtgApp<'_> {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_none() {
            match event_loop.create_window(
                Window::default_attributes()
                    .with_title("Miravryn OTG")
                    .with_inner_size(LogicalSize::new(360, 160))
                    .with_resizable(false),
            ) {
                Ok(window) => self.window = Some(window),
                Err(error) => {
                    self.error = Some(error.to_string());
                    event_loop.exit();
                }
            }
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        let input = match event {
            WindowEvent::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } => WindowInputEvent::KeyboardInput { event },
            WindowEvent::ModifiersChanged(modifiers) => WindowInputEvent::ModifiersChanged {
                state: modifiers.state(),
            },
            WindowEvent::MouseInput { state, button, .. } => {
                WindowInputEvent::MouseInput { state, button }
            }
            WindowEvent::MouseWheel { delta, .. } => WindowInputEvent::MouseWheel { delta },
            WindowEvent::Focused(focused) => WindowInputEvent::Focused(focused),
            WindowEvent::CloseRequested => {
                self.input.release_all_active_inputs();
                event_loop.exit();
                return;
            }
            _ => return,
        };
        self.dispatch(input);
    }

    fn device_event(&mut self, _: &ActiveEventLoop, _: DeviceId, event: DeviceEvent) {
        if let DeviceEvent::MouseMotion { delta: (dx, dy) } = event {
            self.dispatch(WindowInputEvent::RawMouseMotion { dx, dy });
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let now = Instant::now();
        if self.usb.disconnected()
            || self.interrupted.load(Ordering::Acquire)
            || self.deadline.is_some_and(|deadline| now >= deadline)
        {
            self.input.release_all_active_inputs();
            event_loop.exit();
        } else {
            event_loop.set_control_flow(ControlFlow::WaitUntil(now + Duration::from_millis(100)));
        }
    }
}
