use crate::error::AdbError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdbDeviceState {
    Device,
    Unauthorized,
    Offline,
    Bootloader,
    Recovery,
    Sideload,
    Unknown,
}

impl AdbDeviceState {
    pub fn parse(s: &str) -> Self {
        match s {
            "device" => Self::Device,
            "unauthorized" => Self::Unauthorized,
            "offline" => Self::Offline,
            "bootloader" => Self::Bootloader,
            "recovery" => Self::Recovery,
            "sideload" => Self::Sideload,
            _ => Self::Unknown,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Device => "device",
            Self::Unauthorized => "unauthorized",
            Self::Offline => "offline",
            Self::Bootloader => "bootloader",
            Self::Recovery => "recovery",
            Self::Sideload => "sideload",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdbTransportKind {
    Usb,
    TcpIp,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdbDeviceInfo {
    pub serial: String,
    pub state: AdbDeviceState,
    pub product: Option<String>,
    pub model: Option<String>,
    pub device: Option<String>,
    pub transport_id: Option<String>,
    pub transport_kind: AdbTransportKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum DeviceSelector {
    #[default]
    AutoSingle,
    Serial(String),
    UsbOnly,
    TcpIpOnly,
}

/// Parses output from `host:devices-l` (`<serial> <state> [k:v ...]`).
pub fn parse_devices_long(raw: &str) -> Vec<AdbDeviceInfo> {
    let mut out = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with("List of devices") || trimmed.starts_with('*')
        {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let Some(serial) = parts.next() else {
            continue;
        };
        let Some(state_str) = parts.next() else {
            continue;
        };
        let state = AdbDeviceState::parse(state_str);
        let mut product = None;
        let mut model = None;
        let mut device = None;
        let mut transport_id = None;
        for kv in parts {
            if let Some((k, v)) = kv.split_once(':') {
                match k {
                    "product" => product = Some(v.to_owned()),
                    "model" => model = Some(v.to_owned()),
                    "device" => device = Some(v.to_owned()),
                    "transport_id" => transport_id = Some(v.to_owned()),
                    _ => {}
                }
            }
        }
        let transport_kind = classify_transport(serial);
        out.push(AdbDeviceInfo {
            serial: serial.to_owned(),
            state,
            product,
            model,
            device,
            transport_id,
            transport_kind,
        });
    }
    out
}

fn classify_transport(serial: &str) -> AdbTransportKind {
    if serial.contains(':')
        || serial.starts_with("emulator-")
        || serial
            .trim_end_matches('.')
            .ends_with("._adb-tls-connect._tcp")
    {
        AdbTransportKind::TcpIp
    } else if !serial.is_empty() {
        AdbTransportKind::Usb
    } else {
        AdbTransportKind::Unknown
    }
}

/// Selects a single target device according to `-s`, `-d`, `-e`, or `ANDROID_SERIAL`.
/// Never silently picks an arbitrary device when multiple candidates exist.
pub fn select_device<'a>(
    devices: &'a [AdbDeviceInfo],
    selector: &DeviceSelector,
) -> Result<&'a AdbDeviceInfo, AdbError> {
    let filtered: Vec<&'a AdbDeviceInfo> = match selector {
        DeviceSelector::Serial(s) => devices.iter().filter(|d| d.serial == *s).collect(),
        DeviceSelector::UsbOnly => devices
            .iter()
            .filter(|d| d.transport_kind == AdbTransportKind::Usb)
            .collect(),
        DeviceSelector::TcpIpOnly => devices
            .iter()
            .filter(|d| d.transport_kind == AdbTransportKind::TcpIp)
            .collect(),
        DeviceSelector::AutoSingle => devices.iter().collect(),
    };

    if filtered.is_empty() {
        return Err(AdbError::NoDeviceFound);
    }
    if filtered.len() > 1 {
        return Err(AdbError::MultipleDevices {
            count: filtered.len(),
        });
    }

    let dev = filtered[0];
    match dev.state {
        AdbDeviceState::Device => Ok(dev),
        AdbDeviceState::Unauthorized => Err(AdbError::DeviceUnauthorized {
            serial: dev.serial.clone(),
        }),
        other => Err(AdbError::DeviceNotReady {
            serial: dev.serial.clone(),
            state: other.as_str().to_owned(),
        }),
    }
}
