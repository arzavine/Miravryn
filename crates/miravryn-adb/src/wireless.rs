//! DNS-SD lookup for the launcher. The released MSYS2 ADB lacks mDNS commands.
use std::{
    io::Write,
    net::{Ipv4Addr, SocketAddr, SocketAddrV4},
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

use mdns_sd::{Receiver, ServiceDaemon, ServiceEvent};
use miravryn_i18n::{message, tr};

use crate::AdbCliFallback;

/// Hands the secret to the bundled ADB over stdin. Never return child output as diagnostic text.
pub fn pair(address: &str, secret: &str, cancel: &AtomicBool) -> Result<Option<String>, String> {
    if cancel.load(Ordering::Acquire) {
        return Err(tr("adb.cancelled").into());
    }
    let fallback = AdbCliFallback::resolve();
    let mut command = Command::new(fallback.executable());
    command
        .args(["pair", address])
        .env_remove("ADB_TRACE")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let mut child = command.spawn().map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            tr("adb.missing").into()
        } else {
            message("adb.launch", &[("error", &error.to_string())])
        }
    })?;
    let sent = child
        .stdin
        .take()
        .is_some_and(|mut stdin| writeln!(stdin, "{secret}").is_ok());
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let cancelled = cancel.load(Ordering::Acquire);
        if !sent || cancelled || Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err((if cancelled {
                tr("adb.cancelled")
            } else if !sent {
                tr("adb.stdin")
            } else {
                tr("adb.timeout")
            })
            .into());
        }
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => std::thread::sleep(Duration::from_millis(45)),
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(tr("adb.finish").into());
            }
        }
    }
    let output = child.wait_with_output().map_err(|_| tr("adb.output"))?;
    if cancel.load(Ordering::Acquire) {
        return Err(tr("adb.cancelled").into());
    }
    let text = String::from_utf8_lossy(&output.stdout);
    if !output.status.success() {
        return Err(tr("adb.denied").into());
    }
    pairing_confirmation(&text).ok_or_else(|| tr("adb.unconfirmed").into())
}

fn pairing_confirmation(text: &str) -> Option<Option<String>> {
    let (_, confirmation) = text.split_once("Successfully paired to ")?;
    Some(
        confirmation
            .split_once(" [guid=")
            .and_then(|(_, suffix)| canonical_guid(suffix.split_once(']')?.0)),
    )
}

