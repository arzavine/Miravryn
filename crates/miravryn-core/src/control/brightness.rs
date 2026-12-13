use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use miravryn_protocol::ControlMsg;
use tracing::{debug, trace, warn};

use super::channel::ControlSender;
use super::keycodes::{
    AKEY_EVENT_ACTION_DOWN, AKEY_EVENT_ACTION_UP, AKEYCODE_BRIGHTNESS_DOWN, AKEYCODE_BRIGHTNESS_UP,
};

const STEP_PERCENT: i32 = 10;
const DISCRETE_SNAP_MIN: i32 = 5;
const MAX_STEPS_PER_TICK: i32 = 10;

/// Maps host display brightness percentage updates (`0..=100`) to discrete
/// Android `AKEYCODE_BRIGHTNESS_UP`/`DOWN` step counts.
#[derive(Debug)]
pub struct BrightnessDeltaMapper {
    anchor: i32,
    last_raw: i32,
    last_policy: u8,
}

impl BrightnessDeltaMapper {
    pub fn new(initial_level: u8, initial_policy: u8) -> Self {
        let level = i32::from(initial_level.min(100));
        Self {
            anchor: level,
            last_raw: level,
            last_policy: initial_policy,
        }
    }

    pub fn resync(&mut self, level: u8, policy: u8) {
        let clamped = i32::from(level.min(100));
        self.anchor = clamped;
        self.last_raw = clamped;
        self.last_policy = policy;
    }

    /// Feeds a new host `(level, policy)` reading and returns a signed Android
    /// brightness step count (`> 0` up, `< 0` down, `0` no change).
    pub fn update(&mut self, level: u8, policy: u8) -> i32 {
        let cur = i32::from(level.min(100));
        if policy != self.last_policy {
            self.resync(level, policy);
            return 0;
        }

        let raw_delta = cur - self.last_raw;
        if raw_delta == 0 {
            return 0;
        }

        let diff = cur - self.anchor;
        let mut steps = diff / STEP_PERCENT;
        if steps != 0 {
            self.anchor = (self.anchor + steps * STEP_PERCENT).clamp(0, 100);
        } else if raw_delta.abs() >= DISCRETE_SNAP_MIN
            && diff.abs() >= DISCRETE_SNAP_MIN
            && raw_delta.signum() == diff.signum()
        {
            steps = diff.signum();
            self.anchor = cur;
        } else if cur == 0 && self.last_raw > 0 {
            steps = -1;
            self.anchor = 0;
        } else if cur == 100 && self.last_raw < 100 {
            steps = 1;
            self.anchor = 100;
        }

        self.last_raw = cur;
        steps.clamp(-MAX_STEPS_PER_TICK, MAX_STEPS_PER_TICK)
    }
}

fn monotonic_ms() -> u64 {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    let epoch = EPOCH.get_or_init(Instant::now);
    // Reserve `0` for "never recorded".
    (epoch.elapsed().as_millis() as u64).saturating_add(1)
}

/// Coordinates deduplication when a keyboard emits `NamedKey::Brightness*`
/// AND also adjusts Windows panel brightness at the driver level.
#[derive(Debug, Default)]
pub struct BrightnessKeyDedup {
    last_key_ms: AtomicU64,
}

impl BrightnessKeyDedup {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn mark_key_event(&self) {
        self.last_key_ms.store(monotonic_ms(), Ordering::Release);
    }

    pub fn is_recent(&self, window: Duration) -> bool {
        let prev = self.last_key_ms.load(Ordering::Acquire);
        if prev == 0 {
            return false;
        }
        let now = monotonic_ms();
        let elapsed_ms = now.saturating_sub(prev);
        u128::from(elapsed_ms) <= window.as_millis()
    }
}

#[cfg(windows)]
pub(crate) mod win_lcd {
    use core::ffi::c_void;
    use core::mem::size_of;

    const GENERIC_READ: u32 = 0x8000_0000;
    const GENERIC_WRITE: u32 = 0x4000_0000;
    const FILE_SHARE_READ: u32 = 1;
    const FILE_SHARE_WRITE: u32 = 2;
    const OPEN_EXISTING: u32 = 3;
    const INVALID_HANDLE_VALUE: isize = -1isize;
    const IOCTL_VIDEO_QUERY_DISPLAY_BRIGHTNESS: u32 = 0x0023_0498;
    const IOCTL_VIDEO_SET_DISPLAY_BRIGHTNESS: u32 = 0x0023_049C;
    const DISPLAYPOLICY_BOTH: u8 = 3;
    const DISPLAYPOLICY_AC: u8 = 1;
    const DISPLAYPOLICY_DC: u8 = 2;

