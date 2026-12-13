use std::io::{Cursor, Read};

use miravryn_media::audio::{AudioDecoder, AudioHeader, read_audio_header, read_audio_packet};
use miravryn_media::recorder::{RecordFormat, Recorder, RecordingConfig};
use miravryn_protocol::{
    AudioCodec, CodecHeader, CodecId, MediaHeader, PacketFlags, PacketHeader, SessionPacket,
    VideoCodec,
};

struct Fragmented<R>(R);

impl<R: Read> Read for Fragmented<R> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let len = buffer.len().min(2);
        self.0.read(&mut buffer[..len])
    }
}

fn packet_bytes(pts: Option<u64>, data: &[u8]) -> Vec<u8> {
    let header = PacketHeader::Media(MediaHeader {
        pts_us: pts,
        size: data.len() as u32,
        flags: PacketFlags {
            is_config: pts.is_none(),
            is_key_frame: false,
        },
    });
    [header.to_bytes().as_slice(), data].concat()
}

#[test]
fn audio_demux_is_fragment_safe_and_rejects_invalid_metadata() {
    for (wire, expected) in [
        (CodecId::Disabled, AudioHeader::Unavailable),
        (CodecId::ConfigError, AudioHeader::ConfigError),
        (
            CodecId::Audio(AudioCodec::Flac),
            AudioHeader::Enabled(AudioCodec::Flac),
        ),
    ] {
        let bytes = CodecHeader::to_be_bytes(wire);
        assert_eq!(
            read_audio_header(&mut Fragmented(Cursor::new(bytes))).unwrap(),
            expected
        );
    }
    assert!(read_audio_header(&mut b"h264".as_slice()).is_err());
    let bytes = packet_bytes(Some(12_345), &[0, 1, 2, 3]);
    let decoded = read_audio_packet(&mut Fragmented(Cursor::new(&bytes)), AudioCodec::Raw)
        .unwrap()
        .unwrap();
    assert_eq!(decoded.pts_us, Some(12_345));
    assert_eq!(decoded.data, [0, 1, 2, 3]);
    assert!(read_audio_packet(&mut &bytes[..bytes.len() - 1], AudioCodec::Raw).is_err());
    assert!(read_audio_packet(&mut &packet_bytes(None, b"broken")[..], AudioCodec::Opus).is_err());
    let video = PacketHeader::Session(SessionPacket {
        width: 128,
        height: 64,
        client_resized: false,
    });
    assert!(read_audio_packet(&mut video.to_bytes().as_slice(), AudioCodec::Raw).is_err());
    let oversized = PacketHeader::Media(MediaHeader {
        pts_us: Some(1),
        size: miravryn_protocol::MAX_AUDIO_PACKET_SIZE + 1,
        flags: PacketFlags {
            is_config: false,
            is_key_frame: false,
        },
    });
    assert!(read_audio_packet(&mut oversized.to_bytes().as_slice(), AudioCodec::Raw).is_err());
}

#[test]
fn raw_audio_decodes_to_stereo_frames_with_source_pts() {
    let mut decoder = AudioDecoder::open(AudioCodec::Raw, &[]).unwrap();
    let bytes = packet_bytes(Some(900_000), &[0, 1, 0, 2, 0, 3, 0, 4]);
    let packet = read_audio_packet(&mut bytes.as_slice(), AudioCodec::Raw)
        .unwrap()
        .unwrap();
    let mut frames = 0;
    decoder
        .decode(&packet, |frame| {
            frames += 1;
            assert_eq!(frame.rate(), 48_000);
            assert_eq!(frame.samples(), 2);
            assert_eq!(frame.channels(), 2);
            assert_eq!(frame.pts(), Some(900_000));
            assert_eq!(&frame.data(0)[..8], &packet.data);
            Ok(())
        })
        .unwrap();
    decoder
        .flush(|_| panic!("PCM unexpectedly delayed a frame"))
        .unwrap();
    assert_eq!(frames, 1);
}

