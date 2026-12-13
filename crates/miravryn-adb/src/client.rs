use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::Duration;

use crate::error::{AdbError, MAX_ADB_RESPONSE_LEN};
use crate::parser::{AdbDeviceInfo, DeviceSelector, parse_devices_long, select_device};
use crate::sync;

/// Default local ADB smart-socket endpoint (`127.0.0.1:5037`).
pub const DEFAULT_ADB_ADDR: ([u8; 4], u16) = ([127, 0, 0, 1], 5037);

#[derive(Debug, Clone)]
pub struct AdbClientConfig {
    pub addr: SocketAddr,
    pub connect_timeout: Duration,
    pub io_timeout: Duration,
}

impl Default for AdbClientConfig {
    fn default() -> Self {
        Self {
            addr: SocketAddr::from(DEFAULT_ADB_ADDR),
            connect_timeout: Duration::from_secs(3),
            io_timeout: Duration::from_secs(10),
        }
    }
}

/// Native Rust ADB smart-socket client communicating with the local ADB server over TCP `5037`.
#[derive(Debug, Clone)]
pub struct AdbClient {
    config: AdbClientConfig,
}

impl AdbClient {
    pub fn new(config: AdbClientConfig) -> Self {
        Self { config }
    }

    pub fn with_default_endpoint() -> Self {
        Self::new(AdbClientConfig::default())
    }

    pub fn endpoint_string(&self) -> String {
        self.config.addr.to_string()
    }

    /// Opens a fresh connection to the local ADB daemon and checks if it is reachable.
    pub fn connect_raw(&self) -> Result<TcpStream, AdbError> {
        let stream = TcpStream::connect_timeout(&self.config.addr, self.config.connect_timeout)
            .map_err(|source| AdbError::Io {
                endpoint: self.endpoint_string(),
                source,
            })?;
        let _ = stream.set_read_timeout(Some(self.config.io_timeout));
        let _ = stream.set_write_timeout(Some(self.config.io_timeout));
        let _ = stream.set_nodelay(true);
        Ok(stream)
    }

    /// Sends a length-prefixed smart-socket service request (`%04x<service>`) and verifies `OKAY`.
    pub fn send_request(&self, stream: &mut TcpStream, service: &str) -> Result<(), AdbError> {
        if service.len() > 0xffff {
            return Err(AdbError::InvalidArgument(format!(
                "ADB service string too long: {} bytes",
                service.len()
            )));
        }
        let framed = format!("{:04x}{}", service.len(), service);
        stream
            .write_all(framed.as_bytes())
            .map_err(|source| AdbError::Io {
                endpoint: self.endpoint_string(),
                source,
            })?;
        self.read_status(stream)
    }

    /// Reads the 4-byte smart-socket status (`OKAY` or `FAIL` + 4-hex length + message).
    pub fn read_status(&self, stream: &mut TcpStream) -> Result<(), AdbError> {
        let mut status = [0u8; 4];
        stream
            .read_exact(&mut status)
            .map_err(|source| AdbError::Io {
                endpoint: self.endpoint_string(),
                source,
            })?;
        match &status {
            b"OKAY" => Ok(()),
            b"FAIL" => {
                let msg = self.read_len_prefixed_string(stream)?;
                Err(AdbError::DaemonFail(msg))
            }
            other => Err(AdbError::MalformedResponse(format!(
                "expected OKAY/FAIL status, got {:?}",
                String::from_utf8_lossy(other)
            ))),
        }
    }