    #[repr(C)]
    #[derive(Default)]
    struct DisplayBrightness {
        display_policy: u8,
        ac_brightness: u8,
        dc_brightness: u8,
    }

    #[repr(C)]
    #[derive(Default)]
    struct SystemPowerStatus {
        ac_line_status: u8,
        battery_flag: u8,
        battery_life_percent: u8,
        system_status_flag: u8,
        battery_life_time: u32,
        battery_full_life_time: u32,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateFileW(
            lp_file_name: *const u16,
            dw_desired_access: u32,
            dw_share_mode: u32,
            lp_security_attributes: *const c_void,
            dw_creation_disposition: u32,
            dw_flags_and_attributes: u32,
            h_template_file: isize,
        ) -> isize;
        fn DeviceIoControl(
            h_device: isize,
            dw_io_control_code: u32,
            lp_in_buffer: *const c_void,
            n_in_buffer_size: u32,
            lp_out_buffer: *mut c_void,
            n_out_buffer_size: u32,
            lp_bytes_returned: *mut u32,
            lp_overlapped: *mut c_void,
        ) -> i32;
        fn CloseHandle(h_object: isize) -> i32;
        fn GetSystemPowerStatus(lp_system_power_status: *mut SystemPowerStatus) -> i32;
    }

    pub(crate) struct LcdDevice(isize);

    impl LcdDevice {
        pub(crate) fn open() -> Option<Self> {
            Self::open_with(GENERIC_READ)
        }

        /// Opens the panel for reading and changing brightness.
        pub(crate) fn open_rw() -> Option<Self> {
            Self::open_with(GENERIC_READ | GENERIC_WRITE)
        }

        fn open_with(access: u32) -> Option<Self> {
            // "\\.\LCD\0" UTF-16
            const LCD_PATH: [u16; 8] = [
                b'\\' as u16,
                b'\\' as u16,
                b'.' as u16,
                b'\\' as u16,
                b'L' as u16,
                b'C' as u16,
                b'D' as u16,
                0,
            ];
            let handle = unsafe {
                CreateFileW(
                    LCD_PATH.as_ptr(),
                    access,
                    FILE_SHARE_READ | FILE_SHARE_WRITE,
                    core::ptr::null(),
                    OPEN_EXISTING,
                    0,
                    0,
                )
            };
            if handle == 0 || handle == INVALID_HANDLE_VALUE {
                None
            } else {
                Some(Self(handle))
            }
        }

        /// Sets AC and DC brightness to `percent` (`0..=100`).
        pub(crate) fn set_percent(&self, percent: u8) -> bool {
            let db = DisplayBrightness {
                display_policy: DISPLAYPOLICY_BOTH,
                ac_brightness: percent.min(100),
                dc_brightness: percent.min(100),
            };
            let mut bytes_returned = 0u32;
            let ok = unsafe {
                DeviceIoControl(
                    self.0,
                    IOCTL_VIDEO_SET_DISPLAY_BRIGHTNESS,
                    (&db as *const DisplayBrightness).cast::<c_void>(),
                    size_of::<DisplayBrightness>() as u32,
                    core::ptr::null_mut(),
                    0,
                    &mut bytes_returned,
                    core::ptr::null_mut(),
                )
            };
            ok != 0
        }

        pub(crate) fn query(&self) -> Option<(u8, u8)> {
            let mut db = DisplayBrightness::default();
            let mut bytes_returned = 0u32;
            let ok = unsafe {
                DeviceIoControl(
                    self.0,
                    IOCTL_VIDEO_QUERY_DISPLAY_BRIGHTNESS,
                    core::ptr::null(),
                    0,
                    (&mut db as *mut DisplayBrightness).cast::<c_void>(),
                    size_of::<DisplayBrightness>() as u32,
                    &mut bytes_returned,
                    core::ptr::null_mut(),
                )
            };
            if ok == 0 || (bytes_returned as usize) < size_of::<DisplayBrightness>() {
                return None;
            }

            let resolved = match db.display_policy {
                DISPLAYPOLICY_AC => (db.ac_brightness, DISPLAYPOLICY_AC),
                DISPLAYPOLICY_DC => (db.dc_brightness, DISPLAYPOLICY_DC),
                _ => {
                    let mut pwr = SystemPowerStatus::default();
                    let pwr_ok = unsafe { GetSystemPowerStatus(&mut pwr) };
                    if pwr_ok != 0 && pwr.ac_line_status == 0 {
                        (db.dc_brightness, DISPLAYPOLICY_DC)
                    } else {
                        (db.ac_brightness, DISPLAYPOLICY_AC)
                    }
                }
            };
            Some(resolved)
        }
    }

