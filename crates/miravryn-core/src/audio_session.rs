use std::net::{Shutdown, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use miravryn_media::MediaError;
use miravryn_media::audio::{
    AudioDecoder, AudioHeader, AudioOutput, AudioOutputConfig, read_audio_header, read_audio_packet,
};
use miravryn_media::recorder::RecordSink;
use miravryn_protocol::AudioCodec;
use tracing::{info, warn};

use crate::config::AudioConfig;
use crate::error::MiravrynError;

#[derive(Debug, Default, Clone)]
pub struct SessionAudioStats {
    pub codec: Option<AudioCodec>,
    pub packets: u64,
    pub bytes: u64,
    pub first_pts_us: Option<i64>,
    pub last_pts_us: Option<i64>,
    pub max_packet_gap_ms: u128,
    profile: AudioProfile,
}

#[derive(Debug, Default, Clone)]
struct AudioProfile {
    enabled: bool,
    output_init_ms: u128,
    decode_us: u128,
    output_push_us: u128,
    packets_sampled: u128,
}

pub fn spawn(
    mut stream: TcpStream,
    config: AudioConfig,
    stop: Arc<AtomicBool>,
    recording: Option<RecordSink>,
    stop_session: impl Fn() + Send + 'static,
    open_output: impl FnMut(AudioOutputConfig) -> Result<AudioOutput, MediaError> + Send + 'static,
) -> Result<JoinHandle<Result<SessionAudioStats, MiravrynError>>, MiravrynError> {
    std::thread::Builder::new().name("miravryn-audio".into()).spawn(move || {
        let mut stats = SessionAudioStats {
            profile: AudioProfile {
                enabled: std::env::var_os("MIRAVRYN_PROFILE").is_some(),
                ..AudioProfile::default()
            },
            ..SessionAudioStats::default()
        };
        let mut fatal = config.required;
        let result = run(&mut stream, &config, &stop, recording.as_ref(), &mut stats, &mut fatal, open_output);
        let _ = stream.shutdown(Shutdown::Both);
        if let Some(rec) = recording.as_ref() {
            rec.audio_ended();
        }
        if let Err(error) = result && !stop.load(Ordering::Acquire) {
            if fatal {
                stop_session();
                return Err(error);
            }
            warn!("Audio forwarding ended: {error}");
        }
        if stats.codec.is_some() {
            info!(
                "Audio forwarding summary: packets={} bytes={} first_pts_us={:?} last_pts_us={:?} max_packet_gap_ms={}",
                stats.packets, stats.bytes, stats.first_pts_us, stats.last_pts_us, stats.max_packet_gap_ms,
            );
        }
        if stats.profile.packets_sampled > 0 {
            let p = &stats.profile;
            info!(
                "[PROFILE-AUDIO] cpal_init_ms={} sampled_packets={} decode_only_avg_us={} resample_and_enqueue_avg_us={}",
                p.output_init_ms,
                p.packets_sampled,
                p.decode_us.saturating_sub(p.output_push_us) / p.packets_sampled,
                p.output_push_us / p.packets_sampled,
            );
        }
        Ok(stats)
    }).map_err(|error| MiravrynError::ServerFailed(format!("cannot start audio worker: {error}")))
}

fn run(
    stream: &mut TcpStream,
    config: &AudioConfig,
    stop: &AtomicBool,
    recording: Option<&RecordSink>,
    stats: &mut SessionAudioStats,
    fatal: &mut bool,
    mut open_output: impl FnMut(AudioOutputConfig) -> Result<AudioOutput, MediaError>,
) -> Result<(), MiravrynError> {
    stream
        .set_read_timeout(Some(Duration::from_secs(4)))
        .map_err(MediaError::Io)?;
    let codec = match read_audio_header(stream)? {
        AudioHeader::Enabled(codec) => codec,
        AudioHeader::Unavailable => {
            return Err(MediaError::Audio(
                "Android could not capture the requested audio source or start its encoder".into(),
            )
            .into());
        }
        AudioHeader::ConfigError => {
            *fatal = true;
            return Err(MediaError::Audio(
                "Android rejected the requested audio encoder configuration".into(),
            )
            .into());
        }
    };
    if codec != config.codec {
        *fatal = true;
        return Err(MediaError::Audio(format!(
            "expected {}, got {}",
            config.codec.as_str(),
            codec.as_str()
        ))
        .into());
    }
    stream.set_read_timeout(None).map_err(MediaError::Io)?;
    stats.codec = Some(codec);
    if let Some(rec) = recording {
        rec.audio_header(Some(codec));
    }
    info!(
        "Audio connected ({}, source={})",
        codec.as_str(),
        config.source()
    );

    let mut playback = config.playback;
    let mut decoder = None;
    let mut output: Option<AudioOutput> = None;
    let mut config_data = Vec::new();
    let mut retry_at = Instant::now();
    let mut packet_arrived: Option<Instant> = None;
    while !stop.load(Ordering::Acquire) {
        let Some(packet) = read_audio_packet(stream, codec)? else {
            if let (Some(decoder), Some(output)) = (decoder.as_mut(), output.as_mut()) {
                let _ = flush(decoder, output);
            }
            return Err(MiravrynError::Disconnected);
        };
        if let Some(rec) = recording {
            rec.audio(&packet);
        }
        if let Some(pts) = packet.pts_us {
            let now = Instant::now();
            if let Some(previous) = packet_arrived.replace(now) {
                stats.max_packet_gap_ms = stats
                    .max_packet_gap_ms
                    .max(now.duration_since(previous).as_millis());
            }
            stats.first_pts_us.get_or_insert(pts);
            stats.last_pts_us = Some(pts);
            stats.packets += 1;
            stats.bytes += packet.data.len() as u64;
        } else {
            config_data = packet.data;
            decoder = None;
            continue;
        }
        if !playback {
            continue;
        }
        if decoder.is_none() {
            match AudioDecoder::open(codec, &config_data) {
                Ok(next) => decoder = Some(next),
                Err(error) if config.required => return Err(error.into()),
                Err(error) if recording.is_none() => return Err(error.into()),
                Err(error) => {
                    warn!("Audio playback disabled, encoded recording continues: {error}");
                    playback = false;
                    continue;
                }
            }
        }
        if output.as_ref().is_some_and(AudioOutput::failed) {
            if config.required {
                return Err(MediaError::Audio("desktop output device disconnected".into()).into());
            }
            warn!("Default audio output disconnected, reopening lazily");
            output = None;
            retry_at = Instant::now();
        }
        if output.is_none() && Instant::now() >= retry_at {
            let started = Instant::now();
            match open_output(config.output()) {
                Ok(next) => {
                    stats.profile.output_init_ms = started.elapsed().as_millis();
                    output = Some(next);
                }
                Err(error) if config.required => return Err(error.into()),
                Err(error) => {
                    warn!("Desktop audio unavailable, retrying in 3 seconds: {error}");
                    retry_at = Instant::now() + Duration::from_secs(3);
                }
            }
        }
        let sample = (stats.profile.enabled && stats.packets.is_multiple_of(32)).then(Instant::now);
        let result =
            decoder
                .as_mut()
                .expect("initialized audio decoder")
                .decode(&packet, |frame| {
                    let started = sample.map(|_| Instant::now());
                    let result = match output.as_mut() {
                        Some(output) => output.push_frame(frame),
                        None => Ok(()),
                    };
                    if let Some(started) = started {
                        stats.profile.output_push_us += started.elapsed().as_micros();
                    }
                    result
                });
        if let Some(started) = sample {
            stats.profile.decode_us += started.elapsed().as_micros();
            stats.profile.packets_sampled += 1;
        }
        if let Err(error) = result {
            if config.required || recording.is_none() {
                return Err(error.into());
            }
            warn!("Audio playback disabled, encoded recording continues: {error}");
            output = None;
            playback = false;
        }
    }
    Ok(())
}

fn flush(decoder: &mut AudioDecoder, output: &mut AudioOutput) -> Result<(), MediaError> {
    decoder.flush(|frame| output.push_frame(frame))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::net::TcpListener;

    use miravryn_protocol::{CodecHeader, CodecId};

    fn unavailable(
        id: CodecId,
        required: bool,
    ) -> (bool, Result<SessionAudioStats, MiravrynError>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let stream = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (mut remote, _) = listener.accept().unwrap();
        // Deliberately send one byte per write to exercise the worker's initial read.
        for byte in CodecHeader::to_be_bytes(id) {
            remote.write_all(&[byte]).unwrap();
        }
        let stopped = Arc::new(AtomicBool::new(false));
        let callback = stopped.clone();
        let handle = spawn(
            stream,
            AudioConfig {
                required,
                ..AudioConfig::default()
            },
            Arc::new(AtomicBool::new(false)),
            None,
            move || callback.store(true, Ordering::Release),
            AudioOutput::open,
        )
        .unwrap();
        let result = handle.join().unwrap();
        (stopped.load(Ordering::Acquire), result)
    }

    #[test]
    fn optional_unavailable_audio_preserves_the_session() {
        let (stopped, result) = unavailable(CodecId::Disabled, false);
        assert!(!stopped);
        assert_eq!(result.unwrap().codec, None);
    }

    #[test]
    fn required_audio_and_explicit_config_errors_stop_the_session() {
        let (stopped, result) = unavailable(CodecId::Disabled, true);
        assert!(stopped && result.is_err());
        let (stopped, result) = unavailable(CodecId::ConfigError, false);
        assert!(stopped && result.is_err());
    }

    #[test]
    fn failed_desktop_output_is_optional_with_video_and_fatal_when_required() {
        use miravryn_protocol::{MediaHeader, PacketFlags, PacketHeader};

        for required in [false, true] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let stream = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
            let (mut remote, _) = listener.accept().unwrap();
            remote
                .write_all(&CodecHeader::to_be_bytes(CodecId::Audio(AudioCodec::Raw)))
                .unwrap();
            for pts in [10_000, 20_000] {
                let header = PacketHeader::Media(MediaHeader {
                    pts_us: Some(pts),
                    size: 1920,
                    flags: PacketFlags {
                        is_config: false,
                        is_key_frame: false,
                    },
                });
                remote.write_all(&header.to_bytes()).unwrap();
                remote.write_all(&[0; 1920]).unwrap();
            }
            remote.shutdown(Shutdown::Write).unwrap();
            let stopped = Arc::new(AtomicBool::new(false));
            let callback = stopped.clone();
            let handle = spawn(
                stream,
                AudioConfig {
                    codec: AudioCodec::Raw,
                    required,
                    ..AudioConfig::default()
                },
                Arc::new(AtomicBool::new(false)),
                None,
                move || callback.store(true, Ordering::Release),
                |_| {
                    Err(MediaError::Audio(
                        "simulated unavailable playback device".into(),
                    ))
                },
            )
            .unwrap();
            let result = handle.join().unwrap();
            assert_eq!(stopped.load(Ordering::Acquire), required);
            if required {
                assert!(
                    result
                        .unwrap_err()
                        .to_string()
                        .contains("unavailable playback device")
                );
            } else {
                assert_eq!(result.unwrap().packets, 2);
            }
        }
    }
}
