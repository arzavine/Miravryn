use miravryn_render::{
    RenderFit, compute_virtual_finger_point, map_client_point_clamped, map_client_point_to_video,
};

#[test]
fn letterbox_portrait_rejects_black_bars_and_maps_center_and_corners() {
    // 1920x1080 surface displaying 1080x2400 portrait video -> pillarboxed horizontally.
    // Video scaled height = 1080, width = 1080 * 1080 / 2400 = 486 px -> x in [717, 1203).
    assert_eq!(
        map_client_point_to_video(100.0, 540.0, 1920, 1080, 1080, 2400, RenderFit::Letterbox),
        None
    );
    assert_eq!(
        map_client_point_to_video(1800.0, 540.0, 1920, 1080, 1080, 2400, RenderFit::Letterbox),
        None
    );

    // Exact center maps near (540, 1200).
    let center =
        map_client_point_to_video(960.0, 540.0, 1920, 1080, 1080, 2400, RenderFit::Letterbox)
            .expect("center inside video");
    assert!((center.0 - 540).abs() <= 1, "center x={}", center.0);
    assert!((center.1 - 1200).abs() <= 2, "center y={}", center.1);

    // Top-left and bottom-right of the video rect.
    let tl = map_client_point_to_video(718.0, 1.0, 1920, 1080, 1080, 2400, RenderFit::Letterbox)
        .expect("top-left");
    assert!(tl.0 <= 5 && tl.1 <= 5);

    let br =
        map_client_point_to_video(1202.0, 1079.0, 1920, 1080, 1080, 2400, RenderFit::Letterbox)
            .expect("bottom-right");
    assert!(br.0 >= 1074 && br.1 >= 2394);
}

#[test]
fn letterbox_landscape_maps_full_width_with_top_bottom_bars() {
    // 1000x1000 window showing 2400x1080 landscape -> video height = 450, y in [275, 725).
    assert_eq!(
        map_client_point_to_video(500.0, 50.0, 1000, 1000, 2400, 1080, RenderFit::Letterbox),
        None
    );
    assert_eq!(
        map_client_point_to_video(500.0, 950.0, 1000, 1000, 2400, 1080, RenderFit::Letterbox),
        None
    );
    let mid = map_client_point_to_video(500.0, 500.0, 1000, 1000, 2400, 1080, RenderFit::Letterbox)
        .expect("center");
    assert!((mid.0 - 1200).abs() <= 2);
    assert!((mid.1 - 540).abs() <= 2);
}

#[test]
fn stretched_and_unscaled_and_clamped_drag_match_viewport_geometry() {
    // Stretched: corners cover entire client area regardless of aspect ratio.
    let tl = map_client_point_to_video(0.0, 0.0, 800, 600, 1080, 2400, RenderFit::Stretched)
        .expect("stretched tl");
    assert_eq!(tl, (0, 0));

    // Clamped drag: moving left/right past border still clamps safely to [0..video_w-1].
    let clamped =
        map_client_point_clamped(-50.0, 540.0, 1920, 1080, 1080, 2400, RenderFit::Letterbox)
            .expect("clamped drag");
    assert_eq!(clamped.0, 0);
    assert!((clamped.1 - 1200).abs() <= 2);

    // Unscaled: centered 1:1 pixels inside larger surface.
    let inside = map_client_point_to_video(700.0, 500.0, 1400, 1000, 400, 800, RenderFit::Unscaled)
        .expect("unscaled center");
    assert!((inside.0 - 200).abs() <= 1);
    assert!((inside.1 - 400).abs() <= 1);
    assert_eq!(
        map_client_point_to_video(10.0, 10.0, 1400, 1000, 400, 800, RenderFit::Unscaled),
        None
    );
}

#[test]
fn virtual_finger_symmetries_cover_rotate_and_tilts() {
    assert_eq!(
        compute_virtual_finger_point(200, 500, 1080, 2400, true, true),
        (880, 1900)
    );
    assert_eq!(
        compute_virtual_finger_point(200, 500, 1080, 2400, true, false),
        (880, 500)
    );
    assert_eq!(
        compute_virtual_finger_point(200, 500, 1080, 2400, false, true),
        (200, 1900)
    );
}

#[test]
fn display_orientation_maps_rotated_and_flipped_pixels_to_source() {
    use miravryn_render::DisplayOrientation;
    let rotation = DisplayOrientation::parse("90").unwrap();
    assert_eq!(rotation.dimensions((640, 480)), (480, 640));
    assert_eq!(rotation.to_source((0, 0), (640, 480)), (0, 479));
    assert_eq!(rotation.flip(false).to_source((0, 0), (640, 480)), (0, 0));
    assert_eq!(
        rotation.flip(true).to_source((0, 0), (640, 480)),
        (639, 479)
    );
}
