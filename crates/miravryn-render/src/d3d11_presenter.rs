#![cfg(windows)]

use std::ffi::c_void;
use std::mem::ManuallyDrop;
use std::ptr;
use std::sync::Arc;

use miravryn_media::{ColorMatrix, ColorRange, DecodedFrame, FramePayload, SharedD3d11Device};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use tracing::info;
use windows::Win32::Foundation::{BOOL, HMODULE, HWND};
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1,
    D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST, D3D11_SRV_DIMENSION_TEXTURE2D, ID3DBlob,
};
use windows::Win32::Graphics::Direct3D10::ID3D10Multithread;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_CONSTANT_BUFFER, D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE,
    D3D11_COMPARISON_NEVER, D3D11_CPU_ACCESS_WRITE, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
    D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_CULL_NONE, D3D11_FILL_SOLID,
    D3D11_FILTER_MIN_MAG_MIP_LINEAR, D3D11_FILTER_MIN_MAG_MIP_POINT, D3D11_MAP_WRITE_DISCARD,
    D3D11_MAPPED_SUBRESOURCE, D3D11_RASTERIZER_DESC, D3D11_RESOURCE_MISC_FLAG, D3D11_SDK_VERSION,
    D3D11_SHADER_RESOURCE_VIEW_DESC, D3D11_SHADER_RESOURCE_VIEW_DESC_0, D3D11_SUBRESOURCE_DATA,
    D3D11_TEX2D_SRV, D3D11_TEXTURE_ADDRESS_CLAMP, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT,
    D3D11_USAGE_DYNAMIC, D3D11_VIEWPORT, D3D11CreateDevice, ID3D11Buffer, ID3D11Device,
    ID3D11DeviceContext, ID3D11PixelShader, ID3D11RasterizerState, ID3D11RenderTargetView,
    ID3D11Resource, ID3D11SamplerState, ID3D11ShaderResourceView, ID3D11Texture2D,
    ID3D11VertexShader,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_UNSPECIFIED, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_NV12,
    DXGI_FORMAT_R8_UNORM, DXGI_FORMAT_R8G8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_RESET, DXGI_ERROR_WAS_STILL_DRAWING,
    DXGI_FEATURE_PRESENT_ALLOW_TEARING, DXGI_MWA_NO_ALT_ENTER, DXGI_PRESENT,
    DXGI_PRESENT_ALLOW_TEARING, DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_CHAIN_FLAG,
    DXGI_SWAP_CHAIN_FLAG_ALLOW_TEARING, DXGI_SWAP_EFFECT_FLIP_DISCARD,
    DXGI_USAGE_RENDER_TARGET_OUTPUT, IDXGIAdapter1, IDXGIDevice, IDXGIFactory2, IDXGIFactory5,
    IDXGISwapChain1,
};
use windows::core::{Interface, PCSTR};

use crate::layout::{DisplayOrientation, RenderFit};
use crate::wgpu_presenter::{PresenterConfig, PresenterTelemetry, RenderTier};
use crate::{RenderError, VideoSurfacePresenter};

const VIDEO_VS_HLSL: &str = r#"
cbuffer FrameUniforms : register(b0) {
    float ndc_scale_x;
    float ndc_scale_y;
    float uv_max_x;
    float uv_max_y;
    uint full_range;
    uint bt709;
    uint orientation;
    uint pad1;
};

struct VsOut {
    float4 pos : SV_POSITION;
    float2 uv  : TEXCOORD0;
};

VsOut vs_main(uint idx : SV_VertexID) {
    static const float2 corners[6] = {
        float2(-1.0,  1.0),
        float2(-1.0, -1.0),
        float2( 1.0, -1.0),
        float2(-1.0,  1.0),
        float2( 1.0, -1.0),
        float2( 1.0,  1.0),
    };
    static const float2 uvs[6] = {
        float2(0.0, 0.0),
        float2(0.0, 1.0),
        float2(1.0, 1.0),
        float2(0.0, 0.0),
        float2(1.0, 1.0),
        float2(1.0, 0.0),
    };
    VsOut o;
    float2 p = corners[idx];
    float2 u = uvs[idx];
    o.pos = float4(p.x * ndc_scale_x, p.y * ndc_scale_y, 0.0, 1.0);
    switch (orientation & 3u) {
        case 1u: u = float2(u.y, 1.0 - u.x); break;
        case 2u: u = 1.0 - u; break;
        case 3u: u = float2(1.0 - u.y, u.x); break;
    }
    if ((orientation & 4u) != 0u) {
        u.x = 1.0 - u.x;
    }
    o.uv = float2(u.x * uv_max_x, u.y * uv_max_y);
    return o;
}
"#;

const NV12_PS_HLSL: &str = r#"
cbuffer FrameUniforms : register(b0) {
    float ndc_scale_x;
    float ndc_scale_y;
    float uv_max_x;
    float uv_max_y;
    uint full_range;
    uint bt709;
    uint orientation;
    uint pad1;
};

Texture2D<float>  y_tex  : register(t0);
Texture2D<float2> uv_tex : register(t1);
SamplerState      samp   : register(s0);

struct PsIn {
    float4 pos : SV_POSITION;
    float2 uv  : TEXCOORD0;
};

