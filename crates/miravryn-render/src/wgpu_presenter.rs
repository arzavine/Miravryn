use std::num::NonZeroU64;
use std::sync::Arc;

#[cfg(windows)]
use miravryn_media::SharedD3d12Device;
use miravryn_media::{ColorMatrix, ColorRange, DecodedFrame, FramePayload};
use tracing::{debug, info, warn};

#[cfg(windows)]
use crate::dx12_interop::Dx12Interoperator;
use crate::layout::{DisplayOrientation, RenderFit, ViewportTransform, srgb_bytes_to_linear_rgba};
use crate::{RenderError, VideoSurfacePresenter};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RenderDriverPref {
    #[default]
    Auto,
    D3d11,
    Dx12,
    Vulkan,
    Gl,
    Metal,
}

impl RenderDriverPref {
    pub fn parse(s: &str) -> Result<Self, RenderError> {
        match s.to_ascii_lowercase().as_str() {
            "auto" => Ok(Self::Auto),
            "d3d11" | "direct3d11" | "direct3d" => Ok(Self::D3d11),
            "dx12" | "direct3d12" | "d3d12" | "wgpu" => Ok(Self::Dx12),
            "vulkan" => Ok(Self::Vulkan),
            "opengl" | "gl" | "opengles" | "opengles2" => Ok(Self::Gl),
            "metal" => Ok(Self::Metal),
            "software" => Err(RenderError::BackendInit("the SDL software renderer is unavailable; use --hwdec=disabled for software decoding".into())),
            _ => Err(RenderError::BackendInit(format!(
                "unsupported --render-driver '{s}' (expected auto, d3d11, dx12, vulkan, or opengl)"
            ))),
        }
    }

    pub fn available_on_host(self) -> bool {
        match self {
            Self::D3d11 | Self::Dx12 => cfg!(windows),
            Self::Metal => cfg!(target_os = "macos"),
            _ => true,
        }
    }

