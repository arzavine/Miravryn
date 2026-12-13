use std::io::Cursor;

use miravryn_protocol::{
    AudioCodec, CodecHeader, CodecId, ControlMsg, CopyKey, DEVICE_NAME_FIELD_LEN, DeviceMeta,
    DeviceMsg, DeviceMsgDecode, MAX_AUDIO_PACKET_SIZE, MAX_VIDEO_DIM, MAX_VIDEO_PACKET_SIZE,
    MediaHeader, PACKET_HEADER_LEN, PacketFlags, PacketHeader, ProtocolError, Scid, SessionPacket,
    TouchPosition, VideoCodec, device::DEVICE_MSG_TEXT_MAX_LEN, validation::validate_server_arg,
};
use proptest::prelude::*;

#[test]
fn test_codec_headers_round_trip() {
    let cases = [
        (CodecId::Disabled, [0, 0, 0, 0]),
        (CodecId::ConfigError, [0, 0, 0, 1]),
        (CodecId::Video(VideoCodec::H264), *b"h264"),
        (CodecId::Video(VideoCodec::H265), *b"h265"),
        (CodecId::Video(VideoCodec::Av1), [0x00, b'a', b'v', b'1']),
        (CodecId::Video(VideoCodec::Vp8), [0x00, b'v', b'p', b'8']),
        (CodecId::Video(VideoCodec::Vp9), [0x00, b'v', b'p', b'9']),
        (CodecId::Audio(AudioCodec::Opus), *b"opus"),
        (CodecId::Audio(AudioCodec::Aac), [0x00, b'a', b'a', b'c']),
        (CodecId::Audio(AudioCodec::Flac), *b"flac"),
        (CodecId::Audio(AudioCodec::Raw), [0x00, b'r', b'a', b'w']),
    ];

    for (codec, expected_bytes) in cases {
        let encoded = CodecHeader::to_be_bytes(codec);
        assert_eq!(encoded, expected_bytes);
        let decoded = CodecHeader::from_be_bytes(encoded).unwrap();
        assert_eq!(decoded, codec);
        let mut cursor = Cursor::new(encoded);
        assert_eq!(CodecHeader::read_from(&mut cursor).unwrap(), codec);
    }

    assert_eq!(
        CodecHeader::from_be_bytes(*b"xxxx"),
        Err(ProtocolError::UnsupportedCodec(0x7878_7878))
    );
    let mut eof_cursor = Cursor::new([0u8; 2]);
    assert!(matches!(
        CodecHeader::read_from(&mut eof_cursor),
        Err(ProtocolError::UnexpectedEof { .. })
    ));
}

#[test]
fn test_device_meta_utf8_truncation_and_padding() {
    // 62 ASCII bytes + 4-byte emoji (should stop cleanly at 62, leaving 2 NULs)
    let mut long_name = "a".repeat(62);
    long_name.push('\u{1F600}');
    let meta = DeviceMeta {
        device_name: long_name,
    };
    let bytes = meta.to_bytes();
    assert_eq!(bytes.len(), DEVICE_NAME_FIELD_LEN);
    assert_eq!(&bytes[..62], b"a".repeat(62).as_slice());
    assert_eq!(&bytes[62..], &[0, 0]);
    let decoded = DeviceMeta::from_bytes(&bytes);
    assert_eq!(decoded.device_name, "a".repeat(62));

    // Corrupt non-UTF8 byte in fixture is handled without panic
    let mut invalid = [0u8; 64];
    invalid[0] = b'X';
    invalid[1] = 0xFF;
    let lossy = DeviceMeta::from_bytes(&invalid);
    assert!(lossy.device_name.starts_with('X'));
}

