use std::io::{self, Read};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use miravryn_protocol::{
    CodecHeader, CodecId, MAX_VIDEO_PACKET_SIZE, PacketHeader, ProtocolError, SessionPacket,
    VideoCodec,
};
use tracing::debug;

use crate::MediaError;
use crate::queue::{VideoPacket, VideoPacketQueue, VideoQueueItem};

/// Initial stream metadata parsed from the first 16 bytes (4B codec + 12B initial SESSION header).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VideoStreamInit {
    pub codec: VideoCodec,
    pub initial_session: SessionPacket,
}

#[derive(Debug)]
pub enum DemuxStopReason {
    Eof,
    Interrupted,
    Error(MediaError),
}

/// Statistics emitted when `VideoDemuxer` finishes.
#[derive(Debug, Clone, Copy, Default)]
pub struct DemuxStats {
    pub total_bytes: u64,
    pub packets_received: u64,
    pub session_updates: u64,
}

#[derive(Debug, Default)]
pub struct VideoDemuxer;

impl VideoDemuxer {
    /// Reads the 4-byte video codec ID and initial 12-byte `SessionPacket` header from `reader`.
    pub fn read_stream_init<R: Read>(reader: &mut R) -> Result<VideoStreamInit, MediaError> {
        let codec_id = CodecHeader::read_from(reader)?;
        let codec = match codec_id {
            CodecId::Video(v) => v,
            CodecId::ConfigError => return Err(MediaError::RemoteConfigError),
            CodecId::Disabled => return Err(MediaError::RemoteStreamDisabled),
            CodecId::Audio(_) => {
                return Err(MediaError::Protocol(ProtocolError::UnsupportedCodec(0)));
            }
        };

        let Some(first_hdr) = PacketHeader::read_from(reader, MAX_VIDEO_PACKET_SIZE)? else {
            return Err(MediaError::Protocol(ProtocolError::UnexpectedEof {
                context: "initial video session header",
            }));
        };
        let PacketHeader::Session(initial_session) = first_hdr else {
            return Err(MediaError::Decode(
                "expected initial 12-byte SESSION packet after video codec header".to_owned(),
            ));
        };

        Ok(VideoStreamInit {
            codec,
            initial_session,
        })
    }

    /// Reads encoded video packets and dynamic session updates from `reader` into `queue`
    /// until clean EOF, stop signal, or error.
    pub fn run<R: Read>(
        reader: &mut R,
        codec: VideoCodec,
        queue: &Arc<VideoPacketQueue>,
        stop_flag: &AtomicBool,
    ) -> (DemuxStopReason, DemuxStats) {
        Self::run_with_recording(reader, codec, Some(queue), stop_flag, None)
    }

    pub fn run_with_recording<R: Read>(
        reader: &mut R,
        codec: VideoCodec,
        queue: Option<&Arc<VideoPacketQueue>>,
        stop_flag: &AtomicBool,
        recorder: Option<&crate::recorder::RecordSink>,
    ) -> (DemuxStopReason, DemuxStats) {
        let mut pending_config: Option<Vec<u8>> = None;
        let must_merge_config = matches!(codec, VideoCodec::H264 | VideoCodec::H265);
        let mut stats = DemuxStats::default();

        loop {
            if stop_flag.load(Ordering::Acquire) {
                return (DemuxStopReason::Interrupted, stats);
            }

            let hdr = match PacketHeader::read_from(reader, MAX_VIDEO_PACKET_SIZE) {
                Ok(Some(h)) => h,
                Ok(None) => {
                    return (
                        if stop_flag.load(Ordering::Acquire) {
                            DemuxStopReason::Interrupted
                        } else {
                            DemuxStopReason::Eof
                        },
                        stats,
                    );
                }
                Err(err) => {
                    if stop_flag.load(Ordering::Acquire) {
                        return (DemuxStopReason::Interrupted, stats);
                    }
                    return (DemuxStopReason::Error(MediaError::Protocol(err)), stats);
                }
            };

            match hdr {
                PacketHeader::Session(session) => {
                    stats.session_updates += 1;
                    debug!(
                        "Video SESSION update: {}x{} (client_resized={})",
                        session.width, session.height, session.client_resized
                    );
                    if let Some(recorder) = recorder {
                        recorder.session(session);
                    }
                    if queue.is_some_and(|queue| !queue.push(VideoQueueItem::Session(session))) {
                        return (DemuxStopReason::Interrupted, stats);
                    }
                }
                PacketHeader::Media(media) => {
                    let payload_len = media.size as usize;
                    let mut payload = vec![0u8; payload_len];
                    if let Err(io_err) = read_exact_retry_eintr(reader, &mut payload) {
                        if stop_flag.load(Ordering::Acquire) {
                            return (DemuxStopReason::Interrupted, stats);
                        }
                        if io_err.kind() == io::ErrorKind::UnexpectedEof {
                            return (
                                DemuxStopReason::Error(MediaError::Protocol(
                                    ProtocolError::UnexpectedEof {
                                        context: "video packet payload",
                                    },
                                )),
                                stats,
                            );
                        }
                        return (DemuxStopReason::Error(MediaError::Io(io_err)), stats);
                    }

                    let recv_at = Instant::now();
                    stats.total_bytes += 12 + payload_len as u64;
                    stats.packets_received += 1;

                    if let Some(recorder) = recorder {
                        recorder.video(media, &payload);
                    }
                    let Some(queue) = queue else { continue };
                    if media.flags.is_config && must_merge_config {
                        queue.update_latest_config(&payload);
                        pending_config = Some(payload);
                        continue;
                    }

                    let mut is_config = media.flags.is_config;
                    if let Some(cfg) = pending_config.take() {
                        let mut merged = Vec::with_capacity(cfg.len() + payload.len());
                        merged.extend_from_slice(&cfg);
                        merged.extend_from_slice(&payload);
                        payload = merged;
                        is_config = false;
                    }

                    let packet = VideoPacket {
                        codec,
                        pts_us: media.pts_us.map(|v| v as i64),
                        is_key_frame: media.flags.is_key_frame,
                        is_config,
                        data: payload,
                        recv_at,
                    };
                    if !queue.push(VideoQueueItem::Packet(packet)) {
                        return (DemuxStopReason::Interrupted, stats);
                    }
                }
            }
        }
    }
}

fn read_exact_retry_eintr<R: Read>(reader: &mut R, buf: &mut [u8]) -> io::Result<()> {
    let mut offset = 0usize;
    while offset < buf.len() {
        match reader.read(&mut buf[offset..]) {
            Ok(0) => {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "unexpected EOF reading video payload",
                ));
            }
            Ok(n) => offset += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    Ok(())
}
