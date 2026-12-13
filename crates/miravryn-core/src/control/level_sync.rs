//! Two-way media volume and screen brightness synchronization (Miravryn extension).
//!
//! The phone reports its media volume and brightness over the control channel
//! (`DeviceMsg::Volume` / `DeviceMsg::Brightness`). A worker thread applies those values to the
//! Windows master volume and the laptop panel, and forwards host changes back to the phone with
//! `ControlMsg::SetVolume` / `ControlMsg::SetBrightness`. Values travel as per mille (`0..=1000`).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use miravryn_protocol::{ControlMsg, DeviceMsg};
use tracing::{debug, trace, warn};

use super::brightness::BrightnessKeyDedup;
use super::channel::ControlSender;

const POLL_INTERVAL: Duration = Duration::from_millis(100);
/// Smallest change (per mille) treated as a real change rather than rounding noise.
const TOLERANCE_PERMILLE: u16 = 15;
/// The laptop panel never goes below this brightness because of a dim phone (percent).
const MIN_HOST_BRIGHTNESS_PERCENT: u8 = 10;
/// After the host was changed by us, readings are re-baselined silently for this long. Panel
/// brightness takes a moment to settle and must not be mistaken for a user change.
const HOST_QUIET_PERIOD: Duration = Duration::from_millis(1500);
const NONE: i32 = -1;

/// Latest values reported by the phone, handed from the control-channel callback to the worker.
#[derive(Debug)]
pub struct PhoneLevels {
    volume: AtomicI32,
    brightness: AtomicI32,
}

impl Default for PhoneLevels {
    fn default() -> Self {
        Self {
            volume: AtomicI32::new(NONE),
            brightness: AtomicI32::new(NONE),
        }
    }
}

impl PhoneLevels {
    pub fn new() -> Self {
        Self::default()
    }

    /// Records a phone report. Other device messages are ignored.
    pub fn handle_device_msg(&self, msg: &DeviceMsg) {
        match msg {
            DeviceMsg::Volume { permille } => {
                self.volume.store(i32::from(*permille), Ordering::Release);
            }
            DeviceMsg::Brightness { permille } => {
                self.brightness
                    .store(i32::from(*permille), Ordering::Release);
            }
            _ => {}
        }
    }

    fn take_volume(&self) -> Option<u16> {
        take(&self.volume)
    }

    fn take_brightness(&self) -> Option<u16> {
        take(&self.brightness)
    }
}

fn take(slot: &AtomicI32) -> Option<u16> {
    let v = slot.swap(NONE, Ordering::AcqRel);
    u16::try_from(v).ok()
}

/// Decides when a value is a real change and breaks the echo loop between phone and host.
#[derive(Debug, Default)]
pub struct LevelTracker {
    last: Option<u16>,
    quiet_until: Option<Instant>,
}

impl LevelTracker {
    /// Feeds a host reading. Returns the value to send to the phone if the user changed it.
    /// The first reading only establishes a baseline.
    pub fn host_changed(&mut self, current: u16, now: Instant) -> Option<u16> {
        if self.quiet_until.is_some_and(|until| now < until) {
            // The host is still settling after a change we made; follow it without reporting.
            self.last = Some(current);
            return None;
        }
        match self.last {
            None => {
                self.last = Some(current);
                None
            }
            Some(last) if current.abs_diff(last) >= TOLERANCE_PERMILLE => {
                self.last = Some(current);
                Some(current)
            }
            Some(_) => None,
        }
    }

    /// Feeds a phone report. Returns the value to apply to the host, if it differs.
    pub fn phone_changed(&mut self, reported: u16) -> Option<u16> {
        match self.last {
            Some(last) if reported.abs_diff(last) < TOLERANCE_PERMILLE => None,
            _ => Some(reported),
        }
    }

    /// Records what the host actually reads after a value was applied, so the change is not
    /// sent back to the phone.
    pub fn settle(&mut self, actual: u16) {
        self.last = Some(actual);
    }

    /// Starts the quiet period after the host was changed on behalf of the phone.
    pub fn begin_quiet(&mut self, now: Instant) {
        self.quiet_until = Some(now + HOST_QUIET_PERIOD);
    }
}

trait HostLevel {
    fn get(&mut self) -> Option<u16>;
    fn set(&mut self, permille: u16) -> bool;
}

#[cfg(windows)]
mod win_volume {
    use super::HostLevel;
    use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
    use windows::Win32::Media::Audio::{
        IMMDeviceEnumerator, MMDeviceEnumerator, eConsole, eRender,
    };
    use windows::Win32::System::Com::{
        CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
    };

    pub(super) struct MasterVolume {
        endpoint: Option<IAudioEndpointVolume>,
        refresh_in: u32,
    }