    fn backend_candidates(self) -> Vec<wgpu::Backends> {
        match self {
            Self::Auto | Self::D3d11 => {
                if cfg!(windows) {
                    vec![wgpu::Backends::DX12, wgpu::Backends::VULKAN]
                } else {
                    vec![wgpu::Backends::PRIMARY]
                }
            }
            Self::Dx12 => vec![wgpu::Backends::DX12],
            Self::Vulkan => vec![wgpu::Backends::VULKAN],
            Self::Gl => vec![wgpu::Backends::GL],
            Self::Metal => vec![wgpu::Backends::METAL],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenderTier {
    Tier1bD3d11IntraGpuNv12,
    Tier1bDx12IntraGpuNv12,
    Tier2StagingNv12,
    Tier3SwYuv420p,
}

impl RenderTier {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Tier1bD3d11IntraGpuNv12 => {
                "Tier 1B (D3D11VA -> D3D11 NV12 intra-GPU copy, zero CPU readback)"
            }
            Self::Tier1bDx12IntraGpuNv12 => {
                "Tier 1B (D3D12VA -> wgpu NV12 intra-GPU copy, zero CPU readback)"
            }
            Self::Tier2StagingNv12 => "Tier 2 (HW/NV12 staging -> R8+Rg8)",
            Self::Tier3SwYuv420p => "Tier 3 (SW YUV420p -> 3-plane)",
        }
    }
}

#[derive(Debug, Clone)]
pub struct PresenterConfig {
    pub driver: RenderDriverPref,
    pub fit: RenderFit,
    pub orientation: DisplayOrientation,
    pub background_rgb: [u8; 3],
    pub no_mipmaps: bool,
}

impl Default for PresenterConfig {
    fn default() -> Self {
        Self {
            driver: RenderDriverPref::Auto,
            fit: RenderFit::Letterbox,
            orientation: DisplayOrientation::default(),
            background_rgb: [0x22, 0x22, 0x22],
            no_mipmaps: false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct PresenterTelemetry {
    pub adapter_name: String,
    pub backend_name: String,
    pub present_mode: String,
    pub active_tier: Option<RenderTier>,
    pub frames_presented: u64,
    pub last_frame_size: Option<(u32, u32)>,
}

enum CachedGpuFrame {
    Dx12HalNv12 {
        tex_w: u32,
        tex_h: u32,
        _texture: wgpu::Texture,
        bind_group: wgpu::BindGroup,
    },
    Nv12Split {
        tex_w: u32,
        tex_h: u32,
        y_tex: wgpu::Texture,
        uv_tex: wgpu::Texture,
        bind_group: wgpu::BindGroup,
    },
    Yuv420Split {
        tex_w: u32,
        tex_h: u32,
        y_tex: wgpu::Texture,
        u_tex: wgpu::Texture,
        v_tex: wgpu::Texture,
        bind_group: wgpu::BindGroup,
    },
}

/// GPU-backed `VideoSurfacePresenter` built on `wgpu 27` (`DX12` / `Vulkan` / `GL`).
pub struct WgpuPresenter {
    #[cfg(windows)]
    dx12_interop: Option<Dx12Interoperator>,
    cached_frame: Option<CachedGpuFrame>,
    offscreen_target: Option<(u32, u32, wgpu::Texture, wgpu::TextureView)>,
    uniform_buffer: wgpu::Buffer,
    sampler: wgpu::Sampler,
    nv12_bgl: wgpu::BindGroupLayout,
    nv12_pipeline: wgpu::RenderPipeline,
    yuv420_bgl: wgpu::BindGroupLayout,
    yuv420_pipeline: wgpu::RenderPipeline,
    surface: Option<wgpu::Surface<'static>>,
    surface_config: Option<wgpu::SurfaceConfiguration>,
    queue: wgpu::Queue,
    device: wgpu::Device,
    _instance: wgpu::Instance,
    target_format: wgpu::TextureFormat,
    adapter_name: String,
    backend_name: String,
    present_mode_name: String,
    supports_hal_nv12: bool,
    config: PresenterConfig,
    frames_presented: u64,
    active_tier: Option<RenderTier>,
    last_frame_size: Option<(u32, u32)>,
}

impl std::fmt::Debug for WgpuPresenter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WgpuPresenter")
            .field("adapter_name", &self.adapter_name)
            .field("backend_name", &self.backend_name)
            .field("present_mode", &self.present_mode_name)
            .field("active_tier", &self.active_tier)
            .field("frames_presented", &self.frames_presented)
            .finish()
    }
}

impl WgpuPresenter {
    pub fn new_windowed(
        window: Arc<winit::window::Window>,
        width: u32,
        height: u32,
        config: PresenterConfig,
    ) -> Result<Self, RenderError> {
        let instance_flags = if std::env::var_os("MIRAVRYN_WGPU_DEBUG").is_some() {
            wgpu::InstanceFlags::DEBUG | wgpu::InstanceFlags::VALIDATION
        } else {
            wgpu::InstanceFlags::default()
        };
        let mut last_err = None;
        for backends in config.driver.backend_candidates() {
            let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
                backends,
                flags: instance_flags,
                ..Default::default()
            });
            let surface = match instance.create_surface(window.clone()) {
                Ok(s) => s,
                Err(e) => {
                    last_err = Some(RenderError::BackendInit(format!(
                        "create_surface failed: {e}"
                    )));
                    continue;
                }
            };
            let adapter = match pick_best_adapter(&instance, backends, Some(&surface)) {
                Ok(a) => a,
                Err(e) => {
                    last_err = Some(e);
                    continue;
                }
            };
            let caps = surface.get_capabilities(&adapter);
            let format = caps
                .formats
                .iter()
                .copied()
                .find(|f| !f.is_srgb())
                .or_else(|| caps.formats.first().copied())
                .ok_or_else(|| {
                    RenderError::BackendInit("surface reports zero formats".to_owned())
                })?;

            let present_mode = if caps.present_modes.contains(&wgpu::PresentMode::Mailbox) {
                wgpu::PresentMode::Mailbox
            } else if caps.present_modes.contains(&wgpu::PresentMode::AutoNoVsync) {
                wgpu::PresentMode::AutoNoVsync
            } else {
                wgpu::PresentMode::Fifo
            };

            let surf_w = width.max(1);
            let surf_h = height.max(1);
            let surf_cfg = wgpu::SurfaceConfiguration {
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                format,
                width: surf_w,
                height: surf_h,
                present_mode,
                alpha_mode: caps
                    .alpha_modes
                    .first()
                    .copied()
                    .unwrap_or(wgpu::CompositeAlphaMode::Opaque),
                view_formats: vec![],
                desired_maximum_frame_latency: 1,
            };

