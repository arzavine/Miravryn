use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
    time::Duration,
};

use gilrs::{Axis, Button, EventType, GamepadId, Gilrs};
use miravryn_protocol::ControlMsg;

use super::hid::{self, FIRST_GAMEPAD_ID, GAMEPAD_DESCRIPTOR, HidSink};
use crate::MiravrynError;

pub(crate) struct GamepadWorker {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl GamepadWorker {
    pub(crate) fn start(sink: HidSink) -> Result<Self, MiravrynError> {
        let stop = Arc::new(AtomicBool::new(false));
        let quit = stop.clone();
        let (ready_tx, ready_rx) = mpsc::sync_channel(1);
        let thread = thread::Builder::new()
            .name("gamepad".to_owned())
            .spawn(move || match Gilrs::new() {
                Ok(gilrs) => {
                    let _ = ready_tx.send(Ok(()));
                    run(gilrs, &sink, &quit);
                }
                Err(error) => {
                    let _ = ready_tx.send(Err(error.to_string()));
                }
            })
            .map_err(|error| MiravrynError::Config(format!("gamepad worker: {error}")))?;
        let worker = Self {
            stop,
            thread: Some(thread),
        };
        ready_rx
            .recv()
            .map_err(|error| MiravrynError::Config(format!("gamepad startup: {error}")))?
            .map_err(|error| MiravrynError::Config(format!("gamepad initialization: {error}")))?;
        Ok(worker)
    }
}

impl Drop for GamepadWorker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn attach(devices: &mut HashMap<GamepadId, (u16, Report)>, sink: &HidSink, id: GamepadId) {
    if devices.contains_key(&id) {
        return;
    }
    let Some(slot) = (FIRST_GAMEPAD_ID..FIRST_GAMEPAD_ID + 8)
        .find(|slot| devices.values().all(|(used, _)| used != slot))
    else {
        tracing::warn!("No free HID gamepad slots");
        return;
    };
    if sink(hid::create(slot, GAMEPAD_DESCRIPTOR, "Miravryn Gamepad")) {
        let report = Report::default();
        sink(hid::input(slot, &report.bytes()));
        devices.insert(id, (slot, report));
    }
}

fn run(mut gilrs: Gilrs, sink: &HidSink, stop: &AtomicBool) {
    let mut devices = HashMap::new();
    for (id, _) in gilrs.gamepads() {
        attach(&mut devices, sink, id);
    }
    while !stop.load(Ordering::Acquire) {
        let mut any = false;
        while let Some(event) = gilrs.next_event() {
            any = true;
            match event.event {
                EventType::Connected => attach(&mut devices, sink, event.id),
                EventType::Disconnected => {
                    if let Some((id, _)) = devices.remove(&event.id) {
                        sink(ControlMsg::UhidDestroy { id });
                    }
                }
                event_type => {
                    if let Some((id, report)) = devices.get_mut(&event.id) {
                        let before = report.bytes();
                        report.update(event_type);
                        let after = report.bytes();
                        if before != after {
                            sink(hid::input(*id, &after));
                        }
                    }
                }
            }
        }
        if !any {
            thread::sleep(Duration::from_millis(8));
        }
    }
    for (_, (id, _)) in devices {
        sink(ControlMsg::UhidDestroy { id });
    }
}

#[derive(Default)]
struct Report {
    axes: [f32; 6],
    buttons: u16,
    dpad: u8,
}

impl Report {
    fn update(&mut self, event: EventType) {
        match event {
            EventType::AxisChanged(axis, value, _) => match axis {
                Axis::LeftStickX => self.axes[0] = value,
                Axis::LeftStickY => self.axes[1] = -value,
                Axis::RightStickX => self.axes[2] = value,
                Axis::RightStickY => self.axes[3] = -value,
                Axis::LeftZ => self.axes[4] = value,
                Axis::RightZ => self.axes[5] = value,
                _ => {}
            },
            EventType::ButtonChanged(Button::LeftTrigger2, value, _) => self.axes[4] = value,
            EventType::ButtonChanged(Button::RightTrigger2, value, _) => self.axes[5] = value,
            EventType::ButtonPressed(button, _) => self.button(button, true),
            EventType::ButtonReleased(button, _) => self.button(button, false),
            _ => {}
        }
    }

    fn button(&mut self, button: Button, pressed: bool) {
        let mask = match button {
            Button::South => 0x0001,
            Button::East => 0x0002,
            Button::West => 0x0008,
            Button::North => 0x0010,
            Button::LeftTrigger => 0x0040,
            Button::RightTrigger => 0x0080,
            Button::Select => 0x0400,
            Button::Start => 0x0800,
            Button::Mode => 0x1000,
            Button::LeftThumb => 0x2000,
            Button::RightThumb => 0x4000,
            Button::DPadUp | Button::DPadDown | Button::DPadLeft | Button::DPadRight => {
                let mask = match button {
                    Button::DPadUp => 1,
                    Button::DPadDown => 2,
                    Button::DPadLeft => 4,
                    _ => 8,
                };
                self.dpad = (self.dpad & !mask) | if pressed { mask } else { 0 };
                return;
            }
            _ => return,
        };
        self.buttons = (self.buttons & !mask) | if pressed { mask } else { 0 };
    }

    fn bytes(&self) -> [u8; 15] {
        let mut result = [0; 15];
        for (i, axis) in self.axes.into_iter().enumerate() {
            let value = if i < 4 {
                ((axis.clamp(-1.0, 1.0) + 1.0) * 32767.5).round() as u16
            } else {
                (axis.clamp(0.0, 1.0) * 32767.0).round() as u16
            };
            result[i * 2..i * 2 + 2].copy_from_slice(&value.to_le_bytes());
        }
        result[12..14].copy_from_slice(&self.buttons.to_le_bytes());
        result[14] = match self.dpad {
            1 => 1,
            9 => 2,
            8 => 3,
            10 => 4,
            2 => 5,
            6 => 6,
            4 => 7,
            5 => 8,
            _ => 0,
        };
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gamepad_report_encodes_axes_buttons_and_diagonal_hat() {
        let mut report = Report {
            axes: [-1.0, 1.0, 0.0, 0.0, 1.0, 0.0],
            ..Report::default()
        };
        report.button(Button::South, true);
        report.button(Button::DPadLeft, true);
        report.button(Button::DPadUp, true);
        assert_eq!(
            report.bytes(),
            [0, 0, 255, 255, 0, 128, 0, 128, 255, 127, 0, 0, 1, 0, 8]
        );
        report.button(Button::DPadLeft, false);
        assert_eq!(report.bytes()[14], 1);
    }
}
