/// Display aspect/scaling mode matching `--render-fit`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RenderFit {
    #[default]
    Letterbox,
    Stretched,
    Unscaled,
}

impl RenderFit {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.to_ascii_lowercase().as_str() {
            "auto" | "letterbox" | "fit" => Ok(Self::Letterbox),
            "stretch" | "stretched" => Ok(Self::Stretched),
            "unscaled" | "1:1" => Ok(Self::Unscaled),
            _ => Err(format!(
                "invalid --render-fit '{s}' (expected letterbox, stretched, or unscaled)"
            )),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Letterbox => "letterbox",
            Self::Stretched => "stretched",
            Self::Unscaled => "unscaled",
        }
    }
}

/// Desktop-only clockwise orientation with an optional horizontal flip before rotation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DisplayOrientation(u32);

impl DisplayOrientation {
    pub fn parse(value: &str) -> Result<Self, String> {
        let (angle, flip) = value
            .strip_prefix("flip")
            .map_or((value, 0), |angle| (angle, 4));
        let turns = match angle {
            "0" => 0,
            "90" => 1,
            "180" => 2,
            "270" => 3,
            _ => return Err(format!("invalid --display-orientation '{value}'")),
        };
        Ok(Self(turns | flip))
    }

    pub fn bits(self) -> u32 {
        self.0
    }

    pub fn dimensions(self, (width, height): (u32, u32)) -> (u32, u32) {
        if self.0 & 1 == 0 {
            (width, height)
        } else {
            (height, width)
        }
    }

    pub fn rotate(self, turns: i8) -> Self {
        Self((self.0 & 4) | ((self.0 & 3) as i8 + turns).rem_euclid(4) as u32)
    }

    pub fn flip(self, vertical: bool) -> Self {
        Self(self.0 ^ if vertical ^ (self.0 & 1 != 0) { 6 } else { 4 })
    }

    pub fn to_source(self, (x, y): (i32, i32), (width, height): (u32, u32)) -> (i32, i32) {
        let (right, bottom) = (
            width.saturating_sub(1) as i32,
            height.saturating_sub(1) as i32,
        );
        let (x, y) = match self.0 & 3 {
            1 => (y, bottom - x),
            2 => (right - x, bottom - y),
            3 => (right - y, x),
            _ => (x, y),
        };
        (if self.0 & 4 == 0 { x } else { right - x }, y)
    }

    pub(crate) fn viewport(
        self,
        surface: (u32, u32),
        frame: (u32, u32),
        texture: (u32, u32),
        fit: RenderFit,
    ) -> ViewportTransform {
        let (fw, fh) = self.dimensions(frame);
        let (tw, th) = self.dimensions(texture);
        let mut viewport = ViewportTransform::compute(surface.0, surface.1, fw, fh, tw, th, fit);
        if self.0 & 1 != 0 {
            std::mem::swap(&mut viewport.uv_max_x, &mut viewport.uv_max_y);
        }
        viewport
    }
}

/// Parses `#RGB` or `#RRGGBB` (optional leading `#`) into sRGB `[f64; 3]` (`0.0..=1.0`) and normalized RGB bytes.
pub fn parse_hex_color(input: &str) -> Result<[u8; 3], String> {
    let hex = input.strip_prefix('#').unwrap_or(input);
    match hex.len() {
        3 => {
            let expand = |idx: usize| -> Result<u8, String> {
                let n = u8::from_str_radix(&hex[idx..=idx], 16)
                    .map_err(|_| format!("invalid hex color '{input}'"))?;
                Ok(n * 17)
            };
            Ok([expand(0)?, expand(1)?, expand(2)?])
        }
        6 => {
            let byte = |idx: usize| -> Result<u8, String> {
                u8::from_str_radix(&hex[idx..idx + 2], 16)
                    .map_err(|_| format!("invalid hex color '{input}'"))
            };
            Ok([byte(0)?, byte(2)?, byte(4)?])
        }
        _ => Err(format!(
            "invalid hex color '{input}' (expected #RGB or #RRGGBB)"
        )),
    }
}