            match Self::init_with_adapter(
                instance,
                &adapter,
                Some(surface),
                Some(surf_cfg),
                format,
                config.clone(),
            ) {
                Ok(mut presenter) => {
                    if width > 0 && height > 0 {
                        presenter.reconfigure(width, height)?;
                    }
                    return Ok(presenter);
                }
                Err(e) => {
                    last_err = Some(e);
                }
            }
        }
        Err(last_err.unwrap_or_else(|| {
            RenderError::BackendInit("no compatible GPU backend available".to_owned())
        }))
    }

    pub fn new_headless(
        width: u32,
        height: u32,
        config: PresenterConfig,
    ) -> Result<Self, RenderError> {
        let instance_flags = if std::env::var_os("MIRAVRYN_WGPU_DEBUG").is_some() {
            wgpu::InstanceFlags::DEBUG | wgpu::InstanceFlags::VALIDATION
        } else {
            wgpu::InstanceFlags::default()
        };
        let mut last_err = None;
        for backends in config.driver.backend_candidates() {
            let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
                backends,
                flags: instance_flags,
                ..Default::default()
            });
            let adapter = match pick_best_adapter(&instance, backends, None) {
                Ok(a) => a,
                Err(e) => {
                    last_err = Some(e);
                    continue;
                }
            };
            let format = wgpu::TextureFormat::Bgra8Unorm;
            match Self::init_with_adapter(instance, &adapter, None, None, format, config.clone()) {
                Ok(mut presenter) => {
                    presenter.reconfigure(width.max(1), height.max(1))?;
                    return Ok(presenter);
                }
                Err(e) => {
                    last_err = Some(e);
                }
            }
        }
        Err(last_err.unwrap_or_else(|| {
            RenderError::BackendInit("no compatible headless GPU backend available".to_owned())
        }))
    }

    fn init_with_adapter(
        instance: wgpu::Instance,
        adapter: &wgpu::Adapter,
        surface: Option<wgpu::Surface<'static>>,
        surface_config: Option<wgpu::SurfaceConfiguration>,
        target_format: wgpu::TextureFormat,
        config: PresenterConfig,
    ) -> Result<Self, RenderError> {
        let info = adapter.get_info();
        let adapter_name = info.name.clone();
        let backend_name = format!("{:?}", info.backend);
        let adapter_features = adapter.features();
        let supports_hal_nv12 = adapter_features.contains(wgpu::Features::TEXTURE_FORMAT_NV12);

        let required_features = if supports_hal_nv12 {
            wgpu::Features::TEXTURE_FORMAT_NV12
        } else {
            wgpu::Features::empty()
        };

        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("miravryn-wgpu-device"),
            required_features,
            required_limits: wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits()),
            memory_hints: wgpu::MemoryHints::MemoryUsage,
            trace: wgpu::Trace::Off,
            experimental_features: wgpu::ExperimentalFeatures::disabled(),
        }))
        .map_err(|e| RenderError::BackendInit(format!("request_device failed: {e}")))?;

        let present_mode_name = surface_config
            .as_ref()
            .map(|c| format!("{:?}", c.present_mode))
            .unwrap_or_else(|| "Headless".to_owned());

        let uniform_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("miravryn-frame-uniforms"),
            size: 32,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let filter = if config.no_mipmaps {
            wgpu::FilterMode::Nearest
        } else {
            wgpu::FilterMode::Linear
        };
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("miravryn-video-sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: filter,
            mipmap_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });

        let (nv12_bgl, nv12_pipeline) = build_nv12_pipeline(&device, target_format);
        let (yuv420_bgl, yuv420_pipeline) = build_yuv420_pipeline(&device, target_format);

        #[cfg(windows)]
        let dx12_interop = if supports_hal_nv12 {
            match Dx12Interoperator::try_from_wgpu_device(&device) {
                Ok(v) => v,
                Err(e) => {
                    warn!("D3D12 interop disabled ({e}); falling back to Tier 2 staging");
                    None
                }
            }
        } else {
            None
        };

        info!(
            "GPU presenter ready: adapter='{}' backend={} present={} hal_nv12={}",
            adapter_name, backend_name, present_mode_name, supports_hal_nv12
        );

        Ok(Self {
            #[cfg(windows)]
            dx12_interop,
            cached_frame: None,
            offscreen_target: None,
            uniform_buffer,
            sampler,
            nv12_bgl,
            nv12_pipeline,
            yuv420_bgl,
            yuv420_pipeline,
            surface,
            surface_config,
            queue,
            device,
            _instance: instance,
            target_format,
            adapter_name,
            backend_name,
            present_mode_name,
            supports_hal_nv12,
            config,
            frames_presented: 0,
            active_tier: None,
            last_frame_size: None,
        })
    }

    #[cfg(windows)]
    pub fn shared_d3d12_device(&self) -> Option<Arc<dyn SharedD3d12Device>> {
        self.dx12_interop
            .as_ref()
            .map(|d| Arc::new(d.shared_device_handle(&self.device)) as Arc<dyn SharedD3d12Device>)
    }

    pub fn telemetry(&self) -> PresenterTelemetry {
        PresenterTelemetry {
            adapter_name: self.adapter_name.clone(),
            backend_name: self.backend_name.clone(),
            present_mode: self.present_mode_name.clone(),
            active_tier: self.active_tier,
            frames_presented: self.frames_presented,
            last_frame_size: self.last_frame_size,
        }
    }

    pub fn present_frame(&mut self, frame: DecodedFrame) -> Result<(), RenderError> {
        let frame_w = frame.width.max(1);
        let frame_h = frame.height.max(1);
        let full_range = matches!(frame.color_range, ColorRange::Full);
        let bt709 = matches!(frame.color_matrix, ColorMatrix::Bt709);

        let (tex_w, tex_h, use_nv12_pipeline) = match frame.payload {
            FramePayload::D3d11Texture(_) => {
                return Err(RenderError::Present(
                    "D3d11Texture payload requires native D3D11 presenter".to_owned(),
                ));
            }
            #[cfg(windows)]
            FramePayload::D3d12Texture(handle) => {
                let Some(interop) = self.dx12_interop.as_mut() else {
                    return Err(RenderError::Present(
                        "received D3d12Texture frame without Dx12Interoperator".to_owned(),
                    ));
                };
                if !self.supports_hal_nv12 {
                    return Err(RenderError::Present(
                        "adapter lacks TEXTURE_FORMAT_NV12 for D3d12Texture".to_owned(),
                    ));
                }
                let tw = frame_w.next_multiple_of(2);
                let th = frame_h.next_multiple_of(2);
                let new_tex = interop
                    .ensure_nv12_texture(&self.device, tw, th)
                    .map_err(RenderError::Present)?;
                if let Some(tex) = new_tex {
                    let y_view = tex.create_view(&wgpu::TextureViewDescriptor {
                        label: Some("nv12-y-plane"),
                        format: Some(wgpu::TextureFormat::R8Unorm),
                        aspect: wgpu::TextureAspect::Plane0,
                        ..Default::default()
                    });
                    let uv_view = tex.create_view(&wgpu::TextureViewDescriptor {
                        label: Some("nv12-uv-plane"),
                        format: Some(wgpu::TextureFormat::Rg8Unorm),
                        aspect: wgpu::TextureAspect::Plane1,
                        ..Default::default()
                    });
                    let bg = build_nv12_bind_group(
                        &self.device,
                        &self.nv12_bgl,
                        &y_view,
                        &uv_view,
                        &self.sampler,
                        &self.uniform_buffer,
                    );
                    self.cached_frame = Some(CachedGpuFrame::Dx12HalNv12 {
                        tex_w: tw,
                        tex_h: th,
                        _texture: tex,
                        bind_group: bg,
                    });
                }
                interop
                    .copy_d3d12va_frame(handle)
                    .map_err(RenderError::Present)?;
                self.active_tier = Some(RenderTier::Tier1bDx12IntraGpuNv12);
                (tw, th, true)
            }
            #[cfg(not(windows))]
            FramePayload::D3d12Texture(_) => {
                return Err(RenderError::Present(
                    "D3d12Texture unsupported on non-Windows host".to_owned(),
                ));
            }
            FramePayload::Nv12Planar {
                ref y,
                ref uv,
                y_stride,
                uv_stride,
            } => {
                let tw = frame_w.next_multiple_of(2);
                let th = frame_h.next_multiple_of(2);
                let needs_alloc = !matches!(
                    self.cached_frame,
                    Some(CachedGpuFrame::Nv12Split { tex_w, tex_h, .. }) if tex_w == tw && tex_h == th
                );
                if needs_alloc {
                    let y_tex = create_plane_texture(
                        &self.device,
                        "nv12-split-y",
                        tw,
                        th,
                        wgpu::TextureFormat::R8Unorm,
                    );
                    let uv_tex = create_plane_texture(
                        &self.device,
                        "nv12-split-uv",
                        (tw / 2).max(1),
                        (th / 2).max(1),
                        wgpu::TextureFormat::Rg8Unorm,
                    );
                    let y_view = y_tex.create_view(&Default::default());
                    let uv_view = uv_tex.create_view(&Default::default());
                    let bg = build_nv12_bind_group(
                        &self.device,
                        &self.nv12_bgl,
                        &y_view,
                        &uv_view,
                        &self.sampler,
                        &self.uniform_buffer,
                    );
                    self.cached_frame = Some(CachedGpuFrame::Nv12Split {
                        tex_w: tw,
                        tex_h: th,
                        y_tex,
                        uv_tex,
                        bind_group: bg,
                    });
                }
                if let Some(CachedGpuFrame::Nv12Split { y_tex, uv_tex, .. }) =
                    self.cached_frame.as_ref()
                {
                    upload_plane(&self.queue, y_tex, y, y_stride as u32, frame_w, frame_h);
                    upload_plane(
                        &self.queue,
                        uv_tex,
                        uv,
                        uv_stride as u32,
                        frame_w.div_ceil(2),
                        frame_h.div_ceil(2),
                    );
                }
                self.active_tier = Some(RenderTier::Tier2StagingNv12);
                (tw, th, true)
            }
            FramePayload::Yuv420Planar {
                ref y,
                ref u,
                ref v,
                y_stride,
                u_stride,
                v_stride,
            } => {
                let tw = frame_w.next_multiple_of(2);
                let th = frame_h.next_multiple_of(2);
                let cw = (tw / 2).max(1);
                let ch = (th / 2).max(1);
                let needs_alloc = !matches!(
                    self.cached_frame,
                    Some(CachedGpuFrame::Yuv420Split { tex_w, tex_h, .. }) if tex_w == tw && tex_h == th
                );
                if needs_alloc {
                    let y_tex = create_plane_texture(
                        &self.device,
                        "yuv420-y",
                        tw,
                        th,
                        wgpu::TextureFormat::R8Unorm,
                    );
                    let u_tex = create_plane_texture(
                        &self.device,
                        "yuv420-u",
                        cw,
                        ch,
                        wgpu::TextureFormat::R8Unorm,
                    );
                    let v_tex = create_plane_texture(
                        &self.device,
                        "yuv420-v",
                        cw,
                        ch,
                        wgpu::TextureFormat::R8Unorm,
                    );
                    let y_view = y_tex.create_view(&Default::default());
                    let u_view = u_tex.create_view(&Default::default());
                    let v_view = v_tex.create_view(&Default::default());
                    let bg = build_yuv420_bind_group(
                        &self.device,
                        &self.yuv420_bgl,
                        &y_view,
                        &u_view,
                        &v_view,
                        &self.sampler,
                        &self.uniform_buffer,
                    );
                    self.cached_frame = Some(CachedGpuFrame::Yuv420Split {
                        tex_w: tw,
                        tex_h: th,
                        y_tex,
                        u_tex,
                        v_tex,
                        bind_group: bg,
                    });
                }
                if let Some(CachedGpuFrame::Yuv420Split {
                    y_tex,
                    u_tex,
                    v_tex,
                    ..
                }) = self.cached_frame.as_ref()
                {
                    let real_cw = frame_w.div_ceil(2);
                    let real_ch = frame_h.div_ceil(2);
                    upload_plane(&self.queue, y_tex, y, y_stride as u32, frame_w, frame_h);
                    upload_plane(&self.queue, u_tex, u, u_stride as u32, real_cw, real_ch);
                    upload_plane(&self.queue, v_tex, v, v_stride as u32, real_cw, real_ch);
                }
                self.active_tier = Some(RenderTier::Tier3SwYuv420p);
                (tw, th, false)
            }
        };

        self.last_frame_size = Some((frame_w, frame_h));
        self.render_cached(
            frame_w,
            frame_h,
            tex_w,
            tex_h,
            full_range,
            bt709,
            use_nv12_pipeline,
        )
    }

    pub(crate) fn set_display_orientation(&mut self, orientation: DisplayOrientation) {
        self.config.orientation = orientation;
    }

    pub fn redraw_last(&mut self) -> Result<(), RenderError> {
        let Some((fw, fh)) = self.last_frame_size else {
            return Ok(());
        };
        let (tw, th, use_nv12) = match self.cached_frame {
            Some(CachedGpuFrame::Dx12HalNv12 { tex_w, tex_h, .. }) => (tex_w, tex_h, true),
            Some(CachedGpuFrame::Nv12Split { tex_w, tex_h, .. }) => (tex_w, tex_h, true),
            Some(CachedGpuFrame::Yuv420Split { tex_w, tex_h, .. }) => (tex_w, tex_h, false),
            None => return Ok(()),
        };
        self.render_cached(fw, fh, tw, th, false, fw.max(fh) >= 720, use_nv12)
    }

    #[allow(clippy::too_many_arguments)]
    fn render_cached(
        &mut self,
        frame_w: u32,
        frame_h: u32,
        tex_w: u32,
        tex_h: u32,
        full_range: bool,
        bt709: bool,
        use_nv12_pipeline: bool,
    ) -> Result<(), RenderError> {
        let (surf_w, surf_h) = if let Some(cfg) = self.surface_config.as_ref() {
            (cfg.width, cfg.height)
        } else if let Some((w, h, _, _)) = self.offscreen_target.as_ref() {
            (*w, *h)
        } else {
            return Ok(());
        };

        if surf_w == 0 || surf_h == 0 {
            // Window is minimized; skip drawing cleanly until restored.
            return Ok(());
        }

        let xform = self.config.orientation.viewport(
            (surf_w, surf_h),
            (frame_w, frame_h),
            (tex_w, tex_h),
            self.config.fit,
        );
        let uniform_bytes = encode_uniforms(xform, full_range, bt709, self.config.orientation);
        self.queue
            .write_buffer(&self.uniform_buffer, 0, &uniform_bytes);

        enum FrameTarget {
            Surface(wgpu::SurfaceTexture),
            Offscreen,
        }

        let target = if let Some(surface) = self.surface.as_ref() {
            match surface.get_current_texture() {
                Ok(tex) => FrameTarget::Surface(tex),
                Err(wgpu::SurfaceError::Lost | wgpu::SurfaceError::Outdated) => {
                    if let Some(cfg) = self.surface_config.as_ref() {
                        surface.configure(&self.device, cfg);
                    }
                    return Ok(());
                }
                Err(wgpu::SurfaceError::Timeout) => {
                    debug!("wgpu surface acquire timeout; skipping stale frame");
                    return Ok(());
                }
                Err(wgpu::SurfaceError::OutOfMemory) => {
                    return Err(RenderError::Present("GPU surface out of memory".to_owned()));
                }
                Err(wgpu::SurfaceError::Other) => {
                    return Err(RenderError::Present(
                        "wgpu surface acquisition error".to_owned(),
                    ));
                }
            }
        } else {
            FrameTarget::Offscreen
        };

        let surface_view = match &target {
            FrameTarget::Surface(tex) => Some(
                tex.texture
                    .create_view(&wgpu::TextureViewDescriptor::default()),
            ),
            FrameTarget::Offscreen => None,
        };
        let target_view = match (&surface_view, &self.offscreen_target) {
            (Some(v), _) => v,
            (None, Some((_, _, _, v))) => v,
            (None, None) => return Ok(()),
        };

        let rgba = if self.target_format.is_srgb() {
            srgb_bytes_to_linear_rgba(self.config.background_rgb)
        } else {
            let [r, g, b] = self.config.background_rgb;
            [
                f64::from(r) / 255.0,
                f64::from(g) / 255.0,
                f64::from(b) / 255.0,
                1.0,
            ]
        };
        let clear = wgpu::Color {
            r: rgba[0],
            g: rgba[1],
            b: rgba[2],
            a: rgba[3],
        };

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("miravryn-render-encoder"),
            });

        {
            let mut rpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("miravryn-video-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(clear),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                occlusion_query_set: None,
                timestamp_writes: None,
            });

            if let Some(cached) = self.cached_frame.as_ref() {
                if use_nv12_pipeline {
                    rpass.set_pipeline(&self.nv12_pipeline);
                    match cached {
                        CachedGpuFrame::Dx12HalNv12 { bind_group, .. }
                        | CachedGpuFrame::Nv12Split { bind_group, .. } => {
                            rpass.set_bind_group(0, bind_group, &[]);
                        }
                        CachedGpuFrame::Yuv420Split { .. } => {}
                    }
                } else {
                    rpass.set_pipeline(&self.yuv420_pipeline);
                    if let CachedGpuFrame::Yuv420Split { bind_group, .. } = cached {
                        rpass.set_bind_group(0, bind_group, &[]);
                    }
                }
                rpass.draw(0..6, 0..1);
            }
        }

        self.queue.submit(Some(encoder.finish()));

        #[cfg(windows)]
        if let Some(interop) = self.dx12_interop.as_mut()
            && matches!(self.cached_frame, Some(CachedGpuFrame::Dx12HalNv12 { .. }))
        {
            interop.mark_drawn_by_wgpu();
        }

        if let FrameTarget::Surface(surf_tex) = target {
            surf_tex.present();
        }
        self.frames_presented += 1;
        Ok(())
    }
}

