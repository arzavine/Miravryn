use std::ffi::{CStr, c_int, c_void};
use std::ptr;
use std::sync::{Arc, OnceLock};
use std::time::Instant;

fn profile_enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("MIRAVRYN_PROFILE").is_some())
}

use ffmpeg_next as ffmpeg;
use ffmpeg_next::ffi;
use ffmpeg_next::packet::Ref as _;
use miravryn_protocol::{SessionPacket, VideoCodec};
use tracing::{debug, info, warn};

use crate::MediaError;
use crate::frame_slot::{
    ColorMatrix, ColorRange, D3d11HwFrameHandle, D3d12HwFrameHandle, DecodedFrame, FramePayload,
};
use crate::queue::VideoPacket;

/// Trait allowing `miravryn-render` (native D3D11 presenter) to lend a multithread-protected
/// `AddRef`'d `ID3D11Device*` pointer to `miravryn-media`'s D3D11VA FFmpeg context.
pub trait SharedD3d11Device: Send + Sync + std::fmt::Debug {
    /// Returns an `AddRef`'d `ID3D11Device*` pointer whose COM reference is consumed when FFmpeg
    /// releases its `AVD3D11VADeviceContext`.
    ///
    /// # Safety
    /// Caller must assign the returned pointer to `AVD3D11VADeviceContext::device` before
    /// `av_hwdevice_ctx_init` (or release it if `AVHWDeviceContext` setup is aborted).
    unsafe fn clone_device_addref_raw(&self) -> *mut c_void;
}

/// Trait allowing `miravryn-render` (DX12 `wgpu` device) to lend an `AddRef`'d `ID3D12Device`
/// pointer to `miravryn-media`'s D3D12VA FFmpeg context without leaking COM dependencies.
pub trait SharedD3d12Device: Send + Sync + std::fmt::Debug {
    /// Returns an `AddRef`'d `ID3D12Device*` pointer whose COM reference is consumed when FFmpeg
    /// releases its `AVD3D12VADeviceContext`.
    ///
    /// # Safety
    /// Caller must assign the returned pointer to `AVD3D12VADeviceContext::device` before
    /// `av_hwdevice_ctx_init` (or release it if `AVHWDeviceContext` setup is aborted).
    unsafe fn clone_device_addref_raw(&self) -> *mut c_void;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HwDecMode {
    #[default]
    Auto,
    Disabled,
    D3d11va,
    D3d12va,
    Vaapi,
    VideoToolbox,
}

impl HwDecMode {
    pub fn parse(s: &str) -> Result<Self, MediaError> {
        match s.to_ascii_lowercase().as_str() {
            "auto" => Ok(Self::Auto),
            "disabled" | "none" | "sw" => Ok(Self::Disabled),
            "d3d11va" => Ok(Self::D3d11va),
            "d3d12va" => Ok(Self::D3d12va),
            "vaapi" => Ok(Self::Vaapi),
            "videotoolbox" => Ok(Self::VideoToolbox),
            _ => Err(MediaError::Decode(format!(
                "unsupported --hwdec mode '{s}' (expected auto, disabled, d3d11va, d3d12va, vaapi, videotoolbox)"
            ))),
        }
    }

    pub fn available_on_host(self) -> bool {
        match self {
            Self::D3d11va | Self::D3d12va => cfg!(windows),
            Self::Vaapi => cfg!(target_os = "linux"),
            Self::VideoToolbox => cfg!(target_os = "macos"),
            _ => true,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Disabled => "disabled",
            Self::D3d11va => "d3d11va",
            Self::D3d12va => "d3d12va",
            Self::Vaapi => "vaapi",
            Self::VideoToolbox => "videotoolbox",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveDecodePath {
    D3d11vaZeroReadback,
    D3d12vaZeroReadback,
    D3d12vaStaging,
    D3d11vaStaging,
    VaapiStaging,
    VideoToolboxStaging,
    Software,
}

impl ActiveDecodePath {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::D3d11vaZeroReadback => "d3d11va (intra-GPU copy, zero CPU readback)",
            Self::D3d12vaZeroReadback => "d3d12va (intra-GPU copy, zero CPU readback)",
            Self::D3d12vaStaging => "d3d12va (staging transfer)",
            Self::D3d11vaStaging => "d3d11va (staging transfer)",
            Self::VaapiStaging => "vaapi (staging transfer)",
            Self::VideoToolboxStaging => "videotoolbox (staging transfer)",
            Self::Software => "software",
        }
    }

    pub fn is_hardware(self) -> bool {
        !matches!(self, Self::Software)
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct DecoderTelemetry {
    pub active_path: Option<ActiveDecodePath>,
    pub frames_decoded: u64,
    pub hw_fallbacks: u64,
    pub resizes_handled: u64,
}

struct OwnedAvBufferRef {
    ptr: *mut ffi::AVBufferRef,
}

// SAFETY: FFmpeg `AVBufferRef` is reference-counted thread-safely and moved exclusively with `VideoDecoder`.
unsafe impl Send for OwnedAvBufferRef {}

impl Drop for OwnedAvBufferRef {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            // SAFETY: `self.ptr` was allocated by FFmpeg and is non-null.
            unsafe { ffi::av_buffer_unref(&mut self.ptr) };
        }
    }
}

struct OwnedCodecCtx {
    ptr: *mut ffi::AVCodecContext,
}

// SAFETY: `AVCodecContext` is owned exclusively by the `VideoDecoder` thread and freed cleanly on Drop.
unsafe impl Send for OwnedCodecCtx {}

impl Drop for OwnedCodecCtx {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            // SAFETY: `self.ptr` was allocated by `avcodec_alloc_context3`.
            unsafe { ffi::avcodec_free_context(&mut self.ptr) };
        }
    }
}

struct CodecSessionState {
    ctx: OwnedCodecCtx,
    _hw_dev: Option<OwnedAvBufferRef>,
    active_path: ActiveDecodePath,
    decoder_name: String,
    _forced_marker: Option<Box<u8>>,
}