pub fn canonical_guid(value: &str) -> Option<String> {
    let value = value.trim();
    (value.len() > 4
        && value.len() <= 63
        && value.starts_with("adb-")
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-'))
    .then(|| value.to_ascii_lowercase())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ServiceKind {
    Pairing,
    Tls,
    Legacy,
}

impl ServiceKind {
    const ALL: [Self; 3] = [Self::Pairing, Self::Tls, Self::Legacy];

    fn domain(self) -> &'static str {
        match self {
            Self::Pairing => "_adb-tls-pairing._tcp.local.",
            Self::Tls => "_adb-tls-connect._tcp.local.",
            Self::Legacy => "_adb._tcp.local.",
        }
    }

    fn instance(self, name: &str) -> Option<String> {
        let name = name.to_ascii_lowercase();
        let label = name.strip_suffix(self.domain())?.strip_suffix('.')?;
        (!label.is_empty() && label.len() <= 63 && !label.contains('.')).then(|| label.to_owned())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WirelessService {
    pub kind: ServiceKind,
    pub instance: String,
    pub endpoints: Vec<SocketAddr>,
}

impl WirelessService {
    fn resolve(
        kind: ServiceKind,
        fullname: &str,
        port: u16,
        addresses: impl IntoIterator<Item = Ipv4Addr>,
    ) -> Option<Self> {
        let instance = kind.instance(fullname)?;
        let mut endpoints: Vec<_> = addresses
            .into_iter()
            .filter(|ip| {
                !ip.is_unspecified()
                    && !ip.is_loopback()
                    && !ip.is_multicast()
                    && !ip.is_broadcast()
                    && port != 0
            })
            .map(|ip| SocketAddrV4::new(ip, port).into())
            .collect();
        endpoints.sort_unstable();
        endpoints.dedup();
        (!endpoints.is_empty()).then_some(Self {
            kind,
            instance,
            endpoints,
        })
    }
}

/// A service with conflicting addresses never supplies an automatic connection target.
pub fn unique_endpoint(
    services: &[WirelessService],
    kind: ServiceKind,
    instance: &str,
) -> Option<SocketAddr> {
    let mut addresses = services
        .iter()
        .filter(|service| service.kind == kind && service.instance.eq_ignore_ascii_case(instance))
        .flat_map(|service| service.endpoints.iter().copied());
    let first = addresses.next()?;
    addresses.all(|address| address == first).then_some(first)
}

pub struct Discovery {
    daemon: ServiceDaemon,
    events: Vec<(ServiceKind, Receiver<ServiceEvent>)>,
}

impl std::fmt::Debug for Discovery {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Discovery").finish_non_exhaustive()
    }
}

impl Discovery {
    pub fn start() -> Result<Self, mdns_sd::Error> {
        let mut discovery = Self {
            daemon: ServiceDaemon::new()?,
            events: Vec::new(),
        };
        // Browse exactly the three Android debug service types. DNS-SD owns refresh and expiry.
        for kind in ServiceKind::ALL {
            discovery
                .events
                .push((kind, discovery.daemon.browse(kind.domain())?));
        }
        Ok(discovery)
    }

    /// Drains a bounded batch of multicast events without waiting on I/O.
    pub fn update(&self, services: &mut Vec<WirelessService>) {
        for (kind, events) in &self.events {
            for event in events.try_iter().take(64) {
                match event {
                    ServiceEvent::ServiceResolved(info) => {
                        if let Some(name) = kind.instance(info.get_fullname()) {
                            services.retain(|old| old.kind != *kind || old.instance != name);
                            if let Some(service) = WirelessService::resolve(
                                *kind,
                                info.get_fullname(),
                                info.get_port(),
                                info.get_addresses_v4(),
                            ) {
                                if services.len() < 128 {
                                    services.push(service);
                                }
                            }
                        }
                    }
                    ServiceEvent::ServiceRemoved(_, fullname) => {
                        if let Some(name) = kind.instance(&fullname) {
                            services.retain(|old| old.kind != *kind || old.instance != name);
                        }
                    }
                    _ => {}
                }
            }
        }
    }
}

impl Drop for Discovery {
    fn drop(&mut self) {
        let _ = self.daemon.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pairing_acknowledgement_extracts_only_the_device_guid() {
        assert_eq!(
            pairing_confirmation(
                "Enter pairing code: Successfully paired to 192.0.2.1:40100 [guid=adb-Example-01]\n"
            ),
            Some(Some("adb-example-01".into()))
        );
        assert_eq!(pairing_confirmation("Failed: invalid pairing code"), None);
        assert_eq!(
            pairing_confirmation("Successfully paired to device [guid=bad;value]"),
            Some(None)
        );
    }

    #[test]
    fn service_types_stay_separate_and_conflicting_targets_are_rejected() {
        let a = Ipv4Addr::new(192, 0, 2, 4);
        let b = Ipv4Addr::new(192, 0, 2, 5);
        let name = "studio-Ab01234567";
        let pairing = format!("{name}._adb-tls-pairing._tcp.local.");
        let resolved =
            WirelessService::resolve(ServiceKind::Pairing, &pairing, 37001, [a, a]).unwrap();
        assert_eq!(
            unique_endpoint(&[resolved.clone()], ServiceKind::Pairing, name),
            Some(SocketAddrV4::new(a, 37001).into())
        );
        assert_eq!(unique_endpoint(&[resolved], ServiceKind::Tls, name), None);
        assert!(WirelessService::resolve(ServiceKind::Tls, &pairing, 37001, [a]).is_none());
        let collision =
            WirelessService::resolve(ServiceKind::Pairing, &pairing, 37001, [a, b]).unwrap();
        assert_eq!(
            unique_endpoint(&[collision], ServiceKind::Pairing, name),
            None
        );
        assert!(WirelessService::resolve(ServiceKind::Pairing, &pairing, 0, [a]).is_none());
    }
}
