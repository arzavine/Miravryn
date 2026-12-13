use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use miravryn_media::{
    ActiveDecodePath, ColorMatrix, ColorRange, D3d11FramePointers, D3d11HwFrameHandle,
    DecodedFrame, DemuxStopReason, FramePayload, FrameSlot, HwDecMode, MediaError,
    SharedD3d11Device, VideoDecoder, VideoDemuxer, VideoPacket, VideoPacketQueue, VideoQueueItem,
    VideoRegulator,
};
use miravryn_protocol::{
    CodecHeader, CodecId, MediaHeader, PacketFlags, PacketHeader, SessionPacket, VideoCodec,
};

fn ffmpeg_exe_path() -> PathBuf {
    if let Ok(dir) = std::env::var("FFMPEG_DIR") {
        let candidate = Path::new(&dir).join("bin").join("ffmpeg.exe");
        if candidate.is_file() {
            return candidate;
        }
    }
    let default = PathBuf::from(r"D:\Tools\ffmpeg-8.1-lgpl-shared\bin\ffmpeg.exe");
    if default.is_file() {
        return default;
    }
    PathBuf::from("ffmpeg.exe")
}

struct FixtureSpec<'a> {
    name: &'a str,
    codec: VideoCodec,
    encoder: &'a str,
    pix_fmt: &'a str,
    fmt: &'a str,
    width: u32,
    height: u32,
    frames: u32,
}

fn generate_fixture_packets(spec: &FixtureSpec<'_>) -> Vec<VideoPacket> {
    let FixtureSpec {
        name,
        codec,
        encoder,
        pix_fmt,
        fmt,
        width,
        height,
        frames,
    } = *spec;
    let dir = std::env::temp_dir().join("miravryn_media_test_fixtures");
    std::fs::create_dir_all(&dir).expect("create temp fixture dir");
    let out_path = dir.join(format!("{name}_{width}x{height}.{fmt}"));

    let size_arg = format!("testsrc=size={width}x{height}:rate=30");
    let frames_arg = frames.to_string();
    let ffmpeg = ffmpeg_exe_path();

    let status = Command::new(&ffmpeg)
        .args([
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            &size_arg,
            "-frames:v",
            &frames_arg,
            "-pix_fmt",
            pix_fmt,
            "-c:v",
            encoder,
            "-f",
            fmt,
        ])
        .arg(&out_path)
        .status()
        .unwrap_or_else(|e| panic!("failed invoking {}: {e}", ffmpeg.display()));
    assert!(
        status.success(),
        "ffmpeg fixture gen failed for {name} ({encoder})"
    );

    ffmpeg_next::init().expect("ffmpeg init");
    let mut ictx = ffmpeg_next::format::input(&out_path).expect("open fixture bitstream");
    let stream_idx = ictx
        .streams()
        .best(ffmpeg_next::media::Type::Video)
        .expect("video stream")
        .index();

    let mut out = Vec::new();
    for (idx, (stream, packet)) in ictx.packets().enumerate() {
        if stream.index() != stream_idx {
            continue;
        }
        let data = packet.data().expect("packet data").to_vec();
        if data.is_empty() {
            continue;
        }
        out.push(VideoPacket {
            codec,
            pts_us: Some((idx as i64) * 33_333),
            is_key_frame: packet.is_key() || idx == 0,
            is_config: false,
            data,
            recv_at: Instant::now(),
        });
    }
    let _ = std::fs::remove_file(&out_path);
    assert!(!out.is_empty(), "fixture produced zero packets for {name}");
    out
}

fn packet_wire_bytes(hdr: PacketHeader, payload: &[u8]) -> Vec<u8> {
    let mut buf = Vec::with_capacity(12 + payload.len());
    buf.extend_from_slice(&hdr.to_bytes());
    buf.extend_from_slice(payload);
    buf
}