impl VideoSurfacePresenter for WgpuPresenter {
    fn reconfigure(&mut self, width: u32, height: u32) -> Result<(), RenderError> {
        if width == 0 || height == 0 {
            if let Some(cfg) = self.surface_config.as_mut() {
                cfg.width = 0;
                cfg.height = 0;
            }
            return Ok(());
        }

        if let (Some(surface), Some(cfg)) = (self.surface.as_ref(), self.surface_config.as_mut()) {
            cfg.width = width;
            cfg.height = height;
            surface.configure(&self.device, cfg);
        } else {
            let tex = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("miravryn-headless-target"),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: self.target_format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
            self.offscreen_target = Some((width, height, tex, view));
        }
        Ok(())
    }

    fn set_render_fit(&mut self, fit: RenderFit) {
        self.config.fit = fit;
    }
}

impl Drop for WgpuPresenter {
    fn drop(&mut self) {
        self.cached_frame = None;
        self.offscreen_target = None;
        let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
        #[cfg(windows)]
        if let Some(mut interop) = self.dx12_interop.take() {
            interop.wait_and_release_in_flight();
            drop(interop);
        }
        self.surface = None;
    }
}

fn pick_best_adapter(
    instance: &wgpu::Instance,
    backends: wgpu::Backends,
    surface: Option<&wgpu::Surface<'_>>,
) -> Result<wgpu::Adapter, RenderError> {
    let adapters = instance.enumerate_adapters(backends);
    let mut best: Option<(i32, wgpu::Adapter)> = None;

    for adapter in adapters {
        if let Some(surf) = surface
            && !adapter.is_surface_supported(surf)
        {
            continue;
        }
        let info = adapter.get_info();
        let lower_name = info.name.to_ascii_lowercase();
        let mut score = match info.device_type {
            wgpu::DeviceType::DiscreteGpu => 1000,
            wgpu::DeviceType::IntegratedGpu => 900,
            wgpu::DeviceType::Other => 400,
            wgpu::DeviceType::VirtualGpu => 100,
            wgpu::DeviceType::Cpu => 10,
        };
        if info.backend == wgpu::Backend::Dx12 {
            score += 200;
        }
        if adapter
            .features()
            .contains(wgpu::Features::TEXTURE_FORMAT_NV12)
        {
            score += 100;
        }
        if lower_name.contains("mumu")
            || lower_name.contains("microsoft basic")
            || lower_name.contains("warp")
        {
            score -= 800;
        }
        if best.as_ref().is_none_or(|(best_s, _)| score > *best_s) {
            best = Some((score, adapter));
        }
    }

    best.map(|(_, a)| a).ok_or_else(|| {
        RenderError::BackendInit(
            "no compatible GPU adapter found for Miravryn presenter".to_owned(),
        )
    })
}

