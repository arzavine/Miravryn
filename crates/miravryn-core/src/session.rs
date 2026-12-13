use std::io::{BufRead, BufReader, Read};
use std::net::{Ipv4Addr, Shutdown, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

fn profile_enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("MIRAVRYN_PROFILE").is_some())
}

use miravryn_adb::{
    AdbCliFallback, AdbClient, AdbDeviceInfo, AdbError, AdbTransportKind, OwnedTunnel,
    TunnelDirection, TunnelSpec,
};
use miravryn_media::recorder::Recorder;
use miravryn_media::{
    ActiveDecodePath, DecoderTelemetry, FfmpegValidationReport, FrameSlot, HwDecMode, MediaError,
    SharedD3d11Device, SharedD3d12Device, VideoDecoder, VideoDemuxer, VideoPacketQueue,
    VideoQueueItem, VideoRegulator, VideoStreamInit, probe_ffmpeg_runtime,
};
use miravryn_protocol::{
    ControlMsg, DEVICE_NAME_FIELD_LEN, DeviceMeta, PROTOCOL_COMPAT_VERSION, Scid, VideoCodec,
    validate_server_arg,
};
use miravryn_render::{
    EventLoopProxy, InputEventCallback, PresenterConfig, RenderDriverPref, RenderEvent, RenderTier,
    SharedDeviceArg, WindowConfig, run_mirroring_window_with_input,
};
use tracing::{debug, info, warn};

use crate::aoa::AoaWorker;
use crate::audio_session::{self, SessionAudioStats};
use crate::config::{SessionAction, ValidatedConfig};
use crate::control::MouseMode;
use crate::control::gamepad::GamepadWorker;
use crate::control::hid::{self, HidSink};
use crate::control::{
    BrightnessKeyDedup, ClipboardManager, ControlChannelHandle, FileDropWorker,
    HostBrightnessMonitor, InputConfig, InputManager, KeyboardMode, LevelSyncWorker, PhoneLevels,
};
use crate::error::MiravrynError;
use crate::logging::redact_serial;
use crate::server_locator::resolve_server_jar;

pub const REMOTE_SERVER_JAR_PATH: &str = "/data/local/tmp/miravryn-server.jar";

#[derive(Default)]
struct ActiveSignalTarget {
    stop_flag: Option<Arc<AtomicBool>>,
    intentional_stop: Option<Arc<AtomicBool>>,
    video_cancel: Option<TcpStream>,
    audio_cancel: Option<TcpStream>,
    window_proxy: Option<EventLoopProxy<RenderEvent>>,
}

static GLOBAL_SIGNAL_TARGET: OnceLock<Mutex<ActiveSignalTarget>> = OnceLock::new();
static CTRLC_INSTALLED: OnceLock<()> = OnceLock::new();

fn signal_target_mutex() -> &'static Mutex<ActiveSignalTarget> {
    GLOBAL_SIGNAL_TARGET.get_or_init(|| Mutex::new(ActiveSignalTarget::default()))
}

fn ensure_ctrlc_installed() {
    CTRLC_INSTALLED.get_or_init(|| {
        let _ = ctrlc::set_handler(request_session_stop);
    });
}

/// Requests the same orderly teardown used for an interactive interrupt.
pub fn request_session_stop() {
    if let Ok(target) = signal_target_mutex().lock() {
        for flag in [&target.intentional_stop, &target.stop_flag]
            .into_iter()
            .flatten()
        {
            flag.store(true, Ordering::Release);
        }
        for socket in [&target.video_cancel, &target.audio_cancel]
            .into_iter()
            .flatten()
        {
            let _ = socket.shutdown(Shutdown::Both);
        }
        if let Some(proxy) = &target.window_proxy {
            let _ = proxy.send_event(RenderEvent::Shutdown);
        }
    }
}

/// Sends a presentation action to a running Live Surface.
pub fn request_window_action(
    action: miravryn_render::WindowControlAction,
) -> Option<miravryn_render::WindowPresentation> {
    let proxy = signal_target_mutex().lock().ok()?.window_proxy.clone()?;
    let (send, receive) = std::sync::mpsc::channel();
    proxy
        .send_event(RenderEvent::WindowAction(action, send))
        .ok()?;
    receive.recv_timeout(Duration::from_secs(1)).ok()
}

struct ActiveSignalGuard;

