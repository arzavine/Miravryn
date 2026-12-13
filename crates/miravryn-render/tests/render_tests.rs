use std::sync::Arc;
use std::time::Instant;

use miravryn_media::{ColorMatrix, ColorRange, DecodedFrame, FramePayload};
#[cfg(windows)]
use miravryn_render::D3d11Presenter;
use miravryn_render::{
    PresenterConfig, RenderDriverPref, RenderFit, RenderTier, VideoSurfacePresenter,
    ViewportTransform, WgpuPresenter, WorkArea, compute_centered_window_position,
    compute_initial_window_size, compute_recentered_window_position, compute_resized_window_size,
    parse_hex_color, srgb_bytes_to_linear_rgba, yuv_to_rgb_u8,
};

#[test]
fn test_viewport_layout_and_odd_uv_crop() {
    // 1080x2400 portrait stream in 1200x1200 square surface -> letterbox pillars
    let lb = ViewportTransform::compute(1200, 1200, 1080, 2400, 1080, 2400, RenderFit::Letterbox);
    assert!((lb.ndc_scale_x - 0.45).abs() < 1e-5);
    assert!((lb.ndc_scale_y - 1.0).abs() < 1e-5);
    assert!((lb.uv_max_x - 1.0).abs() < 1e-6);
    assert!((lb.uv_max_y - 1.0).abs() < 1e-6);

    // Odd-dimension frame (1079x2399) stored in align_up(2) texture (1080x2400)
    let odd = ViewportTransform::compute(1079, 2399, 1079, 2399, 1080, 2400, RenderFit::Stretched);
    assert!((odd.ndc_scale_x - 1.0).abs() < 1e-6);
    assert!((odd.ndc_scale_y - 1.0).abs() < 1e-6);
    assert!((odd.uv_max_x - (1079.0 / 1080.0)).abs() < 1e-5);
    assert!((odd.uv_max_y - (2399.0 / 2400.0)).abs() < 1e-5);

    // Unscaled 1:1 on larger window
    let unscaled = ViewportTransform::compute(1920, 1080, 720, 480, 720, 480, RenderFit::Unscaled);
    assert!((unscaled.ndc_scale_x - (720.0 / 1920.0)).abs() < 1e-5);
    assert!((unscaled.ndc_scale_y - (480.0 / 1080.0)).abs() < 1e-5);
}

#[test]
fn test_window_sizing_and_rotation_preserve_aspect() {
    let (w, h) = compute_initial_window_size(1080, 2400, None, None, 1632, 918);
    assert!(w <= 1632 && h <= 918);
    let ratio = w as f64 / h as f64;
    assert!((ratio - (1080.0 / 2400.0)).abs() < 0.01);

    // Portrait -> Landscape rotation keeps major edge (~918) while flipping ratio
    let (lw, lh) = compute_resized_window_size(w, h, 2400, 1080, 1632, 918);
    assert!(lw > lh);
    let lratio = lw as f64 / lh as f64;
    assert!((lratio - (2400.0 / 1080.0)).abs() < 0.01);
}

#[test]
fn test_hex_color_parser_and_yuv_math() {
    assert_eq!(parse_hex_color("#222").unwrap(), [0x22, 0x22, 0x22]);
    assert_eq!(parse_hex_color("184898").unwrap(), [0x18, 0x48, 0x98]);
    assert!(parse_hex_color("xyz").is_err());

    let rgba = srgb_bytes_to_linear_rgba([0x22, 0x22, 0x22]);
    assert!(rgba[0] > 0.0 && rgba[0] < 0.05);
    assert!((rgba[3] - 1.0).abs() < 1e-6);

    // Limited-range black (Y=16, U=128, V=128) & white (Y=235, U=128, V=128)
    assert_eq!(yuv_to_rgb_u8(16, 128, 128, false, true), [0, 0, 0]);
    assert_eq!(yuv_to_rgb_u8(235, 128, 128, false, true), [255, 255, 255]);
    // Pure BT.709 red-ish check: R dominant
    let red = yuv_to_rgb_u8(63, 102, 240, false, true);
    assert!(red[0] > 200 && red[1] < 40 && red[2] < 40, "got {red:?}");
}

#[test]
fn test_headless_wgpu_presenter_nv12_and_yuv420_lifecycle() {
    let mut presenter = WgpuPresenter::new_headless(
        320,
        240,
        PresenterConfig {
            orientation: Default::default(),
            driver: RenderDriverPref::Auto,
            fit: RenderFit::Letterbox,
            background_rgb: [0x22, 0x22, 0x22],
            no_mipmaps: false,
        },
    )
    .expect("headless wgpu presenter init");

    // 1. Tier 2 NV12 split staging frame
    let y = vec![128u8; 128 * 96];
    let uv = vec![128u8; 128 * 48];
    presenter
        .present_frame(DecodedFrame {
            width: 128,
            height: 96,
            pts_us: Some(0),
            recv_at: Instant::now(),
            decode_done_at: Instant::now(),
            color_range: ColorRange::Limited,
            color_matrix: ColorMatrix::Bt601,
            payload: FramePayload::Nv12Planar {
                y,
                uv,
                y_stride: 128,
                uv_stride: 128,
            },
        })
        .expect("present NV12 frame");
    assert_eq!(
        presenter.telemetry().active_tier,
        Some(RenderTier::Tier2StagingNv12)
    );

    // 2. Tier 3 SW YUV420p frame + reconfigure
    presenter.set_render_fit(RenderFit::Stretched);
    presenter.reconfigure(640, 360).expect("reconfigure");
    presenter
        .present_frame(DecodedFrame {
            width: 192,
            height: 128,
            pts_us: Some(33_333),
            recv_at: Instant::now(),
            decode_done_at: Instant::now(),
            color_range: ColorRange::Full,
            color_matrix: ColorMatrix::Bt709,
            payload: FramePayload::Yuv420Planar {
                y: vec![200u8; 192 * 128],
                u: vec![128u8; 96 * 64],
                v: vec![128u8; 96 * 64],
                y_stride: 192,
                u_stride: 96,
                v_stride: 96,
            },
        })
        .expect("present YUV420 frame");

    let tel = presenter.telemetry();
    assert_eq!(tel.active_tier, Some(RenderTier::Tier3SwYuv420p));
    assert_eq!(tel.frames_presented, 2);
    assert_eq!(tel.last_frame_size, Some((192, 128)));
}