#[test]
fn test_demuxer_config_merge_error_and_eof() {
    // 1. ConfigError sentinel triggers RemoteConfigError cleanly
    let mut bad_stream = Cursor::new(CodecHeader::to_be_bytes(CodecId::ConfigError));
    assert!(matches!(
        VideoDemuxer::read_stream_init(&mut bad_stream),
        Err(MediaError::RemoteConfigError)
    ));

    // 2. Normal stream init + H.264 CONFIG merge into next media frame + clean EOF
    let mut wire = Vec::new();
    wire.extend_from_slice(&CodecHeader::to_be_bytes(CodecId::Video(VideoCodec::H264)));
    wire.extend_from_slice(
        &PacketHeader::Session(SessionPacket {
            client_resized: false,
            width: 720,
            height: 1280,
        })
        .to_bytes(),
    );

    let cfg_bytes = vec![0x00, 0x00, 0x00, 0x01, 0x67, 0x42];
    let idr_bytes = vec![0x00, 0x00, 0x00, 0x01, 0x65, 0x88, 0x84];
    wire.extend_from_slice(&packet_wire_bytes(
        PacketHeader::Media(MediaHeader {
            flags: PacketFlags {
                is_config: true,
                is_key_frame: false,
            },
            pts_us: None,
            size: cfg_bytes.len() as u32,
        }),
        &cfg_bytes,
    ));
    wire.extend_from_slice(&packet_wire_bytes(
        PacketHeader::Media(MediaHeader {
            flags: PacketFlags {
                is_config: false,
                is_key_frame: true,
            },
            pts_us: Some(1000),
            size: idr_bytes.len() as u32,
        }),
        &idr_bytes,
    ));

    let mut cursor = Cursor::new(wire);
    let init = VideoDemuxer::read_stream_init(&mut cursor).expect("stream init");
    assert_eq!(init.codec, VideoCodec::H264);
    assert_eq!(init.initial_session.width, 720);
    assert_eq!(init.initial_session.height, 1280);

    let queue = Arc::new(VideoPacketQueue::new(16));
    let stop = AtomicBool::new(false);
    let (reason, stats) = VideoDemuxer::run(&mut cursor, init.codec, &queue, &stop);
    assert!(matches!(reason, DemuxStopReason::Eof));
    assert_eq!(stats.packets_received, 2);
    queue.close();

    let item = queue.pop().expect("merged packet");
    match item {
        VideoQueueItem::Packet(pkt) => {
            assert!(pkt.is_key_frame);
            assert!(!pkt.is_config);
            assert_eq!(pkt.pts_us, Some(1000));
            let mut expected = cfg_bytes;
            expected.extend_from_slice(&idr_bytes);
            assert_eq!(pkt.data, expected);
        }
        other => panic!("expected merged Packet, got {other:?}"),
    }
    assert!(queue.pop().is_none());
}

#[test]
fn test_queue_idr_flush_preserves_session_and_config() {
    let queue = VideoPacketQueue::new(3);
    queue.update_latest_config(&[0x00, 0x00, 0x00, 0x01, 0x67]);

    let make_pkt = |pts: i64, is_key: bool| {
        VideoQueueItem::Packet(VideoPacket {
            codec: VideoCodec::H264,
            pts_us: Some(pts),
            is_key_frame: is_key,
            is_config: false,
            data: vec![0xaa, pts as u8],
            recv_at: Instant::now(),
        })
    };

    assert!(queue.push(make_pkt(1, false)));
    assert!(queue.push(VideoQueueItem::Session(SessionPacket {
        client_resized: false,
        width: 1080,
        height: 2400,
    })));
    assert!(queue.push(make_pkt(2, false)));

    // Queue is now full (3 items). Pushing a KEY_FRAME must flush pre-IDR packets,
    // preserve the latest SessionPacket, and prepend cached SPS/PPS CONFIG!
    assert!(queue.push(make_pkt(10, true)));

    let stats = queue.stats();
    assert_eq!(stats.idr_flushes, 1);
    assert_eq!(stats.dropped_gop_packets, 2);

    match queue.pop().unwrap() {
        VideoQueueItem::Session(s) => {
            assert_eq!(s.width, 1080);
            assert_eq!(s.height, 2400);
        }
        other => panic!("expected preserved SessionPacket first, got {other:?}"),
    }
    match queue.pop().unwrap() {
        VideoQueueItem::Packet(pkt) => {
            assert!(pkt.is_key_frame);
            assert_eq!(pkt.pts_us, Some(10));
            assert_eq!(pkt.data, vec![0x00, 0x00, 0x00, 0x01, 0x67, 0xaa, 10]);
        }
        other => panic!("expected IDR packet with prepended config, got {other:?}"),
    }
}