fn create_plane_texture(
    device: &wgpu::Device,
    label: &str,
    width: u32,
    height: u32,
    format: wgpu::TextureFormat,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: width.max(1),
            height: height.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    })
}

fn upload_plane(
    queue: &wgpu::Queue,
    tex: &wgpu::Texture,
    data: &[u8],
    bytes_per_row: u32,
    width: u32,
    height: u32,
) {
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        data,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(bytes_per_row),
            rows_per_image: Some(height),
        },
        wgpu::Extent3d {
            width: width.max(1),
            height: height.max(1),
            depth_or_array_layers: 1,
        },
    );
}

fn encode_uniforms(
    xform: ViewportTransform,
    full_range: bool,
    bt709: bool,
    orientation: DisplayOrientation,
) -> [u8; 32] {
    let mut out = [0u8; 32];
    out[0..4].copy_from_slice(&xform.ndc_scale_x.to_le_bytes());
    out[4..8].copy_from_slice(&xform.ndc_scale_y.to_le_bytes());
    out[8..12].copy_from_slice(&xform.uv_max_x.to_le_bytes());
    out[12..16].copy_from_slice(&xform.uv_max_y.to_le_bytes());
    out[16..20].copy_from_slice(&u32::from(full_range).to_le_bytes());
    out[20..24].copy_from_slice(&u32::from(bt709).to_le_bytes());
    out[24..28].copy_from_slice(&orientation.bits().to_le_bytes());
    out
}