float4 ps_main(PsIn inp) : SV_TARGET {
    float y_raw = y_tex.Sample(samp, inp.uv);
    float2 uv_raw = uv_tex.Sample(samp, inp.uv);

    float y_val, u_val, v_val;
    if (full_range != 0u) {
        y_val = y_raw;
        u_val = uv_raw.x - (128.0 / 255.0);
        v_val = uv_raw.y - (128.0 / 255.0);
    } else {
        y_val = (y_raw - (16.0 / 255.0)) * (255.0 / 219.0);
        u_val = (uv_raw.x - (128.0 / 255.0)) * (255.0 / 224.0);
        v_val = (uv_raw.y - (128.0 / 255.0)) * (255.0 / 224.0);
    }

    float r, g, b;
    if (bt709 != 0u) {
        r = y_val + 1.5748 * v_val;
        g = y_val - 0.187324 * u_val - 0.468124 * v_val;
        b = y_val + 1.8556 * u_val;
    } else {
        r = y_val + 1.402 * v_val;
        g = y_val - 0.344136 * u_val - 0.714136 * v_val;
        b = y_val + 1.772 * u_val;
    }
    return float4(saturate(float3(r, g, b)), 1.0);
}
"#;

const YUV420_PS_HLSL: &str = r#"
cbuffer FrameUniforms : register(b0) {
    float ndc_scale_x;
    float ndc_scale_y;
    float uv_max_x;
    float uv_max_y;
    uint full_range;
    uint bt709;
    uint orientation;
    uint pad1;
};

Texture2D<float> y_tex : register(t0);
Texture2D<float> u_tex : register(t1);
Texture2D<float> v_tex : register(t2);
SamplerState     samp  : register(s0);

struct PsIn {
    float4 pos : SV_POSITION;
    float2 uv  : TEXCOORD0;
};

float4 ps_main(PsIn inp) : SV_TARGET {
    float y_raw = y_tex.Sample(samp, inp.uv);
    float u_raw = u_tex.Sample(samp, inp.uv);
    float v_raw = v_tex.Sample(samp, inp.uv);

    float y_val, u_val, v_val;
    if (full_range != 0u) {
        y_val = y_raw;
        u_val = u_raw - (128.0 / 255.0);
        v_val = v_raw - (128.0 / 255.0);
    } else {
        y_val = (y_raw - (16.0 / 255.0)) * (255.0 / 219.0);
        u_val = (u_raw - (128.0 / 255.0)) * (255.0 / 224.0);
        v_val = (v_raw - (128.0 / 255.0)) * (255.0 / 224.0);
    }

    float r, g, b;
    if (bt709 != 0u) {
        r = y_val + 1.5748 * v_val;
        g = y_val - 0.187324 * u_val - 0.468124 * v_val;
        b = y_val + 1.8556 * u_val;
    } else {
        r = y_val + 1.402 * v_val;
        g = y_val - 0.344136 * u_val - 0.714136 * v_val;
        b = y_val + 1.772 * u_val;
    }
    return float4(saturate(float3(r, g, b)), 1.0);
}
"#;

#[repr(C)]
#[derive(Clone, Copy)]
struct D3d11Uniforms {
    ndc_scale_x: f32,
    ndc_scale_y: f32,
    uv_max_x: f32,
    uv_max_y: f32,
    full_range: u32,
    bt709: u32,
    orientation: u32,
    pad1: u32,
}

/// Shared COM handle lending a multithread-protected `ID3D11Device*` to FFmpeg `AV_HWDEVICE_TYPE_D3D11VA`.
#[derive(Debug, Clone)]
pub struct D3d11SharedDeviceHandle {
    device: ID3D11Device,
}

// SAFETY: `ID3D11Device` is COM reference-counted and `SetMultithreadProtected(TRUE)` is enabled
// on creation before sharing with the FFmpeg decoder thread.
unsafe impl Send for D3d11SharedDeviceHandle {}
unsafe impl Sync for D3d11SharedDeviceHandle {}

impl SharedD3d11Device for D3d11SharedDeviceHandle {
    unsafe fn clone_device_addref_raw(&self) -> *mut c_void {
        Interface::into_raw(self.device.clone())
    }
}

enum CachedD3d11Source {
    /// Tier 1B: One persistent `DXGI_FORMAT_NV12` `D3D11_USAGE_DEFAULT` texture populated via
    /// GPU-only `CopySubresourceRegion`, bound via native `R8_UNORM` + `R8G8_UNORM` SRVs.
    Nv12Default {
        tex_w: u32,
        tex_h: u32,
        texture: ID3D11Texture2D,
        y_srv: ID3D11ShaderResourceView,
        uv_srv: ID3D11ShaderResourceView,
    },
    /// Tier 2: Reused dynamic `R8_UNORM` + `R8G8_UNORM` textures updated via `Map(WRITE_DISCARD)`.
    Nv12Dynamic {
        tex_w: u32,
        tex_h: u32,
        y_tex: ID3D11Texture2D,
        uv_tex: ID3D11Texture2D,
        y_srv: ID3D11ShaderResourceView,
        uv_srv: ID3D11ShaderResourceView,
    },
    /// Tier 3: Reused dynamic `R8_UNORM` ×3 textures updated via `Map(WRITE_DISCARD)`.
    Yuv420Dynamic {
        tex_w: u32,
        tex_h: u32,
        y_tex: ID3D11Texture2D,
        u_tex: ID3D11Texture2D,
        v_tex: ID3D11Texture2D,
        y_srv: ID3D11ShaderResourceView,
        u_srv: ID3D11ShaderResourceView,
        v_srv: ID3D11ShaderResourceView,
    },
}

