use miravryn_i18n::tr;

use std::{
    collections::HashMap,
    net::SocketAddr,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use iced::{Subscription, Task, widget::image};
use miravryn_adb::{
    AdbClient, AdbClientConfig, AdbDeviceInfo, AdbDeviceState, AdbTransportKind,
    wireless::{self, Discovery, ServiceKind, WirelessService, canonical_guid, unique_endpoint},
};
use miravryn_core::EngineHandle;
use serde::{Deserialize, Serialize};

use crate::{
    app::{Launcher, Message, Method, Page},
    backend,
};

const INVITATION_LIFETIME: Duration = Duration::from_secs(100);
const DISCOVERY_WINDOW: Duration = Duration::from_secs(12);
const RETRY_DELAYS: [Duration; 3] = [
    Duration::ZERO,
    Duration::from_secs(3),
    Duration::from_secs(9),
];
const ADVERTISE_WAIT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PairMethod {
    #[default]
    Qr,
    Manual,
}

#[derive(Clone)]
pub struct ManualCode(pub String);

impl std::fmt::Debug for ManualCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ManualCode([redacted])")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DeviceIdentity {
    Wireless(String),
    Hardware(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RememberedDevice {
    pub identity: DeviceIdentity,
    pub label: String,
    pub last_endpoint: String,
    pub last_success_unix: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedConnections {
    pub remembered: Vec<RememberedDevice>,
    pub auto_reconnect: bool,
    pub last_wireless: Option<DeviceIdentity>,
}

impl SavedConnections {
    fn remember(&mut self, device: &AdbDeviceInfo, identity: DeviceIdentity, endpoint: &str) {
        let entry = RememberedDevice {
            identity: identity.clone(),
            label: Launcher::device_label_for_storage(device),
            last_endpoint: endpoint.to_owned(),
            last_success_unix: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |elapsed| elapsed.as_secs()),
        };
        self.remembered.retain(|old| old.identity != identity);
        self.remembered.insert(0, entry);
        self.remembered.truncate(16);
        self.last_wireless = Some(identity);
    }

    fn suppress_last(&mut self, identity: &DeviceIdentity) {
        if self.last_wireless.as_ref() == Some(identity) {
            self.last_wireless = None;
        }
    }

    fn forget(&mut self, identity: &DeviceIdentity) {
        self.suppress_last(identity);
        self.remembered.retain(|entry| &entry.identity != identity);
    }
}

pub struct Invitation {
    service: String,
    secret: String,
    expires: Instant,
    pub qr: image::Handle,
}

fn payload(service: &str, secret: &str) -> String {
    format!("WIFI:T:ADB;S:{service};P:{secret};;")
}

fn token() -> Result<String, &'static str> {
    // Rejection sampling keeps the ASCII alphabet uniform and avoids QR escaping.
    const ALPHABET: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789";
    let mut token = String::with_capacity(12);
    while token.len() < 12 {
        let mut random = [0_u8; 20];
        getrandom::fill(&mut random)
            .map_err(|_| tr("ui.could.not.generate.a.secure.pairing.invitation"))?;
        for byte in random.into_iter().filter(|byte| *byte < 252) {
            token.push(ALPHABET[byte as usize % ALPHABET.len()] as char);
            if token.len() == 12 {
                break;
            }
        }
    }
    Ok(token)
}

impl Invitation {
    fn create(now: Instant) -> Result<Self, &'static str> {
        let service = format!("studio-{}", &token()?[..10]);
        let secret = token()?;
        let qr = qrcode::QrCode::with_error_correction_level(
            payload(&service, &secret),
            qrcode::EcLevel::M,
        )
        .map_err(|_| tr("ui.could.not.encode.the.android.qr.code"))?;
        let width = qr.width();
        let pixels_per_module = 8;
        let side = (width + 8) * pixels_per_module;
        let mut rgba = vec![255; side * side * 4];
        for y in 0..width {
            for x in 0..width {
                if qr[(x, y)] == qrcode::Color::Dark {
                    for row in 0..pixels_per_module {
                        let start = (((y + 4) * pixels_per_module + row) * side
                            + (x + 4) * pixels_per_module)
                            * 4;
                        for pixel in rgba[start..start + pixels_per_module * 4].chunks_exact_mut(4)
                        {
                            pixel.copy_from_slice(&[0, 0, 0, 255]);
                        }
                    }
                }
            }
        }
        Ok(Self {
            service,
            secret,
            expires: now + INVITATION_LIFETIME,
            qr: image::Handle::from_rgba(side as u32, side as u32, rgba),
        })
    }

    fn target(&self, now: Instant, services: &[WirelessService]) -> Option<SocketAddr> {
        (now < self.expires)
            .then(|| unique_endpoint(services, ServiceKind::Pairing, &self.service))
            .flatten()
    }

    pub fn seconds_left(&self) -> u64 {
        self.expires
            .saturating_duration_since(Instant::now())
            .as_secs()
    }
}

#[derive(Default)]
pub enum PairState {
    #[default]
    Idle,
    Scan(Invitation),
    Pairing,
    Paired {
        guid: String,
        deadline: Instant,
    },
    ManualFallback(Option<String>),
    ManualConnection,
    Connecting,
    Complete,
    Cancelled,
    Expired,
    Error(String),
}