/// Converts an sRGB `[u8; 3]` background color to linear color components for `wgpu::Color`.
pub fn srgb_bytes_to_linear_rgba(rgb: [u8; 3]) -> [f64; 4] {
    let comp = |c: u8| -> f64 {
        let s = f64::from(c) / 255.0;
        if s <= 0.04045 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    };
    [comp(rgb[0]), comp(rgb[1]), comp(rgb[2]), 1.0]
}

/// Normalized NDC quad bounds and UV crop bounds passed to YUV->RGB shaders.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ViewportTransform {
    /// Width fraction of viewport covered by the video rectangle (`<= 1.0` for letterbox, `1.0` for stretched).
    pub ndc_scale_x: f32,
    /// Height fraction of viewport covered by the video rectangle.
    pub ndc_scale_y: f32,
    /// Maximum U coordinate (`frame_w / tex_w`) cropping even-padded texture width.
    pub uv_max_x: f32,
    /// Maximum V coordinate (`frame_h / tex_h`) cropping even-padded texture height.
    pub uv_max_y: f32,
}

impl ViewportTransform {
    pub fn compute(
        surface_w: u32,
        surface_h: u32,
        frame_w: u32,
        frame_h: u32,
        tex_w: u32,
        tex_h: u32,
        fit: RenderFit,
    ) -> Self {
        let sw = surface_w.max(1) as f64;
        let sh = surface_h.max(1) as f64;
        let fw = frame_w.max(1) as f64;
        let fh = frame_h.max(1) as f64;
        let tw = tex_w.max(frame_w).max(1) as f64;
        let th = tex_h.max(frame_h).max(1) as f64;

        let uv_max_x = (fw / tw) as f32;
        let uv_max_y = (fh / th) as f32;

        let (ndc_scale_x, ndc_scale_y) = match fit {
            RenderFit::Stretched => (1.0, 1.0),
            RenderFit::Unscaled => ((fw / sw) as f32, (fh / sh) as f32),
            RenderFit::Letterbox => {
                let surface_ar = sw / sh;
                let frame_ar = fw / fh;
                if frame_ar > surface_ar {
                    (1.0, (surface_ar / frame_ar) as f32)
                } else {
                    ((frame_ar / surface_ar) as f32, 1.0)
                }
            }
        };

        Self {
            ndc_scale_x,
            ndc_scale_y,
            uv_max_x,
            uv_max_y,
        }
    }
}

/// Computes an initial desktop window physical pixel size preserving the Android video's aspect
/// ratio and fitting inside `max_work_w x max_work_h` (e.g. 85% of the active monitor).
pub fn compute_initial_window_size(
    video_w: u32,
    video_h: u32,
    req_w: Option<u32>,
    req_h: Option<u32>,
    max_work_w: u32,
    max_work_h: u32,
) -> (u32, u32) {
    let vw = video_w.max(1) as f64;
    let vh = video_h.max(1) as f64;
    let mw = max_work_w.max(1) as f64;
    let mh = max_work_h.max(1) as f64;

    match (req_w.filter(|&v| v > 0), req_h.filter(|&v| v > 0)) {
        (Some(w), Some(h)) => (w, h),
        (Some(w), None) => (w, ((f64::from(w) * vh) / vw).round().max(1.0) as u32),
        (None, Some(h)) => (((f64::from(h) * vw) / vh).round().max(1.0) as u32, h),
        (None, None) => {
            // Fit within desktop work area without enlarging beyond native 1:1 Android resolution
            let scale = (mw / vw).min(mh / vh).min(1.0);
            (
                (vw * scale).round().max(1.0) as u32,
                (vh * scale).round().max(1.0) as u32,
            )
        }
    }
}