/// Native Windows Direct3D 11 presenter supporting `CopySubresourceRegion` Tier 1B zero-CPU-readback
/// directly from shared `ID3D11Device` D3D11VA video decoder arrays (`FlipDiscard` swapchain).
pub struct D3d11Presenter {
    cached: Option<CachedD3d11Source>,
    rtv: Option<ID3D11RenderTargetView>,
    _offscreen_tex: Option<ID3D11Texture2D>,
    swap_chain: Option<IDXGISwapChain1>,
    rasterizer: ID3D11RasterizerState,
    sampler: ID3D11SamplerState,
    uniform_cb: ID3D11Buffer,
    vs: ID3D11VertexShader,
    nv12_ps: ID3D11PixelShader,
    yuv420_ps: ID3D11PixelShader,
    context: ID3D11DeviceContext,
    device: ID3D11Device,
    supports_tearing: bool,
    surface_w: u32,
    surface_h: u32,
    adapter_name: String,
    present_mode_name: String,
    config: PresenterConfig,
    frames_presented: u64,
    active_tier: Option<RenderTier>,
    last_frame_size: Option<(u32, u32)>,
    last_color: (bool, bool),
}

// SAFETY: `D3d11Presenter` stays on the main window/event thread; only its shared `ID3D11Device`
// handle (`D3d11SharedDeviceHandle`) crosses to the decoder thread with `ID3D10Multithread`.
unsafe impl Send for D3d11Presenter {}

impl std::fmt::Debug for D3d11Presenter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("D3d11Presenter")
            .field("adapter_name", &self.adapter_name)
            .field("present_mode", &self.present_mode_name)
            .field("active_tier", &self.active_tier)
            .field("frames_presented", &self.frames_presented)
            .finish()
    }
}

impl D3d11Presenter {
    pub fn new_windowed(
        window: Arc<winit::window::Window>,
        width: u32,
        height: u32,
        config: PresenterConfig,
    ) -> Result<Self, RenderError> {
        let hwnd = extract_hwnd(&window)?;
        Self::init_internal(Some(hwnd), width.max(1), height.max(1), config)
    }

    pub fn new_headless(
        width: u32,
        height: u32,
        config: PresenterConfig,
    ) -> Result<Self, RenderError> {
        Self::init_internal(None, width.max(1), height.max(1), config)
    }