/// Production FFmpeg video decoder supporting H.264, H.265, AV1, VP8, VP9 with Windows HW
/// acceleration (`D3D12VA` shared DX12 device or `D3D11VA`) and automatic SW fallback.
pub struct VideoDecoder {
    codec: VideoCodec,
    hw_mode: HwDecMode,
    session: SessionPacket,
    state: CodecSessionState,
    sw_staging_frame: ffmpeg::frame::Video,
    // Keep shared GPU handles alive strictly until after `state` & `sw_staging_frame` drop.
    shared_d3d12: Option<Arc<dyn SharedD3d12Device>>,
    shared_d3d11: Option<Arc<dyn SharedD3d11Device>>,
    first_frame_decoded: bool,
    frames_decoded: u64,
    hw_fallbacks: u64,
    resizes_handled: u64,
    prof_send_us: u64,
    prof_recv_us: u64,
    prof_hw_xfer_us: u64,
    prof_pack_us: u64,
    prof_bytes: u64,
    prof_frames: u64,
}

impl std::fmt::Debug for VideoDecoder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VideoDecoder")
            .field("codec", &self.codec)
            .field("hw_mode", &self.hw_mode)
            .field("active_path", &self.state.active_path)
            .field("decoder_name", &self.state.decoder_name)
            .field("session", &self.session)
            .field("frames_decoded", &self.frames_decoded)
            .finish()
    }
}

impl VideoDecoder {
    pub fn open(
        codec: VideoCodec,
        initial_session: SessionPacket,
        hw_mode: HwDecMode,
        shared_d3d12: Option<Arc<dyn SharedD3d12Device>>,
    ) -> Result<Self, MediaError> {
        Self::open_with_devices(codec, initial_session, hw_mode, shared_d3d12, None)
    }

    pub fn open_with_devices(
        codec: VideoCodec,
        initial_session: SessionPacket,
        hw_mode: HwDecMode,
        shared_d3d12: Option<Arc<dyn SharedD3d12Device>>,
        shared_d3d11: Option<Arc<dyn SharedD3d11Device>>,
    ) -> Result<Self, MediaError> {
        ffmpeg::init().map_err(|e| MediaError::FfmpegInit(e.to_string()))?;

        let state = open_initial_state(
            codec,
            initial_session,
            hw_mode,
            shared_d3d12.as_ref(),
            shared_d3d11.as_ref(),
        )?;
        info!(
            "Video decoder initialized: codec={} decoder={} path={} size={}x{}",
            codec.as_str(),
            state.decoder_name,
            state.active_path.as_str(),
            initial_session.width,
            initial_session.height
        );

        Ok(Self {
            codec,
            hw_mode,
            shared_d3d12,
            shared_d3d11,
            session: initial_session,
            state,
            first_frame_decoded: false,
            sw_staging_frame: ffmpeg::frame::Video::empty(),
            frames_decoded: 0,
            hw_fallbacks: 0,
            resizes_handled: 0,
            prof_send_us: 0,
            prof_recv_us: 0,
            prof_hw_xfer_us: 0,
            prof_pack_us: 0,
            prof_bytes: 0,
            prof_frames: 0,
        })
    }

    pub fn active_path(&self) -> ActiveDecodePath {
        self.state.active_path
    }

    pub fn decoder_name(&self) -> &str {
        &self.state.decoder_name
    }

    pub fn telemetry(&self) -> DecoderTelemetry {
        DecoderTelemetry {
            active_path: Some(self.state.active_path),
            frames_decoded: self.frames_decoded,
            hw_fallbacks: self.hw_fallbacks,
            resizes_handled: self.resizes_handled,
        }
    }

    /// Updates decoder session geometry (`SESSION` packet); recreates AV1 HW context when needed
    /// (matching `scrcpy/decoder.c#L311`).
    pub fn handle_session_update(&mut self, session: SessionPacket) -> Result<(), MediaError> {
        self.session = session;
        self.resizes_handled += 1;

        if self.codec == VideoCodec::Av1 && self.state.active_path.is_hardware() {
            debug!(
                "Reopening AV1 hardware decoder for new session {}x{}",
                session.width, session.height
            );
            self.state = open_initial_state(
                self.codec,
                session,
                self.hw_mode,
                self.shared_d3d12.as_ref(),
                self.shared_d3d11.as_ref(),
            )?;
        }
        Ok(())
    }

    /// Submits an encoded packet and pushes 0 or more decoded frames into `emit`.
    pub fn decode_packet<F>(&mut self, packet: &VideoPacket, mut emit: F) -> Result<(), MediaError>
    where
        F: FnMut(DecodedFrame),
    {
        let mut pkt = ffmpeg::Packet::new(packet.data.len());
        if let Some(buf) = pkt.data_mut() {
            buf.copy_from_slice(&packet.data);
        }
        if let Some(pts) = packet.pts_us {
            pkt.set_pts(Some(pts));
            pkt.set_dts(Some(pts));
        }
        if packet.is_key_frame {
            pkt.set_flags(ffmpeg::codec::packet::Flags::KEY);
        }

        let t_send = if profile_enabled() {
            Some(Instant::now())
        } else {
            None
        };
        // SAFETY: `self.state.ctx.ptr` and `pkt.as_ptr()` are valid non-null FFmpeg pointers.
        let mut send_ret = unsafe { ffi::avcodec_send_packet(self.state.ctx.ptr, pkt.as_ptr()) };
        if let Some(ts) = t_send {
            self.prof_send_us += ts.elapsed().as_micros() as u64;
        }

        if send_ret < 0
            && send_ret != ffi::AVERROR(ffi::EAGAIN)
            && self.try_pre_frame1_fallback(send_ret)?
        {
            // Retry packet on the fallback decoder
            send_ret = unsafe { ffi::avcodec_send_packet(self.state.ctx.ptr, pkt.as_ptr()) };
        }

        if send_ret < 0 && send_ret != ffi::AVERROR(ffi::EAGAIN) {
            return Err(MediaError::Decode(format!(
                "avcodec_send_packet failed: {}",
                av_err_to_string(send_ret)
            )));
        }

        self.drain_available_frames(packet.recv_at, Some(packet), &mut emit)
    }