#[test]
fn test_frame_slot_overwrite_wake_and_regulator_zero_wait() {
    let slot = FrameSlot::new();
    let wakes = Arc::new(AtomicUsize::new(0));
    let wakes_clone = Arc::clone(&wakes);
    slot.set_wake_callback(Arc::new(move || {
        wakes_clone.fetch_add(1, Ordering::Relaxed);
    }));

    let mk_frame = |w: u32, pts: i64| DecodedFrame {
        width: w,
        height: 96,
        pts_us: Some(pts),
        recv_at: Instant::now(),
        decode_done_at: Instant::now(),
        color_range: ColorRange::Limited,
        color_matrix: ColorMatrix::Bt601,
        payload: FramePayload::Yuv420Planar {
            y: vec![16; (w * 96) as usize],
            u: vec![128; (w * 96 / 4) as usize],
            v: vec![128; (w * 96 / 4) as usize],
            y_stride: w as usize,
            u_stride: (w / 2) as usize,
            v_stride: (w / 2) as usize,
        },
    };

    slot.swap(mk_frame(128, 1000));
    slot.swap(mk_frame(160, 2000));
    assert_eq!(wakes.load(Ordering::Relaxed), 2);

    let stats = slot.stats();
    assert_eq!(stats.received_frames, 2);
    assert_eq!(stats.skipped_frames, 1);

    let taken = slot.take().expect("latest frame");
    assert_eq!(taken.width, 160);
    assert_eq!(taken.pts_us, Some(2000));
    assert!(slot.take().is_none());

    let t0 = Instant::now();
    let mut reg = VideoRegulator::new(0);
    reg.wait_for_frame(Some(0));
    reg.wait_for_frame(Some(1_000_000));
    assert!(t0.elapsed() < Duration::from_millis(20));
}

#[test]
fn test_software_decode_all_five_codecs_and_dynamic_resize() {
    let cases = [
        ("h264", VideoCodec::H264, "libopenh264", "yuv420p", "h264"),
        ("h265", VideoCodec::H265, "hevc_qsv", "nv12", "hevc"),
        ("av1", VideoCodec::Av1, "libsvtav1", "yuv420p", "ivf"),
        ("vp8", VideoCodec::Vp8, "libvpx", "yuv420p", "ivf"),
        ("vp9", VideoCodec::Vp9, "libvpx-vp9", "yuv420p", "ivf"),
    ];

    for (name, codec, encoder, pix_fmt, fmt) in cases {
        let packets = generate_fixture_packets(&FixtureSpec {
            name,
            codec,
            encoder,
            pix_fmt,
            fmt,
            width: 128,
            height: 128,
            frames: 6,
        });
        let session = SessionPacket {
            client_resized: false,
            width: 128,
            height: 128,
        };
        let mut decoder =
            VideoDecoder::open(codec, session, HwDecMode::Disabled, None).expect("open SW decoder");
        assert_eq!(decoder.active_path(), ActiveDecodePath::Software);

        let mut decoded_frames = Vec::new();
        for pkt in &packets {
            decoder
                .decode_packet(pkt, |f| decoded_frames.push(f))
                .expect("decode packet");
        }
        decoder
            .flush(|f| decoded_frames.push(f))
            .expect("flush decoder");

        assert!(
            decoded_frames.len() >= 4,
            "{name} expected >=4 decoded frames, got {}",
            decoded_frames.len()
        );
        for f in &decoded_frames {
            assert_eq!(f.width, 128, "{name} width mismatch");
            assert_eq!(f.height, 128, "{name} height mismatch");
            assert!(matches!(
                f.color_range,
                ColorRange::Limited | ColorRange::Full
            ));
            assert!(matches!(
                f.payload,
                FramePayload::Yuv420Planar { .. } | FramePayload::Nv12Planar { .. }
            ));
        }
    }

    // Dynamic resolution change (128x96 -> 192x128) on H.264
    let first_pkts = generate_fixture_packets(&FixtureSpec {
        name: "res1",
        codec: VideoCodec::H264,
        encoder: "libopenh264",
        pix_fmt: "yuv420p",
        fmt: "h264",
        width: 128,
        height: 96,
        frames: 4,
    });
    let second_pkts = generate_fixture_packets(&FixtureSpec {
        name: "res2",
        codec: VideoCodec::H264,
        encoder: "libopenh264",
        pix_fmt: "yuv420p",
        fmt: "h264",
        width: 192,
        height: 128,
        frames: 4,
    });
    let mut decoder = VideoDecoder::open(
        VideoCodec::H264,
        SessionPacket {
            client_resized: false,
            width: 128,
            height: 96,
        },
        HwDecMode::Disabled,
        None,
    )
    .unwrap();

    let mut out1 = Vec::new();
    for pkt in &first_pkts {
        decoder.decode_packet(pkt, |f| out1.push(f)).unwrap();
    }
    decoder.flush(|f| out1.push(f)).unwrap();
    assert!(!out1.is_empty());
    assert_eq!((out1[0].width, out1[0].height), (128, 96));

    decoder
        .handle_session_update(SessionPacket {
            client_resized: false,
            width: 192,
            height: 128,
        })
        .unwrap();
    let mut out2 = Vec::new();
    for pkt in &second_pkts {
        decoder.decode_packet(pkt, |f| out2.push(f)).unwrap();
    }
    decoder.flush(|f| out2.push(f)).unwrap();
    assert!(!out2.is_empty());
    assert_eq!(
        (out2.last().unwrap().width, out2.last().unwrap().height),
        (192, 128)
    );
}

