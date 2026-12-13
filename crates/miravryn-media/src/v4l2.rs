use std::{
    path::Path,
    sync::{Arc, atomic::AtomicBool},
};

use crate::{DecodedFrame, MediaError};

#[cfg(target_os = "linux")]
pub use linux::V4l2Sink;

#[cfg(not(target_os = "linux"))]
#[derive(Debug)]
pub struct V4l2Sink;

#[cfg(not(target_os = "linux"))]
impl V4l2Sink {
    pub fn spawn(
        _: &Path,
        _: (u32, u32),
        _: u32,
        _: Arc<AtomicBool>,
        _: impl FnOnce() + Send + 'static,
    ) -> Result<Self, MediaError> {
        Err(MediaError::Decode("V4L2 output requires Linux".into()))
    }

    pub fn submit(&self, _: &DecodedFrame) -> Result<(), MediaError> {
        unreachable!("V4L2 is unavailable on this platform")
    }

    pub fn finish(self) -> Result<(), MediaError> {
        Ok(())
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use crate::FramePayload;
    use crossbeam_channel::{Receiver, Sender, TrySendError, bounded};
    use ffmpeg_next::{self as ffmpeg, ffi};
    use std::sync::atomic::Ordering;
    use std::{
        ffi::CString,
        os::unix::ffi::OsStrExt,
        ptr,
        sync::mpsc,
        thread::{self, JoinHandle},
        time::{Duration, Instant},
    };

    #[derive(Debug)]
    pub struct V4l2Sink {
        frames: Sender<ffmpeg::Packet>,
        worker: JoinHandle<Result<(), MediaError>>,
        failure: Receiver<String>,
        size: (u32, u32),
    }

    impl V4l2Sink {
        pub fn spawn(
            path: &Path,
            size: (u32, u32),
            buffer_ms: u32,
            stop: Arc<AtomicBool>,
            on_failure: impl FnOnce() + Send + 'static,
        ) -> Result<Self, MediaError> {
            let path = path.to_owned();
            let capacity = (buffer_ms.div_ceil(16) as usize + 2).clamp(2, 32);
            let (frames, rx) = bounded(capacity);
            let (ready_tx, ready) = mpsc::sync_channel(1);
            let (failure_tx, failure) = bounded(1);
            let worker = thread::Builder::new()
                .name("miravryn-v4l2".into())
                .spawn(move || {
                    let mut sink = match Output::open(&path, size) {
                        Ok(sink) => sink,
                        Err(error) => {
                            let _ = ready_tx.send(Err(error));
                            return Ok(());
                        }
                    };
                    let _ = ready_tx.send(Ok(()));
                    let result = pump(&mut sink, rx, buffer_ms, &stop);
                    if let Err(error) = &result {
                        let _ = failure_tx.send(error.to_string());
                        stop.store(true, Ordering::Release);
                        on_failure();
                    }
                    result
                })
                .map_err(|error| output_error(error.to_string()))?;
            ready
                .recv()
                .map_err(|error| output_error(error.to_string()))??;
            Ok(Self {
                frames,
                worker,
                failure,
                size,
            })
        }

        pub fn submit(&self, frame: &DecodedFrame) -> Result<(), MediaError> {
            if (frame.width, frame.height) != self.size {
                return Err(output_error(
                    "stream dimensions changed while V4L2 was active",
                ));
            }
            if self.frames.is_full() {
                // A slow consumer must not stall decoding or the desktop presenter.
                return Ok(());
            }
            let (w, h) = (frame.width as usize, frame.height as usize);
            let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
            let mut packet = ffmpeg::Packet::new(w * h + 2 * cw * ch);
            let data = packet
                .data_mut()
                .ok_or_else(|| output_error("could not allocate raw video packet"))?;
            let (out_y, chroma) = data.split_at_mut(w * h);
            let (out_u, out_v) = chroma.split_at_mut(cw * ch);
            match &frame.payload {
                FramePayload::Yuv420Planar {
                    y,
                    u,
                    v,
                    y_stride,
                    u_stride,
                    v_stride,
                } => {
                    copy_rows(y, *y_stride, w, out_y);
                    copy_rows(u, *u_stride, cw, out_u);
                    copy_rows(v, *v_stride, cw, out_v);
                }
                FramePayload::Nv12Planar {
                    y,
                    uv,
                    y_stride,
                    uv_stride,
                } => {
                    copy_rows(y, *y_stride, w, out_y);
                    for (row, uv) in uv.chunks_exact(*uv_stride).take(ch).enumerate() {
                        for (col, sample) in uv.chunks_exact(2).take(cw).enumerate() {
                            out_u[row * cw + col] = sample[0];
                            out_v[row * cw + col] = sample[1];
                        }
                    }
                }
                _ => return Err(output_error("V4L2 requires accessible YUV video planes")),
            }
            packet.set_pts(frame.pts_us);
            packet.set_dts(frame.pts_us);
            match self.frames.try_send(packet) {
                Ok(()) | Err(TrySendError::Full(_)) => Ok(()),
                Err(TrySendError::Disconnected(_)) => Err(output_error(
                    self.failure
                        .try_recv()
                        .unwrap_or_else(|_| "output worker stopped".into()),
                )),
            }
        }

        pub fn finish(self) -> Result<(), MediaError> {
            drop(self.frames);
            self.worker
                .join()
                .map_err(|_| output_error("output worker panicked"))?
        }
    }

    fn copy_rows(source: &[u8], stride: usize, width: usize, dest: &mut [u8]) {
        for (out, row) in dest
            .chunks_exact_mut(width)
            .zip(source.chunks_exact(stride))
        {
            out.copy_from_slice(&row[..width]);
        }
    }

    fn pump(
        out: &mut Output,
        frames: Receiver<ffmpeg::Packet>,
        buffer_ms: u32,
        stop: &AtomicBool,
    ) -> Result<(), MediaError> {
        let delay = Duration::from_millis(u64::from(buffer_ms));
        let mut anchor = None;
        while let Ok(packet) = frames.recv() {
            if stop.load(Ordering::Acquire) {
                break;
            }
            if !delay.is_zero()
                && let Some(pts) = packet.pts()
            {
                let (first_pts, start) = *anchor.get_or_insert_with(|| (pts, Instant::now()));
                let elapsed = Duration::from_micros(pts.saturating_sub(first_pts).max(0) as u64);
                let time = start + elapsed + delay;
                while time > Instant::now() && !stop.load(Ordering::Acquire) {
                    thread::sleep(
                        time.saturating_duration_since(Instant::now())
                            .min(Duration::from_millis(10)),
                    );
                }
            }
            if stop.load(Ordering::Acquire) {
                break;
            }
            out.write(&packet)?;
        }
        Ok(())
    }

    struct Output(*mut ffi::AVFormatContext, bool);

    impl Output {
        fn open(path: &Path, (width, height): (u32, u32)) -> Result<Self, MediaError> {
            let name = CString::new(path.as_os_str().as_bytes())
                .map_err(|_| output_error("invalid output path"))?;
            ffmpeg::init().map_err(|error| output_error(error.to_string()))?;
            // SAFETY: the selected libavdevice muxer owns the V4L2 file descriptor (AVFMT_NOFILE).
            unsafe {
                let mut context = ptr::null_mut();
                check(ffi::avformat_alloc_output_context2(
                    &mut context,
                    ptr::null_mut(),
                    c"v4l2".as_ptr(),
                    name.as_ptr(),
                ))?;
                if context.is_null() {
                    return Err(output_error("libavdevice has no v4l2 output muxer"));
                }
                let mut out = Self(context, false);
                let stream = ffi::avformat_new_stream(context, ptr::null());
                if stream.is_null() {
                    return Err(output_error("could not allocate raw video stream"));
                }
                (*stream).time_base = ffi::AVRational {
                    num: 1,
                    den: 1_000_000,
                };
                let params = (*stream).codecpar;
                (*params).codec_type = ffi::AVMediaType::AVMEDIA_TYPE_VIDEO;
                (*params).codec_id = ffi::AVCodecID::AV_CODEC_ID_RAWVIDEO;
                (*params).format = ffi::AVPixelFormat::AV_PIX_FMT_YUV420P as i32;
                (*params).width = width as i32;
                (*params).height = height as i32;
                check(ffi::avformat_write_header(context, ptr::null_mut()))?;
                out.1 = true;
                Ok(out)
            }
        }

        fn write(&mut self, packet: &ffmpeg::Packet) -> Result<(), MediaError> {
            use ffmpeg::codec::packet::Ref;
            // SAFETY: write_frame borrows the initialized packet and output context.
            check(unsafe { ffi::av_write_frame(self.0, packet.as_ptr().cast_mut()) })
        }
    }

    impl Drop for Output {
        fn drop(&mut self) {
            // SAFETY: the context owns the stream and is freed exactly once.
            unsafe {
                if self.1 {
                    ffi::av_write_trailer(self.0);
                }
                ffi::avformat_free_context(self.0);
            }
        }
    }

    fn check(result: i32) -> Result<(), MediaError> {
        if result < 0 {
            Err(output_error(ffmpeg::Error::from(result).to_string()))
        } else {
            Ok(())
        }
    }

    fn output_error(reason: impl std::fmt::Display) -> MediaError {
        MediaError::Decode(format!("V4L2: {reason}"))
    }
}
