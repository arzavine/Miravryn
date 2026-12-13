use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};
use ffmpeg_next as ffmpeg;
use ffmpeg_next::ffi;
use rtrb::{Consumer, Producer, RingBuffer};

use crate::{MediaError, audio::audio_error};

#[derive(Debug, Clone, Copy)]
pub struct AudioOutputConfig {
    pub target_ms: u32,
    pub device_buffer_ms: u32,
}

#[derive(Debug, Default)]
struct OutputStats {
    discontinuity: AtomicU64,
    failed: AtomicBool,
    played: AtomicU64,
    underflow: AtomicU64,
    dropped: AtomicU64,
    smoothed_gaps: AtomicU64,
    peak_frames: AtomicU64,
    discontinuities: AtomicU64,
    scheduled_us: AtomicU64,
    scheduled_samples: AtomicU64,
}

pub struct AudioOutput {
    _stream: cpal::Stream,
    tx: Producer<f32>,
    stats: Arc<OutputStats>,
    channels: usize,
    rate: u32,
    capacity: usize,
    target: usize,
    output_layout: ffmpeg::ChannelLayout,
    resampler: Option<ffmpeg::software::resampling::Context>,
    samples: Vec<f32>,
    next_pts: Option<i64>,
    drift: Drift,
}

impl std::fmt::Debug for AudioOutput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AudioOutput")
            .field("rate", &self.rate)
            .field("channels", &self.channels)
            .finish_non_exhaustive()
    }
}

impl AudioOutput {
    pub fn open(config: AudioOutputConfig) -> Result<Self, MediaError> {
        Self::open_with_recovery(config, false)
    }

    pub fn open_wireless(config: AudioOutputConfig) -> Result<Self, MediaError> {
        Self::open_with_recovery(config, true)
    }

    fn open_with_recovery(config: AudioOutputConfig, wireless: bool) -> Result<Self, MediaError> {
        let host = cpal::default_host();
        let device = host
            .default_output_device()
            .ok_or_else(|| MediaError::Audio("no default audio output device".into()))?;
        let supported = device.default_output_config().map_err(audio_error)?;
        let channels = usize::from(supported.channels());
        let rate = supported.sample_rate();
        if !(1..=32).contains(&channels) || !(8_000..=384_000).contains(&rate) {
            return Err(MediaError::Audio(
                "unsupported host audio layout or sample rate".into(),
            ));
        }
        let mut output = supported.config();
        if let cpal::SupportedBufferSize::Range { min, max } = *supported.buffer_size() {
            let frames = (rate * config.device_buffer_ms / 1000)
                .max(1)
                .clamp(min, max);
            output.buffer_size = cpal::BufferSize::Fixed(frames);
        }
        let target = (u64::from(rate) * u64::from(config.target_ms) / 1000) as usize * channels;
        let max_buffer_frames = (rate as usize * 150) / 1000;
        let max_buffer_frames = match output.buffer_size {
            cpal::BufferSize::Fixed(frames) if wireless => max_buffer_frames.max(frames as usize),
            _ => max_buffer_frames,
        };
        let capacity = target + max_buffer_frames * channels;
        let (tx, rx) = RingBuffer::new(capacity);
        let stats = Arc::new(OutputStats::default());
        let stream = match supported.sample_format() {
            SampleFormat::F32 => {
                build_stream::<f32>(&device, output, rx, target, channels, wireless, &stats)
            }
            SampleFormat::F64 => {
                build_stream::<f64>(&device, output, rx, target, channels, wireless, &stats)
            }
            SampleFormat::I16 => {
                build_stream::<i16>(&device, output, rx, target, channels, wireless, &stats)
            }
            SampleFormat::I24 => {
                build_stream::<cpal::I24>(&device, output, rx, target, channels, wireless, &stats)
            }
            SampleFormat::I32 => {
                build_stream::<i32>(&device, output, rx, target, channels, wireless, &stats)
            }
            SampleFormat::U16 => {
                build_stream::<u16>(&device, output, rx, target, channels, wireless, &stats)
            }
            format => {
                return Err(MediaError::Audio(format!(
                    "unsupported output sample format {format}"
                )));
            }
        }
        .map_err(audio_error)?;
        stream.play().map_err(audio_error)?;
        tracing::info!(
            "Audio playback started ({:?}, {} Hz, {} channels, target {} ms)",
            host.id(),
            rate,
            channels,
            config.target_ms
        );
        Ok(Self {
            _stream: stream,
            tx,
            stats,
            channels,
            rate,
            capacity,
            target,
            output_layout: ffmpeg::ChannelLayout::default(channels as i32),
            resampler: None,
            samples: Vec::new(),
            next_pts: None,
            drift: Drift::new(Instant::now()),
        })
    }

