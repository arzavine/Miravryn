use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::error::AdbError;

/// ADB sync protocol max chunk size (`64 KiB`).
const SYNC_MAX_CHUNK: usize = 65_536;

/// Sends a file payload over an open ADB `sync:` channel using `SEND`, `DATA`, `DONE`, and `QUIT`.
pub fn send_file_bytes(
    stream: &mut TcpStream,
    endpoint: &str,
    remote_path: &str,
    bytes: &[u8],
    unix_mode: u32,
) -> Result<(), AdbError> {
    let spec = format!("{remote_path},{unix_mode}");
    let spec_bytes = spec.as_bytes();
    if spec_bytes.len() > 4096 {
        return Err(AdbError::InvalidArgument(
            "remote_path exceeds sync spec limit".to_owned(),
        ));
    }

    // `SEND` + u32le(len) + spec
    write_sync_header(stream, endpoint, b"SEND", spec_bytes.len() as u32)?;
    write_all_mapped(stream, endpoint, spec_bytes)?;

    // `DATA` chunks <= 64 KiB
    for chunk in bytes.chunks(SYNC_MAX_CHUNK) {
        write_sync_header(stream, endpoint, b"DATA", chunk.len() as u32)?;
        write_all_mapped(stream, endpoint, chunk)?;
    }

    finish_sync_send(stream, endpoint)
}

/// Queries remote file `(mode, size)` via ADB `sync:STAT` (`None` when absent or `mode == 0`).
pub fn stat_file(
    stream: &mut TcpStream,
    endpoint: &str,
    remote_path: &str,
) -> Result<Option<(u32, u32)>, AdbError> {
    let path_bytes = remote_path.as_bytes();
    if path_bytes.is_empty() || path_bytes.len() > 4096 {
        return Err(AdbError::InvalidArgument(
            "remote_path length out of sync range".to_owned(),
        ));
    }
    write_sync_header(stream, endpoint, b"STAT", path_bytes.len() as u32)?;
    write_all_mapped(stream, endpoint, path_bytes)?;

    let mut reply = [0u8; 16];
    read_exact_mapped(stream, endpoint, &mut reply)?;
    let _ = write_sync_header(stream, endpoint, b"QUIT", 0);
    if &reply[0..4] != b"STAT" {
        return Err(AdbError::MalformedResponse(format!(
            "expected STAT reply, got {:?}",
            String::from_utf8_lossy(&reply[0..4])
        )));
    }
    let mode = u32::from_le_bytes(reply[4..8].try_into().unwrap_or_default());
    let size = u32::from_le_bytes(reply[8..12].try_into().unwrap_or_default());
    if mode == 0 {
        Ok(None)
    } else {
        Ok(Some((mode, size)))
    }
}

/// Streams a reader payload in bounded `64 KiB` chunks over an open ADB `sync:` channel without
/// buffering the entire file into memory.
pub fn send_file_reader<R: Read>(
    stream: &mut TcpStream,
    endpoint: &str,
    remote_path: &str,
    reader: &mut R,
    unix_mode: u32,
) -> Result<u64, AdbError> {
    let never_cancel = AtomicBool::new(false);
    send_file_reader_with_progress(
        stream,
        endpoint,
        remote_path,
        reader,
        unix_mode,
        &never_cancel,
        |_| {},
    )
}