#[cfg(windows)]
#[test]
fn test_headless_d3d11_presenter_nv12_yuv420_and_minimize_lifecycle() {
    assert_eq!(
        RenderDriverPref::parse("d3d11").unwrap(),
        RenderDriverPref::D3d11
    );
    assert_eq!(
        RenderDriverPref::parse("D3D11").unwrap(),
        RenderDriverPref::D3d11
    );

    let mut presenter = D3d11Presenter::new_headless(
        320,
        240,
        PresenterConfig {
            orientation: Default::default(),
            driver: RenderDriverPref::D3d11,
            fit: RenderFit::Letterbox,
            background_rgb: [0x14, 0x22, 0x30],
            no_mipmaps: false,
        },
    )
    .expect("headless d3d11 presenter init");

    // Verify shared device handle is usable by decoder.
    let shared = presenter.shared_d3d11_device();
    assert!(Arc::strong_count(&shared) == 1);

    // 1. Tier 2 NV12 split staging frame
    presenter
        .present_frame(DecodedFrame {
            width: 128,
            height: 96,
            pts_us: Some(0),
            recv_at: Instant::now(),
            decode_done_at: Instant::now(),
            color_range: ColorRange::Limited,
            color_matrix: ColorMatrix::Bt601,
            payload: FramePayload::Nv12Planar {
                y: vec![128u8; 128 * 96],
                uv: vec![128u8; 128 * 48],
                y_stride: 128,
                uv_stride: 128,
            },
        })
        .expect("d3d11 present NV12 frame");
    assert_eq!(
        presenter.telemetry().active_tier,
        Some(RenderTier::Tier2StagingNv12)
    );

    // 2. Minimize to 0x0 should safely keep last surface non-panicking, then restore & redraw_last
    presenter.reconfigure(0, 0).expect("minimize reconfigure");
    presenter
        .reconfigure(640, 360)
        .expect("restore reconfigure");
    presenter.redraw_last().expect("redraw_last after restore");

    // 3. Tier 3 SW YUV420p frame
    presenter.set_render_fit(RenderFit::Stretched);
    presenter
        .present_frame(DecodedFrame {
            width: 192,
            height: 128,
            pts_us: Some(33_333),
            recv_at: Instant::now(),
            decode_done_at: Instant::now(),
            color_range: ColorRange::Full,
            color_matrix: ColorMatrix::Bt709,
            payload: FramePayload::Yuv420Planar {
                y: vec![200u8; 192 * 128],
                u: vec![128u8; 96 * 64],
                v: vec![128u8; 96 * 64],
                y_stride: 192,
                u_stride: 96,
                v_stride: 96,
            },
        })
        .expect("d3d11 present YUV420 frame");

    let tel = presenter.telemetry();
    assert_eq!(tel.active_tier, Some(RenderTier::Tier3SwYuv420p));
    assert_eq!(tel.frames_presented, 3);
    assert_eq!(tel.last_frame_size, Some((192, 128)));
}

#[test]
fn test_window_centering_and_rotation_recentering() {
    // Taskbar on bottom (48px) on a 1920x1080 screen -> work 1920x1032
    let work = WorkArea {
        x: 0,
        y: 0,
        width: 1920,
        height: 1032,
    };

    // Portrait outer window 435x917 centered cleanly inside usable work area
    let (px, py) = compute_centered_window_position(435, 917, work, None, None);
    assert_eq!((px, py), (742, 57));

    // Top/left taskbar offset & negative secondary monitor coordinates
    let sec_work = WorkArea {
        x: -1920,
        y: 40,
        width: 1856,
        height: 1040,
    };
    let (sx, sy) = compute_centered_window_position(917, 435, sec_work, None, None);
    assert_eq!((sx, sy), (-1451, 342));

    // Explicit CLI coordinates override centering per-axis cleanly
    assert_eq!(
        compute_centered_window_position(435, 917, work, Some(120), Some(90)),
        (120, 90)
    );
    assert_eq!(
        compute_centered_window_position(435, 917, work, Some(120), None),
        (120, 57)
    );
    assert_eq!(
        compute_centered_window_position(435, 917, work, None, Some(90)),
        (742, 90)
    );

    // Rotation recentering preserves center across Portrait -> Landscape -> Portrait
    let cx = px + 435 / 2;
    let cy = py + 917 / 2;
    let (lx, ly) = compute_recentered_window_position(cx, cy, 917, 435, work);
    let lcx = lx + 917 / 2;
    let lcy = ly + 435 / 2;
    assert!((lcx - cx).abs() <= 1 && (lcy - cy).abs() <= 1);
    let (rx, ry) = compute_recentered_window_position(lcx, lcy, 435, 917, work);
    assert!((rx - px).abs() <= 1 && (ry - py).abs() <= 1);

    // Near-edge window recentering clamps cleanly inside work area without going off-screen/taskbar
    let (clamped_x, clamped_y) = compute_recentered_window_position(100, 950, 917, 435, work);
    assert_eq!(clamped_x, 0);
    assert_eq!(clamped_y, 1032 - 435);
}