    pub fn failed(&self) -> bool {
        self.stats.failed.load(Ordering::Acquire)
    }

    pub fn push_frame(&mut self, frame: &ffmpeg::frame::Audio) -> Result<(), MediaError> {
        if self.failed() {
            return Err(MediaError::Audio(
                "default audio output became unavailable".into(),
            ));
        }
        let input_rate = frame.rate();
        if input_rate == 0 || frame.samples() > 32_768 || !(1..=32).contains(&frame.channels()) {
            return Err(MediaError::Audio(
                "invalid decoded audio frame dimensions".into(),
            ));
        }
        let layout = if frame.channel_layout().is_empty() {
            ffmpeg::ChannelLayout::default(i32::from(frame.channels()))
        } else {
            frame.channel_layout()
        };
        let pts = frame.timestamp().or_else(|| frame.pts());
        let discontinuity = matches!((pts, self.next_pts), (Some(now), Some(expected)) if now.abs_diff(expected) > 100_000);
        if let Some(pts) = pts {
            self.next_pts = Some(pts + frame.samples() as i64 * 1_000_000 / i64::from(input_rate));
        }
        if discontinuity {
            self.resampler = None;
            self.drift = Drift::new(Instant::now());
            self.stats.discontinuities.fetch_add(1, Ordering::Relaxed);
            let stale = self.capacity - self.tx.slots();
            self.stats
                .discontinuity
                .store(stale as u64, Ordering::Release);
        }
        if self.resampler.as_ref().is_none_or(|s| {
            s.input().rate != input_rate
                || s.input().format != frame.format()
                || s.input().channel_layout != layout
        }) {
            // Force the resampler even at equal nominal rates, so compensation can begin later.
            let mut options = ffmpeg::Dictionary::new();
            options.set("flags", "res");
            self.resampler = Some(
                ffmpeg::software::resampling::Context::get_with(
                    frame.format(),
                    layout,
                    input_rate,
                    ffmpeg::format::Sample::F32(ffmpeg::format::sample::Type::Packed),
                    self.output_layout,
                    self.rate,
                    options,
                )
                .map_err(audio_error)?,
            );
        }
        let swr = self.resampler.as_mut().expect("initialized resampler");
        let buffered = (self.capacity - self.tx.slots()) / self.channels;
        self.stats
            .peak_frames
            .fetch_max(buffered as u64, Ordering::Relaxed);
        let target_frames = self.target / self.channels;
        let compensation = self
            .drift
            .update(self.rate, buffered, target_frames, Instant::now());
        let input_count = frame.samples() as i32;
        // SAFETY: swr owns an initialized context with packed F32 output. frame owns extended_data
        // for its input format and sample count. samples is sized for all channels before conversion.
        let count = unsafe {
            let context = swr.as_mut_ptr();
            if let Some(delta) = compensation {
                let status = ffi::swr_set_compensation(context, delta, self.rate as i32);
                if status < 0 {
                    return Err(audio_error(ffmpeg::Error::from(status)));
                }
            }
            let maximum = ffi::swr_get_out_samples(context, input_count);
            if !(0..=262_144).contains(&maximum) {
                return Err(MediaError::Audio("invalid resampler output size".into()));
            }
            self.samples.resize(maximum as usize * self.channels, 0.0);
            let out = self.samples.as_mut_ptr().cast::<u8>();
            ffi::swr_convert(
                context,
                &out,
                maximum,
                (*frame.as_ptr()).extended_data.cast(),
                input_count,
            )
        };
        if count < 0 {
            return Err(audio_error(ffmpeg::Error::from(count)));
        }
        let samples = &self.samples[..count as usize * self.channels];
        let (_, dropped) = self.tx.push_partial_slice(samples);
        if !dropped.is_empty() {
            self.stats
                .dropped
                .fetch_add((dropped.len() / self.channels) as u64, Ordering::Relaxed);
        }
        Ok(())
    }
}

