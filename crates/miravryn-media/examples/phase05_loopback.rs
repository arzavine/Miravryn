//! Windows-only validation probe. Reports aggregates for the Phase 05 test tone and keeps no PCM.
#[cfg(windows)]
mod windows {
    use std::f32::consts::TAU;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::time::Duration;

    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    use cpal::{FromSample, SampleFormat, SizedSample};

    #[derive(Default)]
    struct Stats {
        frames: AtomicU64,
        tone_windows: AtomicU64,
        failed: AtomicBool,
    }

    pub(super) fn run() -> Result<(), Box<dyn std::error::Error>> {
        let seconds = std::env::args()
            .nth(1)
            .map_or(Ok(6), |s| s.parse::<u64>())?;
        let host = cpal::default_host();
        let device = host
            .default_output_device()
            .ok_or("no default WASAPI output device")?;
        let default = device.default_output_config()?;
        let config = default.config();
        let rate = config.sample_rate;
        let stats = Arc::new(Stats::default());
        let stream = match default.sample_format() {
            SampleFormat::F32 => build::<f32>(&device, config, &stats),
            SampleFormat::I16 => build::<i16>(&device, config, &stats),
            SampleFormat::I32 => build::<i32>(&device, config, &stats),
            format => return Err(format!("unsupported validation format {format:?}").into()),
        }?;
        stream.play()?;
        std::thread::sleep(Duration::from_secs(seconds));
        drop(stream);
        println!(
            "{{\"sample_rate\":{rate},\"loopback_frames\":{},\"tone_windows\":{},\"stream_failed\":{}}}",
            stats.frames.load(Ordering::Relaxed),
            stats.tone_windows.load(Ordering::Relaxed),
            stats.failed.load(Ordering::Relaxed),
        );
        Ok(())
    }

    fn build<T: SizedSample>(
        device: &cpal::Device,
        config: cpal::StreamConfig,
        stats: &Arc<Stats>,
    ) -> Result<cpal::Stream, cpal::Error>
    where
        f32: FromSample<T>,
    {
        let rate = config.sample_rate;
        let channels = usize::from(config.channels);
        let window = rate / 50;
        let mut index = 0;
        let mut sin = 0.0;
        let mut cos = 0.0;
        let mut energy = 0.0;
        let totals = stats.clone();
        let errors = stats.clone();
        device.build_input_stream(
            config,
            move |data: &[T], _| {
                for frame in data.chunks_exact(channels) {
                    let value = f32::from_sample_(frame[0]);
                    let phase = (TAU * 880.0 / rate as f32) * index as f32;
                    sin += value * phase.sin();
                    cos += value * phase.cos();
                    energy += value * value;
                    index += 1;
                    if index == window {
                        let n = window as f32;
                        let fraction =
                            2.0 * (sin * sin + cos * cos) / (n * energy.max(f32::EPSILON));
                        if fraction > 0.6 && energy / n > 0.000_001 {
                            totals.tone_windows.fetch_add(1, Ordering::Relaxed);
                        }
                        index = 0;
                        sin = 0.0;
                        cos = 0.0;
                        energy = 0.0;
                    }
                }
                totals
                    .frames
                    .fetch_add((data.len() / channels) as u64, Ordering::Relaxed);
            },
            move |_| errors.failed.store(true, Ordering::Relaxed),
            None,
        )
    }
}

#[cfg(windows)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    windows::run()
}

#[cfg(not(windows))]
fn main() {
    eprintln!("This validation probe requires WASAPI.");
    std::process::exit(1);
}