    /// Flushes remaining frames at EOS and resets FFmpeg internal draining state cleanly so the
    /// decoder can accept subsequent packets (e.g. after dynamic `SESSION` changes) if kept open.
    pub fn flush<F>(&mut self, mut emit: F) -> Result<(), MediaError>
    where
        F: FnMut(DecodedFrame),
    {
        // SAFETY: Passing NULL packet initiates FFmpeg decoder drain cleanly.
        let ret = unsafe { ffi::avcodec_send_packet(self.state.ctx.ptr, ptr::null()) };
        if ret < 0 && ret != ffi::AVERROR_EOF {
            return Err(MediaError::Decode(format!(
                "avcodec_send_packet(NULL) failed: {}",
                av_err_to_string(ret)
            )));
        }
        let res = self.drain_available_frames(Instant::now(), None, &mut emit);
        // SAFETY: Reset draining state back to active packet-accepting state.
        unsafe { ffi::avcodec_flush_buffers(self.state.ctx.ptr) };
        res
    }

    fn try_pre_frame1_fallback(&mut self, err_code: c_int) -> Result<bool, MediaError> {
        if self.first_frame_decoded || self.hw_mode != HwDecMode::Auto {
            return Ok(false);
        }
        match self.state.active_path {
            ActiveDecodePath::D3d12vaZeroReadback | ActiveDecodePath::D3d12vaStaging => {
                warn!(
                    "D3D12VA decode error before frame 1 ({}); falling back to D3D11VA / Software",
                    av_err_to_string(err_code)
                );
                self.hw_fallbacks += 1;
                if let Ok(d11) =
                    open_d3d11_state(self.codec, self.session, self.shared_d3d11.as_ref(), false)
                {
                    self.state = d11;
                    info!(
                        "Video decoder fallback active: decoder={} path={}",
                        self.state.decoder_name,
                        self.state.active_path.as_str()
                    );
                    return Ok(true);
                }
                self.state = open_sw_state(self.codec, self.session)?;
                info!(
                    "Video decoder fallback active: decoder={} path={}",
                    self.state.decoder_name,
                    self.state.active_path.as_str()
                );
                Ok(true)
            }
            ActiveDecodePath::D3d11vaZeroReadback
            | ActiveDecodePath::D3d11vaStaging
            | ActiveDecodePath::VaapiStaging
            | ActiveDecodePath::VideoToolboxStaging => {
                warn!(
                    "{} decode error before frame 1 ({}); falling back to Software",
                    self.state.active_path.as_str(),
                    av_err_to_string(err_code)
                );
                self.hw_fallbacks += 1;
                self.state = open_sw_state(self.codec, self.session)?;
                info!(
                    "Video decoder fallback active: decoder={} path={}",
                    self.state.decoder_name,
                    self.state.active_path.as_str()
                );
                Ok(true)
            }
            ActiveDecodePath::Software => Ok(false),
        }
    }

    fn drain_available_frames<F>(
        &mut self,
        recv_at: Instant,
        retry_packet: Option<&VideoPacket>,
        emit: &mut F,
    ) -> Result<(), MediaError>
    where
        F: FnMut(DecodedFrame),
    {
        loop {
            let mut hw_or_sw_frame = ffmpeg::frame::Video::empty();
            let t_recv = if profile_enabled() {
                Some(Instant::now())
            } else {
                None
            };
            // SAFETY: `self.state.ctx.ptr` and `hw_or_sw_frame.as_mut_ptr()` are valid FFmpeg objects.
            let ret = unsafe {
                ffi::avcodec_receive_frame(self.state.ctx.ptr, hw_or_sw_frame.as_mut_ptr())
            };
            if let Some(tr) = t_recv {
                self.prof_recv_us += tr.elapsed().as_micros() as u64;
            }

            if ret == ffi::AVERROR(ffi::EAGAIN) || ret == ffi::AVERROR_EOF {
                break;
            }
            if ret < 0 {
                if self.try_pre_frame1_fallback(ret)?
                    && let Some(rp) = retry_packet
                {
                    let mut pkt = ffmpeg::Packet::new(rp.data.len());
                    if let Some(buf) = pkt.data_mut() {
                        buf.copy_from_slice(&rp.data);
                    }
                    if let Some(pts) = rp.pts_us {
                        pkt.set_pts(Some(pts));
                        pkt.set_dts(Some(pts));
                    }
                    if rp.is_key_frame {
                        pkt.set_flags(ffmpeg::codec::packet::Flags::KEY);
                    }
                    // SAFETY: Retrying on newly opened fallback context.
                    let _ = unsafe { ffi::avcodec_send_packet(self.state.ctx.ptr, pkt.as_ptr()) };
                    continue;
                }
                return Err(MediaError::Decode(format!(
                    "avcodec_receive_frame failed: {}",
                    av_err_to_string(ret)
                )));
            }

            self.first_frame_decoded = true;
            self.frames_decoded += 1;
            let decode_done_at = Instant::now();

            let decoded = self.convert_received_frame(hw_or_sw_frame, recv_at, decode_done_at)?;
            emit(decoded);
        }
        Ok(())
    }

    fn record_convert_profile(&mut self, xfer_us: u64, pack_us: u64, payload: &FramePayload) {
        if !profile_enabled() {
            return;
        }
        self.prof_hw_xfer_us += xfer_us;
        self.prof_pack_us += pack_us;
        self.prof_frames += 1;
        self.prof_bytes += match payload {
            FramePayload::D3d11Texture(_) | FramePayload::D3d12Texture(_) => 0,
            FramePayload::Nv12Planar { y, uv, .. } => (y.len() + uv.len()) as u64,
            FramePayload::Yuv420Planar { y, u, v, .. } => (y.len() + u.len() + v.len()) as u64,
        };
    }