#[test]
fn test_hardware_decode_d3d11va_and_d3d12va_on_windows_host() {
    let packets = generate_fixture_packets(&FixtureSpec {
        name: "hwtest",
        codec: VideoCodec::H264,
        encoder: "libopenh264",
        pix_fmt: "yuv420p",
        fmt: "h264",
        width: 128,
        height: 96,
        frames: 6,
    });
    let session = SessionPacket {
        client_resized: false,
        width: 128,
        height: 96,
    };

    for (label, mode, expected_path) in [
        (
            "d3d11va",
            HwDecMode::D3d11va,
            ActiveDecodePath::D3d11vaStaging,
        ),
        (
            "d3d12va",
            HwDecMode::D3d12va,
            ActiveDecodePath::D3d12vaStaging,
        ),
    ] {
        let mut decoder = VideoDecoder::open(VideoCodec::H264, session, mode, None)
            .unwrap_or_else(|e| panic!("failed opening {label} decoder on host: {e}"));
        assert_eq!(decoder.active_path(), expected_path);

        let mut frames = Vec::new();
        for pkt in &packets {
            decoder.decode_packet(pkt, |f| frames.push(f)).unwrap();
        }
        decoder.flush(|f| frames.push(f)).unwrap();
        assert!(
            !frames.is_empty(),
            "{label} yielded 0 frames from H.264 stream"
        );
        assert_eq!((frames[0].width, frames[0].height), (128, 96));
    }
}

#[test]
fn test_decoder_rejects_malformed_packet_cleanly() {
    let mut decoder = VideoDecoder::open(
        VideoCodec::H264,
        SessionPacket {
            client_resized: false,
            width: 128,
            height: 96,
        },
        HwDecMode::Disabled,
        None,
    )
    .unwrap();

    let garbage = VideoPacket {
        codec: VideoCodec::H264,
        pts_us: Some(0),
        is_key_frame: false,
        is_config: false,
        data: vec![0xff, 0x00, 0xaa, 0x55, 0x11],
        recv_at: Instant::now(),
    };
    let res = decoder.decode_packet(&garbage, |_| {});
    // FFmpeg may return Err(Decode) on invalid NALUs and never panics
    if let Err(e) = res {
        assert!(matches!(e, MediaError::Decode(_)));
    }
}

#[test]
fn test_d3d11_frame_handle_trait_and_device_contract() {
    let ptrs = D3d11FramePointers {
        texture_ptr: std::ptr::dangling_mut(),
        array_slice: 7,
    };
    assert_eq!(ptrs.array_slice, 7);
    assert!(!ptrs.texture_ptr.is_null());

    // Wrapping an empty SW AVFrame must safely return `None` from `raw_d3d11_info()` without UB.
    // SAFETY: `ffmpeg_next::frame::Video::empty()` returns a valid allocated zeroed `AVFrame`.
    let handle =
        unsafe { D3d11HwFrameHandle::from_ffmpeg_frame(ffmpeg_next::frame::Video::empty()) };
    assert!(handle.raw_d3d11_info().is_none());

    #[derive(Debug)]
    struct NullDevice;
    impl SharedD3d11Device for NullDevice {
        unsafe fn clone_device_addref_raw(&self) -> *mut std::ffi::c_void {
            std::ptr::null_mut()
        }
    }
    let null_dev: Arc<dyn SharedD3d11Device> = Arc::new(NullDevice);
    assert!(unsafe { null_dev.clone_device_addref_raw() }.is_null());
    let _expected = ActiveDecodePath::D3d11vaZeroReadback;
}