    impl MasterVolume {
        pub(super) fn new() -> Option<Self> {
            // Must run on the thread that later uses the interface.
            let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            let mut volume = Self {
                endpoint: None,
                refresh_in: 0,
            };
            volume.acquire();
            volume.endpoint.as_ref()?;
            Some(volume)
        }

        fn acquire(&mut self) {
            self.endpoint = unsafe {
                CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL)
                    .and_then(|e| e.GetDefaultAudioEndpoint(eRender, eConsole))
                    .and_then(|d| d.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None))
                    .ok()
            };
            // Re-resolve the default output every ~2 s so a device switch is followed.
            self.refresh_in = 20;
        }

        fn endpoint(&mut self) -> Option<&IAudioEndpointVolume> {
            if self.endpoint.is_none() || self.refresh_in == 0 {
                self.acquire();
            }
            self.refresh_in = self.refresh_in.saturating_sub(1);
            self.endpoint.as_ref()
        }
    }

    impl HostLevel for MasterVolume {
        fn get(&mut self) -> Option<u16> {
            let scalar = unsafe { self.endpoint()?.GetMasterVolumeLevelScalar().ok()? };
            Some((scalar.clamp(0.0, 1.0) * 1000.0).round() as u16)
        }

        fn set(&mut self, permille: u16) -> bool {
            let scalar = f32::from(permille.min(1000)) / 1000.0;
            match self.endpoint() {
                Some(ep) => unsafe {
                    ep.SetMasterVolumeLevelScalar(scalar, std::ptr::null())
                        .is_ok()
                },
                None => false,
            }
        }
    }

    impl Drop for MasterVolume {
        fn drop(&mut self) {
            self.endpoint = None;
            unsafe { CoUninitialize() };
        }
    }
}

#[cfg(windows)]
mod win_brightness {
    use super::{HostLevel, MIN_HOST_BRIGHTNESS_PERCENT};
    use crate::control::brightness::win_lcd::LcdDevice;

    pub(super) struct PanelBrightness(LcdDevice);

    impl PanelBrightness {
        pub(super) fn new() -> Option<Self> {
            let lcd = LcdDevice::open_rw().or_else(LcdDevice::open)?;
            lcd.query()?;
            Some(Self(lcd))
        }
    }

    impl HostLevel for PanelBrightness {
        fn get(&mut self) -> Option<u16> {
            self.0.query().map(|(percent, _)| u16::from(percent) * 10)
        }

        fn set(&mut self, permille: u16) -> bool {
            let percent = ((permille.min(1000) + 5) / 10) as u8;
            self.0.set_percent(percent.max(MIN_HOST_BRIGHTNESS_PERCENT))
        }
    }
}

/// Background worker that keeps host and phone levels in sync.
pub struct LevelSyncWorker {
    local_stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl std::fmt::Debug for LevelSyncWorker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LevelSyncWorker")
            .field("active", &self.thread.is_some())
            .finish()
    }
}

impl LevelSyncWorker {
    /// Starts the worker. Returns `None` when neither enabled backend is available.
    pub fn spawn(
        sender: ControlSender,
        stop_flag: Arc<AtomicBool>,
        phone: Arc<PhoneLevels>,
        dedup: Option<Arc<BrightnessKeyDedup>>,
        sync_volume: bool,
        sync_brightness: bool,
    ) -> Option<Self> {
        #[cfg(not(windows))]
        {
            let _ = (
                sender,
                stop_flag,
                phone,
                dedup,
                sync_volume,
                sync_brightness,
            );
            None
        }

        #[cfg(windows)]
        {
            if !sync_volume && !sync_brightness {
                return None;
            }
            let local_stop = Arc::new(AtomicBool::new(false));
            let local_stop_c = local_stop.clone();
            let thread = std::thread::Builder::new()
                .name("miravryn-level-sync".to_owned())
                .spawn(move || {
                    let mut volume: Option<Box<dyn HostLevel>> = if sync_volume {
                        win_volume::MasterVolume::new().map(|v| Box::new(v) as Box<dyn HostLevel>)
                    } else {
                        None
                    };
                    let mut brightness: Option<Box<dyn HostLevel>> = if sync_brightness {
                        win_brightness::PanelBrightness::new()
                            .map(|v| Box::new(v) as Box<dyn HostLevel>)
                    } else {
                        None
                    };
                    debug!(
                        "Level sync active (volume={}, brightness={})",
                        volume.is_some(),
                        brightness.is_some()
                    );
                    let mut volume_track = LevelTracker::default();
                    let mut brightness_track = LevelTracker::default();

                    while !local_stop_c.load(Ordering::Acquire)
                        && !stop_flag.load(Ordering::Acquire)
                    {
                        if let Some(host) = volume.as_mut() {
                            step(
                                host.as_mut(),
                                &mut volume_track,
                                phone.take_volume(),
                                false,
                                |p| ControlMsg::SetVolume { permille: p },
                                &sender,
                            );
                        }
                        if let Some(host) = brightness.as_mut() {
                            let keys_active = dedup
                                .as_ref()
                                .is_some_and(|d| d.is_recent(Duration::from_millis(300)));
                            step(
                                host.as_mut(),
                                &mut brightness_track,
                                phone.take_brightness(),
                                keys_active,
                                |p| ControlMsg::SetBrightness { permille: p },
                                &sender,
                            );
                        }
                        std::thread::sleep(POLL_INTERVAL);
                    }
                });
            match thread {
                Ok(handle) => Some(Self {
                    local_stop,
                    thread: Some(handle),
                }),
                Err(e) => {
                    warn!("Failed to spawn level sync thread: {e}");
                    None
                }
            }
        }
    }