impl Drop for AudioOutput {
    fn drop(&mut self) {
        tracing::info!(
            "Audio playback summary: played_frames={} underrun_frames={} dropped_frames={} peak_buffer_ms={} discontinuities={}",
            self.stats.played.load(Ordering::Relaxed),
            self.stats.underflow.load(Ordering::Relaxed),
            self.stats.dropped.load(Ordering::Relaxed),
            self.stats.peak_frames.load(Ordering::Relaxed) * 1000 / u64::from(self.rate),
            self.stats.discontinuities.load(Ordering::Relaxed),
        );
        let smoothed_gaps = self.stats.smoothed_gaps.load(Ordering::Relaxed);
        if smoothed_gaps > 0 && std::env::var_os("MIRAVRYN_PROFILE").is_some() {
            tracing::info!("[PROFILE-WIRELESS-AUDIO] smoothed_gaps={smoothed_gaps}");
        }
        let count = self.stats.scheduled_samples.load(Ordering::Relaxed);
        if let Some(mean) = self
            .stats
            .scheduled_us
            .load(Ordering::Relaxed)
            .checked_div(count)
        {
            tracing::info!(
                "[PROFILE-AUDIO-DEVICE] scheduled_delay_avg_us={} sampled_callbacks={}",
                mean,
                count
            );
        }
    }
}

fn build_stream<T: SizedSample + FromSample<f32>>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    mut rx: Consumer<f32>,
    target: usize,
    channels: usize,
    wireless: bool,
    stats: &Arc<OutputStats>,
) -> Result<cpal::Stream, cpal::Error> {
    let telemetry = stats.clone();
    let errors = stats.clone();
    let mut primed = false;
    let mut faded_to_silence = false;
    let mut last = [0.0_f32; 32];
    let profile = std::env::var_os("MIRAVRYN_PROFILE").is_some();
    let mut callbacks = 0_u64;
    let rate = config.sample_rate;
    device.build_output_stream(
        config,
        move |data: &mut [T], info| {
            if profile {
                callbacks += 1;
                if callbacks.is_multiple_of(64) {
                    let ts = info.timestamp();
                    let delay = ts.playback.duration_since(ts.callback);
                    telemetry
                        .scheduled_us
                        .fetch_add(delay.as_micros() as u64, Ordering::Relaxed);
                    telemetry.scheduled_samples.fetch_add(1, Ordering::Relaxed);
                }
            }
            let stale = telemetry.discontinuity.swap(0, Ordering::AcqRel) as usize;
            let threshold = if wireless {
                target.max(data.len().min(rx.buffer().capacity()))
            } else {
                target.max(channels)
            };
            let ceiling = (if primed {
                target * 11 / 10 + (rate as usize * 60 / 1000) * channels
            } else {
                target + (rate as usize * 10 / 1000) * channels
            })
            .max(threshold);
            let trim = stale.max(rx.slots().saturating_sub(ceiling)) / channels * channels;
            let actual = trim.min(rx.slots());
            if actual > 0
                && let Ok(chunk) = rx.read_chunk(actual)
            {
                chunk.commit_all();
                telemetry
                    .dropped
                    .fetch_add((actual / channels) as u64, Ordering::Relaxed);
            }
            let available = rx.slots();
            let was_primed = primed;
            primed |= available >= threshold;
            let count = if primed { data.len().min(available) } else { 0 };
            let recover = wireless && primed && count < data.len();
            if count > 0
                && let Ok(chunk) = rx.read_chunk(count)
            {
                let (first, second) = chunk.as_slices();
                if wireless {
                    write_wireless_audio(
                        &mut data[..count],
                        first.iter().chain(second).copied(),
                        &mut last[..channels],
                        rate as usize * 3 / 1000,
                        !was_primed || faded_to_silence || actual > 0,
                        recover,
                    );
                } else {
                    for (dst, src) in data[..count].iter_mut().zip(first.iter().chain(second)) {
                        *dst = T::from_sample_(*src);
                    }
                }
                chunk.commit_all();
                telemetry
                    .played
                    .fetch_add((count / channels) as u64, Ordering::Relaxed);
            }
            data[count..].fill(T::from_sample_(0.0));
            if recover && !faded_to_silence && count == 0 {
                let fade_samples = ((rate as usize * 3 / 1000) * channels).min(data.len());
                write_wireless_audio(
                    &mut data[..fade_samples],
                    std::iter::repeat(0.0),
                    &mut last[..channels],
                    fade_samples / channels,
                    true,
                    false,
                );
            }
            if primed && count < data.len() {
                telemetry
                    .underflow
                    .fetch_add(((data.len() - count) / channels) as u64, Ordering::Relaxed);
            }
            if recover {
                last.fill(0.0);
                if !faded_to_silence {
                    telemetry.smoothed_gaps.fetch_add(1, Ordering::Relaxed);
                }
            }
            faded_to_silence = recover;
        },
        move |_| {
            errors.failed.store(true, Ordering::Release);
        },
        None,
    )
}