fn uniform_bgl_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: NonZeroU64::new(32),
        },
        count: None,
    }
}

fn tex2d_bgl_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

fn sampler_bgl_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
        count: None,
    }
}

fn build_nv12_pipeline(
    device: &wgpu::Device,
    target_format: wgpu::TextureFormat,
) -> (wgpu::BindGroupLayout, wgpu::RenderPipeline) {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("miravryn-nv12-shader"),
        source: wgpu::ShaderSource::Wgsl(include_str!("shaders/nv12.wgsl").into()),
    });
    let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("miravryn-nv12-bgl"),
        entries: &[
            tex2d_bgl_entry(0),
            tex2d_bgl_entry(1),
            sampler_bgl_entry(2),
            uniform_bgl_entry(3),
        ],
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("miravryn-nv12-pipeline-layout"),
        bind_group_layouts: &[&bgl],
        push_constant_ranges: &[],
    });
    let pipeline = build_quad_pipeline(
        device,
        &layout,
        &shader,
        target_format,
        "miravryn-nv12-pipeline",
    );
    (bgl, pipeline)
}

fn build_yuv420_pipeline(
    device: &wgpu::Device,
    target_format: wgpu::TextureFormat,
) -> (wgpu::BindGroupLayout, wgpu::RenderPipeline) {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("miravryn-yuv420p-shader"),
        source: wgpu::ShaderSource::Wgsl(include_str!("shaders/yuv420p.wgsl").into()),
    });
    let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("miravryn-yuv420p-bgl"),
        entries: &[
            tex2d_bgl_entry(0),
            tex2d_bgl_entry(1),
            tex2d_bgl_entry(2),
            sampler_bgl_entry(3),
            uniform_bgl_entry(4),
        ],
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("miravryn-yuv420p-pipeline-layout"),
        bind_group_layouts: &[&bgl],
        push_constant_ranges: &[],
    });
    let pipeline = build_quad_pipeline(
        device,
        &layout,
        &shader,
        target_format,
        "miravryn-yuv420p-pipeline",
    );
    (bgl, pipeline)
}