    fn convert_received_frame(
        &mut self,
        frame: ffmpeg::frame::Video,
        recv_at: Instant,
        decode_done_at: Instant,
    ) -> Result<DecodedFrame, MediaError> {
        let width = frame.width();
        let height = frame.height();
        let pts_us = frame.pts();
        let (color_range, color_matrix) = extract_color_metadata(&frame);

        if width == 0 || height == 0 {
            return Err(MediaError::Decode(format!(
                "decoder yielded invalid dimensions {width}x{height}"
            )));
        }

        // SAFETY: `frame.as_ptr()` is non-null and initialized by `avcodec_receive_frame`.
        let pix_fmt = unsafe { (*frame.as_ptr()).format };

        #[cfg(windows)]
        if pix_fmt == ffi::AVPixelFormat::AV_PIX_FMT_D3D12 as c_int {
            if self.state.active_path == ActiveDecodePath::D3d12vaZeroReadback {
                // Tier 1B: keep FFmpeg AVFrame lease pinned for zero-CPU-readback DX12 copy.
                // SAFETY: `pix_fmt == AV_PIX_FMT_D3D12` guarantees `AVD3D12VAFrame` payload.
                let lease = unsafe { D3d12HwFrameHandle::from_ffmpeg_frame(frame) };
                return Ok(DecodedFrame {
                    width,
                    height,
                    pts_us,
                    recv_at,
                    decode_done_at,
                    color_range,
                    color_matrix,
                    payload: FramePayload::D3d12Texture(lease),
                });
            }

            // Tier 2 fallback (`D3D12VA` staging transfer)
            let (payload, xfer_us, pack_us) =
                transfer_hw_frame_to_nv12_profiled(&frame, &mut self.sw_staging_frame)?;
            self.record_convert_profile(xfer_us, pack_us, &payload);
            return Ok(DecodedFrame {
                width,
                height,
                pts_us,
                recv_at,
                decode_done_at,
                color_range,
                color_matrix,
                payload,
            });
        }

        #[cfg(windows)]
        if pix_fmt == ffi::AVPixelFormat::AV_PIX_FMT_D3D11 as c_int {
            let hw_sw_fmt = unsafe {
                let hf = (*frame.as_ptr()).hw_frames_ctx;
                if hf.is_null() {
                    ffi::AVPixelFormat::AV_PIX_FMT_NONE
                } else {
                    (*((*hf).data as *const ffi::AVHWFramesContext)).sw_format
                }
            };
            if self.state.active_path == ActiveDecodePath::D3d11vaZeroReadback
                && hw_sw_fmt == ffi::AVPixelFormat::AV_PIX_FMT_NV12
            {
                self.record_convert_profile(
                    0,
                    0,
                    &FramePayload::Nv12Planar {
                        y: Vec::new(),
                        uv: Vec::new(),
                        y_stride: 0,
                        uv_stride: 0,
                    },
                );
                // SAFETY: `pix_fmt == AV_PIX_FMT_D3D11` guarantees `data[0] = ID3D11Texture2D*` and `data[1] = slice`.
                let lease = unsafe { D3d11HwFrameHandle::from_ffmpeg_frame(frame) };
                return Ok(DecodedFrame {
                    width,
                    height,
                    pts_us,
                    recv_at,
                    decode_done_at,
                    color_range,
                    color_matrix,
                    payload: FramePayload::D3d11Texture(lease),
                });
            }

            let (payload, xfer_us, pack_us) =
                transfer_hw_frame_to_nv12_profiled(&frame, &mut self.sw_staging_frame)?;
            self.record_convert_profile(xfer_us, pack_us, &payload);
            return Ok(DecodedFrame {
                width,
                height,
                pts_us,
                recv_at,
                decode_done_at,
                color_range,
                color_matrix,
                payload,
            });
        }

        if matches!(
            self.state.active_path,
            ActiveDecodePath::VaapiStaging | ActiveDecodePath::VideoToolboxStaging
        ) && (pix_fmt == ffi::AVPixelFormat::AV_PIX_FMT_VAAPI as c_int
            || pix_fmt == ffi::AVPixelFormat::AV_PIX_FMT_VIDEOTOOLBOX as c_int)
        {
            let (payload, xfer_us, pack_us) =
                transfer_hw_frame_to_nv12_profiled(&frame, &mut self.sw_staging_frame)?;
            self.record_convert_profile(xfer_us, pack_us, &payload);
            return Ok(DecodedFrame {
                width,
                height,
                pts_us,
                recv_at,
                decode_done_at,
                color_range,
                color_matrix,
                payload,
            });
        }

        if pix_fmt == ffi::AVPixelFormat::AV_PIX_FMT_NV12 as c_int {
            let payload = pack_nv12_frame(&frame)?;
            return Ok(DecodedFrame {
                width,
                height,
                pts_us,
                recv_at,
                decode_done_at,
                color_range,
                color_matrix,
                payload,
            });
        }

        if pix_fmt == ffi::AVPixelFormat::AV_PIX_FMT_YUV420P as c_int
            || pix_fmt == ffi::AVPixelFormat::AV_PIX_FMT_YUVJ420P as c_int
        {
            let (final_range, final_matrix) =
                if pix_fmt == ffi::AVPixelFormat::AV_PIX_FMT_YUVJ420P as c_int {
                    (ColorRange::Full, color_matrix)
                } else {
                    (color_range, color_matrix)
                };
            let payload = pack_yuv420p_frame(&frame)?;
            return Ok(DecodedFrame {
                width,
                height,
                pts_us,
                recv_at,
                decode_done_at,
                color_range: final_range,
                color_matrix: final_matrix,
                payload,
            });
        }

        // Convert any unexpected SW pixel format cleanly to YUV420P via libswscale
        let mut sws = ffmpeg::software::scaling::Context::get(
            frame.format(),
            width,
            height,
            ffmpeg::format::Pixel::YUV420P,
            width,
            height,
            ffmpeg::software::scaling::Flags::FAST_BILINEAR,
        )
        .map_err(|e| MediaError::Decode(format!("swscale init failed: {e}")))?;
        let mut converted = ffmpeg::frame::Video::empty();
        sws.run(&frame, &mut converted)
            .map_err(|e| MediaError::Decode(format!("swscale conversion failed: {e}")))?;
        let payload = pack_yuv420p_frame(&converted)?;
        Ok(DecodedFrame {
            width,
            height,
            pts_us,
            recv_at,
            decode_done_at,
            color_range,
            color_matrix,
            payload,
        })
    }
}

