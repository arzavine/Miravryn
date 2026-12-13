use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, bounded};
use ffmpeg_next as ffmpeg;
use ffmpeg_next::ffi;
use miravryn_protocol::{AudioCodec, SessionPacket, VideoCodec};
use tempfile::{Builder, NamedTempFile};

use crate::audio::{AudioPacket, MEDIA_TIME_BASE, audio_parameters, set_extradata};
use crate::{MediaError, VideoStreamInit, decoder::to_av_codec_id};

const QUEUE_BYTES: usize = 32 * 1024 * 1024;
const QUEUE_MESSAGES: usize = 256;
const STARTUP_LIMIT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordFormat {
    Mp4,
    Mkv,
    M4a,
    Mka,
    Opus,
    Aac,
    Flac,
    Wav,
}

impl RecordFormat {
    pub fn parse(value: &str) -> Option<Self> {
        match value.to_ascii_lowercase().as_str() {
            "mp4" => Some(Self::Mp4),
            "mkv" => Some(Self::Mkv),
            "m4a" => Some(Self::M4a),
            "mka" => Some(Self::Mka),
            "opus" => Some(Self::Opus),
            "aac" => Some(Self::Aac),
            "flac" => Some(Self::Flac),
            "wav" => Some(Self::Wav),
            _ => None,
        }
    }

    pub fn from_path(path: &Path) -> Option<Self> {
        Self::parse(path.extension()?.to_str()?)
    }

