//! Miravryn GPU rendering & live mirroring window (`D3D11` native + `wgpu 27` + `winit 0.30`).

#[cfg(windows)]
pub mod d3d11_presenter;
#[cfg(windows)]
pub mod dx12_interop;
pub mod layout;
pub mod transfer_overlay;
pub mod wgpu_presenter;
pub mod window;

use thiserror::Error;

#[cfg(windows)]
pub use d3d11_presenter::{D3d11Presenter, D3d11SharedDeviceHandle};

pub use layout::{
    DisplayOrientation, RenderFit, ViewportTransform, WorkArea, compute_centered_window_position,
    compute_initial_window_size, compute_recentered_window_position, compute_resized_window_size,
    compute_virtual_finger_point, map_client_point_clamped, map_client_point_to_video,
    parse_hex_color, srgb_bytes_to_linear_rgba, yuv_to_rgb_u8,
};
pub use transfer_overlay::{
    TransferItemView, TransferPhaseView, TransferUiHooks, format_bytes, format_eta, format_speed,
};
pub use wgpu_presenter::{
    PresenterConfig, PresenterTelemetry, RenderDriverPref, RenderTier, WgpuPresenter,
};
pub use window::{
    InputEventCallback, OnGpuReadyFn, PinchPhase, RenderEvent, SharedDeviceArg, WindowConfig,
    WindowControlAction, WindowInputEvent, WindowPresentation, WindowRunSummary,
    run_mirroring_window, run_mirroring_window_with_input,
};
pub use winit::event_loop::EventLoopProxy;

#[derive(Debug, Error)]
pub enum RenderError {
    #[error("GPU backend initialization failed: {0}")]
    BackendInit(String),

    #[error("GPU surface presentation failed: {0}")]
    Present(String),

    #[error("mirroring window error: {0}")]
    Window(String),
}

/// Public trait contract established in Phase 01 for live video surface presentation.
pub trait VideoSurfacePresenter {
    fn reconfigure(&mut self, width: u32, height: u32) -> Result<(), RenderError>;
    fn set_render_fit(&mut self, fit: RenderFit);
}