impl PairState {
    pub fn description(&self) -> &str {
        match self {
            Self::Idle => tr("ui.create.a.temporary.pairing.invitation"),
            Self::Scan(_) => tr("ui.waiting.for.android.to.scan"),
            Self::Pairing => tr("ui.android.found.pairing.securely"),
            Self::Paired { .. } => tr("ui.paired.finding.the.connection.port"),
            Self::ManualFallback(_) => tr("ui.enter.the.connection.port.to.finish"),
            Self::ManualConnection => tr("ui.connect.a.phone.you.ve.already.paired"),
            Self::Connecting => tr("ui.checking.android.authorization"),
            Self::Complete => tr("ui.authorized.and.ready.to.mirror"),
            Self::Cancelled => tr("ui.pairing.cancelled"),
            Self::Expired => tr("ui.qr.code.expired.generate.a.new.invitation"),
            Self::Error(message) => message,
        }
    }

    pub fn shows_connection_form(&self) -> bool {
        matches!(self, Self::ManualFallback(_) | Self::ManualConnection)
    }

    pub fn is_pairing(&self) -> bool {
        matches!(
            self,
            Self::Scan(_) | Self::Pairing | Self::Paired { .. } | Self::Connecting
        )
    }
}

#[derive(Clone, Debug)]
pub enum WirelessMessage {
    Tick,
    Mode(PairMethod),
    Generate,
    Cancel,
    PairManual,
    TogglePairingHelp,
    OpenConnectionForm,
    ReturnToPairing,
    ConnectManual(String),
    ConnectKnown(DeviceIdentity),
    ConnectDiscovered(String),
    EnableClassic(String),
    Disconnect(String),
    Forget(DeviceIdentity),
    AutoReconnect(bool),
    ToggleDetails,
    DiscoveryReady(Result<Arc<Discovery>, String>),
    Finished(Result<Outcome, String>),
}

#[derive(Clone, Debug)]
pub enum Outcome {
    Paired(Option<String>),
    Connected {
        devices: Vec<AdbDeviceInfo>,
        identity: Option<DeviceIdentity>,
        endpoint: String,
    },
    Devices(Vec<AdbDeviceInfo>),
}

enum Operation {
    Pair,
    PairConnect(Option<String>),
    Connect,
    Auto,
    Disconnect,
}

struct Job {
    operation: Operation,
    cancel: Arc<AtomicBool>,
}

#[derive(Default)]
pub struct Connectivity {
    pub mode: PairMethod,
    pub state: PairState,
    pub services: Vec<WirelessService>,
    pub discovery_error: bool,
    pub details: bool,
    pub show_pairing_help: bool,
    verified: HashMap<String, DeviceIdentity>,
    discovery: Option<Arc<Discovery>>,
    starting_discovery: bool,
    job: Option<Job>,
    next_refresh: Option<Instant>,
    retry: Retry,
}

#[derive(Default)]
struct Retry {
    endpoint: Option<SocketAddr>,
    attempts: usize,
    due: Option<Instant>,
}

impl Retry {
    fn pending(&mut self, endpoint: Option<SocketAddr>, now: Instant) -> Option<SocketAddr> {
        if endpoint != self.endpoint {
            self.endpoint = endpoint;
            self.attempts = 0;
            self.due = None;
        }
        let endpoint = endpoint?;
        (self.attempts < RETRY_DELAYS.len() && self.due.is_none_or(|due| now >= due))
            .then_some(endpoint)
    }

    fn attempted(&mut self, now: Instant) {
        self.attempts += 1;
        self.due = RETRY_DELAYS.get(self.attempts).map(|delay| now + *delay);
    }
}

impl Connectivity {
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }

    pub fn identity(&self, serial: &str) -> Option<DeviceIdentity> {
        self.verified.get(serial).cloned().or_else(|| {
            canonical_guid(
                serial
                    .trim_end_matches('.')
                    .strip_suffix("._adb-tls-connect._tcp")?,
            )
            .map(DeviceIdentity::Wireless)
        })
    }

    pub fn update_verified(&mut self, devices: &[AdbDeviceInfo]) {
        self.verified.retain(|serial, _| {
            devices
                .iter()
                .any(|device| &device.serial == serial && device.state == AdbDeviceState::Device)
        });
    }

    fn start(
        &mut self,
        operation: Operation,
        f: impl FnOnce(&AtomicBool) -> Result<Outcome, String> + Send + 'static,
    ) -> Task<Message> {
        if self.busy() {
            return Task::none();
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.job = Some(Job {
            operation,
            cancel: cancel.clone(),
        });
        backend::background(
            move || f(&cancel),
            |result| Message::Wireless(WirelessMessage::Finished(result)),
        )
    }

    pub fn cancel_pairing(&mut self) {
        if let Some(job) = &self.job
            && matches!(job.operation, Operation::Pair | Operation::PairConnect(_))
        {
            job.cancel.store(true, Ordering::Release);
        }
        if self.state.is_pairing() {
            self.state = PairState::Cancelled;
        }
    }

    pub fn cancel_all(&mut self) {
        if let Some(job) = &self.job {
            job.cancel.store(true, Ordering::Release);
        }
        self.cancel_pairing();
        self.discovery = None;
        self.services.clear();
    }
}