    fn muxer(self) -> &'static str {
        match self {
            Self::Mp4 => "mp4",
            Self::M4a => "ipod",
            Self::Mkv | Self::Mka => "matroska",
            Self::Opus => "opus",
            Self::Aac => "adts",
            Self::Flac => "flac",
            Self::Wav => "wav",
        }
    }

    pub fn validate(
        self,
        video: Option<VideoCodec>,
        audio: Option<AudioCodec>,
    ) -> Result<(), MediaError> {
        if video.is_none() && audio.is_none() {
            return Err(invalid("no enabled streams to record"));
        }
        if !matches!(self, Self::Mp4 | Self::Mkv) && video.is_some() {
            return Err(invalid("audio containers require --no-video"));
        }
        let codec = match self {
            Self::Opus => Some(AudioCodec::Opus),
            Self::Aac => Some(AudioCodec::Aac),
            Self::Flac => Some(AudioCodec::Flac),
            Self::Wav => Some(AudioCodec::Raw),
            _ => None,
        };
        if let Some(codec) = codec
            && audio != Some(codec)
        {
            return Err(invalid(format!(
                "this format requires --audio-codec={}",
                codec.as_str()
            )));
        }
        if matches!(self, Self::Mp4 | Self::M4a)
            && (audio == Some(AudioCodec::Raw) || video == Some(VideoCodec::Vp8))
        {
            return Err(invalid(
                "MP4/M4A does not support raw audio or VP8 video; use Matroska",
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub struct RecordingConfig {
    pub path: PathBuf,
    pub format: RecordFormat,
    pub clockwise_degrees: u16,
}

impl RecordingConfig {
    pub fn validate_target(&self) -> Result<(), MediaError> {
        let path = &self.path;
        if path.file_name().is_none() || path.to_str().is_none_or(|s| s.contains('\0')) {
            return Err(invalid("output requires a valid Unicode filename"));
        }
        let parent = parent_of(path);
        if !parent.is_dir() {
            return Err(invalid(format!(
                "output directory does not exist: {}",
                parent.display()
            )));
        }
        match path.symlink_metadata() {
            Ok(_) => Err(invalid(format!(
                "destination already exists: {}",
                path.display()
            ))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(invalid(e)),
        }
    }
}

fn parent_of(path: &Path) -> &Path {
    path.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
}

#[derive(Debug)]
enum Event {
    AudioHeader(Option<AudioCodec>),
    AudioEnded,
    Session(SessionPacket),
    Packet(Packet),
}

#[derive(Debug)]
struct Packet {
    video: bool,
    pts: Option<i64>,
    keyframe: bool,
    data: Vec<u8>,
}

#[derive(Debug, Default)]
struct QueueState {
    bytes: AtomicUsize,
    failed: AtomicBool,
    finished: AtomicBool,
}

#[derive(Debug, Clone)]
pub struct RecordSink {
    queue: Sender<Event>,
    state: Arc<QueueState>,
}

impl RecordSink {
    fn send(&self, build: impl FnOnce() -> Event, bytes: usize) {
        if self.state.finished.load(Ordering::Acquire) || self.state.failed.load(Ordering::Relaxed)
        {
            return;
        }
        // Keep the Rust 1.88 API spelling until the declared MSRV is raised.
        #[allow(deprecated)]
        let reserved =
            self.state
                .bytes
                .fetch_update(Ordering::AcqRel, Ordering::Relaxed, |current| {
                    current.checked_add(bytes).filter(|n| *n <= QUEUE_BYTES)
                });
        if reserved.is_err() {
            self.state.failed.store(true, Ordering::Release);
            return;
        }
        if self.queue.try_send(build()).is_err() {
            self.state.bytes.fetch_sub(bytes, Ordering::Relaxed);
            self.state.failed.store(true, Ordering::Release);
        }
    }

    pub fn audio_header(&self, codec: Option<AudioCodec>) {
        self.send(|| Event::AudioHeader(codec), 0);
    }

    pub fn audio_ended(&self) {
        self.send(|| Event::AudioEnded, 0);
    }

    pub fn audio(&self, packet: &AudioPacket) {
        self.send(
            || {
                Event::Packet(Packet {
                    video: false,
                    pts: packet.pts_us,
                    keyframe: true,
                    data: packet.data.clone(),
                })
            },
            packet.data.len(),
        );
    }

    pub fn session(&self, session: SessionPacket) {
        self.send(|| Event::Session(session), 0);
    }

    pub fn video(&self, header: miravryn_protocol::MediaHeader, bytes: &[u8]) {
        self.send(
            || {
                Event::Packet(Packet {
                    video: true,
                    pts: header.pts_us.map(|v| v as i64),
                    keyframe: header.flags.is_key_frame,
                    data: bytes.to_vec(),
                })
            },
            bytes.len(),
        );
    }
}

#[derive(Debug)]
pub struct Recorder {
    sink: RecordSink,
    worker: JoinHandle<Result<(), MediaError>>,
}

impl Recorder {
    pub fn spawn(
        settings: RecordingConfig,
        video: Option<VideoStreamInit>,
        expect_audio: bool,
        on_failure: impl FnOnce() + Send + 'static,
    ) -> Result<Self, MediaError> {
        Self::spawn_with_start(settings, video, expect_audio, on_failure, || {})
    }

    pub fn spawn_with_start(
        settings: RecordingConfig,
        video: Option<VideoStreamInit>,
        expect_audio: bool,
        on_failure: impl FnOnce() + Send + 'static,
        on_started: impl FnOnce() + Send + 'static,
    ) -> Result<Self, MediaError> {
        settings.validate_target()?;
        let temporary = Builder::new()
            .prefix(".miravryn-record-")
            .suffix(".part")
            .tempfile_in(parent_of(&settings.path))
            .map_err(invalid)?;
        let (tx, rx) = bounded(QUEUE_MESSAGES);
        let state = Arc::new(QueueState::default());
        let queue_state = state.clone();
        let worker = std::thread::Builder::new()
            .name("miravryn-recorder".into())
            .spawn(move || {
                let result = record(
                    settings,
                    video,
                    expect_audio,
                    temporary,
                    rx,
                    &queue_state,
                    on_started,
                );
                queue_state.finished.store(true, Ordering::Release);
                if let Err(error) = &result {
                    tracing::error!("{error}");
                    on_failure();
                }
                result
            })
            .map_err(invalid)?;
        Ok(Self {
            sink: RecordSink { queue: tx, state },
            worker,
        })
    }

    pub fn sink(&self) -> RecordSink {
        self.sink.clone()
    }

    pub fn finish(self) -> Result<(), MediaError> {
        drop(self.sink);
        self.worker
            .join()
            .map_err(|_| invalid("recording worker panicked"))?
    }
}

fn receive(
    queue: &Receiver<Event>,
    state: &QueueState,
    deadline: Option<Instant>,
) -> Result<Option<Event>, MediaError> {
    loop {
        if state.failed.load(Ordering::Acquire) {
            return Err(invalid(
                "storage could not keep up with the bounded recording queue",
            ));
        }
        let wait = match deadline {
            Some(limit) => {
                let remaining = limit.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    return Err(invalid(
                        "timed out waiting for stream headers or first packets",
                    ));
                }
                remaining.min(Duration::from_millis(200))
            }
            None => Duration::from_millis(200),
        };
        match queue.recv_timeout(wait) {
            Ok(event) => {
                if let Event::Packet(packet) = &event {
                    state.bytes.fetch_sub(packet.data.len(), Ordering::Relaxed);
                }
                return Ok(Some(event));
            }
            Err(crossbeam_channel::RecvTimeoutError::Disconnected) => return Ok(None),
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
        }
    }
}

#[derive(Default)]
struct TrackStart {
    config: Vec<u8>,
    first_pts: Option<i64>,
}

struct RecordingStart {
    audio: Option<AudioCodec>,
    video: TrackStart,
    sound: TrackStart,
    queued: VecDeque<Event>,
    pts_origin: i64,
}

fn read_start(
    queue: &Receiver<Event>,
    state: &QueueState,
    video: Option<VideoStreamInit>,
    expect_audio: bool,
) -> Result<RecordingStart, MediaError> {
    let deadline = Instant::now() + STARTUP_LIMIT;
    let mut start = RecordingStart {
        audio: None,
        video: TrackStart::default(),
        sound: TrackStart::default(),
        queued: VecDeque::new(),
        pts_origin: 0,
    };
    let mut audio_known = !expect_audio;
    let mut bytes = 0;
    while !audio_known
        || (video.is_some() && start.video.first_pts.is_none())
        || (start.audio.is_some() && start.sound.first_pts.is_none())
    {
        let Some(event) = receive(queue, state, Some(deadline))? else {
            // Allow a properly initialized video prefix if the audio socket ended before providing any samples.
            if video.is_some() && start.video.first_pts.is_some() && start.sound.first_pts.is_none()
            {
                start.audio = None;
                break;
            }
            return Err(invalid("session ended before recording received media"));
        };
        match event {
            Event::AudioHeader(codec) => {
                start.audio = codec;
                audio_known = true;
            }
            Event::AudioEnded => {
                audio_known = true;
                if start.sound.first_pts.is_none() {
                    start.audio = None;
                }
            }
            Event::Packet(Packet {
                video,
                pts: None,
                data,
                ..
            }) => {
                let track = if video {
                    &mut start.video
                } else {
                    &mut start.sound
                };
                if track.first_pts.is_none() {
                    track.config = data;
                } else {
                    bytes += data.len();
                    start.queued.push_back(Event::Packet(Packet {
                        video,
                        pts: None,
                        keyframe: false,
                        data,
                    }));
                }
            }
            Event::Packet(packet) => {
                let track = if packet.video {
                    &mut start.video
                } else {
                    &mut start.sound
                };
                track.first_pts = track.first_pts.or(packet.pts);
                bytes += packet.data.len();
                start.queued.push_back(Event::Packet(packet));
            }
            Event::Session(session) => start.queued.push_back(Event::Session(session)),
        }
        if bytes > QUEUE_BYTES || start.queued.len() > QUEUE_MESSAGES {
            return Err(invalid(
                "an enabled stream did not start within the recording buffer",
            ));
        }
    }
    start.pts_origin = start
        .video
        .first_pts
        .into_iter()
        .chain(start.sound.first_pts)
        .min()
        .ok_or_else(|| invalid("recording received no timestamps"))?;
    Ok(start)
}

fn record(
    settings: RecordingConfig,
    video_init: Option<VideoStreamInit>,
    expect_audio: bool,
    temporary: NamedTempFile,
    queue: Receiver<Event>,
    queue_state: &QueueState,
    on_started: impl FnOnce(),
) -> Result<(), MediaError> {
    ffmpeg::init().map_err(invalid)?;
    let start = read_start(&queue, queue_state, video_init, expect_audio)?;
    settings
        .format
        .validate(video_init.map(|video| video.codec), start.audio)?;
    // The explicit file: protocol prevents FFmpeg interpreting Unicode/colon-containing paths as URLs.
    let url = format!(
        "file:{}",
        temporary
            .path()
            .to_str()
            .ok_or_else(|| invalid("non-Unicode staging path"))?
    );
    let mut output = ffmpeg::format::output_as(&url, settings.format.muxer()).map_err(invalid)?;
    let video_index = video_init
        .map(|video| {
            init_video(
                &mut output,
                video,
                &start.video.config,
                settings.format,
                settings.clockwise_degrees,
            )
        })
        .transpose()?;
    let audio_index = start
        .audio
        .map(|codec| {
            let mut stream = output.add_stream(None).map_err(invalid)?;
            stream.set_parameters(audio_parameters(codec, &start.sound.config)?);
            stream.set_time_base(MEDIA_TIME_BASE);
            Ok::<_, MediaError>(stream.index())
        })
        .transpose()?;
    // SAFETY: output owns a live AVFormatContext. Keep interleaving bounded after audio pauses.
    unsafe { (*output.as_mut_ptr()).max_interleave_delta = 500_000 };
    output
        .write_header()
        .map_err(|e| invalid(format!("could not write container header: {e}")))?;
    tracing::info!("Recording started: {}", settings.path.display());
    on_started();
    let mut video = Track::new(&output, video_index);
    let mut audio = Track::new(&output, audio_index);
    let mut queued = start.queued;
    let mut video_config = Vec::new();
    let resize_in_band = matches!(
        video_init.map(|v| v.codec),
        Some(VideoCodec::H264 | VideoCodec::H265)
    );
    let mut latest_pts = start.pts_origin;
    let mut prefix_only = false;
    loop {
        let event = match queued.pop_front() {
            Some(event) => Some(event),
            None => receive(&queue, queue_state, None)?,
        };
        let Some(event) = event else { break };
        match event {
            Event::Session(session)
                if !resize_in_band
                    && video_init.is_some_and(|v| {
                        (v.initial_session.width, v.initial_session.height)
                            != (session.width, session.height)
                    }) =>
            {
                prefix_only = true;
                break;
            }
            Event::Packet(mut packet) => {
                if let Some(pts) = packet.pts {
                    latest_pts = latest_pts.max(pts);
                    if packet.video {
                        if !video_config.is_empty() {
                            video_config.append(&mut packet.data);
                            packet.data = std::mem::take(&mut video_config);
                        }
                        video.push(&mut output, packet, start.pts_origin)?;
                    } else {
                        audio.push(&mut output, packet, start.pts_origin)?;
                    }
                } else if packet.video && resize_in_band {
                    video_config = packet.data;
                }
            }
            _ => {}
        }
    }
    video.flush(&mut output, start.pts_origin)?;
    audio.flush(&mut output, start.pts_origin)?;
    output
        .write_trailer()
        .map_err(|e| invalid(format!("could not finalize container: {e}")))?;
    // SAFETY: output owns a live AVFormatContext with its write AVIOContext. Flush and inspect
    // its I/O status before dropping it and publishing the temporary file.
    unsafe {
        let io = (*output.as_mut_ptr()).pb;
        if !io.is_null() {
            ffi::avio_flush(io);
            if (*io).error < 0 {
                return Err(invalid(ffmpeg::Error::from((*io).error)));
            }
        }
    }
    drop(output);
    temporary.as_file().sync_all().map_err(invalid)?;
    temporary
        .persist_noclobber(&settings.path)
        .map_err(|e| invalid(e.error))?;
    tracing::info!(
        "Recording completed ({:.3}s): {}",
        (latest_pts - start.pts_origin) as f64 / 1_000_000.0,
        settings.path.display()
    );
    if prefix_only {
        tracing::warn!(
            "Recording ended at a resolution change unsupported by this codec/container combination"
        );
    }
    Ok(())
}

fn init_video(
    output: &mut ffmpeg::format::context::Output,
    init: VideoStreamInit,
    config: &[u8],
    format: RecordFormat,
    rotation: u16,
) -> Result<usize, MediaError> {
    if matches!(
        init.codec,
        VideoCodec::H264 | VideoCodec::H265 | VideoCodec::Av1
    ) && config.is_empty()
    {
        return Err(invalid("missing video codec configuration"));
    }
    let mut params = ffmpeg::codec::Parameters::new();
    // SAFETY: params owns the fresh AVCodecParameters and side data allocated with FFmpeg.
    unsafe {
        let raw = &mut *params.as_mut_ptr();
        raw.codec_type = ffi::AVMediaType::AVMEDIA_TYPE_VIDEO;
        raw.codec_id = to_av_codec_id(init.codec);
        raw.width = init.initial_session.width as i32;
        raw.height = init.initial_session.height as i32;
        if format == RecordFormat::Mp4 {
            raw.codec_tag = match init.codec {
                VideoCodec::H264 => u32::from_le_bytes(*b"avc3"),
                VideoCodec::H265 => u32::from_le_bytes(*b"hev1"),
                _ => 0,
            };
        }
        if rotation != 0 {
            let matrix = ffi::av_packet_side_data_new(
                &mut raw.coded_side_data,
                &mut raw.nb_coded_side_data,
                ffi::AVPacketSideDataType::AV_PKT_DATA_DISPLAYMATRIX,
                9 * size_of::<i32>(),
                0,
            );
            if matrix.is_null() {
                return Err(invalid("could not allocate display matrix"));
            }
            ffi::av_display_rotation_set((*matrix).data.cast(), f64::from(rotation));
        }
    }
    set_extradata(&mut params, config)?;
    let mut stream = output.add_stream(None).map_err(invalid)?;
    stream.set_parameters(params);
    stream.set_time_base(MEDIA_TIME_BASE);
    Ok(stream.index())
}

struct Track {
    index: Option<usize>,
    time_base: ffmpeg::Rational,
    pending: Option<Packet>,
    last_duration: i64,
    last_mux_ts: Option<i64>,
}

impl Track {
    fn new(output: &ffmpeg::format::context::Output, index: Option<usize>) -> Self {
        let time_base = index
            .and_then(|i| output.stream(i))
            .map_or(MEDIA_TIME_BASE, |s| s.time_base());
        Self {
            index,
            time_base,
            pending: None,
            last_duration: 0,
            last_mux_ts: None,
        }
    }

    fn push(
        &mut self,
        out: &mut ffmpeg::format::context::Output,
        packet: Packet,
        origin: i64,
    ) -> Result<(), MediaError> {
        if self.index.is_none() {
            return Err(invalid(
                "received a packet for an inactive recording stream",
            ));
        }
        if let Some(previous) = self.pending.replace(packet) {
            let next = self
                .pending
                .as_ref()
                .and_then(|p| p.pts)
                .expect("timestamped packet");
            let duration = next - previous.pts.expect("timestamped packet");
            if duration <= 0 {
                return Err(invalid("Android stream supplied non-monotonic timestamps"));
            }
            self.last_duration = duration;
            self.write(out, previous, duration, origin)?;
        }
        Ok(())
    }

    fn flush(
        &mut self,
        out: &mut ffmpeg::format::context::Output,
        origin: i64,
    ) -> Result<(), MediaError> {
        if let Some(packet) = self.pending.take() {
            self.write(out, packet, self.last_duration, origin)?;
        }
        Ok(())
    }

    fn write(
        &mut self,
        out: &mut ffmpeg::format::context::Output,
        packet: Packet,
        duration: i64,
        origin: i64,
    ) -> Result<(), MediaError> {
        let mut encoded = ffmpeg::Packet::copy(&packet.data);
        let pts = packet.pts.expect("timestamped packet") - origin;
        encoded.set_stream(self.index.expect("active recording stream"));
        // MediaCodec here supplies presentation timestamps for a low-latency, non-reordering stream.
        encoded.set_pts(Some(pts));
        encoded.set_dts(Some(pts));
        encoded.set_duration(duration);
        encoded.set_position(-1);
        if packet.keyframe {
            encoded.set_flags(ffmpeg::codec::packet::Flags::KEY);
        }
        encoded.rescale_ts(MEDIA_TIME_BASE, self.time_base);
        // Two distinct source timestamps can quantize to the same mux time-base tick.
        let now = encoded.pts().expect("rescaled timestamp");
        let stamp = self
            .last_mux_ts
            .map_or(now, |previous| now.max(previous + 1));
        encoded.set_pts(Some(stamp));
        encoded.set_dts(Some(stamp));
        self.last_mux_ts = Some(stamp);
        encoded.write_interleaved(out).map_err(|e| {
            invalid(format!(
                "muxer rejected stream {} packet at {pts} microseconds: {e}",
                encoded.stream()
            ))
        })
    }
}

fn invalid(error: impl std::fmt::Display) -> MediaError {
    MediaError::Recording(error.to_string())
}
