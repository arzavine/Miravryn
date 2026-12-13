use std::ffi::c_void;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ffmpeg_next as ffmpeg;
use ffmpeg_next::ffi;

pub type WakeCallback = Arc<dyn Fn() + Send + Sync>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ColorRange {
    #[default]
    Limited,
    Full,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ColorMatrix {
    Bt601,
    #[default]
    Bt709,
}

/// Raw Direct3D 12 texture + fence pointers borrowed from a pinned FFmpeg `AVD3D12VAFrame`.
#[derive(Debug, Clone, Copy)]
pub struct D3d12FramePointers {
    pub texture_ptr: *mut c_void,
    pub subresource_index: u32,
    pub fence_ptr: *mut c_void,
    pub fence_value: u64,
}

// SAFETY: Pointers inside `D3d12FramePointers` are strictly valid while their owning
// `D3d12HwFrameHandle` stays alive and synchronized on the shared `ID3D12Device`.
unsafe impl Send for D3d12FramePointers {}
unsafe impl Sync for D3d12FramePointers {}

/// RAII lease keeping an FFmpeg `AV_PIX_FMT_D3D12` `AVFrame` (and its `AVBufferRef` surface slot)
/// pinned until the GPU intra-device copy completes. Dropping returns the surface to FFmpeg's pool.
pub struct D3d12HwFrameHandle {
    frame: ffmpeg::frame::Video,
}

impl std::fmt::Debug for D3d12HwFrameHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("D3d12HwFrameHandle")
            .field("width", &self.frame.width())
            .field("height", &self.frame.height())
            .finish()
    }
}

// SAFETY: `ffmpeg::frame::Video` owns an isolated `*mut AVFrame` whose underlying `AVBufferRef`
// allocations use atomic reference counts in FFmpeg; only one thread accesses the wrapper at a time.
unsafe impl Send for D3d12HwFrameHandle {}
unsafe impl Sync for D3d12HwFrameHandle {}

impl D3d12HwFrameHandle {
    /// Wraps a decoded `AV_PIX_FMT_D3D12` `AVFrame`.
    ///
    /// # Safety
    /// Caller must ensure `frame` was validly populated by `avcodec_receive_frame` with format
    /// `AV_PIX_FMT_D3D12` on an initialized `AVD3D12VADeviceContext`.
    pub unsafe fn from_ffmpeg_frame(frame: ffmpeg::frame::Video) -> Self {
        Self { frame }
    }

    #[cfg(windows)]
    pub fn raw_d3d12_info(&self) -> Option<D3d12FramePointers> {
        // SAFETY: `self.frame` owns a valid initialized FFmpeg `AVFrame`.
        unsafe {
            let ptr = self.frame.as_ptr();
            if ptr.is_null() {
                return None;
            }
            if (*ptr).format != ffi::AVPixelFormat::AV_PIX_FMT_D3D12 as i32 {
                return None;
            }
            let hw_frame_ptr = (*ptr).data[0] as *const ffi::AVD3D12VAFrame;
            if hw_frame_ptr.is_null() {
                return None;
            }
            let hw = &*hw_frame_ptr;
            Some(D3d12FramePointers {
                texture_ptr: hw.texture.cast(),
                subresource_index: hw.subresource_index.max(0) as u32,
                fence_ptr: hw.sync_ctx.fence.cast(),
                fence_value: hw.sync_ctx.fence_value,
            })
        }
    }
}

/// Raw Direct3D 11 texture + array-slice pointers borrowed from a pinned FFmpeg `AV_PIX_FMT_D3D11` frame.
#[derive(Debug, Clone, Copy)]
pub struct D3d11FramePointers {
    pub texture_ptr: *mut c_void,
    pub array_slice: u32,
}

// SAFETY: Pointers inside `D3d11FramePointers` are strictly valid while their owning
// `D3d11HwFrameHandle` stays alive on the shared `ID3D11Device` (`ID3D10Multithread` protected).
unsafe impl Send for D3d11FramePointers {}
unsafe impl Sync for D3d11FramePointers {}

/// RAII lease keeping an FFmpeg `AV_PIX_FMT_D3D11` `AVFrame` (and its `AVBufferRef` surface slot)
/// pinned until `ID3D11DeviceContext::CopySubresourceRegion` completes.
pub struct D3d11HwFrameHandle {
    frame: ffmpeg::frame::Video,
}