impl Drop for Connectivity {
    fn drop(&mut self) {
        self.cancel_all();
    }
}

impl RememberedDevice {
    pub fn available(&self, services: &[WirelessService]) -> Option<SocketAddr> {
        match &self.identity {
            DeviceIdentity::Wireless(guid) => unique_endpoint(services, ServiceKind::Tls, guid),
            DeviceIdentity::Hardware(_) => None,
        }
    }
}

fn client() -> AdbClient {
    AdbClient::new(AdbClientConfig {
        io_timeout: Duration::from_secs(4),
        ..Default::default()
    })
}

fn device_guid(device: &AdbDeviceInfo) -> Option<&str> {
    device
        .serial
        .trim_end_matches('.')
        .strip_suffix("._adb-tls-connect._tcp")
}

fn wireless_identity(
    reported_guid: Option<&str>,
    expected: Option<&DeviceIdentity>,
    read_serial: impl FnOnce() -> Option<String>,
) -> Option<DeviceIdentity> {
    if let Some(reported) = reported_guid.map(str::trim).filter(|guid| !guid.is_empty()) {
        return canonical_guid(reported).map(DeviceIdentity::Wireless);
    }
    let Some(DeviceIdentity::Wireless(paired)) = expected else {
        return None;
    };
    // Android may hide its wireless GUID from shell. AOSP embeds ro.serialno in the
    // paired GUID; corroborate it over the authorized transport before trusting a match.
    let (serial, suffix) = paired.strip_prefix("adb-")?.rsplit_once('-')?;
    if serial.is_empty() || suffix.len() != 6 || !suffix.bytes().all(|b| b.is_ascii_alphanumeric())
    {
        return None;
    }
    read_serial()?
        .trim()
        .eq_ignore_ascii_case(serial)
        .then(|| DeviceIdentity::Wireless(paired.clone()))
}

fn connect_device(
    endpoint: &str,
    wireless: bool,
    expected: Option<&DeviceIdentity>,
    cancel: &AtomicBool,
) -> Result<Outcome, String> {
    EngineHandle::default()
        .ensure_adb_daemon_ready()
        .map_err(|error| error.to_string())?;
    let client = client();
    if cancel.load(Ordering::Acquire) {
        return Err(tr("ui.connection.cancelled").into());
    }
    let previous = client.list_devices().map_err(|error| error.to_string())?;
    // An ADB distribution that already connected this GUID needs no second transport.
    let ready_guid = expected
        .and_then(|identity| match identity {
            DeviceIdentity::Wireless(guid) => previous.iter().find(|device| {
                device.state == AdbDeviceState::Device
                    && device_guid(device).is_some_and(|value| guid.eq_ignore_ascii_case(value))
            }),
            _ => None,
        })
        .map(|device| device.serial.clone());
    let serial = ready_guid.as_deref().unwrap_or(endpoint);
    let was_present = previous
        .iter()
        .any(|device| device.serial == serial && device.state == AdbDeviceState::Device);
    if !was_present {
        if cancel.load(Ordering::Acquire) {
            return Err(tr("ui.connection.cancelled").into());
        }
        let _ = client
            .connect_device(endpoint)
            .map_err(|_| tr("ui.could.not.reach.the.android.debugging.endpoint").to_owned())?;
    }
    let until = Instant::now() + ADB_ADVERTISING_SETTLE;
    loop {
        if cancel.load(Ordering::Acquire) {
            if !was_present {
                let _ = client.disconnect_device(endpoint);
            }
            return Err(tr("ui.connection.cancelled").into());
        }
        let mut devices = client.list_devices().map_err(|error| error.to_string())?;
        if let Some(index) = devices.iter().position(|device| device.serial == serial) {
            let device = &devices[index];
            if device.state == AdbDeviceState::Unauthorized {
                if expected.is_some() {
                    return Err(
                        tr("ui.android.authorization.is.required.again.pair.the.device").into(),
                    );
                }
                return Err(
                    tr("ui.android.is.awaiting.authorization.approve.debugging.on.the").into(),
                );
            }
            if device.state == AdbDeviceState::Device {
                let identity = if wireless {
                    let property = if device_guid(device).is_none() {
                        client.shell(serial, "getprop persist.adb.wifi.guid").ok()
                    } else {
                        None
                    };
                    wireless_identity(
                        device_guid(device).or(property.as_deref()),
                        expected,
                        || client.shell(serial, "getprop ro.serialno").ok(),
                    )
                } else {
                    client
                        .shell(serial, "getprop ro.serialno")
                        .ok()
                        .and_then(|value| {
                            let value = value.trim();
                            (!value.is_empty()
                                && value.len() <= 128
                                && value != "unknown"
                                && value.bytes().all(|byte| {
                                    byte.is_ascii_alphanumeric()
                                        || matches!(byte, b'-' | b'_' | b'.')
                                }))
                            .then(|| DeviceIdentity::Hardware(value.to_owned()))
                        })
                };
                if expected.is_some_and(|id| Some(id) != identity.as_ref()) {
                    if !was_present {
                        let _ = client.disconnect_device(endpoint);
                    }
                    return Err(tr("ui.could.not.verify.the.android.device.s.identity").into());
                }
                if cancel.load(Ordering::Acquire) {
                    continue;
                }
                devices.swap(0, index);
                return Ok(Outcome::Connected {
                    devices,
                    identity,
                    endpoint: endpoint.to_owned(),
                });
            }
        }
        if Instant::now() >= until {
            if expected.is_some() {
                return Err(
                    tr("ui.the.android.connection.was.not.authorized.check.wireless").into(),
                );
            }
            return Err(tr("ui.android.is.not.ready.check.the.connection.port").into());
        }
        std::thread::sleep(Duration::from_millis(140));
    }
}