fn write_wireless_audio<T: SizedSample + FromSample<f32>>(
    data: &mut [T],
    samples: impl Iterator<Item = f32>,
    last: &mut [f32],
    fade_frames: usize,
    fade_start: bool,
    fade_end: bool,
) {
    let channels = last.len();
    let count = data.len();
    let fade_frames = fade_frames.min(count / channels);
    let fade_samples = fade_frames * channels;
    for (index, (dst, mut sample)) in data.iter_mut().zip(samples).enumerate() {
        if fade_start && index < fade_samples {
            let mix = (index / channels + 1) as f32 / fade_frames as f32;
            sample = last[index % channels] * (1.0 - mix) + sample * mix;
        }
        if fade_end && index >= count - fade_samples {
            let remaining = (count - index - 1) / channels;
            sample *= remaining as f32 / fade_frames as f32;
        }
        *dst = T::from_sample_(sample);
        if index + channels >= count {
            last[index % channels] = sample;
        }
    }
}

#[derive(Debug)]
struct Drift {
    mean: Option<f64>,
    active: bool,
    last: Instant,
}

impl Drift {
    fn new(now: Instant) -> Self {
        Self {
            mean: None,
            active: false,
            last: now,
        }
    }

    fn update(&mut self, rate: u32, level: usize, target: usize, now: Instant) -> Option<i32> {
        let level = level as f64;
        let mean = self.mean.map_or(level, |m| m + (level - m) / 128.0);
        self.mean = Some(mean);
        if now.duration_since(self.last) < Duration::from_secs(1) {
            return None;
        }
        self.last = now;
        let error = target as f64 - mean;
        let threshold = f64::from(rate) * if self.active { 0.001 } else { 0.004 };
        self.active = error.abs() >= threshold && target > 0;
        if !self.active {
            return Some(0);
        }
        let limit = (rate / 50) as i32;
        Some((error.round() as i32).clamp(-limit, limit))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wireless_audio_fades_stereo_channels_out_and_back_in() {
        let mut last = [1.0, -1.0];
        let mut block = [0.0; 4];
        write_wireless_audio(
            &mut block,
            std::iter::repeat(0.0),
            &mut last,
            2,
            true,
            false,
        );
        assert_eq!(block, [0.5, -0.5, 0.0, 0.0]);
        write_wireless_audio(
            &mut block,
            [1.0, -1.0].into_iter().cycle(),
            &mut last,
            2,
            true,
            false,
        );
        assert_eq!(block, [0.5, -0.5, 1.0, -1.0]);
        write_wireless_audio(
            &mut block,
            [1.0, -1.0].into_iter().cycle(),
            &mut last,
            2,
            false,
            true,
        );
        assert_eq!(block, [0.5, -0.5, 0.0, 0.0]);
    }

    #[test]
    fn drift_waits_for_measurements_then_limits_compensation() {
        let start = Instant::now();
        let mut drift = Drift::new(start);
        assert_eq!(drift.update(48_000, 0, 2_400, start), None);
        assert_eq!(
            drift.update(48_000, 0, 2_400, start + Duration::from_secs(1)),
            Some(960)
        );
        let mut steady = Drift::new(start);
        assert_eq!(
            steady.update(48_000, 2_300, 2_400, start + Duration::from_secs(1)),
            Some(0)
        );
    }
}