/// Streams a reader payload in bounded `64 KiB` chunks with real per-chunk byte progress callbacks
/// and deterministic cooperative cancellation (`AdbError::Cancelled`).
pub fn send_file_reader_with_progress<R: Read, F: FnMut(u64)>(
    stream: &mut TcpStream,
    endpoint: &str,
    remote_path: &str,
    reader: &mut R,
    unix_mode: u32,
    cancel: &AtomicBool,
    mut on_progress: F,
) -> Result<u64, AdbError> {
    let spec = format!("{remote_path},{unix_mode}");
    let spec_bytes = spec.as_bytes();
    if spec_bytes.len() > 4096 {
        return Err(AdbError::InvalidArgument(
            "remote_path exceeds sync spec limit".to_owned(),
        ));
    }

    write_sync_header(stream, endpoint, b"SEND", spec_bytes.len() as u32)?;
    write_all_mapped(stream, endpoint, spec_bytes)?;

    let mut total_bytes: u64 = 0;
    let mut buf = vec![0u8; SYNC_MAX_CHUNK];
    loop {
        if cancel.load(Ordering::Acquire) {
            let _ = stream.shutdown(std::net::Shutdown::Both);
            return Err(AdbError::Cancelled);
        }
        let read = reader.read(&mut buf).map_err(|source| AdbError::Io {
            endpoint: endpoint.to_owned(),
            source,
        })?;
        if read == 0 {
            break;
        }
        if cancel.load(Ordering::Acquire) {
            let _ = stream.shutdown(std::net::Shutdown::Both);
            return Err(AdbError::Cancelled);
        }
        write_sync_header(stream, endpoint, b"DATA", read as u32)?;
        write_all_mapped(stream, endpoint, &buf[..read])?;
        total_bytes = total_bytes.saturating_add(read as u64);
        on_progress(total_bytes);
    }

    if cancel.load(Ordering::Acquire) {
        let _ = stream.shutdown(std::net::Shutdown::Both);
        return Err(AdbError::Cancelled);
    }
    finish_sync_send(stream, endpoint)?;
    Ok(total_bytes)
}

fn finish_sync_send(stream: &mut TcpStream, endpoint: &str) -> Result<(), AdbError> {
    // `DONE` + u32le(mtime)
    let mtime = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as u32)
        .unwrap_or(0);
    write_sync_header(stream, endpoint, b"DONE", mtime)?;

    // Expect `OKAY` + u32le(0) or `FAIL` + u32le(len) + msg
    let mut id = [0u8; 4];
    read_exact_mapped(stream, endpoint, &mut id)?;
    let mut val_bytes = [0u8; 4];
    read_exact_mapped(stream, endpoint, &mut val_bytes)?;
    let val = u32::from_le_bytes(val_bytes) as usize;

    match &id {
        b"OKAY" => {
            let _ = write_sync_header(stream, endpoint, b"QUIT", 0);
            Ok(())
        }
        b"FAIL" => {
            let bounded = val.min(64 * 1024);
            let mut msg_buf = vec![0u8; bounded];
            if bounded > 0 {
                read_exact_mapped(stream, endpoint, &mut msg_buf)?;
            }
            Err(AdbError::DaemonFail(
                String::from_utf8_lossy(&msg_buf).into_owned(),
            ))
        }
        other => Err(AdbError::MalformedResponse(format!(
            "unexpected sync reply id {:?}",
            String::from_utf8_lossy(other)
        ))),
    }
}

fn write_sync_header(
    stream: &mut TcpStream,
    endpoint: &str,
    tag: &[u8; 4],
    val: u32,
) -> Result<(), AdbError> {
    let mut hdr = [0u8; 8];
    hdr[0..4].copy_from_slice(tag);
    hdr[4..8].copy_from_slice(&val.to_le_bytes());
    write_all_mapped(stream, endpoint, &hdr)
}

fn write_all_mapped(stream: &mut TcpStream, endpoint: &str, data: &[u8]) -> Result<(), AdbError> {
    stream.write_all(data).map_err(|source| AdbError::Io {
        endpoint: endpoint.to_owned(),
        source,
    })
}

fn read_exact_mapped(
    stream: &mut TcpStream,
    endpoint: &str,
    buf: &mut [u8],
) -> Result<(), AdbError> {
    stream.read_exact(buf).map_err(|source| AdbError::Io {
        endpoint: endpoint.to_owned(),
        source,
    })
}

#[cfg(test)]
mod tests {
    use super::send_file_reader;
    use std::io::{Cursor, Read, Write};
    use std::net::{TcpListener, TcpStream};

    #[test]
    fn streaming_push_handles_multi_chunk_payload_over_64kib() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let addr = listener.local_addr().expect("addr");

        let payload: Vec<u8> = (0..(150 * 1024)).map(|i| (i % 251) as u8).collect();
        let expected = payload.clone();