const ADB_ADVERTISING_SETTLE: Duration = Duration::from_secs(3);

fn pair_device(address: String, secret: String, cancel: &AtomicBool) -> Result<Outcome, String> {
    if cancel.load(Ordering::Acquire) {
        return Err(tr("ui.pairing.cancelled.2").into());
    }
    EngineHandle::default()
        .ensure_adb_daemon_ready()
        .map_err(|error| error.to_string())?;
    wireless::pair(&address, &secret, cancel).map(Outcome::Paired)
}

fn manual_pairing_address(input: &str, code: &str) -> Result<String, &'static str> {
    let missing_host = tr("ui.enter.the.ip.address.or.hostname.shown.on");
    let missing_port = tr("ui.include.the.pairing.port.after.the.colon");
    let invalid_address = tr("ui.enter.the.address.as.shown.on.android.for");
    let input = input.trim();
    if input.is_empty() {
        return Err(missing_host);
    }
    let (host, port) = if let Some(bracketed) = input.strip_prefix('[') {
        let (host, tail) = bracketed.split_once(']').ok_or(invalid_address)?;
        if host.is_empty() {
            return Err(missing_host);
        }
        if host.parse::<std::net::Ipv6Addr>().is_err() {
            return Err(invalid_address);
        }
        let port = if tail.is_empty() {
            return Err(missing_port);
        } else {
            tail.strip_prefix(':').ok_or(invalid_address)?
        };
        (host, port)
    } else {
        let (host, port) = input.split_once(':').unwrap_or((input, ""));
        let host = host.trim();
        if host.is_empty() {
            return Err(missing_host);
        }
        let ipv4 = host.parse::<std::net::Ipv4Addr>().is_ok();
        let numeric_address =
            host.contains('.') && host.bytes().all(|b| b.is_ascii_digit() || b == b'.');
        let hostname = !numeric_address
            && host
                .strip_suffix('.')
                .unwrap_or(host)
                .split('.')
                .all(|label| {
                    let bytes = label.as_bytes();
                    bytes.len() <= 63
                        && bytes.first().is_some_and(u8::is_ascii_alphanumeric)
                        && bytes.last().is_some_and(u8::is_ascii_alphanumeric)
                        && bytes
                            .iter()
                            .all(|b| b.is_ascii_alphanumeric() || *b == b'-')
                });
        if !(ipv4 || hostname) || port.contains(':') {
            return Err(invalid_address);
        }
        (host, port)
    };
    if port.trim().is_empty() {
        return Err(missing_port);
    }
    let port = port.trim();
    if !port.bytes().all(|b| b.is_ascii_digit()) || !port.parse::<u16>().is_ok_and(|port| port > 0)
    {
        return Err(tr("ui.enter.a.pairing.port.from.1.to.65535"));
    }
    let address = backend::endpoint(host, port).map_err(|_| invalid_address)?;
    if code.len() != 6 || !code.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(tr("ui.enter.the.six.digit.pairing.code.shown.on"));
    }
    Ok(address)
}

impl Launcher {
    pub(crate) fn wireless_subscription(&self) -> Subscription<Message> {
        if self.exit.is_some() {
            return Subscription::none();
        }
        let active = self.page == Page::Devices
            || self.wireless.busy()
            || self.preferences.connections.auto_reconnect
                && self.preferences.connections.last_wireless.is_some();
        if active {
            let speed = if matches!(
                self.wireless.state,
                PairState::Scan(_) | PairState::Paired { .. }
            ) {
                400
            } else {
                1_500
            };
            iced::time::every(Duration::from_millis(speed))
                .map(|_| Message::Wireless(WirelessMessage::Tick))
        } else {
            Subscription::none()
        }
    }

    pub(crate) fn stop_wireless_page(&mut self) {
        self.wireless.cancel_pairing();
        self.wireless.show_pairing_help = false;
        self.code.clear();
        if !self.preferences.connections.auto_reconnect
            || self.preferences.connections.last_wireless.is_none()
        {
            self.wireless.discovery = None;
            self.wireless.services.clear();
            self.wireless.discovery_error = false;
        }
    }

    fn begin_wireless_connect(
        &mut self,
        endpoint: String,
        expected: Option<DeviceIdentity>,
        op: Operation,
        wireless: bool,
    ) -> Task<Message> {
        self.wireless.start(op, move |cancel| {
            connect_device(&endpoint, wireless, expected.as_ref(), cancel)
        })
    }

