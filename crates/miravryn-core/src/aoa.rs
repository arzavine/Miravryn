use std::{
    collections::BTreeSet,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

use crossbeam_channel::{RecvTimeoutError, bounded};
use miravryn_protocol::ControlMsg;
use nusb::{
    DeviceInfo, MaybeFuture,
    transfer::{ControlIn, ControlOut, ControlType, Recipient},
};

use crate::{MiravrynError, control::hid::HidSink};

const TIMEOUT: Duration = Duration::from_millis(500);

#[cfg(windows)]
type UsbHandle = nusb::Interface;
#[cfg(not(windows))]
type UsbHandle = nusb::Device;

fn usb_error(context: &str, cause: impl std::fmt::Display) -> MiravrynError {
    MiravrynError::Usb(format!("{context}: {cause}"))
}

fn open(info: &DeviceInfo) -> Result<UsbHandle, MiravrynError> {
    let device = info
        .open()
        .wait()
        .map_err(|error| usb_error("open device", error))?;
    #[cfg(windows)]
    {
        let mut last_error = None;
        for interface in info.interfaces() {
            match device.claim_interface(interface.interface_number()).wait() {
                Ok(handle) => match check_protocol(&handle) {
                    Ok(()) => return Ok(handle),
                    Err(error) => last_error = Some(error),
                },
                Err(error) => {
                    last_error = Some(usb_error(
                        "claim WinUSB interface (close competing USB sessions such as the ADB daemon)",
                        error,
                    ))
                }
            }
        }
        Err(last_error
            .unwrap_or_else(|| MiravrynError::Usb("no WinUSB interface is exposed".into())))
    }
    #[cfg(not(windows))]
    {
        check_protocol(&device)?;
        Ok(device)
    }
}

fn check_protocol(handle: &UsbHandle) -> Result<(), MiravrynError> {
    let protocol = handle
        .control_in(
            ControlIn {
                control_type: ControlType::Vendor,
                recipient: Recipient::Device,
                request: 51,
                value: 0,
                index: 0,
                length: 2,
            },
            TIMEOUT,
        )
        .wait()
        .map_err(|error| usb_error("AOA protocol query", error))?;
    match protocol.as_slice() {
        [lo, hi] if u16::from_le_bytes([*lo, *hi]) >= 2 => Ok(()),
        _ => Err(MiravrynError::Usb(
            "device does not report AOAv2 HID support".into(),
        )),
    }
}

fn transfer(
    handle: &UsbHandle,
    request: u8,
    value: u16,
    index: u16,
    data: &[u8],
) -> Result<(), MiravrynError> {
    handle
        .control_out(
            ControlOut {
                control_type: ControlType::Vendor,
                recipient: Recipient::Device,
                request,
                value,
                index,
                data,
            },
            TIMEOUT,
        )
        .wait()
        .map_err(|error| usb_error(&format!("AOA request {request}"), error))
}

fn register(handle: &UsbHandle, id: u16, descriptor: &[u8]) -> Result<(), MiravrynError> {
    let length = u16::try_from(descriptor.len())
        .map_err(|error| usb_error("HID descriptor length", error))?;
    transfer(handle, 54, id, length, &[])?;
    if let Err(error) = transfer(handle, 56, id, 0, descriptor) {
        let _ = transfer(handle, 55, id, 0, &[]);
        return Err(error);
    }
    Ok(())
}

fn is_candidate(info: &DeviceInfo, serial: Option<&str>) -> bool {
    if let Some(serial) = serial {
        return info.serial_number() == Some(serial);
    }
    (info.vendor_id() == 0x18d1 && (0x2d00..=0x2d05).contains(&info.product_id()))
        || info.interfaces().any(|interface| {
            (interface.class() == 0xff && interface.subclass() == 0x42) || interface.class() == 6
        })
}

pub(crate) struct AoaWorker {
    sink: HidSink,
    stop: Arc<AtomicBool>,
    disconnected: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl AoaWorker {
    pub(crate) fn start(
        serial: Option<&str>,
        devices: &[(u16, &[u8])],
    ) -> Result<Self, MiravrynError> {
        let mut candidates = nusb::list_devices()
            .wait()
            .map_err(|error| usb_error("USB enumeration", error))?
            .filter(|info| is_candidate(info, serial));
        let info = candidates.next().ok_or_else(|| MiravrynError::Usb(
            "no matching Android USB device; specify its USB serial with --serial or expose its MTP interface".into(),
        ))?;
        if candidates.next().is_some() {
            return Err(MiravrynError::Usb(
                "multiple Android USB candidates; select one with --serial".into(),
            ));
        }
        let handle = open(&info)?;
        let usb_id = info.id();
        let mut registered = BTreeSet::new();
        for &(id, descriptor) in devices {
            if let Err(error) = register(&handle, id, descriptor) {
                for id in registered {
                    let _ = transfer(&handle, 55, id, 0, &[]);
                }
                return Err(error);
            }
            registered.insert(id);
        }

        let (tx, rx) = bounded(128);
        let stop = Arc::new(AtomicBool::new(false));
        let disconnected = Arc::new(AtomicBool::new(false));
        let quit = stop.clone();
        let lost = disconnected.clone();
        let thread = thread::spawn(move || {
            let mut last_device_check = std::time::Instant::now();
            while !quit.load(Ordering::Acquire) {
                let result = match rx.recv_timeout(TIMEOUT) {
                    Ok(ControlMsg::UhidCreate {
                        id, report_desc, ..
                    }) => register(&handle, id, &report_desc).map(|()| {
                        registered.insert(id);
                    }),
                    Ok(ControlMsg::UhidInput { id, data }) if registered.contains(&id) => {
                        transfer(&handle, 57, id, 0, &data)
                    }
                    Ok(ControlMsg::UhidDestroy { id }) if registered.remove(&id) => {
                        transfer(&handle, 55, id, 0, &[])
                    }
                    Ok(_) | Err(RecvTimeoutError::Timeout) => Ok(()),
                    Err(RecvTimeoutError::Disconnected) => break,
                };
                if let Err(error) = result {
                    tracing::warn!("{error}");
                    lost.store(true, Ordering::Release);
                    break;
                }
                if last_device_check.elapsed() >= TIMEOUT {
                    last_device_check = std::time::Instant::now();
                    if nusb::list_devices()
                        .wait()
                        .is_ok_and(|mut infos| !infos.any(|info| info.id() == usb_id))
                    {
                        lost.store(true, Ordering::Release);
                        break;
                    }
                }
            }
            for id in registered {
                let _ = transfer(&handle, 55, id, 0, &[]);
            }
        });
        let sink = Arc::new(move |message| {
            // Input reports are complete state, except for relative mouse deltas.
            // Queue pressure may drop movement, but allow a bounded wait for transitions.
            let relative = matches!(&message, ControlMsg::UhidInput { id: crate::control::hid::MOUSE_ID, data }
                if data.get(1..).is_some_and(|delta| delta.iter().any(|byte| *byte != 0)));
            if relative {
                tx.try_send(message).is_ok()
            } else {
                tx.send_timeout(message, Duration::from_millis(20)).is_ok()
            }
        });
        Ok(Self {
            sink,
            stop,
            disconnected,
            thread: Some(thread),
        })
    }

    pub(crate) fn sink(&self) -> HidSink {
        self.sink.clone()
    }

    pub(crate) fn disconnected(&self) -> bool {
        self.disconnected.load(Ordering::Acquire)
    }
}

impl Drop for AoaWorker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