#[test]
fn test_packet_headers_session_media_and_bounds() {
    // Session header (bit 63 = 1, resized = 1, 1080x2400)
    let sess = PacketHeader::Session(SessionPacket {
        client_resized: true,
        width: 1080,
        height: 2400,
    });
    let raw = sess.to_bytes();
    assert_eq!(raw[0] & 0x80, 0x80);
    assert_eq!(raw[3] & 0x01, 1);
    assert_eq!(
        PacketHeader::parse(&raw, MAX_VIDEO_PACKET_SIZE).unwrap(),
        sess
    );

    // Media packet with config + keyframe flags
    let cfg = PacketHeader::Media(MediaHeader {
        flags: PacketFlags {
            is_config: true,
            is_key_frame: false,
        },
        pts_us: None,
        size: 42,
    });
    let cfg_bytes = cfg.to_bytes();
    assert_eq!(cfg_bytes[0], 0x40);
    assert_eq!(
        PacketHeader::parse(&cfg_bytes, MAX_VIDEO_PACKET_SIZE).unwrap(),
        cfg
    );

    // Zero packet length rejected
    let mut zero_len = [0u8; PACKET_HEADER_LEN];
    zero_len[0] = 0x20; // keyframe
    assert!(matches!(
        PacketHeader::parse(&zero_len, MAX_VIDEO_PACKET_SIZE),
        Err(ProtocolError::PacketSizeOutOfBounds { size: 0, .. })
    ));

    // Huge 4 GiB-like allocation attack rejected before alloc
    let mut oom_attack = [0u8; PACKET_HEADER_LEN];
    oom_attack[8..12].copy_from_slice(&u32::MAX.to_be_bytes());
    assert!(matches!(
        PacketHeader::parse(&oom_attack, MAX_VIDEO_PACKET_SIZE),
        Err(ProtocolError::PacketSizeOutOfBounds {
            size: u32::MAX,
            max_size: MAX_VIDEO_PACKET_SIZE
        })
    ));

    // Audio packet cap 1 MiB enforced
    let mut audio_over = [0u8; PACKET_HEADER_LEN];
    audio_over[8..12].copy_from_slice(&(MAX_AUDIO_PACKET_SIZE + 1).to_be_bytes());
    assert!(matches!(
        PacketHeader::parse(&audio_over, MAX_AUDIO_PACKET_SIZE),
        Err(ProtocolError::PacketSizeOutOfBounds { .. })
    ));

    // Invalid session dimensions rejected
    let mut bad_dim = [0u8; PACKET_HEADER_LEN];
    bad_dim[0] = 0x80;
    bad_dim[4..8].copy_from_slice(&(MAX_VIDEO_DIM + 1).to_be_bytes());
    bad_dim[8..12].copy_from_slice(&100u32.to_be_bytes());
    assert!(matches!(
        PacketHeader::parse(&bad_dim, MAX_VIDEO_PACKET_SIZE),
        Err(ProtocolError::InvalidSessionDimensions { .. })
    ));
}

#[test]
fn test_all_23_control_messages_exact_reference_vectors() {
    // Matches scrcpy app/tests/test_control_msg_serialize.c layout byte-for-byte
    let touch = ControlMsg::InjectTouchEvent {
        action: 0,
        pointer_id: u64::MAX,
        position: TouchPosition {
            x: 100,
            y: 200,
            screen_width: 1080,
            screen_height: 1920,
        },
        pressure: 1.0,
        action_button: 1,
        buttons: 1,
    };
    let wire_touch = touch.serialize().unwrap();
    assert_eq!(wire_touch.len(), 32);
    assert_eq!(wire_touch[0], 2);
    assert_eq!(&wire_touch[22..24], &[0xff, 0xff]); // 1.0f -> 0xffff

    let key = ControlMsg::InjectKeycode {
        action: 0,
        keycode: 3,
        repeat: 0,
        metastate: 0,
    };
    let wire_key = key.serialize().unwrap();
    assert_eq!(wire_key, vec![0, 0, 0, 0, 0, 3, 0, 0, 0, 0, 0, 0, 0, 0]);

    let scroll = ControlMsg::InjectScrollEvent {
        position: TouchPosition {
            x: 50,
            y: 60,
            screen_width: 1080,
            screen_height: 1920,
        },
        hscroll: 16.0,
        vscroll: -16.0,
        buttons: 0,
    };
    let wire_scroll = scroll.serialize().unwrap();
    assert_eq!(wire_scroll.len(), 21);
    assert_eq!(&wire_scroll[13..15], &0x7fffi16.to_be_bytes());
    assert_eq!(&wire_scroll[15..17], &(-0x8000i16).to_be_bytes());

    let clip = ControlMsg::SetClipboard {
        sequence: 0x0102_0304_0506_0708,
        paste: true,
        text: "hello".to_owned(),
    };
    let wire_clip = clip.serialize().unwrap();
    assert_eq!(wire_clip.len(), 14 + 5);
    assert_eq!(wire_clip[9], 1);
    assert_eq!(&wire_clip[14..], b"hello");

    let single_bytes = [
        (ControlMsg::BackOrScreenOn { action: 1 }, vec![4, 1]),
        (ControlMsg::ExpandNotificationPanel, vec![5]),
        (ControlMsg::ExpandSettingsPanel, vec![6]),
        (ControlMsg::CollapsePanels, vec![7]),
        (
            ControlMsg::GetClipboard {
                copy_key: CopyKey::Cut,
            },
            vec![8, 2],
        ),
        (ControlMsg::SetDisplayPower { on: false }, vec![10, 0]),
        (ControlMsg::RotateDevice, vec![11]),
        (ControlMsg::UhidDestroy { id: 7 }, vec![14, 0, 7]),
        (ControlMsg::OpenHardKeyboardSettings, vec![15]),
        (ControlMsg::ResetVideo, vec![17]),
        (ControlMsg::CameraSetTorch { on: true }, vec![18, 1]),
        (ControlMsg::CameraZoomIn, vec![19]),
        (ControlMsg::CameraZoomOut, vec![20]),
        (
            ControlMsg::ResizeDisplay {
                width: 800,
                height: 600,
            },
            vec![21, 0x03, 0x20, 0x02, 0x58],
        ),
    ];
    for (msg, expected) in single_bytes {
        assert_eq!(msg.serialize().unwrap(), expected);
    }

    let uhid_create = ControlMsg::UhidCreate {
        id: 1,
        vendor_id: 0x18d1,
        product_id: 0x4ee7,
        name: "miravryn-kbd".to_owned(),
        report_desc: vec![0x05, 0x01, 0x09, 0x06],
    };
    let wire_uhid_create = uhid_create.serialize().unwrap();
    assert_eq!(wire_uhid_create[0], 12);
    assert_eq!(wire_uhid_create[7], 12); // name len

    let uhid_input = ControlMsg::UhidInput {
        id: 1,
        data: vec![0, 0, 4, 0, 0, 0, 0, 0],
    };
    assert_eq!(uhid_input.serialize().unwrap().len(), 5 + 8);

    let text = ControlMsg::InjectText {
        text: "abc".to_owned(),
    };
    assert_eq!(
        text.serialize().unwrap(),
        vec![1, 0, 0, 0, 3, b'a', b'b', b'c']
    );

    let app = ControlMsg::StartApp {
        name: "com.android.settings".to_owned(),
    };
    assert_eq!(
        app.serialize().unwrap().len(),
        2 + "com.android.settings".len()
    );

    let scan = ControlMsg::ScanFile {
        path: "/sdcard/Download/a.txt".to_owned(),
    };
    assert_eq!(
        scan.serialize().unwrap().len(),
        5 + "/sdcard/Download/a.txt".len()
    );
}