fn open_initial_state(
    codec: VideoCodec,
    session: SessionPacket,
    hw_mode: HwDecMode,
    shared_d3d12: Option<&Arc<dyn SharedD3d12Device>>,
    shared_d3d11: Option<&Arc<dyn SharedD3d11Device>>,
) -> Result<CodecSessionState, MediaError> {
    if !hw_mode.available_on_host() {
        return Err(MediaError::HwDecodeUnavailable {
            requested: hw_mode.as_str().into(),
            reason: "unsupported on this platform".into(),
        });
    }
    match hw_mode {
        HwDecMode::Disabled => open_sw_state(codec, session),
        HwDecMode::D3d11va => open_d3d11_state(codec, session, shared_d3d11, true),
        HwDecMode::D3d12va => {
            warn!(
                "Experimental --hwdec d3d12va selected; note Intel Iris Xe (32.0.101.7085) + FFmpeg 8.1 stalls/outputs zero surfaces on >=1080p H.264 streams"
            );
            open_d3d12_state(codec, session, shared_d3d12, true)
        }
        HwDecMode::Vaapi | HwDecMode::VideoToolbox => open_platform_hw(codec, session, hw_mode),
        HwDecMode::Auto => {
            let attempt = if cfg!(windows) {
                open_d3d11_state(codec, session, shared_d3d11, false)
            } else if cfg!(target_os = "linux") {
                open_platform_hw(codec, session, HwDecMode::Vaapi)
            } else if cfg!(target_os = "macos") {
                open_platform_hw(codec, session, HwDecMode::VideoToolbox)
            } else {
                return open_sw_state(codec, session);
            };
            match attempt {
                Ok(state) => Ok(state),
                Err(error) => {
                    warn!(
                        "Automatic hardware decoding unavailable ({error}); using software decoding"
                    );
                    open_sw_state(codec, session)
                }
            }
        }
    }
}

pub(crate) fn to_av_codec_id(codec: VideoCodec) -> ffi::AVCodecID {
    match codec {
        VideoCodec::H264 => ffi::AVCodecID::AV_CODEC_ID_H264,
        VideoCodec::H265 => ffi::AVCodecID::AV_CODEC_ID_HEVC,
        VideoCodec::Av1 => ffi::AVCodecID::AV_CODEC_ID_AV1,
        VideoCodec::Vp8 => ffi::AVCodecID::AV_CODEC_ID_VP8,
        VideoCodec::Vp9 => ffi::AVCodecID::AV_CODEC_ID_VP9,
    }
}

unsafe extern "C" fn get_format_forced_hw(
    ctx: *mut ffi::AVCodecContext,
    formats: *const ffi::AVPixelFormat,
) -> ffi::AVPixelFormat {
    // SAFETY: FFmpeg passes a valid `ctx` and `AV_PIX_FMT_NONE`-terminated `formats` list.
    unsafe {
        let fmt = ffi::avcodec_default_get_format(ctx, formats);
        let desc = ffi::av_pix_fmt_desc_get(fmt);
        if desc.is_null() || ((*desc).flags & ffi::AV_PIX_FMT_FLAG_HWACCEL as u64) == 0 {
            return ffi::AVPixelFormat::AV_PIX_FMT_NONE;
        }
        fmt
    }
}

unsafe fn find_hw_decoder(
    codec_id: ffi::AVCodecID,
    hw_type: ffi::AVHWDeviceType,
) -> *const ffi::AVCodec {
    let mut iter: *mut c_void = ptr::null_mut();
    loop {
        // SAFETY: `av_codec_iterate` yields valid static `AVCodec` descriptors or NULL at end.
        let codec = unsafe { ffi::av_codec_iterate(&mut iter) };
        if codec.is_null() {
            return ptr::null();
        }
        // SAFETY: `codec` is non-null and valid.
        unsafe {
            if (*codec).id != codec_id || ffi::av_codec_is_decoder(codec) == 0 {
                continue;
            }
            let mut i = 0;
            loop {
                let cfg = ffi::avcodec_get_hw_config(codec, i);
                if cfg.is_null() {
                    break;
                }
                let has_device_ctx =
                    ((*cfg).methods & ffi::AV_CODEC_HW_CONFIG_METHOD_HW_DEVICE_CTX as c_int) != 0;
                if has_device_ctx && (*cfg).device_type == hw_type {
                    return codec;
                }
                i += 1;
            }
        }
    }
}

#[cfg(windows)]
fn open_d3d12_state(
    codec: VideoCodec,
    session: SessionPacket,
    shared_d3d12: Option<&Arc<dyn SharedD3d12Device>>,
    forced: bool,
) -> Result<CodecSessionState, MediaError> {
    let codec_id = to_av_codec_id(codec);
    // SAFETY: Searching read-only FFmpeg codec registry for `AV_HWDEVICE_TYPE_D3D12VA`.
    let av_codec =
        unsafe { find_hw_decoder(codec_id, ffi::AVHWDeviceType::AV_HWDEVICE_TYPE_D3D12VA) };
    if av_codec.is_null() {
        return Err(MediaError::HwDecodeUnavailable {
            requested: "d3d12va".to_owned(),
            reason: format!("no FFmpeg decoder supports d3d12va for {}", codec.as_str()),
        });
    }

    let (hw_dev, active_path) = if let Some(shared) = shared_d3d12 {
        // SAFETY: `av_hwdevice_ctx_alloc` returns an owning `AVBufferRef*` to `AVHWDeviceContext`.
        unsafe {
            let mut dev_ref =
                ffi::av_hwdevice_ctx_alloc(ffi::AVHWDeviceType::AV_HWDEVICE_TYPE_D3D12VA);
            if dev_ref.is_null() {
                return Err(MediaError::HwDecodeUnavailable {
                    requested: "d3d12va".to_owned(),
                    reason: "av_hwdevice_ctx_alloc failed".to_owned(),
                });
            }
            let device_ctx = (*dev_ref).data as *mut ffi::AVHWDeviceContext;
            let hwctx = (*device_ctx).hwctx as *mut ffi::AVD3D12VADeviceContext;
            (*hwctx).device = shared.clone_device_addref_raw().cast();
            let init_ret = ffi::av_hwdevice_ctx_init(dev_ref);
            if init_ret < 0 {
                ffi::av_buffer_unref(&mut dev_ref);
                return Err(MediaError::HwDecodeUnavailable {
                    requested: "d3d12va".to_owned(),
                    reason: format!(
                        "av_hwdevice_ctx_init failed: {}",
                        av_err_to_string(init_ret)
                    ),
                });
            }
            (
                OwnedAvBufferRef { ptr: dev_ref },
                ActiveDecodePath::D3d12vaZeroReadback,
            )
        }
    } else {
        let mut dev_ref: *mut ffi::AVBufferRef = ptr::null_mut();
        // SAFETY: Creates standalone D3D12VA device context when no shared wgpu DX12 device exists.
        let ret = unsafe {
            ffi::av_hwdevice_ctx_create(
                &mut dev_ref,
                ffi::AVHWDeviceType::AV_HWDEVICE_TYPE_D3D12VA,
                ptr::null(),
                ptr::null_mut(),
                0,
            )
        };
        if ret < 0 || dev_ref.is_null() {
            return Err(MediaError::HwDecodeUnavailable {
                requested: "d3d12va".to_owned(),
                reason: format!("av_hwdevice_ctx_create failed: {}", av_err_to_string(ret)),
            });
        }
        (
            OwnedAvBufferRef { ptr: dev_ref },
            ActiveDecodePath::D3d12vaStaging,
        )
    };

    open_context_with_hw(codec, av_codec, session, Some(hw_dev), active_path, forced)
}