/// Computes an updated window physical size when the Android stream changes orientation or geometry,
/// preserving the larger window dimension while adopting the new video aspect ratio.
pub fn compute_resized_window_size(
    current_w: u32,
    current_h: u32,
    new_video_w: u32,
    new_video_h: u32,
    max_work_w: u32,
    max_work_h: u32,
) -> (u32, u32) {
    let major = current_w.max(current_h).max(240) as f64;
    let vw = new_video_w.max(1) as f64;
    let vh = new_video_h.max(1) as f64;

    let (mut w, mut h) = if vw >= vh {
        (major, major * (vh / vw))
    } else {
        (major * (vw / vh), major)
    };

    let mw = max_work_w.max(240) as f64;
    let mh = max_work_h.max(240) as f64;
    let fit_scale = (mw / w).min(mh / h).min(1.0);
    w *= fit_scale;
    h *= fit_scale;

    (w.round().max(1.0) as u32, h.round().max(1.0) as u32)
}

/// Normalized usable desktop work area (in physical pixels, excluding OS taskbars/docks).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkArea {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// Computes an initial desktop window physical pixel position, centering horizontally and vertically
/// within `work` unless overridden by explicit CLI coordinates (`explicit_x` / `explicit_y`).
pub fn compute_centered_window_position(
    outer_w: u32,
    outer_h: u32,
    work: WorkArea,
    explicit_x: Option<i32>,
    explicit_y: Option<i32>,
) -> (i32, i32) {
    let max_x = work
        .x
        .saturating_add(work.width.saturating_sub(outer_w) as i32);
    let max_y = work
        .y
        .saturating_add(work.height.saturating_sub(outer_h) as i32);

    let centered_x = (i64::from(work.x) + (i64::from(work.width) - i64::from(outer_w)) / 2)
        .clamp(i64::from(work.x), i64::from(max_x)) as i32;
    let centered_y = (i64::from(work.y) + (i64::from(work.height) - i64::from(outer_h)) / 2)
        .clamp(i64::from(work.y), i64::from(max_y)) as i32;

    (
        explicit_x.unwrap_or(centered_x),
        explicit_y.unwrap_or(centered_y),
    )
}

/// Computes an updated outer window position after a geometry/orientation change so its previous
/// `(center_x, center_y)` midpoint stays preserved while remaining clamped inside `work`.
pub fn compute_recentered_window_position(
    center_x: i32,
    center_y: i32,
    new_outer_w: u32,
    new_outer_h: u32,
    work: WorkArea,
) -> (i32, i32) {
    let max_x = work
        .x
        .saturating_add(work.width.saturating_sub(new_outer_w) as i32);
    let max_y = work
        .y
        .saturating_add(work.height.saturating_sub(new_outer_h) as i32);

    let desired_x = i64::from(center_x) - i64::from(new_outer_w) / 2;
    let desired_y = i64::from(center_y) - i64::from(new_outer_h) / 2;

    (
        desired_x.clamp(i64::from(work.x), i64::from(max_x)) as i32,
        desired_y.clamp(i64::from(work.y), i64::from(max_y)) as i32,
    )
}

/// Authoritative inverse mapping from desktop window client physical coordinates `(client_x, client_y)`
/// into Android video pixel coordinates `(0..video_w, 0..video_h)`, reusing exact `ViewportTransform::compute`
/// geometry. Returns `None` if `(client_x, client_y)` lands inside blank letterbox/pillarbox margins.
pub fn map_client_point_to_video(
    client_x: f64,
    client_y: f64,
    surface_w: u32,
    surface_h: u32,
    video_w: u32,
    video_h: u32,
    fit: RenderFit,
) -> Option<(i32, i32)> {
    if surface_w == 0 || surface_h == 0 || video_w == 0 || video_h == 0 {
        return None;
    }
    let xform = ViewportTransform::compute(
        surface_w, surface_h, video_w, video_h, video_w, video_h, fit,
    );
    let sx = f64::from(xform.ndc_scale_x);
    let sy = f64::from(xform.ndc_scale_y);
    if sx <= 0.0 || sy <= 0.0 {
        return None;
    }

    // Normalized client coordinates in [-1, 1] NDC (X right, Y down).
    let ndc_x = (client_x / f64::from(surface_w)) * 2.0 - 1.0;
    let ndc_y = (client_y / f64::from(surface_h)) * 2.0 - 1.0;

    // Video rectangle occupies [-sx, sx] x [-sy, sy].
    let u = (ndc_x + sx) / (2.0 * sx);
    let v = (ndc_y + sy) / (2.0 * sy);
    if !(0.0..=1.0).contains(&u) || !(0.0..=1.0).contains(&v) {
        return None;
    }

    let vx = (u * f64::from(video_w)).floor() as i32;
    let vy = (v * f64::from(video_h)).floor() as i32;
    Some((
        vx.clamp(0, video_w.saturating_sub(1) as i32),
        vy.clamp(0, video_h.saturating_sub(1) as i32),
    ))
}