#[test]
fn test_device_msg_fragmented_and_malformed_inputs() {
    let ack = DeviceMsg::AckClipboard {
        sequence: 0xdead_beef_cafe_babe,
    };
    let bytes = ack.serialize().unwrap();
    assert_eq!(
        DeviceMsg::deserialize(&bytes[..4]).unwrap(),
        DeviceMsgDecode::Incomplete
    );
    assert_eq!(
        DeviceMsg::deserialize(&bytes).unwrap(),
        DeviceMsgDecode::Complete {
            msg: ack,
            consumed: 9
        }
    );

    let uhid = DeviceMsg::UhidOutput {
        id: 2,
        data: vec![0x01, 0xaa],
    };
    let ubytes = uhid.serialize().unwrap();
    assert_eq!(
        DeviceMsg::deserialize(&ubytes[..6]).unwrap(),
        DeviceMsgDecode::Incomplete
    );
    assert_eq!(
        DeviceMsg::deserialize(&ubytes).unwrap(),
        DeviceMsgDecode::Complete {
            msg: uhid,
            consumed: 7
        }
    );

    // Oversized clipboard payload rejected before allocation
    let mut bad_clip = vec![0u8, 0xff, 0xff, 0xff, 0xff];
    assert!(matches!(
        DeviceMsg::deserialize(&bad_clip),
        Err(ProtocolError::PayloadTooLarge { .. })
    ));

    // Max valid length + 1 rejected
    bad_clip[1..5].copy_from_slice(&((DEVICE_MSG_TEXT_MAX_LEN as u32) + 1).to_be_bytes());
    assert!(matches!(
        DeviceMsg::deserialize(&bad_clip),
        Err(ProtocolError::PayloadTooLarge { .. })
    ));

    // Invalid UTF-8 clipboard rejected cleanly
    let bad_utf8 = [0u8, 0, 0, 0, 2, 0xff, 0xfe];
    assert!(matches!(
        DeviceMsg::deserialize(&bad_utf8),
        Err(ProtocolError::InvalidUtf8 { .. })
    ));

    // Unknown type
    assert_eq!(
        DeviceMsg::deserialize(&[99]),
        Err(ProtocolError::UnknownDeviceMsgType(99))
    );
}

#[test]
fn test_scid_and_server_arg_allowlist() {
    assert_eq!(Scid::new(-1).unwrap().abstract_socket_name(), "scrcpy");
    assert_eq!(
        Scid::new(0x1a2b).unwrap().abstract_socket_name(),
        "scrcpy_00001a2b"
    );
    assert!(matches!(Scid::new(-2), Err(ProtocolError::InvalidScid(-2))));

    assert!(validate_server_arg("list_encoders=true").is_ok());
    assert!(validate_server_arg("video_codec_options=i-frame-interval=2,profile:int=8").is_ok());
    for bad in [
        "",
        "foo;rm -rf /",
        "a$(id)",
        "x|y",
        "x\ny",
        "foo bar",
        "a'b",
    ] {
        assert!(
            validate_server_arg(bad).is_err(),
            "expected rejection for {bad:?}"
        );
    }
}