    fn wireless_tick(&mut self) -> Task<Message> {
        let now = Instant::now();
        if let Some(discovery) = &self.wireless.discovery {
            discovery.update(&mut self.wireless.services);
        } else if !self.wireless.starting_discovery && !self.wireless.discovery_error {
            self.wireless.starting_discovery = true;
            return backend::background(
                || {
                    Discovery::start()
                        .map(Arc::new)
                        .map_err(|_| tr("ui.local.wireless.discovery.is.unavailable").into())
                },
                |result| Message::Wireless(WirelessMessage::DiscoveryReady(result)),
            );
        }
        if let PairState::Scan(invitation) = &self.wireless.state {
            if invitation.expires <= now {
                self.wireless.state = PairState::Expired;
            } else if !self.wireless.busy()
                && self.busy.is_none()
                && let Some(target) = invitation.target(now, &self.wireless.services)
                && let PairState::Scan(invitation) =
                    std::mem::replace(&mut self.wireless.state, PairState::Pairing)
            {
                self.wireless_host = target.ip().to_string();
                self.wireless_port.clear();
                return self.wireless.start(Operation::Pair, move |cancel| {
                    pair_device(target.to_string(), invitation.secret, cancel)
                });
            }
        }
        if let PairState::Paired { guid, deadline } = &self.wireless.state {
            if !self.wireless.busy()
                && self.busy.is_none()
                && let Some(address) =
                    unique_endpoint(&self.wireless.services, ServiceKind::Tls, guid)
            {
                let guid = guid.clone();
                self.wireless.state = PairState::Connecting;
                return self.begin_wireless_connect(
                    address.to_string(),
                    Some(DeviceIdentity::Wireless(guid.clone())),
                    Operation::PairConnect(Some(guid)),
                    true,
                );
            }
            if now >= *deadline {
                self.wireless.state = PairState::ManualFallback(Some(guid.clone()));
            }
        }
        if self.live.is_none()
            && self.busy.is_none()
            && !self.wireless.busy()
            && !matches!(
                self.wireless.state,
                PairState::Scan(_) | PairState::Paired { .. }
            )
            && self.preferences.connections.auto_reconnect
            && let Some(DeviceIdentity::Wireless(guid)) =
                &self.preferences.connections.last_wireless
        {
            let endpoint = unique_endpoint(&self.wireless.services, ServiceKind::Tls, guid);
            let connected = self.devices.iter().any(|device| device.state == AdbDeviceState::Device
                && matches!(self.wireless.identity(&device.serial), Some(DeviceIdentity::Wireless(name)) if name == *guid));
            if connected {
                self.wireless.retry = Retry::default();
            } else if let Some(address) = self.wireless.retry.pending(endpoint, now) {
                let guid = guid.clone();
                self.wireless.retry.attempted(now);
                return self.begin_wireless_connect(
                    address.to_string(),
                    Some(DeviceIdentity::Wireless(guid)),
                    Operation::Auto,
                    true,
                );
            }
        }
        if self.busy.is_none()
            && !self.wireless.busy()
            && self.wireless.next_refresh.is_none_or(|due| now >= due)
        {
            self.wireless.next_refresh = Some(now + ADVERTISE_WAIT);
            return self.refresh();
        }
        Task::none()
    }