        let srv = std::thread::spawn(move || {
            let (mut sock, _) = listener.accept().expect("accept");
            let mut hdr = [0u8; 8];
            sock.read_exact(&mut hdr).expect("SEND");
            assert_eq!(&hdr[0..4], b"SEND");
            let path_len = u32::from_le_bytes(hdr[4..8].try_into().unwrap()) as usize;
            let mut path_mode = vec![0u8; path_len];
            sock.read_exact(&mut path_mode).expect("path+mode");
            assert_eq!(
                String::from_utf8(path_mode).unwrap(),
                "/sdcard/Download/blob.bin,420"
            );

            let mut received = Vec::new();
            let mut chunk_count = 0usize;
            loop {
                sock.read_exact(&mut hdr).expect("tag");
                let val = u32::from_le_bytes(hdr[4..8].try_into().unwrap()) as usize;
                match &hdr[0..4] {
                    b"DATA" => {
                        assert!(val > 0 && val <= 64 * 1024);
                        chunk_count += 1;
                        let mut buf = vec![0u8; val];
                        sock.read_exact(&mut buf).expect("data chunk");
                        received.extend_from_slice(&buf);
                    }
                    b"DONE" => break,
                    other => panic!("unexpected tag {:?}", other),
                }
            }
            assert!(chunk_count >= 3);
            assert_eq!(received, expected);
            sock.write_all(b"OKAY\0\0\0\0").expect("OKAY");
        });

        let mut client = TcpStream::connect(addr).expect("connect");
        let mut cursor = Cursor::new(payload);
        let written = send_file_reader(
            &mut client,
            "127.0.0.1",
            "/sdcard/Download/blob.bin",
            &mut cursor,
            0o644,
        )
        .expect("send_file_reader");
        assert_eq!(written, 150 * 1024);
        srv.join().expect("server thread");
    }

    #[test]
    fn streaming_progress_reports_real_bytes_and_stops_on_cancel() {
        use super::{send_file_reader_with_progress, stat_file};
        use crate::error::AdbError;
        use std::sync::atomic::{AtomicBool, Ordering};

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");

        let srv = std::thread::spawn(move || {
            let (mut s1, _) = listener.accept().expect("stat accept");
            let mut hdr = [0u8; 8];
            s1.read_exact(&mut hdr).unwrap();
            assert_eq!(&hdr[0..4], b"STAT");
            let plen = u32::from_le_bytes(hdr[4..8].try_into().unwrap()) as usize;
            let mut pbuf = vec![0u8; plen];
            s1.read_exact(&mut pbuf).unwrap();
            let mut reply = Vec::from(&b"STAT"[..]);
            reply.extend_from_slice(&0o100644u32.to_le_bytes());
            reply.extend_from_slice(&1234u32.to_le_bytes());
            reply.extend_from_slice(&0u32.to_le_bytes());
            s1.write_all(&reply).unwrap();

            let (mut s2, _) = listener.accept().expect("cancel accept");
            let mut drain = [0u8; 4096];
            while s2.read(&mut drain).unwrap_or(0) > 0 {}
        });

        let mut c1 = TcpStream::connect(addr).unwrap();
        let st = stat_file(&mut c1, "127.0.0.1", "/sdcard/Download/x.bin").unwrap();
        assert_eq!(st, Some((0o100644, 1234)));

        let mut c2 = TcpStream::connect(addr).unwrap();
        let payload = vec![7u8; 256 * 1024];
        let mut cursor = Cursor::new(payload);
        let cancel = AtomicBool::new(false);
        let mut ticks = Vec::new();
        let res = send_file_reader_with_progress(
            &mut c2,
            "127.0.0.1",
            "/sdcard/Download/big.bin",
            &mut cursor,
            0o644,
            &cancel,
            |bytes| {
                ticks.push(bytes);
                if bytes >= 128 * 1024 {
                    cancel.store(true, Ordering::Release);
                }
            },
        );
        assert!(matches!(res, Err(AdbError::Cancelled)));
        assert_eq!(ticks, vec![65_536, 131_072]);
        srv.join().unwrap();
    }
}