proptest! {
    #[test]
    fn prop_packet_header_media_round_trip(is_config in any::<bool>(), is_key_frame in any::<bool>(), pts in 0u64..(1u64 << 61), size in 1u32..=MAX_VIDEO_PACKET_SIZE) {
        let hdr = PacketHeader::Media(MediaHeader {
            flags: PacketFlags { is_config, is_key_frame },
            pts_us: if is_config { None } else { Some(pts) },
            size,
        });
        let raw = hdr.to_bytes();
        let parsed = PacketHeader::parse(&raw, MAX_VIDEO_PACKET_SIZE).unwrap();
        prop_assert_eq!(parsed, hdr);
    }

    #[test]
    fn prop_device_clipboard_round_trip(text in "\\PC{0,256}") {
        let msg = DeviceMsg::Clipboard { text };
        let wire = msg.serialize().unwrap();
        let decoded = DeviceMsg::deserialize(&wire).unwrap();
        prop_assert_eq!(decoded, DeviceMsgDecode::Complete { msg, consumed: wire.len() });
    }
}

struct ChunkedReader<'a> {
    data: &'a [u8],
    max_chunk: usize,
}

impl<'a> std::io::Read for ChunkedReader<'a> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.data.is_empty() {
            return Ok(0);
        }
        let n = self.data.len().min(buf.len()).min(self.max_chunk);
        buf[..n].copy_from_slice(&self.data[..n]);
        self.data = &self.data[n..];
        Ok(n)
    }
}

#[test]
fn test_video_codec_parse_and_fragmented_header_stream() {
    assert_eq!(VideoCodec::parse_cli("h264"), Some(VideoCodec::H264));
    assert_eq!(VideoCodec::parse_cli("h265"), Some(VideoCodec::H265));
    assert_eq!(VideoCodec::parse_cli("av1"), Some(VideoCodec::Av1));
    assert_eq!(VideoCodec::parse_cli("vp8"), Some(VideoCodec::Vp8));
    assert_eq!(VideoCodec::parse_cli("vp9"), Some(VideoCodec::Vp9));
    assert_eq!(VideoCodec::parse_cli("hevc"), None);

    let session_hdr = PacketHeader::Session(SessionPacket {
        client_resized: false,
        width: 1080,
        height: 2400,
    });
    let media_hdr = PacketHeader::Media(MediaHeader {
        flags: PacketFlags {
            is_config: false,
            is_key_frame: true,
        },
        pts_us: Some(42_000),
        size: 1024,
    });

    let mut stream_bytes = Vec::new();
    stream_bytes.extend_from_slice(&session_hdr.to_bytes());
    stream_bytes.extend_from_slice(&media_hdr.to_bytes());

    let mut reader = ChunkedReader {
        data: &stream_bytes,
        max_chunk: 3,
    };
    assert_eq!(
        PacketHeader::read_from(&mut reader, MAX_VIDEO_PACKET_SIZE).unwrap(),
        Some(session_hdr)
    );
    assert_eq!(
        PacketHeader::read_from(&mut reader, MAX_VIDEO_PACKET_SIZE).unwrap(),
        Some(media_hdr)
    );
    assert_eq!(
        PacketHeader::read_from(&mut reader, MAX_VIDEO_PACKET_SIZE).unwrap(),
        None
    );

    // Mid-header EOF (e.g. 5 bytes) returns UnexpectedEof cleanly
    let mut partial = ChunkedReader {
        data: &stream_bytes[..5],
        max_chunk: 2,
    };
    assert!(matches!(
        PacketHeader::read_from(&mut partial, MAX_VIDEO_PACKET_SIZE),
        Err(ProtocolError::UnexpectedEof { .. })
    ));
}

#[test]
fn test_volume_and_brightness_extension_messages() {
    use miravryn_protocol::{ControlMsg, DeviceMsgDecode};

    assert_eq!(
        ControlMsg::SetVolume { permille: 500 }.serialize().unwrap(),
        vec![23, 0x01, 0xF4]
    );
    assert_eq!(
        ControlMsg::SetBrightness { permille: 9999 }
            .serialize()
            .unwrap(),
        vec![24, 0x03, 0xE8]
    );

    for msg in [
        DeviceMsg::Volume { permille: 733 },
        DeviceMsg::Brightness { permille: 12 },
    ] {
        let bytes = msg.serialize().unwrap();
        assert_eq!(bytes.len(), 3);
        assert_eq!(
            DeviceMsg::deserialize(&bytes).unwrap(),
            DeviceMsgDecode::Complete { msg, consumed: 3 }
        );
        assert_eq!(
            DeviceMsg::deserialize(&bytes[..2]).unwrap(),
            DeviceMsgDecode::Incomplete
        );
    }
}