impl std::fmt::Debug for D3d11HwFrameHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("D3d11HwFrameHandle")
            .field("width", &self.frame.width())
            .field("height", &self.frame.height())
            .finish()
    }
}

// SAFETY: `ffmpeg::frame::Video` owns an isolated `*mut AVFrame` whose underlying `AVBufferRef`
// allocations use atomic reference counts in FFmpeg; only one thread accesses the wrapper at a time.
unsafe impl Send for D3d11HwFrameHandle {}
unsafe impl Sync for D3d11HwFrameHandle {}

impl D3d11HwFrameHandle {
    /// Wraps a decoded `AV_PIX_FMT_D3D11` `AVFrame`.
    ///
    /// # Safety
    /// Caller must ensure `frame` was validly populated by `avcodec_receive_frame` with format
    /// `AV_PIX_FMT_D3D11` on an initialized `AVD3D11VADeviceContext`.
    pub unsafe fn from_ffmpeg_frame(frame: ffmpeg::frame::Video) -> Self {
        Self { frame }
    }

    pub fn raw_d3d11_info(&self) -> Option<D3d11FramePointers> {
        // SAFETY: `self.frame` owns a valid initialized FFmpeg `AVFrame` with `data[0]=ID3D11Texture2D*`
        // and `data[1]=(intptr_t)array_index` per `libavutil/hwcontext_d3d11va.h`.
        unsafe {
            let ptr = self.frame.as_ptr();
            if ptr.is_null() {
                return None;
            }
            if (*ptr).format != ffi::AVPixelFormat::AV_PIX_FMT_D3D11 as i32 {
                return None;
            }
            let texture_ptr: *mut c_void = (*ptr).data[0].cast();
            if texture_ptr.is_null() {
                return None;
            }
            let array_slice = ((*ptr).data[1] as isize).max(0) as u32;
            Some(D3d11FramePointers {
                texture_ptr,
                array_slice,
            })
        }
    }
}

#[derive(Debug)]
pub enum FramePayload {
    /// Tier 1B (D3D11): Hardware D3D11VA surface on the same `ID3D11Device` as `D3d11Presenter` (zero CPU readback).
    D3d11Texture(D3d11HwFrameHandle),
    /// Tier 1B (D3D12): Hardware D3D12VA surface on the same `ID3D12Device` as `wgpu` (zero CPU readback).
    D3d12Texture(D3d12HwFrameHandle),
    /// Tier 2 (or native NV12): Packed 2-plane NV12 buffers (`y` = `y_stride * h`, `uv` = `uv_stride * ceil(h/2)`).
    Nv12Planar {
        y: Vec<u8>,
        uv: Vec<u8>,
        y_stride: usize,
        uv_stride: usize,
    },
    /// Tier 3 (SW decode): Packed 3-plane YUV420p (`y`, `u`, `v`).
    Yuv420Planar {
        y: Vec<u8>,
        u: Vec<u8>,
        v: Vec<u8>,
        y_stride: usize,
        u_stride: usize,
        v_stride: usize,
    },
}

/// Owned decoded video frame moving from `VideoDecoder` through `FrameSlot` into `VideoSurfacePresenter`.
#[derive(Debug)]
pub struct DecodedFrame {
    pub width: u32,
    pub height: u32,
    pub pts_us: Option<i64>,
    pub recv_at: Instant,
    pub decode_done_at: Instant,
    pub color_range: ColorRange,
    pub color_matrix: ColorMatrix,
    pub payload: FramePayload,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct FrameSlotStats {
    pub received_frames: u64,
    pub taken_frames: u64,
    pub skipped_frames: u64,
}

/// Single-slot latest-frame handoff separating `miravryn-vid-dec` from the desktop render loop.
///
/// When `video_buffer == 0`, incoming decoded frames atomically replace any unconsumed older frame,
/// releasing older `D3d12HwFrameHandle` leases immediately so FFmpeg's HW surface pool never starves.
pub struct FrameSlot {
    slot: Mutex<Option<DecodedFrame>>,
    received_frames: AtomicU64,
    taken_frames: AtomicU64,
    skipped_frames: AtomicU64,
    wake_cb: Mutex<Option<WakeCallback>>,
}

impl std::fmt::Debug for FrameSlot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FrameSlot")
            .field("stats", &self.stats())
            .finish()
    }
}

