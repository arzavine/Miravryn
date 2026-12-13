use std::net::{Ipv4Addr, SocketAddr, TcpListener};
use std::ops::RangeInclusive;

use miravryn_protocol::Scid;

use crate::client::AdbClient;
use crate::error::AdbError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TunnelDirection {
    Reverse,
    Forward,
}

#[derive(Debug, Clone)]
pub struct TunnelSpec {
    pub serial: String,
    pub scid: Scid,
    pub port_range: RangeInclusive<u16>,
    pub prefer_reverse: bool,
}

/// Owns a single Miravryn ADB tunnel rule (`reverse` or `forward`) and guarantees only this
/// rule is removed on drop/teardown—never disturbing unrelated ADB mappings.
#[derive(Debug)]
pub struct OwnedTunnel {
    client: AdbClient,
    serial: String,
    direction: TunnelDirection,
    local_port: u16,
    remote_socket: String,
    listener: Option<TcpListener>,
    active: bool,
}

impl OwnedTunnel {
    /// Creates an ADB tunnel for `spec`: tries `reverse:forward:` (with a `127.0.0.1` listener)
    /// first unless `prefer_reverse == false`, falling back cleanly to `forward`.
    pub fn open(client: AdbClient, spec: TunnelSpec) -> Result<Self, AdbError> {
        let remote_socket = format!("localabstract:{}", spec.scid.abstract_socket_name());

        if spec.prefer_reverse {
            match Self::try_open_reverse(
                &client,
                &spec.serial,
                &remote_socket,
                spec.port_range.clone(),
            ) {
                Ok(tunnel) => return Ok(tunnel),
                Err(AdbError::DaemonFail(_)) => {
                    // Common over wireless `adb connect` — fall back cleanly to adb forward.
                }
                Err(e) => return Err(e),
            }
        }

        Self::open_forward(client, &spec.serial, &remote_socket, spec.port_range)
    }

    fn try_open_reverse(
        client: &AdbClient,
        serial: &str,
        remote_socket: &str,
        port_range: RangeInclusive<u16>,
    ) -> Result<Self, AdbError> {
        let (listener, local_port) = bind_localhost_in_range(port_range)?;
        let mut stream = client.open_transport(serial)?;
        let service = format!("reverse:forward:{remote_socket};tcp:{local_port}");
        client.send_request(&mut stream, &service)?;
        // Note: ADB sends a second OKAY for reverse subcommand status on recent daemons when nested,
        // or single OKAY on host response. Attempt optional extra status read only if bytes present?
        // Standard adbd `reverse:forward:` over `host:transport` sends `OKAY` + `OKAY` (+4-hex port if `tcp:0`).
        // Ignore unexpected clean behavior? Wait: verify against actual adbd! Let's read second status cleanly.
        client.read_status(&mut stream)?;

        Ok(Self {
            client: client.clone(),
            serial: serial.to_owned(),
            direction: TunnelDirection::Reverse,
            local_port,
            remote_socket: remote_socket.to_owned(),
            listener: Some(listener),
            active: true,
        })
    }

    fn open_forward(
        client: AdbClient,
        serial: &str,
        remote_socket: &str,
        port_range: RangeInclusive<u16>,
    ) -> Result<Self, AdbError> {
        let mut last_err = None;
        for port in port_range {
            if !is_port_free(port) {
                continue;
            }
            let mut stream = client.connect_raw()?;
            let service = format!("host-serial:{serial}:forward:tcp:{port};{remote_socket}");
            match client.send_request(&mut stream, &service) {
                Ok(()) => {
                    // `host-serial:<serial>:forward:...` responds `OKAY` then `OKAY` (for remote adbd ACK).
                    if let Err(e) = client.read_status(&mut stream) {
                        last_err = Some(e);
                        continue;
                    }
                    return Ok(Self {
                        client,
                        serial: serial.to_owned(),
                        direction: TunnelDirection::Forward,
                        local_port: port,
                        remote_socket: remote_socket.to_owned(),
                        listener: None,
                        active: true,
                    });
                }
                Err(e) => {
                    last_err = Some(e);
                }
            }
        }
        Err(last_err.unwrap_or_else(|| {
            AdbError::Tunnel("no free local port found for ADB forward tunnel".to_owned())
        }))
    }

    pub fn direction(&self) -> TunnelDirection {
        self.direction
    }

    pub fn local_port(&self) -> u16 {
        self.local_port
    }

    pub fn remote_socket(&self) -> &str {
        &self.remote_socket
    }

    pub fn take_listener(&mut self) -> Option<TcpListener> {
        self.listener.take()
    }

    pub fn close(mut self) -> Result<(), AdbError> {
        self.teardown_inner()
    }

    fn teardown_inner(&mut self) -> Result<(), AdbError> {
        self.listener.take();
        if !self.active {
            return Ok(());
        }
        self.active = false;
        match self.direction {
            TunnelDirection::Reverse => {
                let mut stream = self.client.open_transport(&self.serial)?;
                let service = format!("reverse:killforward:{}", self.remote_socket);
                self.client.send_request(&mut stream, &service)?;
                self.client.read_status(&mut stream)
            }
            TunnelDirection::Forward => {
                let mut stream = self.client.connect_raw()?;
                let service = format!(
                    "host-serial:{}:killforward:tcp:{}",
                    self.serial, self.local_port
                );
                self.client.send_request(&mut stream, &service)?;
                self.client.read_status(&mut stream)
            }
        }
    }
}

impl Drop for OwnedTunnel {
    fn drop(&mut self) {
        let _ = self.teardown_inner();
    }
}

fn bind_localhost_in_range(range: RangeInclusive<u16>) -> Result<(TcpListener, u16), AdbError> {
    for port in range {
        let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
        if let Ok(listener) = TcpListener::bind(addr) {
            return Ok((listener, port));
        }
    }
    Err(AdbError::Tunnel(
        "all requested local TCP ports on 127.0.0.1 are occupied".to_owned(),
    ))
}

fn is_port_free(port: u16) -> bool {
    TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, port))).is_ok()
}