    pub fn shutdown(mut self) {
        self.stop();
    }

    fn stop(&mut self) {
        self.local_stop.store(true, Ordering::Release);
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for LevelSyncWorker {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(windows)]
fn step(
    host: &mut dyn HostLevel,
    track: &mut LevelTracker,
    phone_value: Option<u16>,
    suppress_host: bool,
    make_msg: impl Fn(u16) -> ControlMsg,
    sender: &ControlSender,
) {
    if let Some(reported) = phone_value
        && let Some(target) = track.phone_changed(reported)
    {
        if host.set(target) {
            if let Some(actual) = host.get() {
                track.settle(actual);
            }
            track.begin_quiet(Instant::now());
            trace!("Applied phone level {target}/1000 to host");
        } else {
            debug!("Host rejected level {target}/1000");
        }
        return;
    }
    let Some(current) = host.get() else {
        return;
    };
    if suppress_host {
        // A keyboard brightness key is already forwarded to the phone as a key event.
        track.settle(current);
        return;
    }
    if let Some(changed) = track.host_changed(current, Instant::now()) {
        trace!("Host level changed to {changed}/1000, sending to phone");
        let _ = sender.send_priority(make_msg(changed));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_host_reading_is_only_a_baseline() {
        let mut t = LevelTracker::default();
        let now = Instant::now();
        assert_eq!(t.host_changed(400, now), None);
        assert_eq!(t.host_changed(405, now), None);
        assert_eq!(t.host_changed(500, now), Some(500));
    }

    #[test]
    fn phone_value_is_always_applied_before_baseline() {
        let mut t = LevelTracker::default();
        assert_eq!(t.phone_changed(800), Some(800));
    }

    #[test]
    fn applied_phone_value_is_not_echoed_back() {
        let mut t = LevelTracker::default();
        assert_eq!(t.phone_changed(533), Some(533));
        // Host rounds the value to its own step; the readback becomes the baseline.
        t.settle(530);
        let now = Instant::now();
        assert_eq!(t.host_changed(530, now), None);
        assert_eq!(t.host_changed(533, now), None);
    }

    #[test]
    fn host_settling_after_our_change_is_not_reported() {
        let mut t = LevelTracker::default();
        let start = Instant::now();
        t.settle(200); // stale readback right after the host was set
        t.begin_quiet(start);
        // The panel then settles on the real value inside the quiet period.
        assert_eq!(
            t.host_changed(100, start + Duration::from_millis(300)),
            None
        );
        // Afterwards the settled value is the baseline, so nothing is reported...
        let later = start + HOST_QUIET_PERIOD + Duration::from_millis(1);
        assert_eq!(t.host_changed(100, later), None);
        // ...but a genuine user change after the quiet period is.
        assert_eq!(t.host_changed(400, later), Some(400));
    }

    #[test]
    fn small_phone_jitter_is_ignored_and_real_change_applies() {
        let mut t = LevelTracker::default();
        t.settle(500);
        assert_eq!(t.phone_changed(510), None);
        assert_eq!(t.phone_changed(600), Some(600));
    }

    #[test]
    fn phone_levels_keep_only_the_latest_value_and_consume_it() {
        let levels = PhoneLevels::new();
        levels.handle_device_msg(&DeviceMsg::Volume { permille: 100 });
        levels.handle_device_msg(&DeviceMsg::Volume { permille: 300 });
        levels.handle_device_msg(&DeviceMsg::Brightness { permille: 900 });
        levels.handle_device_msg(&DeviceMsg::AckClipboard { sequence: 1 });
        assert_eq!(levels.take_volume(), Some(300));
        assert_eq!(levels.take_volume(), None);
        assert_eq!(levels.take_brightness(), Some(900));
    }
}