#[cfg(windows)]
fn open_d3d11_state(
    codec: VideoCodec,
    session: SessionPacket,
    shared_d3d11: Option<&Arc<dyn SharedD3d11Device>>,
    forced: bool,
) -> Result<CodecSessionState, MediaError> {
    let codec_id = to_av_codec_id(codec);
    // SAFETY: Searching read-only FFmpeg codec registry for `AV_HWDEVICE_TYPE_D3D11VA`.
    let av_codec =
        unsafe { find_hw_decoder(codec_id, ffi::AVHWDeviceType::AV_HWDEVICE_TYPE_D3D11VA) };
    if av_codec.is_null() {
        return Err(MediaError::HwDecodeUnavailable {
            requested: "d3d11va".to_owned(),
            reason: format!("no FFmpeg decoder supports d3d11va for {}", codec.as_str()),
        });
    }

    if let Some(shared) = shared_d3d11 {
        // SAFETY: `av_hwdevice_ctx_alloc` allocates `AVHWDeviceContext`; we lend multithread-safe
        // `ID3D11Device` from `D3d11Presenter` so FFmpeg decodes directly on the same GPU device.
        let shared_res = unsafe {
            let mut dev_ref =
                ffi::av_hwdevice_ctx_alloc(ffi::AVHWDeviceType::AV_HWDEVICE_TYPE_D3D11VA);
            if dev_ref.is_null() {
                Err(MediaError::HwDecodeUnavailable {
                    requested: "d3d11va".to_owned(),
                    reason: "av_hwdevice_ctx_alloc failed".to_owned(),
                })
            } else {
                let device_ctx = (*dev_ref).data as *mut ffi::AVHWDeviceContext;
                let hwctx = (*device_ctx).hwctx as *mut ffi::AVD3D11VADeviceContext;
                (*hwctx).device = shared.clone_device_addref_raw().cast();
                let init_ret = ffi::av_hwdevice_ctx_init(dev_ref);
                if init_ret < 0 {
                    ffi::av_buffer_unref(&mut dev_ref);
                    Err(MediaError::HwDecodeUnavailable {
                        requested: "d3d11va".to_owned(),
                        reason: format!(
                            "av_hwdevice_ctx_init failed: {}",
                            av_err_to_string(init_ret)
                        ),
                    })
                } else {
                    open_context_with_hw(
                        codec,
                        av_codec,
                        session,
                        Some(OwnedAvBufferRef { ptr: dev_ref }),
                        ActiveDecodePath::D3d11vaZeroReadback,
                        forced,
                    )
                }
            }
        };
        if shared_res.is_ok() {
            return shared_res;
        }
        warn!(
            "Shared ID3D11Device D3D11VA init skipped ({}); falling back to standalone D3D11VA staging",
            shared_res.as_ref().err().map_or("", |e| match e {
                MediaError::HwDecodeUnavailable { reason, .. } => reason.as_str(),
                _ => "init error",
            })
        );
    }

    let mut dev_ref: *mut ffi::AVBufferRef = ptr::null_mut();
    // SAFETY: Creates standalone owned D3D11VA hardware device context for Tier 2 staging.
    let ret = unsafe {
        ffi::av_hwdevice_ctx_create(
            &mut dev_ref,
            ffi::AVHWDeviceType::AV_HWDEVICE_TYPE_D3D11VA,
            ptr::null(),
            ptr::null_mut(),
            0,
        )
    };
    if ret < 0 || dev_ref.is_null() {
        return Err(MediaError::HwDecodeUnavailable {
            requested: "d3d11va".to_owned(),
            reason: format!("av_hwdevice_ctx_create failed: {}", av_err_to_string(ret)),
        });
    }

    open_context_with_hw(
        codec,
        av_codec,
        session,
        Some(OwnedAvBufferRef { ptr: dev_ref }),
        ActiveDecodePath::D3d11vaStaging,
        forced,
    )
}

#[cfg(not(windows))]
fn open_d3d11_state(
    _: VideoCodec,
    _: SessionPacket,
    _: Option<&Arc<dyn SharedD3d11Device>>,
    _: bool,
) -> Result<CodecSessionState, MediaError> {
    Err(MediaError::HwDecodeUnavailable {
        requested: "d3d11va".into(),
        reason: "requires Windows".into(),
    })
}

#[cfg(not(windows))]
fn open_d3d12_state(
    _: VideoCodec,
    _: SessionPacket,
    _: Option<&Arc<dyn SharedD3d12Device>>,
    _: bool,
) -> Result<CodecSessionState, MediaError> {
    Err(MediaError::HwDecodeUnavailable {
        requested: "d3d12va".into(),
        reason: "requires Windows".into(),
    })
}

