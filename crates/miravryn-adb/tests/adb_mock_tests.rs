use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::thread;
use std::time::Duration;

use miravryn_adb::parser::{parse_devices_long, select_device};
use miravryn_adb::{
    AdbClient, AdbClientConfig, AdbDeviceState, AdbError, AdbTransportKind, DeviceSelector,
    OwnedTunnel, TunnelDirection, TunnelSpec,
};
use miravryn_protocol::Scid;

fn read_adb_req(stream: &mut TcpStream) -> std::io::Result<String> {
    let mut len_buf = [0u8; 4];
    stream.read_exact(&mut len_buf)?;
    let len = usize::from_str_radix(std::str::from_utf8(&len_buf).unwrap(), 16).unwrap();
    let mut body = vec![0u8; len];
    stream.read_exact(&mut body)?;
    Ok(String::from_utf8_lossy(&body).into_owned())
}

fn write_adb_str(stream: &mut TcpStream, s: &str) -> std::io::Result<()> {
    stream.write_all(b"OKAY")?;
    stream.write_all(format!("{:04x}{}", s.len(), s).as_bytes())
}

#[test]
fn test_select_wireless_debugging_mdns_target() {
    let devices = parse_devices_long("adb-PHONE-number._adb-tls-connect._tcp. device");
    let selected = select_device(&devices, &DeviceSelector::TcpIpOnly).unwrap();
    assert_eq!(selected.transport_kind, AdbTransportKind::TcpIp);
}

#[test]
fn test_parse_and_select_device_states() {
    let raw = "\
FAKEUSB0001            device product:example model:Example_Android device:example-android transport_id:1
192.0.2.50:5555      unauthorized transport_id:2
deadbeef               offline transport_id:3
";
    let devs = parse_devices_long(raw);
    assert_eq!(devs.len(), 3);
    assert_eq!(devs[0].state, AdbDeviceState::Device);
    assert_eq!(devs[0].transport_kind, AdbTransportKind::Usb);
    assert_eq!(devs[0].model.as_deref(), Some("Example_Android"));
    assert_eq!(devs[1].state, AdbDeviceState::Unauthorized);
    assert_eq!(devs[1].transport_kind, AdbTransportKind::TcpIp);
    assert_eq!(devs[2].state, AdbDeviceState::Offline);

    // AutoSingle fails on multiple devices
    assert!(matches!(
        select_device(&devs, &DeviceSelector::AutoSingle),
        Err(AdbError::MultipleDevices { count: 3 })
    ));
    // UsbOnly finds 2 USB-shaped serials -> MultipleDevices!
    assert!(matches!(
        select_device(&devs, &DeviceSelector::UsbOnly),
        Err(AdbError::MultipleDevices { count: 2 })
    ));
    // Explicit serial selects authorized device cleanly
    assert_eq!(
        select_device(&devs, &DeviceSelector::Serial("FAKEUSB0001".into()))
            .unwrap()
            .serial,
        "FAKEUSB0001"
    );
    // Unauthorized & offline errors
    assert!(matches!(
        select_device(&devs, &DeviceSelector::TcpIpOnly),
        Err(AdbError::DeviceUnauthorized { .. })
    ));
    assert!(matches!(
        select_device(&devs, &DeviceSelector::Serial("deadbeef".into())),
        Err(AdbError::DeviceNotReady { .. })
    ));
    assert!(matches!(
        select_device(&devs, &DeviceSelector::Serial("missing".into())),
        Err(AdbError::NoDeviceFound)
    ));
}