    /// Reads a `4-hex` ASCII length followed by that many UTF-8 bytes.
    pub fn read_len_prefixed_string(&self, stream: &mut TcpStream) -> Result<String, AdbError> {
        let bytes = self.read_len_prefixed_bytes(stream)?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    pub fn read_len_prefixed_bytes(&self, stream: &mut TcpStream) -> Result<Vec<u8>, AdbError> {
        let mut len_hex = [0u8; 4];
        stream
            .read_exact(&mut len_hex)
            .map_err(|source| AdbError::Io {
                endpoint: self.endpoint_string(),
                source,
            })?;
        let hex_str = std::str::from_utf8(&len_hex)
            .map_err(|_| AdbError::MalformedResponse("non-UTF8 4-hex payload length".to_owned()))?;
        let len = usize::from_str_radix(hex_str, 16).map_err(|_| {
            AdbError::MalformedResponse(format!("invalid 4-hex payload length: {hex_str:?}"))
        })?;
        if len > MAX_ADB_RESPONSE_LEN {
            return Err(AdbError::ResponseTooLarge {
                len,
                max: MAX_ADB_RESPONSE_LEN,
            });
        }
        let mut buf = vec![0u8; len];
        stream.read_exact(&mut buf).map_err(|source| AdbError::Io {
            endpoint: self.endpoint_string(),
            source,
        })?;
        Ok(buf)
    }

    /// Queries the ADB server protocol version (`host:version`).
    pub fn host_version(&self) -> Result<u32, AdbError> {
        let mut stream = self.connect_raw()?;
        self.send_request(&mut stream, "host:version")?;
        let hex_ver = self.read_len_prefixed_string(&mut stream)?;
        u32::from_str_radix(hex_ver.trim(), 16).map_err(|_| {
            AdbError::MalformedResponse(format!("invalid host:version hex: {hex_ver:?}"))
        })
    }

    pub fn connect_device(&self, address: &str) -> Result<String, AdbError> {
        validate_simple_arg(address, "TCP/IP device address")?;
        self.host_string(&format!("host:connect:{address}"))
    }

    pub fn disconnect_device(&self, address: &str) -> Result<String, AdbError> {
        validate_simple_arg(address, "TCP/IP device address")?;
        self.host_string(&format!("host:disconnect:{address}"))
    }

    pub fn enable_tcpip(&self, serial: &str, port: u16) -> Result<(), AdbError> {
        let mut stream = self.open_transport(serial)?;
        self.send_request(&mut stream, &format!("tcpip:{port}"))
    }

    pub fn kill_server(&self) -> Result<(), AdbError> {
        let mut stream = self.connect_raw()?;
        self.send_request(&mut stream, "host:kill")
    }

    fn host_string(&self, service: &str) -> Result<String, AdbError> {
        let mut stream = self.connect_raw()?;
        self.send_request(&mut stream, service)?;
        self.read_len_prefixed_string(&mut stream)
    }

    /// Lists attached devices (`host:devices-l`).
    pub fn list_devices(&self) -> Result<Vec<AdbDeviceInfo>, AdbError> {
        let mut stream = self.connect_raw()?;
        self.send_request(&mut stream, "host:devices-l")?;
        let payload = self.read_len_prefixed_string(&mut stream)?;
        Ok(parse_devices_long(&payload))
    }

    /// Discovers and selects a single ready device matching `selector`.
    pub fn select_target(&self, selector: &DeviceSelector) -> Result<AdbDeviceInfo, AdbError> {
        let devices = self.list_devices()?;
        Ok(select_device(&devices, selector)?.clone())
    }

    /// Opens a transport-bound stream (`host:transport:<serial>`) for device services (`shell:`, `sync:`, `reverse:`).
    pub fn open_transport(&self, serial: &str) -> Result<TcpStream, AdbError> {
        validate_simple_arg(serial, "serial")?;
        let mut stream = self.connect_raw()?;
        let service = format!("host:transport:{serial}");
        self.send_request(&mut stream, &service)?;
        Ok(stream)
    }

    /// Opens a persistent `shell:<command>` byte stream after receiving ADB `OKAY`.
    /// Callers can `try_clone()` the returned `TcpStream` to send EOF/`Shutdown::Both` cleanly.
    pub fn open_shell(&self, serial: &str, command: &str) -> Result<TcpStream, AdbError> {
        let mut stream = self.open_transport(serial)?;
        let service = format!("shell:{command}");
        self.send_request(&mut stream, &service)?;
        Ok(stream)
    }

    /// Executes an interactive/one-shot shell command via `shell:<cmd>` and collects stdout/stderr bytes.
    ///
    /// Note: ADB `shell:` returns raw stream bytes until EOF after `OKAY` (not length-prefixed).
    pub fn shell(&self, serial: &str, command: &str) -> Result<String, AdbError> {
        let mut stream = self.open_shell(serial, command)?;
        let mut out = Vec::new();
        stream
            .read_to_end(&mut out)
            .map_err(|source| AdbError::Io {
                endpoint: self.endpoint_string(),
                source,
            })?;
        Ok(String::from_utf8_lossy(&out).into_owned())
    }

    /// Executes `shell:<command>` and streams each output line to `on_line`, returning the full output.
    pub fn shell_streaming<F>(
        &self,
        serial: &str,
        command: &str,
        mut on_line: F,
    ) -> Result<String, AdbError>
    where
        F: FnMut(&str),
    {
        let mut stream = self.open_transport(serial)?;
        let service = format!("shell:{command}");
        self.send_request(&mut stream, &service)?;
        let reader = BufReader::new(stream);
        let mut full = String::new();
        for line_res in reader.lines() {
            let line = line_res.map_err(|source| AdbError::Io {
                endpoint: self.endpoint_string(),
                source,
            })?;
            on_line(&line);
            full.push_str(&line);
            full.push('\n');
        }
        Ok(full)
    }

    /// Pushes `bytes` directly to `remote_path` using native ADB `sync:` (`SEND`/`DATA`/`DONE`/`QUIT`).
    pub fn push_bytes(
        &self,
        serial: &str,
        remote_path: &str,
        bytes: &[u8],
    ) -> Result<(), AdbError> {
        validate_simple_arg(remote_path, "remote_path")?;
        let mut stream = self.open_transport(serial)?;
        self.send_request(&mut stream, "sync:")?;
        sync::send_file_bytes(
            &mut stream,
            &self.endpoint_string(),
            remote_path,
            bytes,
            0o644,
        )
    }

    /// Queries whether `remote_path` exists on the device via ADB `sync:STAT`.
    pub fn stat_remote_exists(&self, serial: &str, remote_path: &str) -> Result<bool, AdbError> {
        validate_simple_arg(remote_path, "remote_path")?;
        let mut stream = self.open_transport(serial)?;
        self.send_request(&mut stream, "sync:")?;
        Ok(sync::stat_file(&mut stream, &self.endpoint_string(), remote_path)?.is_some())
    }

    /// Streams a local file to `remote_path` in bounded `64 KiB` chunks over native ADB `sync:`.
    pub fn push_file_streaming(
        &self,
        serial: &str,
        local_path: &std::path::Path,
        remote_path: &str,
        unix_mode: u32,
    ) -> Result<u64, AdbError> {
        let cancel = std::sync::atomic::AtomicBool::new(false);
        self.push_file_streaming_cancellable(
            serial,
            local_path,
            remote_path,
            unix_mode,
            &cancel,
            |_| {},
        )
    }

    /// Streams a local file to `remote_path` with real byte-progress callbacks and cancellation.
    pub fn push_file_streaming_cancellable<F: FnMut(u64)>(
        &self,
        serial: &str,
        local_path: &std::path::Path,
        remote_path: &str,
        unix_mode: u32,
        cancel: &std::sync::atomic::AtomicBool,
        on_progress: F,
    ) -> Result<u64, AdbError> {
        validate_simple_arg(remote_path, "remote_path")?;
        let mut file = std::fs::File::open(local_path).map_err(|source| AdbError::Io {
            endpoint: local_path.to_string_lossy().into_owned(),
            source,
        })?;
        let mut stream = self.open_transport(serial)?;
        self.send_request(&mut stream, "sync:")?;
        sync::send_file_reader_with_progress(
            &mut stream,
            &self.endpoint_string(),
            remote_path,
            &mut file,
            unix_mode,
            cancel,
            on_progress,
        )
    }
}

pub(crate) fn validate_simple_arg(s: &str, label: &str) -> Result<(), AdbError> {
    if s.is_empty() || s.bytes().any(|b| b == 0 || b == b'\n' || b == b'\r') {
        return Err(AdbError::InvalidArgument(format!(
            "invalid {label}: must be non-empty without NUL or newline"
        )));
    }
    Ok(())
}