fn open_platform_hw(
    codec: VideoCodec,
    session: SessionPacket,
    mode: HwDecMode,
) -> Result<CodecSessionState, MediaError> {
    let (kind, path) = match mode {
        HwDecMode::Vaapi => (
            ffi::AVHWDeviceType::AV_HWDEVICE_TYPE_VAAPI,
            ActiveDecodePath::VaapiStaging,
        ),
        HwDecMode::VideoToolbox => (
            ffi::AVHWDeviceType::AV_HWDEVICE_TYPE_VIDEOTOOLBOX,
            ActiveDecodePath::VideoToolboxStaging,
        ),
        _ => unreachable!("platform decoder mode"),
    };
    let unavailable = |reason: String| MediaError::HwDecodeUnavailable {
        requested: mode.as_str().into(),
        reason,
    };
    // SAFETY: The registry returns static codecs. FFmpeg initializes and owns the AVBufferRef.
    unsafe {
        let decoder = find_hw_decoder(to_av_codec_id(codec), kind);
        if decoder.is_null() {
            return Err(unavailable(format!(
                "FFmpeg has no {} hardware decoder",
                codec.as_str()
            )));
        }
        let mut device = ptr::null_mut();
        let result =
            ffi::av_hwdevice_ctx_create(&mut device, kind, ptr::null(), ptr::null_mut(), 0);
        if result < 0 {
            return Err(unavailable(av_err_to_string(result)));
        }
        open_context_with_hw(
            codec,
            decoder,
            session,
            Some(OwnedAvBufferRef { ptr: device }),
            path,
            true,
        )
    }
}

fn open_sw_state(
    codec: VideoCodec,
    session: SessionPacket,
) -> Result<CodecSessionState, MediaError> {
    let codec_id = to_av_codec_id(codec);
    // SAFETY: `avcodec_find_decoder` returns static codec descriptor or NULL.
    let av_codec = unsafe { ffi::avcodec_find_decoder(codec_id) };
    if av_codec.is_null() {
        return Err(MediaError::Decode(format!(
            "no software decoder found for {}",
            codec.as_str()
        )));
    }
    open_context_with_hw(
        codec,
        av_codec,
        session,
        None,
        ActiveDecodePath::Software,
        false,
    )
}

fn open_context_with_hw(
    codec: VideoCodec,
    av_codec: *const ffi::AVCodec,
    session: SessionPacket,
    hw_dev: Option<OwnedAvBufferRef>,
    active_path: ActiveDecodePath,
    forced: bool,
) -> Result<CodecSessionState, MediaError> {
    // SAFETY: Allocating and opening `AVCodecContext` using valid FFmpeg pointers.
    unsafe {
        let ctx_ptr = ffi::avcodec_alloc_context3(av_codec);
        if ctx_ptr.is_null() {
            return Err(MediaError::Decode(
                "avcodec_alloc_context3 failed".to_owned(),
            ));
        }
        let ctx = OwnedCodecCtx { ptr: ctx_ptr };
        (*ctx.ptr).width = session.width as c_int;
        (*ctx.ptr).height = session.height as c_int;
        (*ctx.ptr).pix_fmt = ffi::AVPixelFormat::AV_PIX_FMT_YUV420P;
        (*ctx.ptr).flags |= ffi::AV_CODEC_FLAG_LOW_DELAY as c_int;

        let mut forced_marker = None;
        if let Some(ref dev) = hw_dev {
            let ref_copy = ffi::av_buffer_ref(dev.ptr);
            if ref_copy.is_null() {
                return Err(MediaError::Decode("av_buffer_ref failed".to_owned()));
            }
            (*ctx.ptr).hw_device_ctx = ref_copy;
            if codec == VideoCodec::H264 {
                // Allowed only for H.264 baseline -> main/high HW decoders (matches scrcpy hwdec.c)
                (*ctx.ptr).hwaccel_flags |= ffi::AV_HWACCEL_FLAG_ALLOW_PROFILE_MISMATCH as c_int;
            }
            if forced {
                let marker = Box::new(1u8);
                (*ctx.ptr).get_format = Some(get_format_forced_hw);
                forced_marker = Some(marker);
            }
        }

        let open_ret = ffi::avcodec_open2(ctx.ptr, av_codec, ptr::null_mut());
        if open_ret < 0 {
            return Err(MediaError::Decode(format!(
                "avcodec_open2 failed: {}",
                av_err_to_string(open_ret)
            )));
        }

        let decoder_name = if !(*av_codec).name.is_null() {
            CStr::from_ptr((*av_codec).name)
                .to_string_lossy()
                .into_owned()
        } else {
            codec.as_str().to_owned()
        };

        Ok(CodecSessionState {
            ctx,
            _hw_dev: hw_dev,
            active_path,
            decoder_name,
            _forced_marker: forced_marker,
        })
    }
}

fn extract_color_metadata(frame: &ffmpeg::frame::Video) -> (ColorRange, ColorMatrix) {
    let range = match frame.color_range() {
        ffmpeg::color::Range::JPEG => ColorRange::Full,
        _ => ColorRange::Limited,
    };
    let matrix = match frame.color_space() {
        ffmpeg::color::Space::BT709 => ColorMatrix::Bt709,
        ffmpeg::color::Space::BT470BG | ffmpeg::color::Space::SMPTE170M => ColorMatrix::Bt601,
        _ => {
            // Default HD (>= 720p) to BT.709, SD to BT.601
            if frame.width().max(frame.height()) >= 720 {
                ColorMatrix::Bt709
            } else {
                ColorMatrix::Bt601
            }
        }
    };
    (range, matrix)
}