    fn init_internal(
        hwnd: Option<HWND>,
        width: u32,
        height: u32,
        config: PresenterConfig,
    ) -> Result<Self, RenderError> {
        let flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT;
        let levels = [D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0];
        let mut dev_opt: Option<ID3D11Device> = None;
        let mut ctx_opt: Option<ID3D11DeviceContext> = None;

        // SAFETY: Standard Direct3D 11 hardware device creation with video decoder support.
        let create_res = unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                flags,
                Some(&levels),
                D3D11_SDK_VERSION,
                Some(&mut dev_opt),
                None,
                Some(&mut ctx_opt),
            )
        };
        if create_res.is_err() {
            let fallback_levels = [D3D_FEATURE_LEVEL_11_0];
            unsafe {
                D3D11CreateDevice(
                    None,
                    D3D_DRIVER_TYPE_HARDWARE,
                    HMODULE::default(),
                    flags,
                    Some(&fallback_levels),
                    D3D11_SDK_VERSION,
                    Some(&mut dev_opt),
                    None,
                    Some(&mut ctx_opt),
                )
            }
            .map_err(|e| RenderError::BackendInit(format!("D3D11CreateDevice failed: {e}")))?;
        }

        let device = dev_opt.ok_or_else(|| {
            RenderError::BackendInit("D3D11CreateDevice returned None".to_owned())
        })?;
        let context = ctx_opt.ok_or_else(|| {
            RenderError::BackendInit("D3D11CreateDevice returned None context".to_owned())
        })?;

        // Enable multithread protection immediately before sharing with FFmpeg D3D11VA decoder thread.
        let mt: ID3D10Multithread = device
            .cast()
            .map_err(|e| RenderError::BackendInit(format!("ID3D10Multithread cast failed: {e}")))?;
        // SAFETY: Valid COM call on freshly created D3D11 device.
        unsafe {
            let _ = mt.SetMultithreadProtected(true);
        }

        let dxgi_dev: IDXGIDevice = device
            .cast()
            .map_err(|e| RenderError::BackendInit(format!("IDXGIDevice cast failed: {e}")))?;
        // SAFETY: Standard DXGI adapter/factory queries on live device.
        let (adapter_name, factory2, supports_tearing) = unsafe {
            let adapter = dxgi_dev
                .GetAdapter()
                .map_err(|e| RenderError::BackendInit(format!("GetAdapter failed: {e}")))?;
            let adapter1: IDXGIAdapter1 = adapter
                .cast()
                .map_err(|e| RenderError::BackendInit(format!("IDXGIAdapter1 failed: {e}")))?;
            let desc = adapter1
                .GetDesc1()
                .map_err(|e| RenderError::BackendInit(format!("GetDesc1 failed: {e}")))?;
            let name_len = desc
                .Description
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(desc.Description.len());
            let name = String::from_utf16_lossy(&desc.Description[..name_len]);
            let factory: IDXGIFactory2 = adapter.GetParent().map_err(|e| {
                RenderError::BackendInit(format!("GetParent(IDXGIFactory2) failed: {e}"))
            })?;
            let mut allow_tearing: BOOL = BOOL(0);
            if let Ok(f5) = factory.cast::<IDXGIFactory5>() {
                let _ = f5.CheckFeatureSupport(
                    DXGI_FEATURE_PRESENT_ALLOW_TEARING,
                    ptr::addr_of_mut!(allow_tearing).cast(),
                    std::mem::size_of::<BOOL>() as u32,
                );
            }
            (name, factory, allow_tearing.as_bool())
        };

        let vs_blob = compile_hlsl(VIDEO_VS_HLSL, "vs_main", "vs_4_0")?;
        let nv12_blob = compile_hlsl(NV12_PS_HLSL, "ps_main", "ps_4_0")?;
        let yuv_blob = compile_hlsl(YUV420_PS_HLSL, "ps_main", "ps_4_0")?;

        let (vs, nv12_ps, yuv420_ps, uniform_cb, sampler, rasterizer) = unsafe {
            let vs_bytes = std::slice::from_raw_parts(
                vs_blob.GetBufferPointer().cast::<u8>(),
                vs_blob.GetBufferSize(),
            );
            let nv12_bytes = std::slice::from_raw_parts(
                nv12_blob.GetBufferPointer().cast::<u8>(),
                nv12_blob.GetBufferSize(),
            );
            let yuv_bytes = std::slice::from_raw_parts(
                yuv_blob.GetBufferPointer().cast::<u8>(),
                yuv_blob.GetBufferSize(),
            );
            let mut vs: Option<ID3D11VertexShader> = None;
            device
                .CreateVertexShader(vs_bytes, None, Some(&mut vs))
                .map_err(|e| RenderError::BackendInit(format!("CreateVertexShader failed: {e}")))?;
            let mut nv12_ps: Option<ID3D11PixelShader> = None;
            device
                .CreatePixelShader(nv12_bytes, None, Some(&mut nv12_ps))
                .map_err(|e| {
                    RenderError::BackendInit(format!("CreatePixelShader NV12 failed: {e}"))
                })?;
            let mut yuv_ps: Option<ID3D11PixelShader> = None;
            device
                .CreatePixelShader(yuv_bytes, None, Some(&mut yuv_ps))
                .map_err(|e| {
                    RenderError::BackendInit(format!("CreatePixelShader YUV420 failed: {e}"))
                })?;

            let cb_desc = windows::Win32::Graphics::Direct3D11::D3D11_BUFFER_DESC {
                ByteWidth: std::mem::size_of::<D3d11Uniforms>() as u32,
                Usage: D3D11_USAGE_DYNAMIC,
                BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
                MiscFlags: 0,
                StructureByteStride: 0,
            };
            let mut cb: Option<ID3D11Buffer> = None;
            device
                .CreateBuffer(&cb_desc, None, Some(&mut cb))
                .map_err(|e| {
                    RenderError::BackendInit(format!("CreateBuffer uniform failed: {e}"))
                })?;

            let filter = if config.no_mipmaps {
                D3D11_FILTER_MIN_MAG_MIP_POINT
            } else {
                D3D11_FILTER_MIN_MAG_MIP_LINEAR
            };
            let samp_desc = windows::Win32::Graphics::Direct3D11::D3D11_SAMPLER_DESC {
                Filter: filter,
                AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
                MipLODBias: 0.0,
                MaxAnisotropy: 1,
                ComparisonFunc: D3D11_COMPARISON_NEVER,
                BorderColor: [0.0; 4],
                MinLOD: 0.0,
                MaxLOD: f32::MAX,
            };
            let mut samp: Option<ID3D11SamplerState> = None;
            device
                .CreateSamplerState(&samp_desc, Some(&mut samp))
                .map_err(|e| RenderError::BackendInit(format!("CreateSamplerState failed: {e}")))?;

            let rs_desc = D3D11_RASTERIZER_DESC {
                FillMode: D3D11_FILL_SOLID,
                CullMode: D3D11_CULL_NONE,
                FrontCounterClockwise: BOOL(0),
                DepthBias: 0,
                DepthBiasClamp: 0.0,
                SlopeScaledDepthBias: 0.0,
                DepthClipEnable: BOOL(1),
                ScissorEnable: BOOL(0),
                MultisampleEnable: BOOL(0),
                AntialiasedLineEnable: BOOL(0),
            };
            let mut rs: Option<ID3D11RasterizerState> = None;
            device
                .CreateRasterizerState(&rs_desc, Some(&mut rs))
                .map_err(|e| {
                    RenderError::BackendInit(format!("CreateRasterizerState failed: {e}"))
                })?;

            (
                vs.expect("checked"),
                nv12_ps.expect("checked"),
                yuv_ps.expect("checked"),
                cb.expect("checked"),
                samp.expect("checked"),
                rs.expect("checked"),
            )
        };

        let (swap_chain, present_mode_name) = if let Some(hwnd) = hwnd {
            let sc_flags = if supports_tearing {
                DXGI_SWAP_CHAIN_FLAG_ALLOW_TEARING.0 as u32
            } else {
                0
            };
            let sc_desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: width,
                Height: height,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                Stereo: BOOL(0),
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                Scaling: DXGI_SCALING_STRETCH,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
                AlphaMode: DXGI_ALPHA_MODE_UNSPECIFIED,
                Flags: sc_flags,
            };
            let sc = unsafe {
                let sc = factory2
                    .CreateSwapChainForHwnd(&device, hwnd, &sc_desc, None, None)
                    .map_err(|e| {
                        RenderError::BackendInit(format!("CreateSwapChainForHwnd failed: {e}"))
                    })?;
                let _ = factory2.MakeWindowAssociation(hwnd, DXGI_MWA_NO_ALT_ENTER);
                sc
            };
            let pmode = if supports_tearing {
                "FlipDiscard+AllowTearing"
            } else {
                "FlipDiscard"
            };
            (Some(sc), pmode.to_owned())
        } else {
            (None, "Headless".to_owned())
        };

        let mut presenter = Self {
            cached: None,
            rtv: None,
            _offscreen_tex: None,
            swap_chain,
            rasterizer,
            sampler,
            uniform_cb,
            vs,
            nv12_ps,
            yuv420_ps,
            context,
            device,
            supports_tearing,
            surface_w: width,
            surface_h: height,
            adapter_name,
            present_mode_name,
            config,
            frames_presented: 0,
            active_tier: None,
            last_frame_size: None,
            last_color: (false, true),
        };
        presenter.rebuild_render_target(width, height)?;

        info!(
            "GPU presenter ready: adapter='{}' backend=D3D11 present={} multithread=true",
            presenter.adapter_name, presenter.present_mode_name
        );
        Ok(presenter)
    }

    pub fn shared_d3d11_device(&self) -> Arc<dyn SharedD3d11Device> {
        Arc::new(D3d11SharedDeviceHandle {
            device: self.device.clone(),
        })
    }

    pub fn telemetry(&self) -> PresenterTelemetry {
        PresenterTelemetry {
            adapter_name: self.adapter_name.clone(),
            backend_name: "D3D11".to_owned(),
            present_mode: self.present_mode_name.clone(),
            active_tier: self.active_tier,
            frames_presented: self.frames_presented,
            last_frame_size: self.last_frame_size,
        }
    }

    fn rebuild_render_target(&mut self, width: u32, height: u32) -> Result<(), RenderError> {
        self.rtv = None;
        self._offscreen_tex = None;
        unsafe {
            self.context.OMSetRenderTargets(None, None);
        }

        if let Some(sc) = self.swap_chain.as_ref() {
            let flags = if self.supports_tearing {
                DXGI_SWAP_CHAIN_FLAG_ALLOW_TEARING
            } else {
                DXGI_SWAP_CHAIN_FLAG(0)
            };
            unsafe {
                sc.ResizeBuffers(2, width, height, DXGI_FORMAT_B8G8R8A8_UNORM, flags)
                    .map_err(|e| RenderError::Present(format!("ResizeBuffers failed: {e}")))?;
                let back_buf: ID3D11Texture2D = sc
                    .GetBuffer(0)
                    .map_err(|e| RenderError::Present(format!("GetBuffer(0) failed: {e}")))?;
                let mut rtv: Option<ID3D11RenderTargetView> = None;
                self.device
                    .CreateRenderTargetView(&back_buf, None, Some(&mut rtv))
                    .map_err(|e| {
                        RenderError::Present(format!("CreateRenderTargetView failed: {e}"))
                    })?;
                self.rtv = rtv;
            }
        } else {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: width,
                Height: height,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            };
            unsafe {
                let mut tex: Option<ID3D11Texture2D> = None;
                self.device
                    .CreateTexture2D(&desc, None, Some(&mut tex))
                    .map_err(|e| {
                        RenderError::Present(format!("CreateTexture2D headless RT failed: {e}"))
                    })?;
                let tex = tex.expect("checked");
                let mut rtv: Option<ID3D11RenderTargetView> = None;
                self.device
                    .CreateRenderTargetView(&tex, None, Some(&mut rtv))
                    .map_err(|e| {
                        RenderError::Present(format!("CreateRenderTargetView headless failed: {e}"))
                    })?;
                self._offscreen_tex = Some(tex);
                self.rtv = rtv;
            }
        }
        Ok(())
    }

    pub fn present_frame(&mut self, frame: DecodedFrame) -> Result<(), RenderError> {
        let frame_w = frame.width.max(1);
        let frame_h = frame.height.max(1);
        let full_range = matches!(frame.color_range, ColorRange::Full);
        let bt709 = matches!(frame.color_matrix, ColorMatrix::Bt709);

        let (tex_w, tex_h, use_nv12) = match frame.payload {
            FramePayload::D3d11Texture(lease) => {
                let ptrs = lease.raw_d3d11_info().ok_or_else(|| {
                    RenderError::Present("D3d11Texture frame missing ID3D11Texture2D".to_owned())
                })?;
                // SAFETY: Borrowed `ID3D11Texture2D` kept alive by `lease` across `CopySubresourceRegion`.
                let (surf_w, surf_h) = unsafe {
                    let src_tex = ID3D11Texture2D::from_raw_borrowed(&ptrs.texture_ptr)
                        .ok_or_else(|| {
                            RenderError::Present("invalid source ID3D11Texture2D ptr".to_owned())
                        })?;
                    let mut desc = D3D11_TEXTURE2D_DESC::default();
                    src_tex.GetDesc(&mut desc);
                    (desc.Width.max(1), desc.Height.max(1))
                };
                self.ensure_nv12_default_source(surf_w, surf_h)?;
                if let Some(CachedD3d11Source::Nv12Default { texture, .. }) = self.cached.as_ref() {
                    // SAFETY: Copy decoded slice into our `BIND_SHADER_RESOURCE` NV12 texture on same device.
                    unsafe {
                        let src_res = ID3D11Resource::from_raw_borrowed(&ptrs.texture_ptr)
                            .ok_or_else(|| {
                                RenderError::Present("invalid source ID3D11Resource ptr".to_owned())
                            })?;
                        let dst_res: ID3D11Resource = texture.cast().map_err(|e| {
                            RenderError::Present(format!("ID3D11Resource cast: {e}"))
                        })?;
                        self.context.CopySubresourceRegion(
                            &dst_res,
                            0,
                            0,
                            0,
                            0,
                            src_res,
                            ptrs.array_slice,
                            None,
                        );
                    }
                }
                // Release FFmpeg D3D11 surface slot immediately after queueing intra-GPU copy.
                drop(lease);
                self.active_tier = Some(RenderTier::Tier1bD3d11IntraGpuNv12);
                (surf_w, surf_h, true)
            }
            FramePayload::D3d12Texture(_) => {
                return Err(RenderError::Present(
                    "D3d11Presenter cannot consume D3d12Texture frames (use --render-driver dx12)"
                        .to_owned(),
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
                self.ensure_nv12_dynamic_source(tw, th)?;
                if let Some(CachedD3d11Source::Nv12Dynamic { y_tex, uv_tex, .. }) =
                    self.cached.as_ref()
                {
                    upload_dynamic_plane(&self.context, y_tex, y, y_stride, frame_w, frame_h)?;
                    upload_dynamic_plane(
                        &self.context,
                        uv_tex,
                        uv,
                        uv_stride,
                        (tw / 2) * 2,
                        th / 2,
                    )?;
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
                self.ensure_yuv420_dynamic_source(tw, th)?;
                if let Some(CachedD3d11Source::Yuv420Dynamic {
                    y_tex,
                    u_tex,
                    v_tex,
                    ..
                }) = self.cached.as_ref()
                {
                    let cw = frame_w.div_ceil(2);
                    let ch = frame_h.div_ceil(2);
                    upload_dynamic_plane(&self.context, y_tex, y, y_stride, frame_w, frame_h)?;
                    upload_dynamic_plane(&self.context, u_tex, u, u_stride, cw, ch)?;
                    upload_dynamic_plane(&self.context, v_tex, v, v_stride, cw, ch)?;
                }
                self.active_tier = Some(RenderTier::Tier3SwYuv420p);
                (tw, th, false)
            }
        };

        self.last_frame_size = Some((frame_w, frame_h));
        self.last_color = (full_range, bt709);
        self.render_cached(frame_w, frame_h, tex_w, tex_h, full_range, bt709, use_nv12)
    }

    pub(crate) fn set_display_orientation(&mut self, orientation: DisplayOrientation) {
        self.config.orientation = orientation;
    }

    pub fn redraw_last(&mut self) -> Result<(), RenderError> {
        let Some((fw, fh)) = self.last_frame_size else {
            return Ok(());
        };
        let (tw, th, use_nv12) = match self.cached {
            Some(CachedD3d11Source::Nv12Default { tex_w, tex_h, .. })
            | Some(CachedD3d11Source::Nv12Dynamic { tex_w, tex_h, .. }) => (tex_w, tex_h, true),
            Some(CachedD3d11Source::Yuv420Dynamic { tex_w, tex_h, .. }) => (tex_w, tex_h, false),
            None => return Ok(()),
        };
        let (full_range, bt709) = self.last_color;
        self.render_cached(fw, fh, tw, th, full_range, bt709, use_nv12)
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
        use_nv12: bool,
    ) -> Result<(), RenderError> {
        if self.surface_w == 0 || self.surface_h == 0 {
            return Ok(());
        }
        let Some(rtv) = self.rtv.as_ref() else {
            return Ok(());
        };

        let xform = self.config.orientation.viewport(
            (self.surface_w, self.surface_h),
            (frame_w, frame_h),
            (tex_w, tex_h),
            self.config.fit,
        );
        let uniforms = D3d11Uniforms {
            ndc_scale_x: xform.ndc_scale_x,
            ndc_scale_y: xform.ndc_scale_y,
            uv_max_x: xform.uv_max_x,
            uv_max_y: xform.uv_max_y,
            full_range: u32::from(full_range),
            bt709: u32::from(bt709),
            orientation: self.config.orientation.bits(),
            pad1: 0,
        };

        let [br, bg, bb] = self.config.background_rgb;
        let clear = [
            f32::from(br) / 255.0,
            f32::from(bg) / 255.0,
            f32::from(bb) / 255.0,
            1.0_f32,
        ];

        unsafe {
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            self.context
                .Map(
                    &self.uniform_cb,
                    0,
                    D3D11_MAP_WRITE_DISCARD,
                    0,
                    Some(&mut mapped),
                )
                .map_err(|e| RenderError::Present(format!("Map uniform_cb failed: {e}")))?;
            ptr::copy_nonoverlapping(&uniforms, mapped.pData.cast::<D3d11Uniforms>(), 1);
            self.context.Unmap(&self.uniform_cb, 0);

            let rtvs = [Some(rtv.clone())];
            self.context.OMSetRenderTargets(Some(&rtvs), None);
            self.context.ClearRenderTargetView(rtv, &clear);

            let vp = D3D11_VIEWPORT {
                TopLeftX: 0.0,
                TopLeftY: 0.0,
                Width: self.surface_w as f32,
                Height: self.surface_h as f32,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            };
            self.context.RSSetViewports(Some(std::slice::from_ref(&vp)));
            self.context.RSSetState(&self.rasterizer);
            self.context
                .IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);

            let cbs = [Some(self.uniform_cb.clone())];
            let samps = [Some(self.sampler.clone())];
            self.context.VSSetShader(&self.vs, None);
            self.context.VSSetConstantBuffers(0, Some(&cbs));
            self.context.PSSetConstantBuffers(0, Some(&cbs));
            self.context.PSSetSamplers(0, Some(&samps));

            if let Some(src) = self.cached.as_ref() {
                if use_nv12 {
                    self.context.PSSetShader(&self.nv12_ps, None);
                    match src {
                        CachedD3d11Source::Nv12Default { y_srv, uv_srv, .. }
                        | CachedD3d11Source::Nv12Dynamic { y_srv, uv_srv, .. } => {
                            let srvs = [Some(y_srv.clone()), Some(uv_srv.clone())];
                            self.context.PSSetShaderResources(0, Some(&srvs));
                        }
                        CachedD3d11Source::Yuv420Dynamic { .. } => {}
                    }
                } else {
                    self.context.PSSetShader(&self.yuv420_ps, None);
                    if let CachedD3d11Source::Yuv420Dynamic {
                        y_srv,
                        u_srv,
                        v_srv,
                        ..
                    } = src
                    {
                        let srvs = [
                            Some(y_srv.clone()),
                            Some(u_srv.clone()),
                            Some(v_srv.clone()),
                        ];
                        self.context.PSSetShaderResources(0, Some(&srvs));
                    }
                }
                self.context.Draw(6, 0);
                let nulls = [None, None, None];
                self.context.PSSetShaderResources(0, Some(&nulls));
            }
        }

        if let Some(sc) = self.swap_chain.as_ref() {
            let pflags = if self.supports_tearing {
                DXGI_PRESENT_ALLOW_TEARING
            } else {
                DXGI_PRESENT(0)
            };
            let hr = unsafe { sc.Present(0, pflags) };
            if hr.is_err() && hr != DXGI_ERROR_WAS_STILL_DRAWING {
                if hr == DXGI_ERROR_DEVICE_REMOVED || hr == DXGI_ERROR_DEVICE_RESET {
                    return Err(RenderError::Present(format!(
                        "DXGI device lost/reset during Present: {hr:?}"
                    )));
                }
                return Err(RenderError::Present(format!(
                    "IDXGISwapChain1::Present failed: {hr:?}"
                )));
            }
        }

        self.frames_presented += 1;
        Ok(())
    }

    fn ensure_nv12_default_source(&mut self, w: u32, h: u32) -> Result<(), RenderError> {
        if matches!(
            self.cached,
            Some(CachedD3d11Source::Nv12Default { tex_w, tex_h, .. }) if tex_w == w && tex_h == h
        ) {
            return Ok(());
        }
        let desc = D3D11_TEXTURE2D_DESC {
            Width: w,
            Height: h,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_NV12,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        unsafe {
            let mut tex: Option<ID3D11Texture2D> = None;
            self.device
                .CreateTexture2D(&desc, None, Some(&mut tex))
                .map_err(|e| RenderError::Present(format!("CreateTexture2D NV12 failed: {e}")))?;
            let tex = tex.expect("checked");
            let y_srv = create_srv_2d(&self.device, &tex, DXGI_FORMAT_R8_UNORM)?;
            let uv_srv = create_srv_2d(&self.device, &tex, DXGI_FORMAT_R8G8_UNORM)?;
            self.cached = Some(CachedD3d11Source::Nv12Default {
                tex_w: w,
                tex_h: h,
                texture: tex,
                y_srv,
                uv_srv,
            });
        }
        Ok(())
    }

    fn ensure_nv12_dynamic_source(&mut self, w: u32, h: u32) -> Result<(), RenderError> {
        if matches!(
            self.cached,
            Some(CachedD3d11Source::Nv12Dynamic { tex_w, tex_h, .. }) if tex_w == w && tex_h == h
        ) {
            return Ok(());
        }
        let y_tex = create_dynamic_tex(&self.device, w, h, DXGI_FORMAT_R8_UNORM)?;
        let uv_tex = create_dynamic_tex(
            &self.device,
            (w / 2).max(1),
            (h / 2).max(1),
            DXGI_FORMAT_R8G8_UNORM,
        )?;
        let y_srv = unsafe { create_srv_2d(&self.device, &y_tex, DXGI_FORMAT_R8_UNORM)? };
        let uv_srv = unsafe { create_srv_2d(&self.device, &uv_tex, DXGI_FORMAT_R8G8_UNORM)? };
        self.cached = Some(CachedD3d11Source::Nv12Dynamic {
            tex_w: w,
            tex_h: h,
            y_tex,
            uv_tex,
            y_srv,
            uv_srv,
        });
        Ok(())
    }

    fn ensure_yuv420_dynamic_source(&mut self, w: u32, h: u32) -> Result<(), RenderError> {
        if matches!(
            self.cached,
            Some(CachedD3d11Source::Yuv420Dynamic { tex_w, tex_h, .. }) if tex_w == w && tex_h == h
        ) {
            return Ok(());
        }
        let cw = (w / 2).max(1);
        let ch = (h / 2).max(1);
        let y_tex = create_dynamic_tex(&self.device, w, h, DXGI_FORMAT_R8_UNORM)?;
        let u_tex = create_dynamic_tex(&self.device, cw, ch, DXGI_FORMAT_R8_UNORM)?;
        let v_tex = create_dynamic_tex(&self.device, cw, ch, DXGI_FORMAT_R8_UNORM)?;
        let y_srv = unsafe { create_srv_2d(&self.device, &y_tex, DXGI_FORMAT_R8_UNORM)? };
        let u_srv = unsafe { create_srv_2d(&self.device, &u_tex, DXGI_FORMAT_R8_UNORM)? };
        let v_srv = unsafe { create_srv_2d(&self.device, &v_tex, DXGI_FORMAT_R8_UNORM)? };
        self.cached = Some(CachedD3d11Source::Yuv420Dynamic {
            tex_w: w,
            tex_h: h,
            y_tex,
            u_tex,
            v_tex,
            y_srv,
            u_srv,
            v_srv,
        });
        Ok(())
    }
}

impl VideoSurfacePresenter for D3d11Presenter {
    fn reconfigure(&mut self, width: u32, height: u32) -> Result<(), RenderError> {
        self.surface_w = width;
        self.surface_h = height;
        if width == 0 || height == 0 {
            return Ok(());
        }
        self.rebuild_render_target(width, height)
    }

    fn set_render_fit(&mut self, fit: RenderFit) {
        self.config.fit = fit;
    }
}

impl Drop for D3d11Presenter {
    fn drop(&mut self) {
        self.cached = None;
        self.rtv = None;
        self._offscreen_tex = None;
        // SAFETY: Clear pipeline bindings and flush immediate context prior to COM object drop.
        unsafe {
            self.context.ClearState();
            self.context.Flush();
        }
    }
}

fn extract_hwnd(window: &winit::window::Window) -> Result<HWND, RenderError> {
    let handle = window
        .window_handle()
        .map_err(|e| RenderError::Window(format!("window_handle failed: {e}")))?;
    match handle.as_raw() {
        RawWindowHandle::Win32(h) => Ok(HWND(h.hwnd.get() as *mut c_void)),
        other => Err(RenderError::BackendInit(format!(
            "unsupported non-Win32 window handle for D3D11: {other:?}"
        ))),
    }
}

fn compile_hlsl(src: &str, entry: &str, target: &str) -> Result<ID3DBlob, RenderError> {
    let mut entry_z = entry.as_bytes().to_vec();
    entry_z.push(0);
    let mut target_z = target.as_bytes().to_vec();
    target_z.push(0);
    let mut code: Option<ID3DBlob> = None;
    let mut errs: Option<ID3DBlob> = None;
    // SAFETY: `D3DCompile` compiles verified static HLSL literals cleanly into bytecode.
    let hr = unsafe {
        D3DCompile(
            src.as_ptr().cast(),
            src.len(),
            PCSTR::null(),
            None,
            None,
            PCSTR::from_raw(entry_z.as_ptr()),
            PCSTR::from_raw(target_z.as_ptr()),
            0,
            0,
            &mut code,
            Some(&mut errs),
        )
    };
    if let Err(e) = hr {
        let msg = if let Some(eb) = errs {
            // SAFETY: Valid error blob bytes returned from D3DCompile.
            unsafe {
                let s = std::slice::from_raw_parts(
                    eb.GetBufferPointer().cast::<u8>(),
                    eb.GetBufferSize(),
                );
                String::from_utf8_lossy(s).trim().to_owned()
            }
        } else {
            e.to_string()
        };
        return Err(RenderError::BackendInit(format!(
            "HLSL D3DCompile({entry}/{target}) failed: {msg}"
        )));
    }
    code.ok_or_else(|| RenderError::BackendInit("D3DCompile returned None".to_owned()))
}

fn create_dynamic_tex(
    device: &ID3D11Device,
    w: u32,
    h: u32,
    format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT,
) -> Result<ID3D11Texture2D, RenderError> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: w,
        Height: h,
        MipLevels: 1,
        ArraySize: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DYNAMIC,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
        MiscFlags: 0,
    };
    let mut tex: Option<ID3D11Texture2D> = None;
    // SAFETY: Standard D3D11 dynamic texture creation on valid device.
    unsafe {
        device
            .CreateTexture2D(&desc, None, Some(&mut tex))
            .map_err(|e| RenderError::Present(format!("CreateTexture2D dynamic failed: {e}")))?;
    }
    Ok(tex.expect("checked"))
}