    pub(crate) fn update_wireless(&mut self, message: WirelessMessage) -> Task<Message> {
        use WirelessMessage::*;
        let idle = self.live.is_none() && self.busy.is_none() && !self.wireless.busy();
        match message {
            Tick => return self.wireless_tick(),
            DiscoveryReady(result) => {
                self.wireless.starting_discovery = false;
                if self.page == Page::Devices || self.preferences.connections.auto_reconnect {
                    match result {
                        Ok(discovery) => self.wireless.discovery = Some(discovery),
                        Err(_) => self.wireless.discovery_error = true,
                    }
                }
            }
            Mode(mode) => {
                let changed = self.wireless.mode != mode;
                if changed {
                    self.wireless.show_pairing_help = false;
                    let waiting_for_scan = matches!(self.wireless.state, PairState::Scan(_));
                    self.wireless.cancel_pairing();
                    if waiting_for_scan {
                        self.wireless.state = PairState::Idle;
                    }
                }
                self.wireless.mode = mode;
                if changed
                    && mode == PairMethod::Qr
                    && matches!(self.wireless.state, PairState::Idle | PairState::Cancelled)
                {
                    return self.update_wireless(Generate);
                }
            }
            Generate if self.live.is_none() && !self.wireless.busy() => {
                self.wireless.state = match Invitation::create(Instant::now()) {
                    Ok(invitation) => PairState::Scan(invitation),
                    Err(error) => PairState::Error(error.into()),
                };
            }
            Cancel => self.wireless.cancel_pairing(),
            TogglePairingHelp => self.wireless.show_pairing_help = !self.wireless.show_pairing_help,
            OpenConnectionForm if idle => {
                self.wireless.cancel_pairing();
                self.wireless.state = PairState::ManualConnection;
            }
            ReturnToPairing if idle => self.wireless.state = PairState::Idle,
            PairManual if idle && !self.wireless.state.is_pairing() => {
                let address = match manual_pairing_address(&self.pair_address, &self.code) {
                    Ok(address) => address,
                    Err(error) => {
                        self.wireless.state = PairState::Error(error.into());
                        return Task::none();
                    }
                };
                if let Some((host, _)) = address.rsplit_once(':') {
                    self.wireless_host = host.to_owned();
                }
                self.wireless_port.clear();
                let code = std::mem::take(&mut self.code);
                self.wireless.state = PairState::Pairing;
                return self.wireless.start(Operation::Pair, move |cancel| {
                    pair_device(address, code, cancel)
                });
            }
            ConnectManual(address) if idle => {
                let wireless = self.method == Method::Wireless;
                if wireless && !self.wireless.state.shows_connection_form() {
                    return Task::none();
                }
                let guid = match &self.wireless.state {
                    PairState::ManualFallback(guid) if wireless => guid.clone(),
                    _ => None,
                };
                if wireless {
                    self.wireless.state = PairState::Connecting;
                }
                return self.begin_wireless_connect(
                    address,
                    guid.clone().map(DeviceIdentity::Wireless),
                    if wireless {
                        Operation::PairConnect(guid)
                    } else {
                        Operation::Connect
                    },
                    wireless,
                );
            }
            ConnectKnown(identity) if idle => {
                if let Some(known) = self
                    .preferences
                    .connections
                    .remembered
                    .iter()
                    .find(|entry| entry.identity == identity)
                {
                    let wireless = matches!(identity, DeviceIdentity::Wireless(_));
                    let endpoint = known
                        .available(&self.wireless.services)
                        .map(|address| address.to_string())
                        .unwrap_or_else(|| known.last_endpoint.clone());
                    if !endpoint.is_empty() {
                        if wireless && known.available(&self.wireless.services).is_none() {
                            self.method = Method::Wireless;
                            self.wireless.mode = PairMethod::Manual;
                            if let Ok(address) = endpoint.parse::<SocketAddr>() {
                                self.wireless_host = address.ip().to_string();
                                self.wireless_port = address.port().to_string();
                            }
                            self.wireless.state = PairState::ManualFallback(match identity {
                                DeviceIdentity::Wireless(guid) => Some(guid),
                                _ => None,
                            });
                            return Self::scroll_top(Page::Devices);
                        } else {
                            return self.begin_wireless_connect(
                                endpoint,
                                Some(identity),
                                Operation::Connect,
                                wireless,
                            );
                        }
                    }
                }
            }
            ConnectDiscovered(instance) if idle => {
                if let Some(endpoint) =
                    unique_endpoint(&self.wireless.services, ServiceKind::Legacy, &instance)
                {
                    return self.begin_wireless_connect(
                        endpoint.to_string(),
                        None,
                        Operation::Connect,
                        false,
                    );
                }
            }
            EnableClassic(serial) if idle => {
                return self.wireless.start(Operation::Connect, move |cancel| {
                    let devices = backend::connect(String::new(), Some(serial))?;
                    let address = devices
                        .first()
                        .ok_or(tr("ui.android.connection.is.unavailable"))?
                        .serial
                        .clone();
                    connect_device(&address, false, None, cancel)
                });
            }
            ToggleDetails => self.wireless.details = !self.wireless.details,
            Disconnect(serial) if idle => {
                if !self.devices.iter().any(|device| {
                    device.serial == serial && device.transport_kind == AdbTransportKind::TcpIp
                }) {
                    return Task::none();
                }
                // Suppression precedes the request so background reconnection can't race Disconnect.
                self.preferences.connections.last_wireless = None;
                self.save_connections();
                return self.wireless.start(Operation::Disconnect, move |_| {
                    let adb = client();
                    adb.disconnect_device(&serial)
                        .map_err(|error| error.to_string())?;
                    let devices = adb.list_devices().map_err(|error| error.to_string())?;
                    if devices.iter().any(|device| {
                        device.serial == serial && device.state == AdbDeviceState::Device
                    }) {
                        return Err(tr("ui.adb.still.reports.this.device.as.connected").into());
                    }
                    Ok(Outcome::Devices(devices))
                });
            }
            Forget(identity) => {
                if self.preferences.connections.last_wireless.as_ref() == Some(&identity) {
                    self.cancel_automatic_reconnect();
                }
                self.preferences.connections.forget(&identity);
                self.save_connections();
                if self.page != Page::Devices
                    && self.preferences.connections.last_wireless.is_none()
                {
                    self.wireless.discovery = None;
                }
            }
            AutoReconnect(value) => {
                self.preferences.connections.auto_reconnect = value;
                if !value {
                    self.cancel_automatic_reconnect();
                }
                self.wireless.retry = Retry::default();
                self.save_connections();
            }
            Finished(result) => {
                let Some(job) = self.wireless.job.take() else {
                    return Task::none();
                };
                // Keep the process alive until an in-flight pairing child has been reaped.
                if let Some(id) = self.exit.filter(|_| self.live.is_none()) {
                    return iced::window::close(id);
                }
                if job.cancel.load(Ordering::Acquire) {
                    return Task::none();
                }
                match result {
                    Ok(Outcome::Paired(guid)) => {
                        if let Some(guid) = &guid
                            && unique_endpoint(&self.wireless.services, ServiceKind::Tls, guid)
                                .is_none()
                        {
                            // Kick off fresh DNS-SD queries after pairing instead of waiting for
                            // the passive browser's next query during the connection window.
                            self.wireless.discovery = None;
                            self.wireless.services.clear();
                            self.wireless.discovery_error = false;
                        }
                        self.wireless.state =
                            guid.map_or(PairState::ManualFallback(None), |guid| {
                                PairState::Paired {
                                    guid,
                                    deadline: Instant::now() + DISCOVERY_WINDOW,
                                }
                            });
                    }
                    Ok(Outcome::Connected {
                        devices,
                        identity,
                        endpoint,
                    }) => {
                        if let (Some(device), Some(identity)) = (devices.first(), identity) {
                            self.preferences.connections.remember(
                                device,
                                identity.clone(),
                                &endpoint,
                            );
                            self.wireless
                                .verified
                                .insert(device.serial.clone(), identity);
                        }
                        let select =
                            !matches!(job.operation, Operation::Auto) || self.ready().is_none();
                        self.set_devices(devices, select);
                        self.save_connections();
                        if matches!(job.operation, Operation::PairConnect(_)) {
                            self.wireless.state = PairState::Complete;
                        }
                        self.notice(tr("ui.android.connection.ready"), false);
                    }
                    Ok(Outcome::Devices(devices)) => {
                        self.set_devices(devices, false);
                        self.notice(tr("ui.wireless.device.disconnected"), false);
                    }
                    Err(error) => {
                        match job.operation {
                            Operation::Pair => {
                                self.wireless.state = PairState::Error(error);
                                return Task::none();
                            }
                            Operation::PairConnect(guid) => {
                                self.wireless.state = PairState::ManualFallback(guid)
                            }
                            _ => {}
                        }
                        self.notice(error, true);
                    }
                }
            }
            _ => {}
        }
        Task::none()
    }