fn wav_config(root: &std::path::Path, name: &str) -> RecordingConfig {
    RecordingConfig {
        path: root.join(name),
        format: RecordFormat::Wav,
        clockwise_degrees: 0,
    }
}

fn enqueue_pcm(rec: &Recorder, block: &[u8]) {
    let sink = rec.sink();
    sink.audio_header(Some(AudioCodec::Raw));
    for pts in [20_000, 30_000, 40_000] {
        let bytes = packet_bytes(Some(pts), block);
        let packet = read_audio_packet(&mut bytes.as_slice(), AudioCodec::Raw)
            .unwrap()
            .unwrap();
        sink.audio(&packet);
    }
    sink.audio_ended();
}

#[test]
fn recorder_finalizes_wave_and_preserves_pcm() {
    let directory = tempfile::tempdir().unwrap();
    let config = wav_config(directory.path(), "audio-é.wav");
    let recorder = Recorder::spawn(config.clone(), None, true, || {}).unwrap();
    let block: Vec<u8> = (0..1920).map(|i| (i % 197) as u8).collect();
    enqueue_pcm(&recorder, &block);
    recorder.finish().unwrap();
    let riff = std::fs::read(&config.path).unwrap();
    assert_eq!(&riff[..4], b"RIFF");
    let mut offset = 12;
    loop {
        let size = u32::from_le_bytes(riff[offset + 4..offset + 8].try_into().unwrap()) as usize;
        if &riff[offset..offset + 4] == b"data" {
            assert_eq!(size, block.len() * 3);
            assert_eq!(&riff[offset + 8..offset + 8 + size], block.repeat(3));
            break;
        }
        offset += 8 + size + (size % 2);
    }
    assert_eq!(directory.path().read_dir().unwrap().count(), 1);
}

#[test]
fn recording_refuses_existing_paths_and_leaves_failed_staging_clean() {
    let directory = tempfile::tempdir().unwrap();
    let config = wav_config(directory.path(), "existing.wav");
    let original = b"user data";
    std::fs::write(&config.path, original).unwrap();
    assert!(Recorder::spawn(config.clone(), None, true, || {}).is_err());
    let racing = wav_config(directory.path(), "late-writer.wav");
    let recorder = Recorder::spawn(racing.clone(), None, true, || {}).unwrap();
    enqueue_pcm(&recorder, &[0; 1920]);
    std::fs::write(&racing.path, original).unwrap();
    assert!(recorder.finish().is_err());
    assert_eq!(std::fs::read(&config.path).unwrap(), original);
    assert_eq!(std::fs::read(&racing.path).unwrap(), original);
    let missing = wav_config(&directory.path().join("missing"), "test.wav");
    assert!(Recorder::spawn(missing, None, true, || {}).is_err());
    assert_eq!(directory.path().read_dir().unwrap().count(), 2);
}

#[test]
fn record_format_validation_enforces_codec_compatibility() {
    assert!(
        RecordFormat::Mp4
            .validate(Some(VideoCodec::Vp8), None)
            .is_err()
    );
    assert!(
        RecordFormat::Mp4
            .validate(Some(VideoCodec::H264), Some(AudioCodec::Raw))
            .is_err()
    );
    assert!(
        RecordFormat::Mka
            .validate(Some(VideoCodec::H264), Some(AudioCodec::Aac))
            .is_err()
    );
    assert!(
        RecordFormat::Opus
            .validate(None, Some(AudioCodec::Flac))
            .is_err()
    );
    assert!(
        RecordFormat::Wav
            .validate(None, Some(AudioCodec::Raw))
            .is_ok()
    );
    assert!(
        RecordFormat::Mkv
            .validate(Some(VideoCodec::Vp8), Some(AudioCodec::Opus))
            .is_ok()
    );
    assert!(
        RecordFormat::Mp4
            .validate(Some(VideoCodec::H264), Some(AudioCodec::Opus))
            .is_ok()
    );
}
