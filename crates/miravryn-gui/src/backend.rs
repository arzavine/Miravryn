use std::io::{BufRead, BufReader, Cursor, Write};
use std::process::{ChildStdin, Command, Stdio};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

use base64::{Engine, engine::general_purpose::STANDARD};
use iced::{
    Task,
    futures::channel::{mpsc, oneshot},
    widget::image,
};
use miravryn_adb::{AdbCliFallback, AdbDeviceInfo};
use miravryn_core::{
    EngineHandle, SessionConfig,
    control::ControlSender,
    session::{request_session_stop, request_window_action},
};
use miravryn_protocol::ControlMsg;
use miravryn_render::WindowControlAction;
use serde::{Deserialize, Serialize};

use crate::profile::Draft;

pub fn background<T, M>(
    action: impl FnOnce() -> Result<T, String> + Send + 'static,
    message: impl FnOnce(Result<T, String>) -> M + Send + 'static,
) -> Task<M>
where
    T: Send + 'static,
    M: Send + 'static,
{
    let (send, receive) = oneshot::channel();
    std::thread::spawn(move || {
        let _ = send.send(action());
    });
    Task::perform(
        async move {
            receive
                .await
                .unwrap_or_else(|_| Err("The operation ended unexpectedly.".into()))
        },
        message,
    )
}

pub fn devices() -> Result<Vec<AdbDeviceInfo>, String> {
    EngineHandle::default()
        .list_devices()
        .map_err(|error| error.to_string())
}

pub fn endpoint(host: &str, port: &str) -> Result<String, String> {
    let host = host.trim().trim_start_matches('[').trim_end_matches(']');
    let port = port
        .trim()
        .parse::<u16>()
        .ok()
        .filter(|port| *port > 0)
        .ok_or("Enter a port from 1 to 65535.")?;
    if host.parse::<std::net::Ipv6Addr>().is_ok() {
        return Ok(format!("[{host}]:{port}"));
    }
    if !host.is_empty()
        && !host.starts_with('-')
        && host.len() <= 253
        && host
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-.".contains(&byte))
    {
        Ok(format!("{host}:{port}"))
    } else {
        Err("Enter a valid IP address or hostname.".into())
    }
}

pub fn connect(request: String, serial: Option<String>) -> Result<Vec<AdbDeviceInfo>, String> {
    let mut config = SessionConfig {
        serial,
        ..SessionConfig::default()
    };
    config.runtime.tcpip = Some(request);
    let mut engine = EngineHandle::default();
    let cfg = config.validate().map_err(|error| error.to_string())?;
    let selected = engine
        .discover_target(&cfg)
        .map_err(|error| error.to_string())?;
    let mut devices = engine.list_devices().map_err(|error| error.to_string())?;
    if let Some(index) = devices
        .iter()
        .position(|device| device.serial == selected.serial)
    {
        devices.swap(0, index);
    } else {
        devices.insert(0, selected);
    }
    Ok(devices)
}