impl Default for FrameSlot {
    fn default() -> Self {
        Self::new()
    }
}

impl FrameSlot {
    pub fn new() -> Self {
        Self {
            slot: Mutex::new(None),
            received_frames: AtomicU64::new(0),
            taken_frames: AtomicU64::new(0),
            skipped_frames: AtomicU64::new(0),
            wake_cb: Mutex::new(None),
        }
    }

    pub fn set_wake_callback(&self, cb: WakeCallback) {
        let mut guard = self.wake_cb.lock().expect("wake_cb mutex poisoned");
        *guard = Some(cb);
    }

    /// Publishes a newly decoded frame, overwriting any unconsumed older frame cleanly.
    pub fn swap(&self, frame: DecodedFrame) {
        self.received_frames.fetch_add(1, Ordering::Relaxed);
        {
            let mut guard = self.slot.lock().expect("frame slot mutex poisoned");
            if guard.replace(frame).is_some() {
                self.skipped_frames.fetch_add(1, Ordering::Relaxed);
            }
        }
        let cb = self
            .wake_cb
            .lock()
            .expect("wake_cb mutex poisoned")
            .as_ref()
            .cloned();
        if let Some(wake) = cb {
            wake();
        }
    }

    /// Consumes the latest available frame (if any).
    pub fn take(&self) -> Option<DecodedFrame> {
        let taken = self.slot.lock().expect("frame slot mutex poisoned").take();
        if taken.is_some() {
            self.taken_frames.fetch_add(1, Ordering::Relaxed);
        }
        taken
    }

    /// Drops any pending frame immediately (used on LIFO shutdown before releasing HW decoder).
    pub fn clear(&self) {
        let mut guard = self.slot.lock().expect("frame slot mutex poisoned");
        *guard = None;
    }

    pub fn stats(&self) -> FrameSlotStats {
        FrameSlotStats {
            received_frames: self.received_frames.load(Ordering::Relaxed),
            taken_frames: self.taken_frames.load(Ordering::Relaxed),
            skipped_frames: self.skipped_frames.load(Ordering::Relaxed),
        }
    }
}

/// Optional `--video-buffer` PTS pacer (`video_buffer_ms == 0` disables buffering with `0 ms` wait).
#[derive(Debug)]
pub struct VideoRegulator {
    buffer_delay: Duration,
    anchor: Option<(i64, Instant)>,
    arrival: crate::arrival_clock::ArrivalClock,
}

impl VideoRegulator {
    pub fn new(video_buffer_ms: u32) -> Self {
        Self {
            buffer_delay: Duration::from_millis(u64::from(video_buffer_ms)),
            anchor: None,
            arrival: crate::arrival_clock::ArrivalClock::default(),
        }
    }

    pub fn wireless_deadline(&mut self, pts_us: Option<i64>, received: Instant) -> Option<Instant> {
        // Keep the automatic hold short, even if transport occasionally stalls for far longer.
        let delay = if self.buffer_delay.is_zero() {
            Duration::from_millis(24)
        } else {
            self.buffer_delay
        };
        self.arrival.observe(pts_us?, received).checked_add(delay)
    }

    /// Sleeps only when `video_buffer_ms > 0` and target display timestamp lies ahead of `Instant::now()`.
    pub fn wait_for_frame(&mut self, pts_us: Option<i64>) {
        if self.buffer_delay.is_zero() {
            return;
        }
        let Some(pts) = pts_us else {
            return;
        };
        let now = Instant::now();
        match self.anchor {
            Some((base_pts, base_instant)) if pts >= base_pts => {
                let delta_us = (pts - base_pts) as u64;
                // Snap cleanly on > 500ms discontinuity (e.g. Android idle sleep gap)
                if delta_us > 500_000
                    && now.saturating_duration_since(base_instant) < Duration::from_millis(250)
                {
                    self.anchor = Some((pts, now));
                    return;
                }
                let target = base_instant + self.buffer_delay + Duration::from_micros(delta_us);
                if target > now {
                    std::thread::sleep(target.saturating_duration_since(now));
                }
            }
            _ => {
                self.anchor = Some((pts, now));
            }
        }
    }
}