unsafe fn create_srv_2d(
    device: &ID3D11Device,
    tex: &ID3D11Texture2D,
    format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT,
) -> Result<ID3D11ShaderResourceView, RenderError> {
    let desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
        Format: format,
        ViewDimension: D3D11_SRV_DIMENSION_TEXTURE2D,
        Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
            Texture2D: D3D11_TEX2D_SRV {
                MostDetailedMip: 0,
                MipLevels: 1,
            },
        },
    };
    let mut srv: Option<ID3D11ShaderResourceView> = None;
    // SAFETY: Caller passes valid `ID3D11Device` and `ID3D11Texture2D`.
    unsafe {
        device
            .CreateShaderResourceView(tex, Some(&desc), Some(&mut srv))
            .map_err(|e| RenderError::Present(format!("CreateShaderResourceView failed: {e}")))?;
    }
    Ok(srv.expect("checked"))
}

fn upload_dynamic_plane(
    context: &ID3D11DeviceContext,
    tex: &ID3D11Texture2D,
    data: &[u8],
    src_stride: usize,
    row_bytes: u32,
    height: u32,
) -> Result<(), RenderError> {
    let h = height as usize;
    let copy_w = (row_bytes as usize).min(src_stride);
    if h == 0 || copy_w == 0 {
        return Ok(());
    }
    // SAFETY: `tex` was created with `D3D11_USAGE_DYNAMIC` and `CPU_ACCESS_WRITE`.
    unsafe {
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        context
            .Map(tex, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped))
            .map_err(|e| RenderError::Present(format!("Map dynamic plane failed: {e}")))?;
        let dst_pitch = mapped.RowPitch as usize;
        let dst_base = mapped.pData.cast::<u8>();
        if src_stride == dst_pitch && data.len() >= dst_pitch * h {
            ptr::copy_nonoverlapping(data.as_ptr(), dst_base, dst_pitch * h);
        } else {
            for row in 0..h {
                let s_off = row * src_stride;
                let d_off = row * dst_pitch;
                let avail = data.len().saturating_sub(s_off);
                let n = copy_w.min(avail);
                if n > 0 {
                    ptr::copy_nonoverlapping(data.as_ptr().add(s_off), dst_base.add(d_off), n);
                }
            }
        }
        context.Unmap(tex, 0);
    }
    Ok(())
}

// Keep unused imports silent if any optional helper constant isn't referenced directly.
const _: Option<D3D11_SUBRESOURCE_DATA> = None;
const _: Option<ManuallyDrop<u8>> = None;
const _: Option<D3D11_RESOURCE_MISC_FLAG> = None;