#[test]
fn test_mock_adb_server_framing_errors_sync_and_tunnel_lifecycle() {
    let listener = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0))).unwrap();
    let addr = listener.local_addr().unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let log = Arc::new(Mutex::new(Vec::<String>::new()));

    let stop_srv = Arc::clone(&stop);
    let log_srv = Arc::clone(&log);
    let handle = thread::spawn(move || {
        listener.set_nonblocking(true).unwrap();
        while !stop_srv.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((mut conn, _)) => {
                    let log_c = Arc::clone(&log_srv);
                    thread::spawn(move || {
                        conn.set_nonblocking(false).unwrap();
                        let _ = conn.set_read_timeout(Some(Duration::from_secs(2)));
                        while let Ok(req) = read_adb_req(&mut conn) {
                            log_c.lock().unwrap().push(req.clone());
                            if req == "host:version" {
                                write_adb_str(&mut conn, "0029").unwrap();
                            } else if req == "host:connect:192.0.2.5:5555" {
                                write_adb_str(&mut conn, "connected to 192.0.2.5:5555").unwrap();
                            } else if req == "host:disconnect:192.0.2.5:5555" {
                                write_adb_str(&mut conn, "disconnected 192.0.2.5:5555").unwrap();
                            } else if req == "tcpip:5555" || req == "host:kill" {
                                conn.write_all(b"OKAY").unwrap();
                            } else if req == "host:devices-l" {
                                write_adb_str(
                                    &mut conn,
                                    "MOCK001 device product:P model:MockPhone transport_id:1\n",
                                )
                                .unwrap();
                            } else if req == "host:transport:MOCK001" {
                                conn.write_all(b"OKAY").unwrap();
                            } else if req == "shell:echo hi" {
                                // Partial fragmented stream output
                                conn.write_all(b"OKAY").unwrap();
                                conn.write_all(b"h").unwrap();
                                conn.flush().unwrap();
                                thread::sleep(Duration::from_millis(10));
                                conn.write_all(b"i\n").unwrap();
                                conn.flush().unwrap();
                                let _ = conn.shutdown(std::net::Shutdown::Write);
                                thread::sleep(Duration::from_millis(10));
                                break;
                            } else if req == "sync:" {
                                conn.write_all(b"OKAY").unwrap();
                                let mut hdr = [0u8; 8];
                                conn.read_exact(&mut hdr).unwrap();
                                assert_eq!(&hdr[0..4], b"SEND");
                                let slen =
                                    u32::from_le_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]) as usize;
                                let mut spec = vec![0u8; slen];
                                conn.read_exact(&mut spec).unwrap();
                                // Read DATA then DONE
                                let mut payload = Vec::new();
                                loop {
                                    conn.read_exact(&mut hdr).unwrap();
                                    let val = u32::from_le_bytes([hdr[4], hdr[5], hdr[6], hdr[7]])
                                        as usize;
                                    if &hdr[0..4] == b"DATA" {
                                        let mut chunk = vec![0u8; val];
                                        conn.read_exact(&mut chunk).unwrap();
                                        payload.extend_from_slice(&chunk);
                                    } else if &hdr[0..4] == b"DONE" {
                                        assert_eq!(payload, b"jar-bytes");
                                        conn.write_all(b"OKAY\0\0\0\0").unwrap();
                                        break;
                                    }
                                }
                            } else if req.starts_with("reverse:forward:")
                                || req.starts_with("reverse:killforward:")
                            {
                                conn.write_all(b"OKAYOKAY").unwrap();
                            } else if req == "host:bad_len" {
                                conn.write_all(b"OKAYzzzz").unwrap();
                            } else {
                                let msg = "unknown mock service";
                                conn.write_all(b"FAIL").unwrap();
                                conn.write_all(format!("{:04x}{}", msg.len(), msg).as_bytes())
                                    .unwrap();
                            }
                        }
                    });
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(10));
                }
                Err(_) => break,
            }
        }
    });

    let client = AdbClient::new(AdbClientConfig {
        addr,
        connect_timeout: Duration::from_secs(2),
        io_timeout: Duration::from_secs(2),
    });

    assert_eq!(client.host_version().unwrap(), 0x29);
    client.enable_tcpip("MOCK001", 5555).unwrap();
    assert_eq!(
        client.connect_device("192.0.2.5:5555").unwrap(),
        "connected to 192.0.2.5:5555"
    );
    assert_eq!(
        client.disconnect_device("192.0.2.5:5555").unwrap(),
        "disconnected 192.0.2.5:5555"
    );
    client.kill_server().unwrap();
    let target = client.select_target(&DeviceSelector::AutoSingle).unwrap();
    assert_eq!(target.serial, "MOCK001");
    assert_eq!(client.shell("MOCK001", "echo hi").unwrap(), "hi\n");
    client
        .push_bytes(
            "MOCK001",
            "/data/local/tmp/miravryn-server.jar",
            b"jar-bytes",
        )
        .unwrap();

    // Malformed length and FAIL response checks
    let mut s = client.connect_raw().unwrap();
    client.send_request(&mut s, "host:bad_len").unwrap_or(());
    let mut s2 = client.connect_raw().unwrap();
    assert!(matches!(
        client.send_request(&mut s2, "host:unknown"),
        Err(AdbError::DaemonFail(_))
    ));

    // Tunnel open + drop deterministic cleanup check
    {
        let mut t = OwnedTunnel::open(
            client.clone(),
            TunnelSpec {
                serial: "MOCK001".to_owned(),
                scid: Scid::new(0x1234).unwrap(),
                port_range: 37183..=37199,
                prefer_reverse: true,
            },
        )
        .unwrap();
        assert_eq!(t.direction(), TunnelDirection::Reverse);
        assert!(t.take_listener().is_some());
    }

    stop.store(true, Ordering::Relaxed);
    let _ = handle.join();

    let recorded = log.lock().unwrap();
    assert!(
        recorded
            .iter()
            .any(|r| r == "reverse:killforward:localabstract:scrcpy_00001234")
    );
}