pub fn pair(address: String, code: String) -> Result<String, String> {
    if code.len() != 6 || !code.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err("Enter the six-digit code shown by Android.".into());
    }
    let fallback = AdbCliFallback::resolve();
    let mut command = Command::new(fallback.executable());
    command
        .args(["pair", &address])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let mut child = command
        .spawn()
        .map_err(|error| format!("Could not start ADB pairing. {error}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = writeln!(stdin, "{code}");
    }
    let output = child
        .wait_with_output()
        .map_err(|error| error.to_string())?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    if output.status.success() && stdout.contains("Successfully paired") {
        return Ok(
            "Paired. Use the connection port shown on the main Wireless debugging screen.".into(),
        );
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let detail = stdout.lines().chain(stderr.lines()).find_map(|line| {
        line.find("error:")
            .map(|index| line[index..].replace(&code, "••••••"))
    });
    Err(detail.unwrap_or_else(|| {
        "Pairing failed. Check the address and request a fresh Android pairing code.".into()
    }))
}

#[derive(Debug, Clone)]
pub struct AndroidApp {
    pub name: String,
    pub package: String,
    pub icon: Option<image::Handle>,
    pub icon_png: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CameraMode {
    pub id: String,
    pub description: String,
    pub sizes: Vec<String>,
    pub fast_sizes: Vec<String>,
    pub fps: Vec<String>,
    pub fast_fps: Vec<String>,
    pub zoom_range: Option<(f32, f32)>,
}

#[derive(Debug, Clone, Default)]
pub struct Capabilities {
    pub video: Vec<(String, String)>,
    pub audio: Vec<(String, String)>,
    pub displays: Vec<(String, String)>,
}

pub fn capabilities(serial: String) -> Result<Capabilities, String> {
    let config = SessionConfig {
        serial: Some(serial),
        ..SessionConfig::default()
    }
    .validate()
    .map_err(|error| error.to_string())?;
    let output = EngineHandle::default()
        .run_enumeration(&config, true, true)
        .map_err(|error| error.to_string())?;
    let token = |line: &str, flag: &str| -> Option<String> {
        line.split_whitespace()
            .find_map(|word| word.strip_prefix(flag))
            .map(str::to_owned)
    };
    let mut found = Capabilities::default();
    for line in output.raw_output.lines() {
        if let (Some(codec), Some(name)) = (
            token(line, "--video-codec="),
            token(line, "--video-encoder="),
        ) {
            found.video.push((codec, name));
        }
        if let (Some(codec), Some(name)) = (
            token(line, "--audio-codec="),
            token(line, "--audio-encoder="),
        ) {
            found.audio.push((codec, name));
        }
        if let Some(id) = token(line, "--display-id=") {
            let name = if id == "0" {
                "Primary display".into()
            } else {
                format!("Display {id}")
            };
            let detail = line
                .split_once('(')
                .map(|(_, detail)| detail.trim_end_matches(')'));
            found.displays.push((
                id,
                detail.map_or_else(|| name.clone(), |detail| format!("{name} · {detail}")),
            ));
        }
    }
    Ok(found)
}

fn enumerate(serial: String, flag: &str) -> Result<String, String> {
    let mut config = SessionConfig {
        serial: Some(serial),
        ..SessionConfig::default()
    };
    config.advanced.enumeration.push(format!("{flag}=true"));
    let config = config.validate().map_err(|error| error.to_string())?;
    EngineHandle::default()
        .run_enumeration(&config, false, false)
        .map(|output| output.raw_output)
        .map_err(|error| error.to_string())
}

pub fn apps(serial: String) -> Result<Vec<AndroidApp>, String> {
    let output = enumerate(serial, "list_app_catalog")?;
    parse_apps(&output)
}

fn parse_apps(output: &str) -> Result<Vec<AndroidApp>, String> {
    if !output.lines().any(|line| line.trim() == "MIRAVRYN_APP_END") {
        return Err(
            "Android did not return a complete app catalog. Check the server artifact and retry."
                .into(),
        );
    }
    let mut apps = Vec::new();
    for json in output
        .lines()
        .filter_map(|line| line.strip_prefix("MIRAVRYN_APP "))
    {
        let (name, package, icon_png): (String, String, Option<String>) =
            serde_json::from_str(json)
                .map_err(|error| format!("Android returned an unreadable app entry. {error}"))?;
        let icon = icon_png.as_deref().and_then(app_icon);
        let icon_png = icon_png.filter(|_| icon.is_some());
        apps.push(AndroidApp {
            name,
            package,
            icon,
            icon_png,
        });
    }
    apps.sort_by_cached_key(|app| (app.name.to_lowercase(), app.package.clone()));
    Ok(apps)
}

pub fn app_icon(encoded: &str) -> Option<image::Handle> {
    STANDARD
        .decode(encoded)
        .ok()
        .and_then(|png| image_handle(&png))
}

pub fn image_handle(bytes: &[u8]) -> Option<image::Handle> {
    let (width, height, rgba) = image_rgba(bytes)?;
    Some(image::Handle::from_rgba(width, height, rgba))
}

pub fn image_rgba(bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().ok()?;
    let mut buffer = vec![0; reader.output_buffer_size()?];
    let result = reader.next_frame(&mut buffer).ok()?;
    buffer.truncate(result.buffer_size());
    let rgba = match result.color_type {
        png::ColorType::Rgba => buffer,
        png::ColorType::Rgb => buffer
            .chunks_exact(3)
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect(),
        png::ColorType::Grayscale => buffer.iter().flat_map(|p| [*p, *p, *p, 255]).collect(),
        png::ColorType::GrayscaleAlpha => buffer
            .chunks_exact(2)
            .flat_map(|p| [p[0], p[0], p[0], p[1]])
            .collect(),
        png::ColorType::Indexed => return None,
    };
    Some((result.width, result.height, rgba))
}

pub fn cameras(serial: String) -> Result<Vec<CameraMode>, String> {
    parse_cameras(&enumerate(serial, "list_camera_sizes")?)
}

fn parse_cameras(output: &str) -> Result<Vec<CameraMode>, String> {
    let mut modes: Vec<CameraMode> = Vec::new();
    let mut fast = false;
    fn fps(line: &str) -> Vec<String> {
        line.split_once("fps={")
            .and_then(|(_, rest)| rest.split_once('}'))
            .map(|(values, _)| {
                values
                    .split(',')
                    .map(str::trim)
                    .filter(|value| value.parse::<u16>().is_ok())
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default()
    }
    for line in output.lines() {
        let line = line.trim();
        if let Some((_, value)) = line.split_once("--camera-id=") {
            if let Some(id) = value.split_whitespace().next() {
                fast = false;
                let zoom_range = value
                    .split_once("zoom-range=[")
                    .and_then(|(_, rest)| rest.split_once(']'))
                    .and_then(|(pair, _)| pair.split_once(", "))
                    .and_then(|(min, max)| Some((min.parse().ok()?, max.parse().ok()?)));
                modes.push(CameraMode {
                    id: id.to_owned(),
                    description: value
                        .split_once('(')
                        .map_or("", |(_, desc)| desc.trim_end_matches(')'))
                        .to_owned(),
                    sizes: Vec::new(),
                    fast_sizes: Vec::new(),
                    fps: fps(value),
                    fast_fps: Vec::new(),
                    zoom_range,
                });
            }
        } else if line.starts_with("High speed capture") {
            fast = true;
        } else if let Some(size) = line
            .strip_prefix("- ")
            .and_then(|v| v.split_whitespace().next())
            && let Some(mode) = modes.last_mut()
            && size
                .split_once('x')
                .is_some_and(|(w, h)| w.parse::<u32>().is_ok() && h.parse::<u32>().is_ok())
        {
            let sizes = if fast {
                &mut mode.fast_sizes
            } else {
                &mut mode.sizes
            };
            if !sizes.iter().any(|existing| existing == size) {
                sizes.push(size.to_owned());
            }
            if fast {
                for rate in fps(line) {
                    if !mode.fast_fps.contains(&rate) {
                        mode.fast_fps.push(rate);
                    }
                }
            }
        }
    }
    if modes.is_empty() {
        return Err("No accessible cameras were reported. Check Android camera permissions and the privacy switch.".into());
    }
    Ok(modes)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Launch {
    pub device: String,
    pub setup: Draft,
    pub app: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Action {
    Stop,
    Fullscreen,
    Rotate,
    Topmost,
    DisplayPower(bool),
    Key(u32),
    Volume(u16),
    Brightness(u16),
    Open(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Event {
    RecordingStarted,
    Viewer {
        fullscreen: bool,
        topmost: bool,
    },
    Connected {
        controls: bool,
    },
    Volume(u16),
    Brightness(u16),
    Notice(String),
    Finished {
        frames: u64,
        tier: String,
        audio: bool,
    },
    Failed(String),
}

pub struct Live {
    stdin: ChildStdin,
    #[cfg(windows)]
    pid: u32,
}

impl Live {
    pub fn start(launch: &Launch) -> Result<(Self, mpsc::UnboundedReceiver<Event>), String> {
        let mut child = Command::new(std::env::current_exe().map_err(|error| error.to_string())?)
            .arg("--session-worker")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| error.to_string())?;
        let mut stdin = child
            .stdin
            .take()
            .ok_or("Live Surface input is unavailable.")?;
        let stdout = child
            .stdout
            .take()
            .ok_or("Live Surface output is unavailable.")?;
        #[cfg(windows)]
        let pid = child.id();
        let (send, receive) = mpsc::unbounded();
        std::thread::spawn(move || {
            let mut finished = false;
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if let Ok(event) = serde_json::from_str::<Event>(&line) {
                    finished |= matches!(event, Event::Finished { .. } | Event::Failed(_));
                    let _ = send.unbounded_send(event);
                }
            }
            let status = child.wait();
            if !finished {
                let _ = send.unbounded_send(Event::Failed(format!(
                    "Live Surface stopped unexpectedly ({status:?})."
                )));
            }
        });
        send_json(&mut stdin, launch).map_err(|error| error.to_string())?;
        Ok((
            Self {
                stdin,
                #[cfg(windows)]
                pid,
            },
            receive,
        ))
    }

    pub fn send(&mut self, action: Action) -> Result<(), String> {
        #[cfg(windows)]
        if matches!(action, Action::Fullscreen | Action::Rotate) {
            use windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow;
            let _ = unsafe { AllowSetForegroundWindow(self.pid) };
        }
        send_json(&mut self.stdin, &action).map_err(|error| error.to_string())
    }
}

fn send_json(mut output: impl Write, value: &impl Serialize) -> std::io::Result<()> {
    serde_json::to_writer(&mut output, value)?;
    writeln!(output)?;
    output.flush()
}

fn event(value: Event) {
    let _ = send_json(std::io::stdout().lock(), &value);
}

pub fn worker() {
    if let Err(error) = run_worker() {
        event(Event::Failed(error));
    }
}

fn run_worker() -> Result<(), String> {
    let mut launch_line = String::new();
    std::io::stdin()
        .read_line(&mut launch_line)
        .map_err(|error| error.to_string())?;
    let launch: Launch = serde_json::from_str(&launch_line).map_err(|error| error.to_string())?;
    let config = launch.setup.session(launch.device, launch.app)?;
    let controls = Arc::new(Mutex::new(None));
    let stop = Arc::new(AtomicBool::new(false));
    let thread_controls = controls.clone();
    let thread_stop = stop.clone();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            if let Ok(action) = serde_json::from_str::<Action>(&line) {
                if matches!(action, Action::Stop) {
                    break;
                }
                let sender = thread_controls.lock().ok().and_then(|slot| (*slot).clone());
                apply_action(action, sender);
            }
        }
        thread_stop.store(true, Ordering::Release);
        request_session_stop();
    });
    let summary = EngineHandle::default()
        .run_video_session_with_events(
            &config,
            |sender| {
                let enabled = sender.is_some();
                if let Ok(mut slot) = controls.lock() {
                    *slot = sender;
                }
                if stop.load(Ordering::Acquire) {
                    request_session_stop();
                } else {
                    event(Event::Connected { controls: enabled });
                }
            },
            |message| {
                use miravryn_protocol::DeviceMsg;
                match message {
                    DeviceMsg::Volume { permille } => event(Event::Volume(*permille)),
                    DeviceMsg::Brightness { permille } => event(Event::Brightness(*permille)),
                    _ => {}
                }
            },
            || event(Event::RecordingStarted),
        )
        .map_err(|error| error.to_string())?;
    event(Event::Finished {
        frames: summary.frames_presented,
        tier: summary
            .active_render_tier
            .map_or_else(String::new, |tier| tier.as_str().to_owned()),
        audio: summary.audio.packets > 0,
    });
    Ok(())
}

fn apply_action(action: Action, sender: Option<ControlSender>) {
    let window_action = match action {
        Action::Fullscreen => Some(WindowControlAction::ToggleFullscreen),
        Action::Topmost => Some(WindowControlAction::ToggleAlwaysOnTop),
        Action::Rotate => Some(WindowControlAction::RotateDisplay(1)),
        _ => None,
    };
    let sent = if let Some(action) = window_action {
        if let Some(state) = request_window_action(action) {
            event(Event::Viewer {
                fullscreen: state.fullscreen,
                topmost: state.topmost,
            });
            true
        } else {
            false
        }
    } else if let Some(sender) = sender {
        match action {
            Action::DisplayPower(on) => sender.send_priority(ControlMsg::SetDisplayPower { on }),
            Action::Key(keycode) => [0, 1].into_iter().all(|action| {
                sender.send_priority(ControlMsg::InjectKeycode {
                    action,
                    keycode,
                    repeat: 0,
                    metastate: 0,
                })
            }),
            Action::Volume(permille) => sender.send(ControlMsg::SetVolume { permille }),
            Action::Brightness(permille) => sender.send(ControlMsg::SetBrightness { permille }),
            Action::Open(name) => sender.send_priority(ControlMsg::StartApp { name }),
            _ => false,
        }
    } else {
        false
    };
    if !sent {
        event(Event::Notice(
            "That control is unavailable for the current session.".into(),
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn android_camera_capabilities_keep_regular_and_fast_modes_separate() {
        let cameras = parse_cameras(
            "    --camera-id=0    (back, 1920x1080, fps={24, 30}, zoom-range=[1, 3.5])\n        - 1920x1080\n      High speed capture (--camera-high-speed):\n        - 1280x720 (fps={120})\n    --camera-id=1    (front, 1280x720, fps={30})\n        - 1280x720"
        ).unwrap();
        assert_eq!(cameras[0].fps, ["24", "30"]);
        assert_eq!(cameras[0].sizes, ["1920x1080"]);
        assert_eq!(cameras[0].fast_fps, ["120"]);
        assert_eq!(cameras[0].fast_sizes, ["1280x720"]);
        assert_eq!(cameras[0].zoom_range, Some((1.0, 3.5)));
        assert!(cameras[1].fast_sizes.is_empty());
    }

    #[test]
    fn catalog_preserves_spaces_and_falls_back_for_missing_icons() {
        let list = parse_apps(
            "MIRAVRYN_APP [\"A long app name\",\"example.app\",null]\nMIRAVRYN_APP_END\n",
        )
        .unwrap();
        assert_eq!(list[0].name, "A long app name");
        assert_eq!(list[0].package, "example.app");
        assert!(list[0].icon.is_none());
        assert!(parse_apps("server error").is_err());
    }

    #[test]
    fn catalog_keeps_decodable_icon_bytes_for_recent_entries() {
        let png = STANDARD.encode(include_bytes!("../../../logo.png"));
        let entry = serde_json::json!(["Example", "example.app", png]);
        let apps = parse_apps(&format!("MIRAVRYN_APP {entry}\nMIRAVRYN_APP_END\n")).unwrap();
        assert!(apps[0].icon.is_some());
        assert!(app_icon(apps[0].icon_png.as_deref().unwrap()).is_some());
        assert!(app_icon("corrupt").is_none());
    }

    #[test]
    fn valid_adb_endpoint_wraps_ipv6() {
        assert_eq!(endpoint("::1", "5555").unwrap(), "[::1]:5555");
        assert!(endpoint("--help", "5555").is_err());
        assert!(endpoint("local", "0").is_err());
    }
}
