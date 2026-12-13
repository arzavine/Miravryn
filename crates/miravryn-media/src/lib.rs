//! FFmpeg video and audio pipelines, desktop output, and encoded recording.

mod arrival_clock;
pub mod audio;
pub mod decoder;
pub mod demuxer;
pub mod frame_slot;
mod playback;
pub mod queue;
pub mod recorder;
pub mod v4l2;

use std::ffi::CStr;

use ffmpeg_next as ffmpeg;
use ffmpeg_next::ffi;
use miravryn_protocol::ProtocolError;
use thiserror::Error;

pub use decoder::{
    ActiveDecodePath, DecoderTelemetry, HwDecMode, SharedD3d11Device, SharedD3d12Device,
    VideoDecoder,
};
pub use demuxer::{DemuxStopReason, VideoDemuxer, VideoStreamInit};
pub use frame_slot::{
    ColorMatrix, ColorRange, D3d11FramePointers, D3d11HwFrameHandle, D3d12FramePointers,
    D3d12HwFrameHandle, DecodedFrame, FramePayload, FrameSlot, FrameSlotStats, VideoRegulator,
    WakeCallback,
};
pub use queue::{VideoPacket, VideoPacketQueue, VideoQueueItem, VideoQueueStats};

#[derive(Debug, Error)]
pub enum MediaError {
    #[error("FFmpeg initialization failed: {0}")]
    FfmpegInit(String),

    #[error("required LGPL validation failed: {0}")]
    LicenseViolation(String),

    #[error("video protocol error: {0}")]
    Protocol(#[from] ProtocolError),

    #[error("video transport I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("Android server rejected or failed video encoder configuration")]
    RemoteConfigError,

    #[error("Android server reported video stream disabled")]
    RemoteStreamDisabled,

    #[error("video decode error: {0}")]
    Decode(String),

    #[error("hardware decoding unavailable ({requested}): {reason}")]
    HwDecodeUnavailable { requested: String, reason: String },

    #[error("audio pipeline error: {0}")]
    Audio(String),

    #[error("recording error: {0}")]
    Recording(String),

    #[error("video pipeline channel closed")]
    ChannelClosed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FfmpegValidationReport {
    pub binding_name: String,
    pub avutil_version: String,
    pub avcodec_version: String,
    pub avformat_version: String,
    pub swresample_version: String,
    pub avcodec_license: String,
    pub avutil_configuration: String,
    pub is_gpl_enabled: bool,
    pub has_h264_decoder: bool,
    pub has_hevc_decoder: bool,
    pub has_av1_decoder: bool,
    pub has_vp8_decoder: bool,
    pub has_vp9_decoder: bool,
    pub has_opus_decoder: bool,
    pub has_aac_decoder: bool,
    pub has_flac_decoder: bool,
    pub has_pcm_s16le_decoder: bool,
    pub hw_device_types: Vec<String>,
    pub packet_frame_alloc_ok: bool,
}

fn format_ffmpeg_version(packed: u32) -> String {
    let major = (packed >> 16) & 0xff;
    let minor = (packed >> 8) & 0xff;
    let micro = packed & 0xff;
    format!("{major}.{minor}.{micro}")
}

/// Probes dynamically loaded FFmpeg shared libraries, verifies non-GPL LGPL configuration,
/// discovers required Phase 03/05 decoders + Windows HW device backends, and exercises
/// `AVCodecContext`/`Packet`/`Frame` allocation & cleanup.
pub fn probe_ffmpeg_runtime() -> Result<FfmpegValidationReport, MediaError> {
    ffmpeg::init().map_err(|e| MediaError::FfmpegInit(e.to_string()))?;

    // SAFETY: FFmpeg version/license/configuration getters return static constant C strings or packed integers.
    let (avutil_ver, avcodec_ver, avformat_ver, swr_ver, license, config) = unsafe {
        let avutil_ver = format_ffmpeg_version(ffi::avutil_version());
        let avcodec_ver = format_ffmpeg_version(ffi::avcodec_version());
        let avformat_ver = format_ffmpeg_version(ffi::avformat_version());
        let swr_ver = format_ffmpeg_version(ffi::swresample_version());
        let license = CStr::from_ptr(ffi::avcodec_license())
            .to_string_lossy()
            .into_owned();
        let config = CStr::from_ptr(ffi::avutil_configuration())
            .to_string_lossy()
            .into_owned();
        (
            avutil_ver,
            avcodec_ver,
            avformat_ver,
            swr_ver,
            license,
            config,
        )
    };

    let is_gpl_enabled = config.contains("--enable-gpl")
        || config.contains("--enable-nonfree")
        || license.to_ascii_uppercase().starts_with("GPL");

    if is_gpl_enabled {
        return Err(MediaError::LicenseViolation(format!(
            "detected GPL/nonfree FFmpeg build (license={license})"
        )));
    }

    let has_decoder = |name: &str| ffmpeg::decoder::find_by_name(name).is_some();

    let mut hw_device_types = Vec::new();
    // SAFETY: `av_hwdevice_iterate_types` returns subsequent enum values until `AV_HWDEVICE_TYPE_NONE`.
    unsafe {
        let mut cur = ffi::AVHWDeviceType::AV_HWDEVICE_TYPE_NONE;
        loop {
            cur = ffi::av_hwdevice_iterate_types(cur);
            if cur == ffi::AVHWDeviceType::AV_HWDEVICE_TYPE_NONE {
                break;
            }
            let name_ptr = ffi::av_hwdevice_get_type_name(cur);
            if !name_ptr.is_null() {
                hw_device_types.push(CStr::from_ptr(name_ptr).to_string_lossy().into_owned());
            }
        }
    }

    let h264_codec = ffmpeg::decoder::find(ffmpeg::codec::Id::H264)
        .ok_or_else(|| MediaError::FfmpegInit("missing H.264 decoder in runtime FFmpeg".into()))?;
    let ctx = ffmpeg::codec::context::Context::new_with_codec(h264_codec);
    let _decoder = ctx
        .decoder()
        .open()
        .map_err(|e| MediaError::FfmpegInit(format!("failed opening h264 decoder: {e}")))?;

    let pkt = ffmpeg::Packet::empty();
    let _ = pkt.size();

    let frame = ffmpeg::frame::Video::new(ffmpeg::format::Pixel::NV12, 1920, 1080);
    // SAFETY: `frame.as_ptr()` points to a valid allocated AVFrame managed by `ffmpeg-next::frame::Video`.
    let packet_frame_alloc_ok = unsafe { !(*frame.as_ptr()).data[0].is_null() };

    Ok(FfmpegValidationReport {
        binding_name: "ffmpeg-next 9.1 (FFmpeg 8.1 dynamic FFI)".to_owned(),
        avutil_version: avutil_ver,
        avcodec_version: avcodec_ver,
        avformat_version: avformat_ver,
        swresample_version: swr_ver,
        avcodec_license: license,
        avutil_configuration: config,
        is_gpl_enabled,
        has_h264_decoder: has_decoder("h264"),
        has_hevc_decoder: has_decoder("hevc"),
        has_av1_decoder: has_decoder("libdav1d") || has_decoder("av1"),
        has_vp8_decoder: has_decoder("vp8"),
        has_vp9_decoder: has_decoder("vp9"),
        has_opus_decoder: has_decoder("libopus") || has_decoder("opus"),
        has_aac_decoder: has_decoder("aac"),
        has_flac_decoder: has_decoder("flac"),
        has_pcm_s16le_decoder: has_decoder("pcm_s16le"),
        hw_device_types,
        packet_frame_alloc_ok,
    })
}