    fn cancel_automatic_reconnect(&mut self) {
        if let Some(job) = &self.wireless.job
            && matches!(job.operation, Operation::Auto)
        {
            job.cancel.store(true, Ordering::Release);
        }
    }

    fn save_connections(&mut self) {
        if let Err(error) = self.save() {
            self.notice(error, true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combined_pairing_address_accepts_android_and_hostname_formats() {
        for input in [
            "192.0.2.10:12345",
            "phone.example:12345",
            "[2001:db8::10]:12345",
        ] {
            assert_eq!(
                manual_pairing_address(input, "123456").as_deref(),
                Ok(input)
            );
        }
        assert_eq!(
            manual_pairing_address(" 192.0.2.10:12345 ", "123456").as_deref(),
            Ok("192.0.2.10:12345")
        );
    }

    #[test]
    fn manual_pairing_explains_missing_and_invalid_input() {
        let error = |address: &str, code: &str| manual_pairing_address(address, code).unwrap_err();
        for address in ["", ":12345", "[]:12345"] {
            assert!(error(address, "123456").starts_with("Enter the IP address"));
        }
        for address in ["192.0.2.10", "phone.example:", "[2001:db8::10]"] {
            assert!(error(address, "123456").starts_with("Include the pairing port"));
        }
        for address in [
            "192.0.2.999:12345",
            "https://phone.example:12345",
            "[2001:db8::10:12345",
            "2001:db8::10:12345",
            "phone..example:12345",
        ] {
            assert!(error(address, "123456").starts_with("Enter the address as shown"));
        }
        for port in ["0", "65536", "-12345", "+12345", "port"] {
            assert_eq!(
                error(&format!("192.0.2.10:{port}"), "123456"),
                "Enter a pairing port from 1 to 65535."
            );
        }
        for code in ["", "12345", "1234567", "1a3456", "１２３４５６"] {
            assert!(
                error("192.0.2.10:12345", code).starts_with("Enter the six-digit pairing code")
            );
        }
    }

    #[test]
    fn connection_form_requires_fallback_or_an_explicit_request() {
        let now = Instant::now();
        for state in [
            PairState::Idle,
            PairState::Scan(Invitation::create(now).unwrap()),
            PairState::Pairing,
            PairState::Paired {
                guid: "adb-example-ab12cd".into(),
                deadline: now,
            },
            PairState::Connecting,
            PairState::Complete,
            PairState::Cancelled,
            PairState::Expired,
            PairState::Error("Example pairing error".into()),
        ] {
            assert!(!state.shows_connection_form());
        }
        assert!(PairState::ManualFallback(None).shows_connection_form());
        assert!(PairState::ManualConnection.shows_connection_form());
    }

    #[test]
    fn hidden_wireless_guid_requires_matching_aosp_hardware_serial() {
        let paired = DeviceIdentity::Wireless("adb-example-42-ab12cd".into());
        assert_eq!(
            wireless_identity(Some("\n"), Some(&paired), || Some("Example-42\n".into())),
            Some(paired.clone())
        );
        assert_eq!(
            wireless_identity(None, Some(&paired), || Some("Example-43".into())),
            None
        );
        assert_eq!(
            wireless_identity(None, None, || panic!(
                "An unpaired serial is not an identity"
            )),
            None
        );
        let malformed = DeviceIdentity::Wireless("adb-example-42-ab".into());
        assert_eq!(
            wireless_identity(None, Some(&malformed), || Some("Example-42".into())),
            None
        );
        assert_eq!(
            wireless_identity(Some("adb-example-42-xx99yy"), Some(&paired), || {
                panic!("A reported GUID must take precedence over the hardware serial")
            }),
            Some(DeviceIdentity::Wireless("adb-example-42-xx99yy".into()))
        );
    }
    use crate::profile::{Appearance, Preferences};

    #[test]
    fn qr_invitation_is_unique_and_only_matches_its_live_pairing_service() {
        let now = Instant::now();
        let invitation = Invitation::create(now).unwrap();
        let next = Invitation::create(now).unwrap();
        assert_eq!(invitation.service.len(), "studio-".len() + 10);
        assert_ne!(invitation.service, next.service);
        assert_ne!(invitation.secret, next.secret);
        assert_eq!(
            payload("studio-abcdefghij", "abc123"),
            "WIFI:T:ADB;S:studio-abcdefghij;P:abc123;;"
        );
        assert!(format!("{:?}", ManualCode("123456".into())).contains("[redacted]"));
        let endpoint = "192.0.2.10:40123".parse().unwrap();
        let mut service = WirelessService {
            kind: ServiceKind::Tls,
            instance: invitation.service.clone(),
            endpoints: vec![endpoint],
        };
        assert_eq!(invitation.target(now, &[service.clone()]), None);
        service.kind = ServiceKind::Pairing;
        assert_eq!(invitation.target(now, &[service.clone()]), Some(endpoint));
        assert_eq!(next.target(now, &[service.clone()]), None);
        assert_eq!(
            invitation.target(now + INVITATION_LIFETIME, &[service]),
            None
        );
    }

    #[test]
    fn loaded_1_0_preferences_keep_appearance_and_reconnect_is_opt_in() {
        let mut prefs: Preferences = serde_json::from_str(
            r#"{"appearance":"GlassLight","reduced_effects":true,"refresh_on_open":false}"#,
        )
        .unwrap();
        assert_eq!(prefs.appearance, Appearance::GlassLight);
        assert!(prefs.reduced_effects);
        assert!(!prefs.refresh_on_open);
        assert!(!prefs.connections.auto_reconnect);
        let device = AdbDeviceInfo {
            serial: "test".into(),
            state: AdbDeviceState::Device,
            product: None,
            model: Some("Example Android".into()),
            device: None,
            transport_id: None,
            transport_kind: AdbTransportKind::TcpIp,
        };
        let id = DeviceIdentity::Wireless("adb-example".into());
        let other = DeviceIdentity::Wireless("adb-other".into());
        prefs
            .connections
            .remember(&device, id.clone(), "192.0.2.10:4567");
        prefs
            .connections
            .remember(&device, other.clone(), "192.0.2.10:4567");
        prefs
            .connections
            .remember(&device, id.clone(), "192.0.2.22:6789");
        let mut restored: Preferences =
            serde_json::from_slice(&serde_json::to_vec(&prefs).unwrap()).unwrap();
        assert_eq!(restored.connections.remembered.len(), 2);
        assert_eq!(
            restored.connections.remembered[0].last_endpoint,
            "192.0.2.22:6789"
        );
        assert_eq!(restored.connections.last_wireless.as_ref(), Some(&id));
        restored.connections.suppress_last(&id);
        assert!(restored.connections.last_wireless.is_none());
        assert_eq!(restored.connections.remembered.len(), 2);
        restored.connections.forget(&id);
        assert_eq!(restored.connections.remembered[0].identity, other);
    }

    #[test]
    fn backoff_is_bounded_until_service_disappears_or_moves() {
        let mut retry = Retry::default();
        let now = Instant::now();
        let current = "192.0.2.10:4321".parse().unwrap();
        assert_eq!(retry.pending(None, now), None);
        assert_eq!(retry.pending(Some(current), now), Some(current));
        retry.attempted(now);
        assert_eq!(
            retry.pending(Some(current), now + Duration::from_secs(2)),
            None
        );
        let next = now + RETRY_DELAYS[1];
        assert_eq!(retry.pending(Some(current), next), Some(current));
        retry.attempted(next);
        let end = next + RETRY_DELAYS[2];
        assert_eq!(retry.pending(Some(current), end), Some(current));
        retry.attempted(end);
        assert_eq!(
            retry.pending(Some(current), end + Duration::from_secs(600)),
            None
        );
        assert_eq!(retry.pending(None, end), None);
        assert_eq!(retry.pending(Some(current), end), Some(current));
    }

    #[test]
    fn cancel_retires_invitation_and_signals_the_active_job() {
        let mut state = Connectivity::default();
        state.state = PairState::Scan(Invitation::create(Instant::now()).unwrap());
        state.cancel_pairing();
        assert!(matches!(state.state, PairState::Cancelled));
        let cancel = Arc::new(AtomicBool::new(false));
        state.state = PairState::Pairing;
        state.job = Some(Job {
            operation: Operation::Pair,
            cancel: cancel.clone(),
        });
        state.cancel_pairing();
        assert!(cancel.load(Ordering::Acquire));
        assert!(state.busy()); // No replacement may run until the cancelled worker returns.
    }
}