/// Clamped inverse mapping for active touch drag/release continuity when the user's cursor leaves
/// the active video rect (always returns valid in-bounds coordinates if surface/video are non-zero).
pub fn map_client_point_clamped(
    client_x: f64,
    client_y: f64,
    surface_w: u32,
    surface_h: u32,
    video_w: u32,
    video_h: u32,
    fit: RenderFit,
) -> Option<(i32, i32)> {
    if surface_w == 0 || surface_h == 0 || video_w == 0 || video_h == 0 {
        return None;
    }
    let xform = ViewportTransform::compute(
        surface_w, surface_h, video_w, video_h, video_w, video_h, fit,
    );
    let sx = f64::from(xform.ndc_scale_x).max(1e-6);
    let sy = f64::from(xform.ndc_scale_y).max(1e-6);

    let ndc_x = (client_x / f64::from(surface_w)) * 2.0 - 1.0;
    let ndc_y = (client_y / f64::from(surface_h)) * 2.0 - 1.0;
    let u = ((ndc_x + sx) / (2.0 * sx)).clamp(0.0, 1.0);
    let v = ((ndc_y + sy) / (2.0 * sy)).clamp(0.0, 1.0);

    let vx = (u * f64::from(video_w)).floor() as i32;
    let vy = (v * f64::from(video_h)).floor() as i32;
    Some((
        vx.clamp(0, video_w.saturating_sub(1) as i32),
        vy.clamp(0, video_h.saturating_sub(1) as i32),
    ))
}

/// Mirrors `(x, y)` around the video midpoint matching `scrcpy` virtual-finger pinch/rotate/tilt.
pub fn compute_virtual_finger_point(
    x: i32,
    y: i32,
    video_w: u32,
    video_h: u32,
    invert_x: bool,
    invert_y: bool,
) -> (i32, i32) {
    let vx = if invert_x { video_w as i32 - x } else { x };
    let vy = if invert_y { video_h as i32 - y } else { y };
    (
        vx.clamp(0, video_w.saturating_sub(1) as i32),
        vy.clamp(0, video_h.saturating_sub(1) as i32),
    )
}

/// Pure-Rust YUV->RGB helper matching the WGSL shader color math (`range`: 0=limited, 1=full; `matrix`: 0=BT601, 1=BT709)
/// for deterministic pixel-level regression tests.
pub fn yuv_to_rgb_u8(y: u8, u: u8, v: u8, full_range: bool, bt709: bool) -> [u8; 3] {
    let (yn, un, vn) = if full_range {
        (
            f64::from(y) / 255.0,
            (f64::from(u) - 128.0) / 255.0,
            (f64::from(v) - 128.0) / 255.0,
        )
    } else {
        (
            (f64::from(y) - 16.0) / 219.0,
            (f64::from(u) - 128.0) / 224.0,
            (f64::from(v) - 128.0) / 224.0,
        )
    };

    let (r, g, b) = if bt709 {
        (
            yn + 1.5748 * vn,
            yn - 0.187324 * un - 0.468124 * vn,
            yn + 1.8556 * un,
        )
    } else {
        (
            yn + 1.402 * vn,
            yn - 0.344136 * un - 0.714136 * vn,
            yn + 1.772 * un,
        )
    };

    let clamp_byte = |val: f64| -> u8 { (val.clamp(0.0, 1.0) * 255.0).round() as u8 };
    [clamp_byte(r), clamp_byte(g), clamp_byte(b)]
}