impl Drop for ActiveSignalGuard {
    fn drop(&mut self) {
        if let Ok(mut guard) = signal_target_mutex().lock() {
            *guard = ActiveSignalTarget::default();
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionState {
    Idle,
    Discovering,
    Deploying,
    Running,
    CleaningUp,
    Terminated,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TunnelProbeMode {
    Reverse,
    Forward,
}

#[derive(Debug, Clone)]
pub struct BootstrapProbeResult {
    pub tunnel_direction: TunnelProbeMode,
    pub device_meta: DeviceMeta,
    pub server_log: String,
    pub elapsed: Duration,
}

#[derive(Debug, Clone)]
pub struct EnumerationOutput {
    pub device: AdbDeviceInfo,
    pub raw_output: String,
    pub server_elapsed: Duration,
    pub push_elapsed: Duration,
}

#[derive(Debug, Clone)]
pub struct VideoSessionSummary {
    pub device_name: String,
    pub codec: Option<VideoCodec>,
    pub audio: SessionAudioStats,
    pub initial_size: (u32, u32),
    pub tunnel_direction: TunnelProbeMode,
    pub frames_decoded: u64,
    pub frames_presented: u64,
    pub frames_skipped: u64,
    pub packets_received: u64,
    pub active_decode_path: Option<ActiveDecodePath>,
    pub active_render_tier: Option<RenderTier>,
    pub adapter_name: Option<String>,
    pub startup_to_first_frame_ms: Option<u64>,
    pub avg_fps: Option<f64>,
    pub control_enabled: bool,
    pub control_msgs_sent: u64,
    pub device_msgs_received: u64,
    pub files_dropped: u64,
}

/// Public session controller shared between CLI and future GUI (`Phase 08`).
#[derive(Debug)]
pub struct EngineHandle {
    adb: AdbClient,
    fallback: AdbCliFallback,
    state: SessionState,
}

impl Default for EngineHandle {
    fn default() -> Self {
        Self::new(
            AdbClient::with_default_endpoint(),
            AdbCliFallback::resolve(),
        )
    }
}

impl EngineHandle {
    pub fn new(adb: AdbClient, fallback: AdbCliFallback) -> Self {
        Self {
            adb,
            fallback,
            state: SessionState::Idle,
        }
    }

    pub fn state(&self) -> SessionState {
        self.state
    }

    /// Ensures the local ADB server is listening on `127.0.0.1:5037`, invoking `adb start-server`
    /// only if the native TCP check fails.
    pub fn ensure_adb_daemon_ready(&self) -> Result<(), MiravrynError> {
        if self.adb.host_version().is_ok() {
            return Ok(());
        }
        info!(
            "ADB daemon not running on {}; invoking fallback `adb start-server`",
            self.adb.endpoint_string()
        );
        self.fallback.start_server()?;
        self.adb.host_version()?;
        Ok(())
    }

    pub fn discover_target(
        &mut self,
        cfg: &ValidatedConfig,
    ) -> Result<AdbDeviceInfo, MiravrynError> {
        self.state = SessionState::Discovering;
        if let Err(e) = self.ensure_adb_daemon_ready() {
            self.state = SessionState::Error;
            return Err(e);
        }
        let selected = if let Some(request) = &cfg.runtime.tcpip {
            self.connect_tcpip(request, &cfg.selector)
        } else {
            self.adb
                .select_target(&cfg.selector)
                .map_err(MiravrynError::from)
        };
        match selected {
            Ok(dev) => {
                debug!(
                    "Selected target device {} (model={:?})",
                    redact_serial(&dev.serial),
                    dev.model
                );
                Ok(dev)
            }
            Err(e) => {
                self.state = SessionState::Error;
                Err(e)
            }
        }
    }

    /// Enumerates ready and unready devices for frontends using the same ADB client.
    pub fn list_devices(&self) -> Result<Vec<AdbDeviceInfo>, MiravrynError> {
        self.ensure_adb_daemon_ready()?;
        Ok(self.adb.list_devices()?)
    }

    fn connect_tcpip(
        &self,
        request: &str,
        selector: &miravryn_adb::DeviceSelector,
    ) -> Result<AdbDeviceInfo, MiravrynError> {
        use miravryn_adb::DeviceSelector;
        let mut force = false;
        let address = if request.is_empty() {
            let device = self.adb.select_target(selector)?;
            if device.transport_kind == miravryn_adb::AdbTransportKind::TcpIp {
                return Ok(device);
            }
            let route = self.adb.shell(&device.serial, "ip -4 route get 1.1.1.1")?;
            let mut words = route.split_whitespace();
            let ip = words
                .find(|word| *word == "src")
                .and_then(|_| words.next())
                .and_then(|address| address.parse::<Ipv4Addr>().ok())
                .ok_or_else(|| {
                    MiravrynError::Config(
                        "could not determine the selected device's IPv4 address".into(),
                    )
                })?;
            let port = self
                .adb
                .shell(&device.serial, "getprop service.adb.tcp.port")?
                .trim()
                .parse::<u16>()
                .ok()
                .filter(|port| *port != 0);
            if port.is_none() {
                self.adb.enable_tcpip(&device.serial, 5555)?;
            }
            format!("{ip}:{}", port.unwrap_or(5555))
        } else {
            force = request.starts_with('+');
            normalize_tcpip_address(request.trim_start_matches('+'))?
        };
        if force {
            self.adb.disconnect_device(&address)?;
        }

        let selector = DeviceSelector::Serial(address.clone());
        let attempts = if request.is_empty() { 8 } else { 1 };
        for attempt in 0..attempts {
            let reply = self.adb.connect_device(&address)?;
            if let Ok(device) = self.adb.select_target(&selector) {
                return Ok(device);
            }
            if attempt + 1 == attempts {
                return Err(AdbError::DaemonFail(reply).into());
            }
            std::thread::sleep(Duration::from_millis(300));
        }
        unreachable!()
    }

    pub fn deploy_server_jar(
        &mut self,
        serial: &str,
        jar_path: &Path,
    ) -> Result<Duration, MiravrynError> {
        self.state = SessionState::Deploying;
        let start = Instant::now();
        let bytes = std::fs::read(jar_path).map_err(|e| {
            self.state = SessionState::Error;
            MiravrynError::ServerArtifactMissing(format!("cannot read {}: {e}", jar_path.display()))
        })?;
        self.adb
            .push_bytes(serial, REMOTE_SERVER_JAR_PATH, &bytes)
            .map_err(|e| {
                self.state = SessionState::Error;
                MiravrynError::Adb(e)
            })?;
        Ok(start.elapsed())
    }

    pub fn run_enumeration(
        &mut self,
        cfg: &ValidatedConfig,
        list_encoders: bool,
        list_displays: bool,
    ) -> Result<EnumerationOutput, MiravrynError> {
        let jar_path = resolve_server_jar(cfg.server_path_override.as_ref())?;
        let device = self.discover_target(cfg)?;
        let push_elapsed = self.deploy_server_jar(&device.serial, &jar_path)?;

        let mut args = vec![
            PROTOCOL_COMPAT_VERSION.to_owned(),
            format!("log_level={}", cfg.verbosity.as_server_arg()),
            format!("cleanup={}", cfg.cleanup),
        ];
        args.extend(cfg.advanced.enumeration.iter().cloned());
        if list_encoders {
            args.push("list_encoders=true".to_owned());
        }
        if list_displays {
            args.push("list_displays=true".to_owned());
        }

        let cmd = build_app_process_command(&args)?;
        self.state = SessionState::Running;
        let run_start = Instant::now();
        let res = self.adb.shell(&device.serial, &cmd);
        let server_elapsed = run_start.elapsed();
        self.state = SessionState::CleaningUp;

        match res {
            Ok(raw_output) => {
                self.state = SessionState::Terminated;
                Ok(EnumerationOutput {
                    device,
                    raw_output,
                    server_elapsed,
                    push_elapsed,
                })
            }
            Err(e) => {
                self.state = SessionState::Error;
                Err(MiravrynError::Adb(e))
            }
        }
    }

    /// Executes an end-to-end ADB tunnel bootstrap probe (`bootstrap_probe=true`):
    /// reverse/forward tunnel -> 1B forward dummy byte -> 64B `DeviceMeta` -> cleanup.
    pub fn run_bootstrap_probe(
        &mut self,
        cfg: &ValidatedConfig,
        prefer_reverse: bool,
    ) -> Result<BootstrapProbeResult, MiravrynError> {
        let jar_path = resolve_server_jar(cfg.server_path_override.as_ref())?;
        let device = self.discover_target(cfg)?;
        let _push_elapsed = self.deploy_server_jar(&device.serial, &jar_path)?;

        let scid = Scid::new(generate_scid_31bit())?;
        let mut tunnel = OwnedTunnel::open(
            self.adb.clone(),
            TunnelSpec {
                serial: device.serial.clone(),
                scid,
                port_range: cfg.port_range.clone(),
                prefer_reverse,
            },
        )?;

        let direction = match tunnel.direction() {
            TunnelDirection::Reverse => TunnelProbeMode::Reverse,
            TunnelDirection::Forward => TunnelProbeMode::Forward,
        };
        let tunnel_forward = direction == TunnelProbeMode::Forward;

        let args = vec![
            PROTOCOL_COMPAT_VERSION.to_owned(),
            format!("scid={}", scid.as_server_arg()),
            format!("tunnel_forward={tunnel_forward}"),
            format!("cleanup={}", cfg.cleanup),
            format!("log_level={}", cfg.verbosity.as_server_arg()),
            "send_dummy_byte=true".to_owned(),
            "bootstrap_probe=true".to_owned(),
        ];
        let cmd = build_app_process_command(&args)?;

        self.state = SessionState::Running;
        let t0 = Instant::now();

        let adb_clone = self.adb.clone();
        let serial_clone = device.serial.clone();
        let server_exited = Arc::new(AtomicBool::new(false));
        let server_exited_c = server_exited.clone();
        let server_handle = std::thread::Builder::new()
            .name("miravryn-server-probe".to_owned())
            .spawn(move || {
                let res = adb_clone.shell(&serial_clone, &cmd);
                server_exited_c.store(true, Ordering::Release);
                res
            })
            .map_err(|e| {
                MiravrynError::ServerFailed(format!("failed to spawn probe thread: {e}"))
            })?;

        let stream_res = accept_or_connect_video_stream(
            &mut tunnel,
            tunnel_forward,
            &cfg.runtime,
            &server_exited,
        );
        let meta_res = match stream_res {
            Ok(mut sock) => {
                let _ = sock.set_read_timeout(Some(Duration::from_secs(5)));
                let res = read_device_meta(&mut sock);
                let _ = sock.shutdown(Shutdown::Both);
                res
            }
            Err(e) => Err(e),
        };

        let server_log = server_handle.join().map_err(|_| {
            MiravrynError::ServerFailed("server observer thread panicked".to_owned())
        })??;

        self.state = SessionState::CleaningUp;
        if let Err(e) = tunnel.close() {
            warn!("Tunnel cleanup warning: {e}");
        }

        let device_meta = meta_res.map_err(|e| append_server_log(e, &server_log))?;
        self.state = SessionState::Terminated;
        Ok(BootstrapProbeResult {
            tunnel_direction: direction,
            device_meta,
            server_log,
            elapsed: t0.elapsed(),
        })
    }

    /// Executes the full Phase 03 live Android video mirroring session with deterministic LIFO teardown.
    pub fn run_video_session(
        &mut self,
        cfg: &ValidatedConfig,
    ) -> Result<VideoSessionSummary, MiravrynError> {
        self.run_video_session_with_controls(cfg, |_| {})
    }

    /// Provides the control sender after the Android control socket is ready.
    /// A frontend may move the sender to its own UI thread.
    pub fn run_video_session_with_controls(
        &mut self,
        cfg: &ValidatedConfig,
        on_controls: impl FnOnce(Option<crate::control::ControlSender>),
    ) -> Result<VideoSessionSummary, MiravrynError> {
        self.run_video_session_with_events(cfg, on_controls, |_| {}, || {})
    }

    /// Supplies session controls and relays messages received on the control thread.
    pub fn run_video_session_with_events(
        &mut self,
        cfg: &ValidatedConfig,
        on_controls: impl FnOnce(Option<crate::control::ControlSender>),
        on_device_message: impl Fn(&miravryn_protocol::DeviceMsg) + Send + Sync + 'static,
        on_recording_started: impl FnOnce() + Send + 'static,
    ) -> Result<VideoSessionSummary, MiravrynError> {
        let t_session_start = Instant::now();
        let jar_path = resolve_server_jar(cfg.server_path_override.as_ref())?;
        let device = self.discover_target(cfg)?;
        let wireless = device.transport_kind == AdbTransportKind::TcpIp
            && !device.serial.starts_with("emulator-");
        let mut aoa_devices = Vec::new();
        if cfg.keyboard_mode == KeyboardMode::Aoa {
            aoa_devices.push((hid::KEYBOARD_ID, hid::KEYBOARD_DESCRIPTOR));
        }
        if cfg.mouse_mode == MouseMode::Aoa {
            aoa_devices.push((hid::MOUSE_ID, hid::MOUSE_DESCRIPTOR));
        }
        let aoa = (!aoa_devices.is_empty() || cfg.advanced.gamepad == "aoa")
            .then(|| AoaWorker::start(Some(&device.serial), &aoa_devices))
            .transpose()?;
        let t_adb_done_ms = t_session_start.elapsed().as_millis() as u64;
        let push_elapsed = self.deploy_server_jar(&device.serial, &jar_path)?;
        let t_deploy_done_ms = t_session_start.elapsed().as_millis() as u64;
        debug!(
            "Deployed server JAR to {} in {} ms",
            redact_serial(&device.serial),
            push_elapsed.as_millis()
        );

        let scid = Scid::new(generate_scid_31bit())?;
        let mut tunnel = OwnedTunnel::open(
            self.adb.clone(),
            TunnelSpec {
                serial: device.serial.clone(),
                scid,
                port_range: cfg.port_range.clone(),
                prefer_reverse: cfg.prefer_reverse,
            },
        )?;
        let t_tunnel_done_ms = t_session_start.elapsed().as_millis() as u64;

        let direction = match tunnel.direction() {
            TunnelDirection::Reverse => TunnelProbeMode::Reverse,
            TunnelDirection::Forward => TunnelProbeMode::Forward,
        };
        let tunnel_forward = direction == TunnelProbeMode::Forward;

        let args = build_video_server_args(cfg, scid, tunnel_forward);
        let cmd = build_app_process_command(&args)?;

        self.state = SessionState::Running;
        let shell_stream = self.adb.open_shell(&device.serial, &cmd).map_err(|e| {
            self.state = SessionState::Error;
            MiravrynError::Adb(e)
        })?;
        let shell_cancel = shell_stream.try_clone().ok();
        let _shell_guard = SocketCleanup(shell_stream.try_clone().ok());

        let server_lines = Arc::new(Mutex::new(Vec::<String>::new()));
        let server_lines_c = server_lines.clone();
        let server_exited = Arc::new(AtomicBool::new(false));
        let server_exited_c = server_exited.clone();
        let server_log_handle = std::thread::Builder::new()
            .name("miravryn-server-log".to_owned())
            .spawn(move || {
                let reader = BufReader::new(shell_stream);
                for line in reader.lines().map_while(Result::ok) {
                    let trimmed = line.trim();
                    if !trimmed.is_empty() {
                        info!("{trimmed}");
                        if let Ok(mut buf) = server_lines_c.lock() {
                            if buf.len() >= 32 {
                                buf.remove(0);
                            }
                            buf.push(trimmed.to_owned());
                        }
                    }
                }
                server_exited_c.store(true, Ordering::Release);
            })
            .map_err(|e| {
                MiravrynError::ServerFailed(format!("failed to spawn server log thread: {e}"))
            })?;

        let SessionSockets {
            mut video,
            mut audio,
            control: mut control_stream_opt,
        } = match accept_or_connect_streams(
            &mut tunnel,
            tunnel_forward,
            [cfg.video, cfg.audio.enabled, cfg.control],
            &cfg.runtime,
            &server_exited,
        ) {
            Ok(streams) => streams,
            Err(err) => {
                self.state = SessionState::CleaningUp;
                let _ = tunnel.close();
                if let Some(ref sh) = shell_cancel {
                    let _ = sh.shutdown(Shutdown::Both);
                }
                let _ = server_log_handle.join();
                let tail = collect_server_log(&server_lines);
                self.state = SessionState::Error;
                return Err(append_server_log(err, &tail));
            }
        };
        let t_video_accept_ms = t_session_start.elapsed().as_millis() as u64;

        // Remove ADB forward/reverse rule immediately once all sockets are connected
        // (matching scrcpy so unrelated sessions stay clean; active TCP streams stay open).
        if let Err(e) = tunnel.close() {
            warn!("Tunnel rule cleanup warning: {e}");
        }

        let handshake_res = (|| {
            let metadata_socket = video
                .as_mut()
                .or(audio.as_mut())
                .or(control_stream_opt.as_mut())
                .ok_or_else(|| MiravrynError::Config("no media or control socket".into()))?;
            let _ = metadata_socket.set_read_timeout(Some(Duration::from_secs(5)));
            let device_meta = read_device_meta(metadata_socket)?;
            let _ = metadata_socket.set_read_timeout(None);
            let init = if let Some(video) = video.as_mut() {
                let _ = video.set_read_timeout(Some(Duration::from_secs(5)));
                let result = VideoDemuxer::read_stream_init(video)?;
                let _ = video.set_read_timeout(None);
                Some(result)
            } else {
                None
            };
            Ok::<_, MiravrynError>((device_meta, init))
        })();
        let (device_meta, stream_init) = match handshake_res {
            Ok(value) => value,
            Err(error) => {
                self.state = SessionState::CleaningUp;
                for socket in [video, audio, control_stream_opt, shell_cancel]
                    .into_iter()
                    .flatten()
                {
                    let _ = socket.shutdown(Shutdown::Both);
                }
                let _ = server_log_handle.join();
                self.state = SessionState::Error;
                return Err(append_server_log(error, &collect_server_log(&server_lines)));
            }
        };
        let t_handshake_done_ms = t_session_start.elapsed().as_millis() as u64;
        let (initial_width, initial_height) = stream_init.map_or((0, 0), |init| {
            (init.initial_session.width, init.initial_session.height)
        });
        if let Some(init) = stream_init {
            info!(
                "Connected {} ({:?}, {}x{}, tunnel={:?})",
                device_meta.device_name, init.codec, initial_width, initial_height, direction
            );
        } else {
            info!(
                "Connected {} (video disabled, tunnel={:?})",
                device_meta.device_name, direction
            );
        }
        let video_cancel = video.as_ref().and_then(|s| s.try_clone().ok());
        let audio_cancel = audio.as_ref().and_then(|s| s.try_clone().ok());
        let _video_guard = SocketCleanup(video.as_ref().and_then(|s| s.try_clone().ok()));
        let _audio_guard = SocketCleanup(audio.as_ref().and_then(|s| s.try_clone().ok()));
        let stop_flag = Arc::new(AtomicBool::new(false));
        let intentional_stop = Arc::new(AtomicBool::new(false));

        let clipboard_mgr = if cfg.control {
            Some(Arc::new(ClipboardManager::new(
                cfg.clipboard_autosync,
                cfg.legacy_paste,
            )))
        } else {
            None
        };

        let phone_levels = Arc::new(PhoneLevels::new());
        let control_handle: Option<ControlChannelHandle> = if let Some(cs) = control_stream_opt {
            let cb_rx = clipboard_mgr.clone();
            let levels_rx = phone_levels.clone();
            let handle = ControlChannelHandle::spawn(cs, stop_flag.clone(), move |msg| {
                levels_rx.handle_device_msg(&msg);
                on_device_message(&msg);
                if let Some(ref cb) = cb_rx {
                    cb.handle_device_msg(msg);
                }
            })
            .map_err(|e| {
                MiravrynError::ServerFailed(format!("control channel spawn failed: {e}"))
            })?;

            if cfg.turn_screen_off {
                let _ = handle
                    .sender()
                    .send_priority(ControlMsg::SetDisplayPower { on: false });
            }
            Some(handle)
        } else {
            None
        };

        let file_drop_worker: Option<FileDropWorker> = if cfg.control {
            Some(
                FileDropWorker::spawn_with_server_jar(
                    self.adb.clone(),
                    device.serial.clone(),
                    cfg.push_target.clone(),
                    control_handle.as_ref().map(|h| h.sender()),
                    Some(jar_path.clone()),
                )
                .map_err(|e| {
                    MiravrynError::ServerFailed(format!("file drop worker spawn failed: {e}"))
                })?,
            )
        } else {
            None
        };
        let file_drop_stats = file_drop_worker.as_ref().map(|w| w.stats());
        let transfer_ui_hooks = file_drop_worker.as_ref().map(|w| w.transfer_ui_hooks());

        let brightness_dedup =
            if cfg.control && cfg.keyboard_mode == KeyboardMode::Sdk && control_handle.is_some() {
                Some(Arc::new(BrightnessKeyDedup::new()))
            } else {
                None
            };
        // Two-way sync replaces the one-way brightness-key monitor when enabled.
        let level_sync: Option<LevelSyncWorker> = control_handle.as_ref().and_then(|ch| {
            LevelSyncWorker::spawn(
                ch.sender(),
                stop_flag.clone(),
                phone_levels.clone(),
                brightness_dedup.clone(),
                cfg.volume_sync,
                cfg.brightness_sync,
            )
        });
        let brightness_monitor: Option<HostBrightnessMonitor> = if cfg.brightness_sync {
            None
        } else if let (Some(ch), Some(dedup)) = (control_handle.as_ref(), brightness_dedup.as_ref())
        {
            HostBrightnessMonitor::spawn(ch.sender(), stop_flag.clone(), dedup.clone())
        } else {
            None
        };

        let uhid: Option<HidSink> = control_handle.as_ref().map(|handle| {
            let sender = handle.sender();
            Arc::new(move |message| sender.send(message)) as HidSink
        });
        let keyboard_hid = match cfg.keyboard_mode {
            KeyboardMode::Uhid => uhid.clone(),
            KeyboardMode::Aoa => aoa.as_ref().map(AoaWorker::sink),
            _ => None,
        };
        let mouse_hid = match cfg.mouse_mode {
            MouseMode::Uhid => uhid.clone(),
            MouseMode::Aoa => aoa.as_ref().map(AoaWorker::sink),
            _ => None,
        };
        if cfg.keyboard_mode == KeyboardMode::Uhid
            && let Some(sink) = &keyboard_hid
        {
            sink(hid::create(
                hid::KEYBOARD_ID,
                hid::KEYBOARD_DESCRIPTOR,
                "Miravryn Keyboard",
            ));
        }
        if cfg.mouse_mode == MouseMode::Uhid
            && let Some(sink) = &mouse_hid
        {
            sink(hid::create(
                hid::MOUSE_ID,
                hid::MOUSE_DESCRIPTOR,
                "Miravryn Mouse",
            ));
        }
        let gamepad_sink = match cfg.advanced.gamepad.as_str() {
            "uhid" => uhid,
            "aoa" => aoa.as_ref().map(AoaWorker::sink),
            _ => None,
        };
        let gamepad = gamepad_sink.and_then(|sink| match GamepadWorker::start(sink) {
            Ok(worker) => Some(worker),
            Err(error) => {
                warn!("{error}");
                None
            }
        });

        let input_manager: Option<Arc<Mutex<InputManager>>> = if cfg.control || !cfg.no_window {
            let mut mgr = InputManager::new(
                InputConfig {
                    control_enabled: cfg.control,
                    keyboard_mode: cfg.keyboard_mode,
                    mouse_mode: cfg.mouse_mode,
                    shortcut_mods: cfg.shortcut_mods.clone(),
                    mouse_bindings: cfg.mouse_bindings,
                    render_fit: cfg.render_fit,
                },
                (initial_width, initial_height),
                control_handle.as_ref().map(|h| h.sender()),
                clipboard_mgr.clone(),
                None,
            );
            mgr.set_hid_sinks(keyboard_hid, mouse_hid);
            mgr.set_runtime_input_options(&cfg.runtime);
            mgr.set_capture_options(cfg.advanced.flex_display, cfg.advanced.camera);
            if let (Some(app), Some(handle)) = (&cfg.advanced.start_app, &control_handle) {
                handle
                    .sender()
                    .send_priority(ControlMsg::StartApp { name: app.clone() });
            }
            if let Some(ref worker) = file_drop_worker {
                mgr.set_file_drop_enqueue(worker.enqueue_fn());
            }
            if let Some(ref dedup) = brightness_dedup {
                mgr.set_brightness_dedup(Some(dedup.clone()));
            }
            Some(Arc::new(Mutex::new(mgr)))
        } else {
            None
        };

        ensure_ctrlc_installed();
        if let Ok(mut tgt) = signal_target_mutex().lock() {
            tgt.stop_flag = Some(stop_flag.clone());
            tgt.intentional_stop = Some(intentional_stop.clone());
            tgt.video_cancel = video_cancel.as_ref().and_then(|s| s.try_clone().ok());
            tgt.audio_cancel = audio_cancel.as_ref().and_then(|s| s.try_clone().ok());
            tgt.window_proxy = None;
        }
        let _signal_guard = ActiveSignalGuard;

        let packet_queue = Arc::new(VideoPacketQueue::new(16));
        let frame_slot = Arc::new(FrameSlot::new());

        let recorder = cfg
            .recording
            .clone()
            .map(|settings| {
                let stop = stop_flag.clone();
                let queue = packet_queue.clone();
                Recorder::spawn_with_start(
                    settings,
                    stream_init,
                    audio.is_some(),
                    move || stop_media(&stop, &queue),
                    on_recording_started,
                )
            })
            .transpose()?;
        let audio_worker = audio
            .map(|socket| {
                let stop = stop_flag.clone();
                let queue = packet_queue.clone();
                audio_session::spawn(
                    socket,
                    cfg.audio.clone(),
                    stop_flag.clone(),
                    recorder.as_ref().map(Recorder::sink),
                    move || stop_media(&stop, &queue),
                    move |output| {
                        if wireless {
                            miravryn_media::audio::AudioOutput::open_wireless(output)
                        } else {
                            miravryn_media::audio::AudioOutput::open(output)
                        }
                    },
                )
            })
            .transpose()?;
        on_controls(control_handle.as_ref().map(ControlChannelHandle::sender));

        let timer_handle: Option<JoinHandle<()>> = if let Some(limit) = cfg.time_limit {
            let stop_c = stop_flag.clone();
            let int_c = intentional_stop.clone();
            let q_c = packet_queue.clone();
            Some(
                std::thread::Builder::new()
                    .name("miravryn-time-limit".to_owned())
                    .spawn(move || {
                        let deadline = Instant::now() + limit;
                        while !stop_c.load(Ordering::Acquire) {
                            let now = Instant::now();
                            if now >= deadline {
                                info!(
                                    "Time limit ({:.2}s) reached; closing session",
                                    limit.as_secs_f64()
                                );
                                int_c.store(true, Ordering::Release);
                                stop_media(&stop_c, &q_c);
                                break;
                            }
                            let rem = deadline.saturating_duration_since(now);
                            std::thread::sleep(rem.min(Duration::from_millis(25)));
                        }
                    })
                    .map_err(|e| MiravrynError::ServerFailed(format!("spawn timer failed: {e}")))?,
            )
        } else {
            None
        };

        let demux_handle = if let (Some(mut socket), Some(init)) = (video, stream_init) {
            let queue = packet_queue.clone();
            let stop = stop_flag.clone();
            let decode = cfg.decode_video;
            let sink = recorder.as_ref().map(Recorder::sink);
            Some(
                std::thread::Builder::new()
                    .name("miravryn-demux-vid".to_owned())
                    .spawn(move || {
                        let result = VideoDemuxer::run_with_recording(
                            &mut socket,
                            init.codec,
                            decode.then_some(&queue),
                            &stop,
                            sink.as_ref(),
                        );
                        stop_media(&stop, &queue);
                        result
                    })
                    .map_err(|e| {
                        MiravrynError::ServerFailed(format!("spawn demuxer failed: {e}"))
                    })?,
            )
        } else {
            None
        };

        let mut frames_presented: u64 = 0;
        let mut active_render_tier: Option<RenderTier> = None;
        let mut adapter_name: Option<String> = None;
        let mut first_present_at: Option<Instant> = None;
        let mut window_err: Option<String> = None;
        let mut dec_handle_opt: Option<JoinHandle<Result<DecoderTelemetry, MediaError>>> = None;
        let t_gpu_ready_ms = Arc::new(AtomicU64::new(0));
        let v4l2 = cfg
            .runtime
            .v4l2_sink
            .clone()
            .map(|path| (path, cfg.runtime.v4l2_buffer_ms.unwrap_or(0)));

        if let Some(stream_init) = stream_init.filter(|_| !cfg.no_window) {
            let (dec_tx, dec_rx) = mpsc::sync_channel::<
                Result<JoinHandle<Result<DecoderTelemetry, MediaError>>, MiravrynError>,
            >(1);
            let title = cfg
                .window_title
                .clone()
                .unwrap_or_else(|| format!("{} — Miravryn", device_meta.device_name));
            let win_cfg = WindowConfig {
                title,
                x: cfg.window_x,
                y: cfg.window_y,
                width: cfg.window_width,
                height: cfg.window_height,
                borderless: cfg.window_borderless,
                always_on_top: cfg.always_on_top,
                fullscreen: cfg.fullscreen,
                aspect_ratio_lock: cfg.window_aspect_ratio_lock,
                flex_display: cfg.advanced.flex_display,
                initial_video_size: (
                    stream_init.initial_session.width,
                    stream_init.initial_session.height,
                ),
                presenter: PresenterConfig {
                    driver: if cfg.hwdec == HwDecMode::D3d12va
                        && cfg.render_driver == RenderDriverPref::Auto
                    {
                        RenderDriverPref::Dx12
                    } else {
                        cfg.render_driver
                    },
                    fit: cfg.render_fit,
                    orientation: cfg.runtime.display_orientation,
                    background_rgb: cfg.background_rgb,
                    no_mipmaps: cfg.no_mipmaps,
                },
                print_fps: cfg.print_fps,
                transfer_ui: transfer_ui_hooks.clone(),
            };

            let q_dec = packet_queue.clone();
            let slot_dec = frame_slot.clone();
            let stop_dec = stop_flag.clone();
            let hwdec_cfg = cfg.hwdec;
            let video_buffer_ms = cfg.video_buffer_ms;
            let t_gpu_ready_c = t_gpu_ready_ms.clone();

            let input_cb: Option<InputEventCallback> = input_manager.as_ref().map(|mgr| {
                let mgr_c = mgr.clone();
                Box::new(move |ev| {
                    mgr_c
                        .lock()
                        .ok()
                        .and_then(|mut guard| guard.handle_event(ev))
                        .into_iter()
                        .collect()
                }) as InputEventCallback
            });

            let win_res = run_mirroring_window_with_input(
                win_cfg,
                frame_slot.clone(),
                stop_flag.clone(),
                Box::new(move |shared_arg: Option<SharedDeviceArg>, proxy| {
                    t_gpu_ready_c.store(
                        t_session_start.elapsed().as_millis() as u64,
                        Ordering::Release,
                    );
                    if let Ok(mut tgt) = signal_target_mutex().lock() {
                        tgt.window_proxy = Some(proxy.clone());
                    }
                    let wake_proxy = proxy.clone();
                    slot_dec.set_wake_callback(Arc::new(move || {
                        let _ = wake_proxy.send_event(RenderEvent::NewFrame);
                    }));
                    if stop_dec.load(Ordering::Acquire) {
                        let _ = proxy.send_event(RenderEvent::Shutdown);
                    }

                    #[cfg(windows)]
                    let (shared_d3d12, shared_d3d11) = match shared_arg {
                        Some(SharedDeviceArg::D3d12(d12)) => {
                            if hwdec_cfg == HwDecMode::D3d12va {
                                (Some(d12), None)
                            } else {
                                (None, None)
                            }
                        }
                        Some(SharedDeviceArg::D3d11(d11)) => {
                            if matches!(hwdec_cfg, HwDecMode::Auto | HwDecMode::D3d11va) {
                                (None, Some(d11))
                            } else {
                                (None, None)
                            }
                        }
                        None => (None, None),
                    };
                    #[cfg(not(windows))]
                    let (shared_d3d12, shared_d3d11) = {
                        let _ = shared_arg;
                        (None, None)
                    };

                    let spawn_res = spawn_decoder_thread(
                        stream_init,
                        hwdec_cfg,
                        video_buffer_ms,
                        wireless,
                        shared_d3d12,
                        shared_d3d11,
                        q_dec,
                        slot_dec,
                        stop_dec,
                        Some(proxy),
                        v4l2,
                    );
                    let _ = dec_tx.send(spawn_res);
                }),
                input_cb,
            );

            // Note: If the window exited before receiving `RenderEvent::Shutdown` from demuxer,
            // it was an intentional user window close (ESC / X / Alt+F4).
            if let Ok(spawn_res) = dec_rx.try_recv() {
                match spawn_res {
                    Ok(h) => dec_handle_opt = Some(h),
                    Err(e) => {
                        window_err.get_or_insert_with(|| e.to_string());
                    }
                }
            }

            match win_res {
                Ok(summary) => {
                    first_present_at = summary.first_present_at;
                    if let Some(tel) = summary.telemetry {
                        frames_presented = tel.frames_presented;
                        active_render_tier = tel.active_tier;
                        adapter_name = Some(tel.adapter_name);
                    }
                    if let Some(err) = summary.error {
                        window_err.get_or_insert(err);
                    }
                }
                Err(e) => {
                    window_err.get_or_insert_with(|| e.to_string());
                }
            }
        } else if let Some(stream_init) = stream_init.filter(|_| cfg.decode_video) {
            // Headless mode (`--no-window`): decode full stream without opening a desktop window.
            let h = spawn_decoder_thread(
                stream_init,
                cfg.hwdec,
                cfg.video_buffer_ms,
                false,
                None,
                None,
                packet_queue.clone(),
                frame_slot.clone(),
                stop_flag.clone(),
                None,
                v4l2,
            )?;
            dec_handle_opt = Some(h);

            let mut fps_start = Instant::now();
            let mut fps_count = 0u64;
            while !stop_flag.load(Ordering::Acquire) {
                if frame_slot.take().is_some() {
                    if first_present_at.is_none() {
                        first_present_at = Some(Instant::now());
                    }
                    frames_presented += 1;
                    fps_count += 1;
                } else {
                    std::thread::sleep(Duration::from_millis(2));
                }
                if cfg.print_fps && fps_start.elapsed() >= Duration::from_secs(1) {
                    let secs = fps_start.elapsed().as_secs_f64();
                    info!("[headless] {:.1} fps", fps_count as f64 / secs);
                    fps_start = Instant::now();
                    fps_count = 0;
                }
            }
            // Drain one final slot if available before closing
            if frame_slot.take().is_some() {
                if first_present_at.is_none() {
                    first_present_at = Some(Instant::now());
                }
                frames_presented += 1;
            }
        } else {
            while !stop_flag.load(Ordering::Acquire) {
                std::thread::sleep(Duration::from_millis(25));
            }
        }

        // Deterministic LIFO teardown:
        // 1. Release any active keys/touch pointers + drop InputManager (releases file_drop sender clone)
        // 2. Shutdown file-drop worker
        // 3. Flush & shutdown control channel
        // 4. Signal stop + unblock video socket read
        // 5. Close packet queue + clear FrameSlot (GPU presenter already dropped in window branch)
        // 6. Join decoder -> demuxer -> timer
        // 7. Shutdown shell TCP stream (triggers miravryn-stdin-eof) -> join server log observer
        self.state = SessionState::CleaningUp;
        if let Some(mgr) = input_manager {
            if let Ok(mut guard) = mgr.lock() {
                guard.release_all_active_inputs();
            }
            drop(mgr);
        }
        if let Some(worker) = file_drop_worker {
            worker.shutdown();
        }
        if let Some(monitor) = brightness_monitor {
            monitor.shutdown();
        }
        if let Some(worker) = level_sync {
            worker.shutdown();
        }
        drop(gamepad);
        let (control_msgs_sent, device_msgs_received) = if let Some(ch) = control_handle {
            let sent = ch.messages_sent();
            let recv = ch.device_msgs_received();
            ch.shutdown();
            (sent, recv)
        } else {
            (0, 0)
        };
        let files_dropped = file_drop_stats.map(|s| s.total_processed()).unwrap_or(0);

        stop_flag.store(true, Ordering::Release);
        if let Some(ref vcancel) = video_cancel {
            let _ = vcancel.shutdown(Shutdown::Both);
        }
        if let Some(ref socket) = audio_cancel {
            let _ = socket.shutdown(Shutdown::Both);
        }
        packet_queue.close();
        frame_slot.clear();

        let dec_res = match dec_handle_opt {
            Some(h) => match h.join() {
                Ok(r) => Some(r),
                Err(_) => Some(Err(MediaError::Decode(
                    "video decoder thread panicked".to_owned(),
                ))),
            },
            None => None,
        };

        let (demux_reason, demux_stats) = match demux_handle.map(JoinHandle::join) {
            Some(Ok(res)) => res,
            Some(Err(_)) => (
                miravryn_media::DemuxStopReason::Error(MediaError::Decode(
                    "video demuxer thread panicked".into(),
                )),
                Default::default(),
            ),
            None => (
                miravryn_media::DemuxStopReason::Interrupted,
                Default::default(),
            ),
        };
        let audio_result = audio_worker
            .map(|worker| {
                worker
                    .join()
                    .map_err(|_| MediaError::Audio("audio worker panicked".into()))
                    .map_err(MiravrynError::from)
                    .and_then(|res| res)
            })
            .transpose();
        let recording_result = recorder.map(Recorder::finish).transpose();

        if let Some(th) = timer_handle {
            let _ = th.join();
        }
        if let Some(ref sh) = shell_cancel {
            let _ = sh.shutdown(Shutdown::Both);
        }
        let _ = server_log_handle.join();

        let total_elapsed = t_session_start.elapsed();
        let startup_to_first_frame_ms = first_present_at.and_then(|t| {
            t.checked_duration_since(t_session_start)
                .map(|d| d.as_millis() as u64)
        });
        if profile_enabled() {
            info!(
                "[PROFILE-STARTUP] adb_ready_ms={} deploy_ms={} tunnel_ms={} video_accept_ms={} handshake_ms={} gpu_ready_ms={} first_frame_ms={}",
                t_adb_done_ms,
                t_deploy_done_ms,
                t_tunnel_done_ms,
                t_video_accept_ms,
                t_handshake_done_ms,
                t_gpu_ready_ms.load(Ordering::Acquire),
                startup_to_first_frame_ms.unwrap_or(0)
            );
        }
        let slot_stats = frame_slot.stats();

        let audio_stats = match audio_result {
            Ok(stats) => stats.unwrap_or_default(),
            Err(error) => {
                self.state = SessionState::Error;
                return Err(error);
            }
        };
        if let Err(error) = recording_result {
            self.state = SessionState::Error;
            return Err(error.into());
        }

        if let Some(Err(e)) = dec_res {
            self.state = SessionState::Error;
            return Err(MiravrynError::Media(e));
        }
        if let Some(werr) = window_err {
            self.state = SessionState::Error;
            return Err(MiravrynError::Render(miravryn_render::RenderError::Window(
                werr,
            )));
        }

        let user_stopped = intentional_stop.load(Ordering::Acquire);
        if !user_stopped
            && matches!(
                demux_reason,
                miravryn_media::DemuxStopReason::Eof | miravryn_media::DemuxStopReason::Error(_)
            )
        {
            self.state = SessionState::Error;
            return Err(MiravrynError::Disconnected);
        }

        let dec_tel = dec_res.and_then(Result::ok).unwrap_or_default();
        let secs = total_elapsed.as_secs_f64();
        let avg_fps = if secs > 0.05 && frames_presented > 0 {
            Some(frames_presented as f64 / secs)
        } else {
            None
        };

        self.state = SessionState::Terminated;
        Ok(VideoSessionSummary {
            device_name: device_meta.device_name,
            codec: stream_init.map(|init| init.codec),
            audio: audio_stats,
            initial_size: (initial_width, initial_height),
            tunnel_direction: direction,
            frames_decoded: dec_tel.frames_decoded,
            frames_presented,
            frames_skipped: slot_stats.skipped_frames,
            packets_received: demux_stats.packets_received,
            active_decode_path: dec_tel.active_path,
            active_render_tier,
            adapter_name,
            startup_to_first_frame_ms,
            avg_fps,
            control_enabled: cfg.control,
            control_msgs_sent,
            device_msgs_received,
            files_dropped,
        })
    }
}

#[cfg(test)]
mod connection_tests {
    use super::*;

    #[test]
    fn tcpip_supports_default_and_explicit_ports_and_rejects_invalid_destinations() {
        assert_eq!(
            normalize_tcpip_address("192.0.2.5").unwrap(),
            "192.0.2.5:5555"
        );
        assert_eq!(
            normalize_tcpip_address("[2001:db8::1]:5556").unwrap(),
            "[2001:db8::1]:5556"
        );
        assert_eq!(
            normalize_tcpip_address("phone.local:5558").unwrap(),
            "phone.local:5558"
        );
        assert!(normalize_tcpip_address("phone.local:0").is_err());
    }
}

fn normalize_tcpip_address(address: &str) -> Result<String, MiravrynError> {
    if let Ok(endpoint) = address.parse::<SocketAddr>()
        && endpoint.port() != 0
    {
        return Ok(endpoint.to_string());
    }
    if let Ok(ip) = address.parse::<std::net::IpAddr>() {
        return Ok(SocketAddr::new(ip, 5555).to_string());
    }
    let (host, port) = address.split_once(':').unwrap_or((address, "5555"));
    if host.is_empty()
        || !host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
        || port.parse::<u16>().ok().filter(|port| *port != 0).is_none()
    {
        return Err(MiravrynError::Config(
            "invalid --tcpip address or port".into(),
        ));
    }
    Ok(format!("{host}:{port}"))
}

struct KillAdbOnDrop(Option<AdbClient>);

impl Drop for KillAdbOnDrop {
    fn drop(&mut self) {
        if let Some(adb) = &self.0
            && let Err(error) = adb.kill_server()
        {
            debug!("ADB shutdown: {error}");
        }
    }
}

#[derive(Debug, Default)]
pub struct SessionManager;

impl SessionManager {
    pub fn check_ffmpeg() -> Result<FfmpegValidationReport, MiravrynError> {
        Ok(probe_ffmpeg_runtime()?)
    }

    pub fn execute(cfg: &ValidatedConfig) -> Result<String, MiravrynError> {
        if cfg.advanced.otg {
            return crate::otg::run(cfg);
        }
        let mut engine = EngineHandle::default();
        let _kill_adb = KillAdbOnDrop(
            (cfg.runtime.kill_adb_on_close && !matches!(cfg.action, SessionAction::CheckFfmpeg))
                .then(|| engine.adb.clone()),
        );
        match &cfg.action {
            SessionAction::MirrorVideo => {
                let _inhibitor = cfg
                    .runtime
                    .disable_screensaver
                    .then(crate::inhibit::ScreenInhibitor::new)
                    .transpose()?;
                let s = engine.run_video_session(cfg)?;
                let dec = s.active_decode_path.map(|p| p.as_str()).unwrap_or("none");
                let tier = s
                    .active_render_tier
                    .map(|t| t.as_str())
                    .unwrap_or("headless");
                let first_ms = s
                    .startup_to_first_frame_ms
                    .map(|ms| format!("{ms} ms"))
                    .unwrap_or_else(|| "n/a".to_owned());
                let fps = s
                    .avg_fps
                    .map(|f| format!("{f:.1}"))
                    .unwrap_or_else(|| "n/a".to_owned());
                Ok(format!(
                    "Session closed cleanly ({}, {}, {}x{}, tunnel={:?}, control={}) | decode={} | render={} | adapter={} | first_frame={} | decoded={} presented={} skipped={} | avg_fps={} | ctrl_tx={} ctrl_rx={} drops={} | audio={} audio_packets={}",
                    s.device_name,
                    s.codec
                        .map_or_else(|| "video disabled".into(), |codec| format!("{codec:?}")),
                    s.initial_size.0,
                    s.initial_size.1,
                    s.tunnel_direction,
                    s.control_enabled,
                    dec,
                    tier,
                    s.adapter_name.as_deref().unwrap_or("n/a"),
                    first_ms,
                    s.frames_decoded,
                    s.frames_presented,
                    s.frames_skipped,
                    fps,
                    s.control_msgs_sent,
                    s.device_msgs_received,
                    s.files_dropped,
                    s.audio.codec.map_or("none", |codec| codec.as_str()),
                    s.audio.packets,
                ))
            }
            SessionAction::ListEncoders => {
                let res = engine.run_enumeration(cfg, true, false)?;
                Ok(res.raw_output)
            }
            SessionAction::ListDisplays => {
                let res = engine.run_enumeration(cfg, false, true)?;
                Ok(res.raw_output)
            }
            SessionAction::ListAdvanced { encoders, displays } => Ok(engine
                .run_enumeration(cfg, *encoders, *displays)?
                .raw_output),
            SessionAction::ListBoth => {
                let res = engine.run_enumeration(cfg, true, true)?;
                Ok(res.raw_output)
            }
            SessionAction::BootstrapProbe { force_forward } => {
                let res = engine.run_bootstrap_probe(cfg, !*force_forward && cfg.prefer_reverse)?;
                Ok(format!(
                    "Bootstrap OK ({:?}, device_meta={:?}, elapsed={} ms)\n{}",
                    res.tunnel_direction,
                    res.device_meta.device_name,
                    res.elapsed.as_millis(),
                    res.server_log.trim()
                ))
            }
            SessionAction::CheckFfmpeg => {
                let rep = Self::check_ffmpeg()?;
                Ok(format!(
                    "FFmpeg GATE-FFMPEG-01 OK | avutil={} avcodec={} avformat={} swresample={} | license={} | gpl={} | encoders(h264/opus)={}/{}",
                    rep.avutil_version,
                    rep.avcodec_version,
                    rep.avformat_version,
                    rep.swresample_version,
                    rep.avcodec_license,
                    rep.is_gpl_enabled,
                    rep.has_h264_decoder,
                    rep.has_opus_decoder
                ))
            }
        }
    }

    pub fn execute_phase02(cfg: &ValidatedConfig) -> Result<String, MiravrynError> {
        Self::execute(cfg)
    }
}

#[allow(clippy::too_many_arguments)]
fn spawn_decoder_thread(
    stream_init: VideoStreamInit,
    hwdec: HwDecMode,
    video_buffer_ms: u32,
    wireless: bool,
    shared_d3d12: Option<Arc<dyn SharedD3d12Device>>,
    shared_d3d11: Option<Arc<dyn SharedD3d11Device>>,
    packet_queue: Arc<VideoPacketQueue>,
    frame_slot: Arc<FrameSlot>,
    stop_flag: Arc<AtomicBool>,
    window_proxy: Option<EventLoopProxy<RenderEvent>>,
    v4l2: Option<(PathBuf, u32)>,
) -> Result<JoinHandle<Result<DecoderTelemetry, MediaError>>, MiravrynError> {
    std::thread::Builder::new()
        .name("miravryn-vid-dec".to_owned())
        .spawn(move || {
            let mut decoder = match VideoDecoder::open_with_devices(
                stream_init.codec,
                stream_init.initial_session,
                hwdec,
                shared_d3d12,
                shared_d3d11,
            ) {
                Ok(d) => d,
                Err(e) => {
                    stop_flag.store(true, Ordering::Release);
                    packet_queue.close();
                    if let Some(ref p) = window_proxy {
                        let _ = p.send_event(RenderEvent::Shutdown);
                    }
                    return Err(e);
                }
            };

            let failure_queue = packet_queue.clone();
            let failure_proxy = window_proxy.clone();
            let on_sink_failure = move || {
                failure_queue.close();
                if let Some(proxy) = &failure_proxy {
                    let _ = proxy.send_event(RenderEvent::Shutdown);
                }
            };
            let v4l2 = match v4l2
                .map(|(path, buffer)| {
                    miravryn_media::v4l2::V4l2Sink::spawn(
                        &path,
                        (
                            stream_init.initial_session.width,
                            stream_init.initial_session.height,
                        ),
                        buffer,
                        stop_flag.clone(),
                        on_sink_failure,
                    )
                })
                .transpose()
            {
                Ok(sink) => sink,
                Err(error) => {
                    stop_media(&stop_flag, &packet_queue);
                    if let Some(proxy) = &window_proxy {
                        let _ = proxy.send_event(RenderEvent::Shutdown);
                    }
                    return Err(error);
                }
            };
            let mut sink_error = None;
            let mut regulator = VideoRegulator::new(video_buffer_ms);
            let mut late_frames = 0_u64;
            loop {
                match packet_queue.pop() {
                    Some(VideoQueueItem::Session(sess)) => {
                        if wireless {
                            regulator = VideoRegulator::new(video_buffer_ms);
                        }
                        if let Err(e) = decoder.handle_session_update(sess) {
                            stop_flag.store(true, Ordering::Release);
                            packet_queue.close();
                            if let Some(ref p) = window_proxy {
                                let _ = p.send_event(RenderEvent::Shutdown);
                            }
                            return Err(e);
                        }
                    }
                    Some(VideoQueueItem::Packet(pkt)) => {
                        if stop_flag.load(Ordering::Acquire) {
                            break;
                        }
                        let result = decoder.decode_packet(&pkt, |frame| {
                            if let Some(sink) = &v4l2
                                && sink_error.is_none()
                            {
                                sink_error = sink.submit(&frame).err();
                            }
                            if wireless {
                                if let Some(deadline) =
                                    regulator.wireless_deadline(frame.pts_us, frame.recv_at)
                                {
                                    let now = Instant::now();
                                    // Only skip when the local decoder queue is lagging behind
                                    // an already received burst. A transport gap alone should
                                    // never suppress the first available frames.
                                    if now.saturating_duration_since(frame.recv_at)
                                        > Duration::from_millis(u64::from(video_buffer_ms) + 40)
                                        && packet_queue.stats().current_occupancy >= 8
                                    {
                                        late_frames += 1;
                                        return;
                                    }
                                    if let Some(wait) = deadline.checked_duration_since(now) {
                                        if video_buffer_ms > 0
                                            || packet_queue.stats().current_occupancy < 4
                                        {
                                            std::thread::sleep(wait);
                                        }
                                    }
                                }
                            } else {
                                regulator.wait_for_frame(frame.pts_us);
                            }
                            if !stop_flag.load(Ordering::Acquire) {
                                frame_slot.swap(frame);
                            }
                        });
                        if let Err(e) = result.and_then(|()| sink_error.take().map_or(Ok(()), Err))
                        {
                            stop_flag.store(true, Ordering::Release);
                            packet_queue.close();
                            if let Some(ref p) = window_proxy {
                                let _ = p.send_event(RenderEvent::Shutdown);
                            }
                            return Err(e);
                        }
                    }
                    None => {
                        if !stop_flag.load(Ordering::Acquire) {
                            let _ = decoder.flush(|frame| {
                                if !stop_flag.load(Ordering::Acquire) {
                                    frame_slot.swap(frame);
                                }
                            });
                        }
                        break;
                    }
                }
            }

            if let Some(sink) = v4l2 {
                sink.finish()?;
            }
            if wireless && profile_enabled() {
                info!(
                    "[PROFILE-WIRELESS-VIDEO] stale_frames={late_frames} queue_peak={}",
                    packet_queue.stats().max_occupancy
                );
            }
            let telemetry = decoder.telemetry();
            drop(decoder);
            Ok(telemetry)
        })
        .map_err(|e| MiravrynError::ServerFailed(format!("failed to spawn decoder thread: {e}")))
}

fn build_video_server_args(cfg: &ValidatedConfig, scid: Scid, tunnel_forward: bool) -> Vec<String> {
    let mut args = vec![
        PROTOCOL_COMPAT_VERSION.to_owned(),
        format!("scid={}", scid.as_server_arg()),
        format!("tunnel_forward={tunnel_forward}"),
        format!("cleanup={}", cfg.cleanup),
        format!("log_level={}", cfg.verbosity.as_server_arg()),
        format!("audio={}", cfg.audio.enabled),
        format!("control={}", cfg.control),
        format!("video={}", cfg.video),
        "send_dummy_byte=true".to_owned(),
        "send_device_meta=true".to_owned(),
        "send_stream_meta=true".to_owned(),
        "send_frame_meta=true".to_owned(),
        format!("clipboard_autosync={}", cfg.clipboard_autosync),
        format!("power_on={}", cfg.power_on),
        format!("power_off_on_close={}", cfg.power_off_on_close),
        format!("stay_awake={}", cfg.stay_awake),
        format!("show_touches={}", cfg.show_touches),
        format!("keep_active={}", cfg.keep_active),
        format!("video_codec={}", cfg.video_codec.as_str()),
    ];

    if cfg.audio.enabled {
        let audio = &cfg.audio;
        args.push(format!("audio_codec={}", audio.codec.as_str()));
        args.push(format!("audio_source={}", audio.source()));
        args.push(format!("audio_dup={}", audio.duplicate));
        if !matches!(
            audio.codec,
            miravryn_protocol::AudioCodec::Raw | miravryn_protocol::AudioCodec::Flac
        ) {
            if let Some(rate) = audio.bit_rate {
                args.push(format!("audio_bit_rate={rate}"));
            }
        } else if audio.bit_rate.is_some() {
            warn!("--audio-bit-rate is ignored for {}", audio.codec.as_str());
        }
        if audio.codec != miravryn_protocol::AudioCodec::Raw {
            if let Some(ref name) = audio.encoder {
                args.push(format!("audio_encoder={name}"));
            }
            if let Some(ref options) = audio.codec_options {
                args.push(format!("audio_codec_options={options}"));
            }
        } else if audio.encoder.is_some() || audio.codec_options.is_some() {
            warn!("Raw audio bypasses the audio encoder and codec options");
        }
    }

    if let Some(timeout_ms) = cfg.screen_off_timeout {
        args.push(format!("screen_off_timeout={timeout_ms}"));
    }

    if let Some(ref enc) = cfg.video_encoder {
        args.push(format!("video_encoder={enc}"));
    }
    if let Some(ms) = cfg.max_size {
        args.push(format!("max_size={ms}"));
    }
    if let Some(br) = cfg.video_bit_rate {
        args.push(format!("video_bit_rate={br}"));
    }
    if let Some(fps) = cfg.max_fps {
        args.push(format!("max_fps={fps}"));
    }
    if let Some(align) = cfg.min_size_alignment {
        args.push(format!("min_size_alignment={align}"));
    }
    if let Some(ref opts) = cfg.video_codec_options {
        args.push(format!("video_codec_options={opts}"));
    }
    if !cfg.downsize_on_error {
        args.push("downsize_on_error=false".to_owned());
    }
    if cfg.ignore_video_encoder_constraints {
        args.push("ignore_video_encoder_constraints=true".to_owned());
    }
    if let Some(did) = cfg.display_id {
        args.push(format!("display_id={did}"));
    }

    args.extend(cfg.advanced.server_args.iter().cloned());
    args
}

pub fn build_app_process_command(args: &[String]) -> Result<String, MiravrynError> {
    for a in args {
        validate_server_arg(a)?;
    }
    Ok(format!(
        "CLASSPATH={REMOTE_SERVER_JAR_PATH} app_process / com.miravryn.server.Server {}",
        args.join(" ")
    ))
}

#[derive(Default)]
struct SessionSockets {
    video: Option<TcpStream>,
    audio: Option<TcpStream>,
    control: Option<TcpStream>,
}

struct SocketCleanup(Option<TcpStream>);

impl Drop for SocketCleanup {
    fn drop(&mut self) {
        if let Some(socket) = &self.0 {
            let _ = socket.shutdown(Shutdown::Both);
        }
    }
}

fn stop_media(stop: &AtomicBool, queue: &VideoPacketQueue) {
    stop.store(true, Ordering::Release);
    queue.close();
    if let Ok(target) = signal_target_mutex().lock() {
        for socket in [&target.video_cancel, &target.audio_cancel]
            .into_iter()
            .flatten()
        {
            let _ = socket.shutdown(Shutdown::Both);
        }
        if let Some(proxy) = &target.window_proxy {
            let _ = proxy.send_event(RenderEvent::Shutdown);
        }
    }
}

fn accept_or_connect_video_stream(
    tunnel: &mut OwnedTunnel,
    tunnel_forward: bool,
    runtime: &crate::RuntimeConfig,
    server_exited: &AtomicBool,
) -> Result<TcpStream, MiravrynError> {
    let sockets = accept_or_connect_streams(
        tunnel,
        tunnel_forward,
        [true, false, false],
        runtime,
        server_exited,
    )?;
    Ok(sockets.video.expect("requested bootstrap socket"))
}

fn accept_or_connect_streams(
    tunnel: &mut OwnedTunnel,
    tunnel_forward: bool,
    channels: [bool; 3],
    runtime: &crate::RuntimeConfig,
    server_exited: &AtomicBool,
) -> Result<SessionSockets, MiravrynError> {
    let mut sockets = SessionSockets::default();
    let listener = if tunnel_forward {
        None
    } else {
        let listener = tunnel
            .take_listener()
            .ok_or_else(|| AdbError::Tunnel("missing reverse listener".into()))?;
        listener
            .set_nonblocking(true)
            .map_err(|e| AdbError::Tunnel(e.to_string()))?;
        Some(listener)
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    let addr = SocketAddr::from((
        runtime.tunnel_host.unwrap_or(Ipv4Addr::LOCALHOST),
        runtime.tunnel_port.unwrap_or(tunnel.local_port()),
    ));
    let mut first = true;
    for ((socket, channel), enabled) in [
        (&mut sockets.video, "video"),
        (&mut sockets.audio, "audio"),
        (&mut sockets.control, "control"),
    ]
    .into_iter()
    .zip(channels)
    {
        if !enabled {
            continue;
        }
        let stream = loop {
            if server_exited.load(Ordering::Acquire) || Instant::now() >= deadline {
                return Err(
                    AdbError::Tunnel(format!("Android did not open the {channel} socket")).into(),
                );
            }
            let candidate = match &listener {
                Some(listener) => match listener.accept() {
                    Ok((s, _)) => Some(s),
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => None,
                    Err(error) => return Err(AdbError::Tunnel(error.to_string()).into()),
                },
                None => TcpStream::connect_timeout(&addr, Duration::from_millis(200)).ok(),
            };
            if let Some(mut stream) = candidate {
                stream
                    .set_nonblocking(false)
                    .map_err(|e| AdbError::Tunnel(e.to_string()))?;
                if first && tunnel_forward {
                    let wait = deadline
                        .saturating_duration_since(Instant::now())
                        .max(Duration::from_millis(1));
                    stream
                        .set_read_timeout(Some(wait.min(Duration::from_secs(5))))
                        .map_err(|e| AdbError::Tunnel(e.to_string()))?;
                    let mut dummy = [0xff];
                    match stream.read_exact(&mut dummy) {
                        Ok(()) if dummy == [0] => {}
                        Ok(()) => {
                            return Err(
                                AdbError::Tunnel("invalid forward dummy byte".into()).into()
                            );
                        }
                        // adbd accepts TCP before the Android server has bound its local socket.
                        Err(error)
                            if matches!(
                                error.kind(),
                                std::io::ErrorKind::UnexpectedEof
                                    | std::io::ErrorKind::ConnectionReset
                                    | std::io::ErrorKind::ConnectionAborted
                            ) =>
                        {
                            std::thread::sleep(Duration::from_millis(40));
                            continue;
                        }
                        Err(error) => {
                            return Err(AdbError::Tunnel(format!(
                                "missing forward dummy byte: {error}"
                            ))
                            .into());
                        }
                    }
                    stream
                        .set_read_timeout(None)
                        .map_err(|e| AdbError::Tunnel(e.to_string()))?;
                }
                break stream;
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        *socket = Some(stream);
        first = false;
    }
    Ok(sockets)
}

fn read_device_meta(sock: &mut TcpStream) -> Result<DeviceMeta, MiravrynError> {
    let mut buf = [0u8; DEVICE_NAME_FIELD_LEN];
    sock.read_exact(&mut buf).map_err(|e| {
        MiravrynError::ServerFailed(format!("failed reading 64-byte DeviceMeta: {e}"))
    })?;
    Ok(DeviceMeta::from_bytes(&buf))
}

fn collect_server_log(lines: &Mutex<Vec<String>>) -> String {
    lines.lock().map(|v| v.join(" | ")).unwrap_or_default()
}

fn append_server_log(err: MiravrynError, server_log: &str) -> MiravrynError {
    let trimmed = server_log.trim();
    if trimmed.is_empty() {
        err
    } else {
        MiravrynError::ServerFailed(format!("{err}; server output: {trimmed}"))
    }
}

fn generate_scid_31bit() -> i32 {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos() ^ (d.as_secs() as u32))
        .unwrap_or(0x1357_2468);
    (nanos & 0x7fff_ffff) as i32
}