fn transfer_hw_frame_to_nv12_profiled(
    hw_frame: &ffmpeg::frame::Video,
    sw_staging: &mut ffmpeg::frame::Video,
) -> Result<(FramePayload, u64, u64), MediaError> {
    let prof = profile_enabled();
    let t_xfer = if prof { Some(Instant::now()) } else { None };
    // SAFETY: Unref resets format/buffers so `av_hwframe_transfer_data` chooses optimal SW pixel format (`NV12`).
    unsafe {
        ffi::av_frame_unref(sw_staging.as_mut_ptr());
        let ret = ffi::av_hwframe_transfer_data(sw_staging.as_mut_ptr(), hw_frame.as_ptr(), 0);
        if ret < 0 {
            return Err(MediaError::Decode(format!(
                "av_hwframe_transfer_data failed: {}",
                av_err_to_string(ret)
            )));
        }
    }
    let xfer_us = t_xfer.map_or(0, |t| t.elapsed().as_micros() as u64);
    let t_pack = if prof { Some(Instant::now()) } else { None };

    // SAFETY: `sw_staging` was freshly populated by `av_hwframe_transfer_data`.
    let sw_fmt = unsafe { (*sw_staging.as_ptr()).format };
    let payload = if sw_fmt == ffi::AVPixelFormat::AV_PIX_FMT_NV12 as c_int {
        pack_nv12_frame(sw_staging)?
    } else if sw_fmt == ffi::AVPixelFormat::AV_PIX_FMT_YUV420P as c_int
        || sw_fmt == ffi::AVPixelFormat::AV_PIX_FMT_YUVJ420P as c_int
    {
        pack_yuv420p_frame(sw_staging)?
    } else {
        let width = sw_staging.width();
        let height = sw_staging.height();
        let mut sws = ffmpeg::software::scaling::Context::get(
            sw_staging.format(),
            width,
            height,
            ffmpeg::format::Pixel::NV12,
            width,
            height,
            ffmpeg::software::scaling::Flags::FAST_BILINEAR,
        )
        .map_err(|e| MediaError::Decode(format!("swscale hw-transfer init failed: {e}")))?;
        let mut nv12 = ffmpeg::frame::Video::empty();
        sws.run(sw_staging, &mut nv12)
            .map_err(|e| MediaError::Decode(format!("swscale hw-transfer failed: {e}")))?;
        pack_nv12_frame(&nv12)?
    };
    let pack_us = t_pack.map_or(0, |t| t.elapsed().as_micros() as u64);
    Ok((payload, xfer_us, pack_us))
}

impl Drop for VideoDecoder {
    fn drop(&mut self) {
        if profile_enabled() && self.frames_decoded > 0 {
            let n = self.frames_decoded.max(1);
            info!(
                "[PROFILE-DECODE] path={} frames={} send_avg_us={:.1} recv_avg_us={:.1} hw_xfer_avg_us={:.1} pack_avg_us={:.1} bytes_per_frame={}",
                self.state.active_path.as_str(),
                self.frames_decoded,
                self.prof_send_us as f64 / n as f64,
                self.prof_recv_us as f64 / n as f64,
                self.prof_hw_xfer_us as f64 / self.prof_frames.max(1) as f64,
                self.prof_pack_us as f64 / self.prof_frames.max(1) as f64,
                self.prof_bytes / self.prof_frames.max(1)
            );
        }
    }
}

fn pack_nv12_frame(frame: &ffmpeg::frame::Video) -> Result<FramePayload, MediaError> {
    let w = frame.width() as usize;
    let h = frame.height() as usize;
    let uv_w = w.next_multiple_of(2);
    let uv_h = h.div_ceil(2);

    let y_src = frame.data(0);
    let y_src_stride = frame.stride(0);
    let uv_src = frame.data(1);
    let uv_src_stride = frame.stride(1);

    if y_src_stride < w || uv_src_stride < w {
        return Err(MediaError::Decode(format!(
            "invalid NV12 stride: y={y_src_stride} uv={uv_src_stride} for width={w}"
        )));
    }

    let y_out = if y_src_stride == w && y_src.len() >= w * h {
        y_src[..w * h].to_vec()
    } else {
        let mut buf = Vec::with_capacity(w * h);
        for row in 0..h {
            let start = row * y_src_stride;
            buf.extend_from_slice(&y_src[start..start + w]);
        }
        buf
    };

    let uv_out = if uv_src_stride == uv_w && uv_src.len() >= uv_w * uv_h {
        uv_src[..uv_w * uv_h].to_vec()
    } else if uv_w == w {
        let mut buf = Vec::with_capacity(uv_w * uv_h);
        for row in 0..uv_h {
            let src_start = row * uv_src_stride;
            let copy_len = w.min(uv_src.len().saturating_sub(src_start));
            buf.extend_from_slice(&uv_src[src_start..src_start + copy_len]);
        }
        buf
    } else {
        let mut buf = vec![0u8; uv_w * uv_h];
        for row in 0..uv_h {
            let src_start = row * uv_src_stride;
            let dst_start = row * uv_w;
            let copy_len = w.min(uv_src.len().saturating_sub(src_start));
            buf[dst_start..dst_start + copy_len]
                .copy_from_slice(&uv_src[src_start..src_start + copy_len]);
        }
        buf
    };

    Ok(FramePayload::Nv12Planar {
        y: y_out,
        uv: uv_out,
        y_stride: w,
        uv_stride: uv_w,
    })
}

fn pack_yuv420p_frame(frame: &ffmpeg::frame::Video) -> Result<FramePayload, MediaError> {
    let w = frame.width() as usize;
    let h = frame.height() as usize;
    let cw = w.div_ceil(2);
    let ch = h.div_ceil(2);

    let y = copy_plane(frame.data(0), frame.stride(0), w, h)?;
    let u = copy_plane(frame.data(1), frame.stride(1), cw, ch)?;
    let v = copy_plane(frame.data(2), frame.stride(2), cw, ch)?;

    Ok(FramePayload::Yuv420Planar {
        y,
        u,
        v,
        y_stride: w,
        u_stride: cw,
        v_stride: cw,
    })
}

fn copy_plane(
    src: &[u8],
    stride: usize,
    width: usize,
    height: usize,
) -> Result<Vec<u8>, MediaError> {
    if stride < width {
        return Err(MediaError::Decode(format!(
            "invalid plane stride {stride} < width {width}"
        )));
    }
    if stride == width && src.len() >= width * height {
        return Ok(src[..width * height].to_vec());
    }
    let mut out = Vec::with_capacity(width * height);
    for row in 0..height {
        let start = row * stride;
        let end = start + width;
        if end > src.len() {
            return Err(MediaError::Decode(
                "FFmpeg plane slice shorter than expected dimensions".to_owned(),
            ));
        }
        out.extend_from_slice(&src[start..end]);
    }
    Ok(out)
}

fn av_err_to_string(errnum: c_int) -> String {
    let mut buf = [0i8; 128];
    // SAFETY: `av_strerror` writes NUL-terminated ASCII into `buf` of length 128.
    unsafe {
        if ffi::av_strerror(errnum, buf.as_mut_ptr(), buf.len()) == 0 {
            return CStr::from_ptr(buf.as_ptr()).to_string_lossy().into_owned();
        }
    }
    format!("AVERROR({errnum})")
}