    impl Drop for LcdDevice {
        fn drop(&mut self) {
            if self.0 != 0 && self.0 != INVALID_HANDLE_VALUE {
                unsafe {
                    let _ = CloseHandle(self.0);
                }
            }
        }
    }
}

/// Watches Windows internal display brightness (`\\.\LCD`) and mirrors step
/// changes onto the connected Android device over the existing control channel.
pub struct HostBrightnessMonitor {
    local_stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl std::fmt::Debug for HostBrightnessMonitor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HostBrightnessMonitor")
            .field("active", &self.thread.is_some())
            .finish()
    }
}

impl HostBrightnessMonitor {
    pub fn spawn(
        sender: ControlSender,
        stop_flag: Arc<AtomicBool>,
        dedup: Arc<BrightnessKeyDedup>,
    ) -> Option<Self> {
        #[cfg(not(windows))]
        {
            let _ = (sender, stop_flag, dedup);
            None
        }

        #[cfg(windows)]
        {
            let lcd = match win_lcd::LcdDevice::open() {
                Some(dev) => dev,
                None => {
                    debug!(
                        "Host LCD brightness interface (\\\\.\\LCD) unavailable; skipping brightness sync"
                    );
                    return None;
                }
            };
            let Some((init_level, init_policy)) = lcd.query() else {
                debug!("Initial host LCD brightness query failed; skipping brightness sync");
                return None;
            };
            debug!(
                "Host brightness sync active (initial_level={}%, policy={})",
                init_level, init_policy
            );

            let local_stop = Arc::new(AtomicBool::new(false));
            let local_stop_c = local_stop.clone();
            let thread = match std::thread::Builder::new()
                .name("miravryn-brightness-sync".to_owned())
                .spawn(move || {
                    let mut mapper = BrightnessDeltaMapper::new(init_level, init_policy);
                    while !local_stop_c.load(Ordering::Acquire)
                        && !stop_flag.load(Ordering::Acquire)
                    {
                        for _ in 0..3 {
                            if local_stop_c.load(Ordering::Acquire)
                                || stop_flag.load(Ordering::Acquire)
                            {
                                return;
                            }
                            std::thread::sleep(Duration::from_millis(25));
                        }
                        let Some((level, policy)) = lcd.query() else {
                            continue;
                        };
                        if dedup.is_recent(Duration::from_millis(300)) {
                            mapper.resync(level, policy);
                            continue;
                        }
                        let steps = mapper.update(level, policy);
                        if steps != 0 {
                            let keycode = if steps > 0 {
                                AKEYCODE_BRIGHTNESS_UP
                            } else {
                                AKEYCODE_BRIGHTNESS_DOWN
                            };
                            trace!(
                                "Host brightness changed ({}%, policy={}) -> {} step(s) (keycode={})",
                                level, policy, steps, keycode
                            );
                            for _ in 0..steps.abs() {
                                if !sender.send_priority(ControlMsg::InjectKeycode {
                                    action: AKEY_EVENT_ACTION_DOWN,
                                    keycode,
                                    repeat: 0,
                                    metastate: 0,
                                }) {
                                    return;
                                }
                                if !sender.send_priority(ControlMsg::InjectKeycode {
                                    action: AKEY_EVENT_ACTION_UP,
                                    keycode,
                                    repeat: 0,
                                    metastate: 0,
                                }) {
                                    return;
                                }
                            }
                        }
                    }
                }) {
                Ok(h) => h,
                Err(e) => {
                    warn!("Failed to spawn host brightness monitor thread: {e}");
                    return None;
                }
            };

            Some(Self {
                local_stop,
                thread: Some(thread),
            })
        }
    }

    pub fn shutdown(mut self) {
        self.local_stop.store(true, Ordering::Release);
        if let Some(h) = self.thread.take() {
            let _ = h.join();
        }
    }
}

impl Drop for HostBrightnessMonitor {
    fn drop(&mut self) {
        self.local_stop.store(true, Ordering::Release);
        if let Some(h) = self.thread.take() {
            let _ = h.join();
        }
    }
}