fn build_quad_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    target_format: wgpu::TextureFormat,
    label: &str,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_main"),
            buffers: &[],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some("fs_main"),
            targets: &[Some(wgpu::ColorTargetState {
                format: target_format,
                blend: Some(wgpu::BlendState::REPLACE),
                write_mask: wgpu::ColorWrites::ALL,
            })],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        }),
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        multiview: None,
        cache: None,
    })
}

fn build_nv12_bind_group(
    device: &wgpu::Device,
    bgl: &wgpu::BindGroupLayout,
    y_view: &wgpu::TextureView,
    uv_view: &wgpu::TextureView,
    sampler: &wgpu::Sampler,
    uniform_buf: &wgpu::Buffer,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("miravryn-nv12-bg"),
        layout: bgl,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(y_view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(uv_view),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: uniform_buf.as_entire_binding(),
            },
        ],
    })
}

fn build_yuv420_bind_group(
    device: &wgpu::Device,
    bgl: &wgpu::BindGroupLayout,
    y_view: &wgpu::TextureView,
    u_view: &wgpu::TextureView,
    v_view: &wgpu::TextureView,
    sampler: &wgpu::Sampler,
    uniform_buf: &wgpu::Buffer,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("miravryn-yuv420p-bg"),
        layout: bgl,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(y_view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(u_view),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::TextureView(v_view),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
            wgpu::BindGroupEntry {
                binding: 4,
                resource: uniform_buf.as_entire_binding(),
            },
        ],
    })
}
