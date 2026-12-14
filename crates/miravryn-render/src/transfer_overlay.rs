use std::sync::Arc;

use miravryn_i18n::{decimal, message, tr};

/// Phase of a dropped file transfer or APK installation displayed in the overlay.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransferPhaseView {
    Queued,
    Transferring,
    Installing,
    Completed { detail: String },
    Cancelled,
    Failed { error: String },
}

impl TransferPhaseView {
    pub fn is_active(&self) -> bool {
        matches!(self, Self::Queued | Self::Transferring | Self::Installing)
    }

    pub fn is_terminal(&self) -> bool {
        !self.is_active()
    }
}

/// Snapshot of a single file push or APK installation item for UI rendering.
#[derive(Debug, Clone, PartialEq)]
pub struct TransferItemView {
    pub id: u64,
    pub file_name: String,
    pub is_apk: bool,
    pub bytes_transferred: u64,
    pub total_bytes: u64,
    pub bytes_per_sec: f64,
    pub eta_seconds: Option<u64>,
    pub phase: TransferPhaseView,
    pub remaining_dismiss_ratio: Option<f32>,
    pub dismiss_paused: bool,
}

impl TransferItemView {
    pub fn progress_ratio(&self) -> f32 {
        match self.phase {
            TransferPhaseView::Completed { .. } => 1.0,
            TransferPhaseView::Queued
            | TransferPhaseView::Cancelled
            | TransferPhaseView::Failed { .. } => {
                if self.total_bytes > 0 {
                    (self.bytes_transferred as f64 / self.total_bytes as f64).clamp(0.0, 1.0) as f32
                } else {
                    0.0
                }
            }
            TransferPhaseView::Transferring => {
                if self.total_bytes > 0 {
                    (self.bytes_transferred as f64 / self.total_bytes as f64).clamp(0.0, 1.0) as f32
                } else {
                    0.0
                }
            }
            TransferPhaseView::Installing => 1.0,
        }
    }

    pub fn percentage(&self) -> u8 {
        (self.progress_ratio() * 100.0).round().clamp(0.0, 100.0) as u8
    }
}

/// Wakeup callback triggered whenever transfer state or progress changes.
pub type TransferWakeCallback = Arc<dyn Fn() + Send + Sync>;

/// Bridge callbacks between the core `FileDropWorker` / `TransferRegistry` and the render window.
#[derive(Clone)]
pub struct TransferUiHooks {
    pub snapshot: Arc<dyn Fn() -> Vec<TransferItemView> + Send + Sync>,
    pub cancel: Arc<dyn Fn(u64) + Send + Sync>,
    pub dismiss: Arc<dyn Fn(u64) + Send + Sync>,
    pub set_wake_callback: Arc<dyn Fn(Option<TransferWakeCallback>) + Send + Sync>,
    pub set_hover_paused: Arc<dyn Fn(bool) + Send + Sync>,
}

impl std::fmt::Debug for TransferUiHooks {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TransferUiHooks").finish_non_exhaustive()
    }
}

/// Formats byte counts compactly with binary units (`B`, `KB`, `MB`, `GB`).
pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{} GB", decimal(b / GB, 2))
    } else if b >= MB {
        format!("{} MB", decimal(b / MB, 1))
    } else if b >= KB {
        format!("{} KB", decimal(b / KB, 1))
    } else {
        format!("{bytes} B")
    }
}

/// Formats transfer throughput cleanly (`--`, `KB/s`, `MB/s`).
pub fn format_speed(bytes_per_sec: f64) -> String {
    if !bytes_per_sec.is_finite() || bytes_per_sec <= 1.0 {
        return "--".to_owned();
    }
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    if bytes_per_sec >= MB {
        format!("{} MB/s", decimal(bytes_per_sec / MB, 1))
    } else if bytes_per_sec >= KB {
        format!("{:.0} KB/s", bytes_per_sec / KB)
    } else {
        format!("{:.0} B/s", bytes_per_sec)
    }
}

/// Formats remaining time (`<1s`, `14s`, `2m 05s`).
pub fn format_eta(seconds: Option<u64>) -> String {
    let Some(secs) = seconds else {
        return String::new();
    };
    if secs == 0 {
        tr("transfer.eta_short").to_owned()
    } else if secs < 60 {
        message("transfer.eta_seconds", &[("seconds", &secs.to_string())])
    } else if secs < 3600 {
        message(
            "transfer.eta_minutes",
            &[
                ("minutes", &(secs / 60).to_string()),
                ("seconds", &format!("{:02}", secs % 60)),
            ],
        )
    } else {
        message(
            "transfer.eta_hours",
            &[
                ("hours", &(secs / 3600).to_string()),
                ("minutes", &((secs % 3600) / 60).to_string()),
            ],
        )
    }
}

/// Formats badge text and secondary status text for an overlay row.
pub fn format_item_status_lines(item: &TransferItemView) -> (String, String) {
    match &item.phase {
        TransferPhaseView::Queued => (
            tr("transfer.queued").to_owned(),
            message(
                "transfer.waiting",
                &[("size", &format_bytes(item.total_bytes))],
            ),
        ),
        TransferPhaseView::Transferring => {
            let pct = format!("{}%", item.percentage());
            let mut detail = format!(
                "{} / {}",
                format_bytes(item.bytes_transferred),
                format_bytes(item.total_bytes)
            );
            let speed = format_speed(item.bytes_per_sec);
            if speed != "--" {
                detail.push_str(" · ");
                detail.push_str(&speed);
            }
            let eta = format_eta(item.eta_seconds);
            if !eta.is_empty() {
                detail.push_str(" · ");
                detail.push_str(&eta);
            }
            (pct, detail)
        }
        TransferPhaseView::Installing => (
            tr("transfer.installing").to_owned(),
            message(
                "transfer.installing_size",
                &[("size", &format_bytes(item.total_bytes))],
            ),
        ),
        TransferPhaseView::Completed { detail } => {
            let (badge, description) = if item.is_apk {
                (
                    "transfer.installed",
                    message("transfer.installed_file", &[("file", &item.file_name)]),
                )
            } else {
                let description = detail.strip_prefix("Saved to ").map_or_else(
                    || detail.clone(),
                    |path| message("transfer.saved", &[("path", path)]),
                );
                ("transfer.sent", description)
            };
            (tr(badge).to_owned(), description)
        }
        TransferPhaseView::Cancelled => (
            tr("transfer.cancelled").to_owned(),
            if item.bytes_transferred > 0 && item.total_bytes > 0 {
                message(
                    "transfer.stopped",
                    &[
                        ("done", &format_bytes(item.bytes_transferred)),
                        ("total", &format_bytes(item.total_bytes)),
                    ],
                )
            } else {
                tr("transfer.cancelled_detail").to_owned()
            },
        ),
        TransferPhaseView::Failed { error } => (
            tr("transfer.failed").to_owned(),
            message("transfer.error", &[("error", error)]),
        ),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OverlayRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl OverlayRect {
    pub fn contains(self, x: i32, y: i32) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowButtonAction {
    Cancel(u64),
    Dismiss(u64),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OverlayRowHitbox {
    pub item_id: u64,
    pub action: RowButtonAction,
    pub rect: OverlayRect,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OverlayGeometry {
    pub width: i32,
    pub height: i32,
    pub visible_count: usize,
    pub extra_queued: usize,
    pub row_height: i32,
    pub header_height: i32,
    pub footer_height: i32,
    pub padding: i32,
    pub row_gap: i32,
    pub hitboxes: Vec<OverlayRowHitbox>,
}

/// Computes compact, DPI-scaled frosted-glass overlay geometry and clickable button rectangles.
pub fn compute_overlay_geometry(items: &[TransferItemView], dpi: u32) -> Option<OverlayGeometry> {
    if items.is_empty() {
        return None;
    }
    let scale = (dpi.max(96) as f32) / 96.0;
    let s = |px: i32| -> i32 { ((px as f32) * scale).round().max(1.0) as i32 };

    let max_rows = 3usize;
    let visible_count = items.len().min(max_rows);
    let extra_queued = items.len().saturating_sub(max_rows);

    let width = s(380);
    let padding = s(14);
    let header_height = s(28);
    let row_height = s(74);
    let row_gap = s(10);
    let footer_height = if extra_queued > 0 { s(22) } else { 0 };

    let rows_total =
        (visible_count as i32) * row_height + ((visible_count.saturating_sub(1)) as i32) * row_gap;
    let height = padding + header_height + s(8) + rows_total + footer_height + padding;

    let mut hitboxes = Vec::with_capacity(visible_count);
    let mut y = padding + header_height + s(8);
    for item in items.iter().take(visible_count) {
        let btn_w = if item.phase.is_active() { s(64) } else { s(28) };
        let btn_h = s(28);
        let btn_right = width - padding - s(10);
        let btn_left = btn_right - btn_w;
        let btn_top = y + s(10);
        let btn_bottom = btn_top + btn_h;
        let action = if item.phase.is_active() {
            RowButtonAction::Cancel(item.id)
        } else {
            RowButtonAction::Dismiss(item.id)
        };
        hitboxes.push(OverlayRowHitbox {
            item_id: item.id,
            action,
            rect: OverlayRect {
                left: btn_left,
                top: btn_top,
                right: btn_right,
                bottom: btn_bottom,
            },
        });
        y += row_height + row_gap;
    }

    Some(OverlayGeometry {
        width,
        height,
        visible_count,
        extra_queued,
        row_height,
        header_height,
        footer_height,
        padding,
        row_gap,
        hitboxes,
    })
}

pub fn hit_test_overlay(geo: &OverlayGeometry, x: i32, y: i32) -> Option<RowButtonAction> {
    geo.hitboxes
        .iter()
        .find(|h| h.rect.contains(x, y))
        .map(|h| h.action)
}

#[cfg(windows)]
mod win32_impl {
    use core::ffi::c_void;
    use std::cell::RefCell;
    use std::ffi::OsStr;
    use std::mem::{size_of, zeroed};
    use std::os::windows::ffi::OsStrExt;
    use std::rc::Rc;

    use miravryn_i18n::{count, message, tr};
    use tracing::warn;
    use windows::Win32::Foundation::{
        COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
    };
    use windows::Win32::Graphics::Dwm::{
        DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmSetWindowAttribute,
    };
    use windows::Win32::Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BeginPaint, BitBlt, CLEARTYPE_QUALITY,
        ClientToScreen, CreateCompatibleDC, CreateDIBSection, CreateFontW, CreateRoundRectRgn,
        DIB_RGB_COLORS, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_PATH_ELLIPSIS, DT_RIGHT,
        DT_SINGLELINE, DT_VCENTER, DeleteDC, DeleteObject, DrawTextW, EndPaint, GetMonitorInfoW,
        HDC, HFONT, HGDIOBJ, HRGN, InvalidateRect, MONITOR_DEFAULTTONEAREST, MONITORINFO,
        MonitorFromWindow, PAINTSTRUCT, SRCCOPY, SelectObject, SetBkMode, SetTextColor,
        SetWindowRgn, TRANSPARENT,
    };
    use windows::Win32::UI::HiDpi::GetDpiForWindow;
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CS_HREDRAW, CS_VREDRAW, CreateWindowExW, DefWindowProcW, DestroyWindow, GWLP_HINSTANCE,
        GWLP_USERDATA, GetClientRect, GetWindowLongPtrW, HWND_TOP, IDC_ARROW, IDC_HAND, IsIconic,
        IsWindow, IsWindowVisible, LoadCursorW, MA_NOACTIVATE, RegisterClassExW, SW_HIDE,
        SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOZORDER, SetCursor, SetWindowLongPtrW,
        SetWindowPos, ShowWindow, WM_ERASEBKGND, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE,
        WM_MOUSEMOVE, WM_NCHITTEST, WM_PAINT, WNDCLASSEXW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
        WS_POPUP,
    };
    use windows::core::PCWSTR;

    use super::{
        OverlayGeometry, RowButtonAction, TransferItemView, TransferPhaseView, TransferUiHooks,
        compute_overlay_geometry, format_item_status_lines, hit_test_overlay,
    };

    const WM_MOUSELEAVE_MSG: u32 = 0x02A3;

    // Miravryn Midnight Sapphire Frosted Glass palette (WCAG AA verified, zero green):
    // Shell tint: #0E1420 @ 82% acrylic; Card fill: #182234 @ 90%;
    // Text #F4F7FB (14.84:1), Meta #A7B8CF (7.90:1), Completed Path #CBD9EC (11.14:1),
    // Glacier Sky #38BDF8 (7.44:1), Sapphire Deep #2563EB, Ice Blue #7DD3FC (9.56:1),
    // Warm Champagne #F5C469 (9.86:1), Soft Rose #FB7185 (5.92:1),
    // Glass Rim #6B85A8 (4.87:1), Button Rest #223047 / Border #7B95B8 (5.19:1), Hover #2C3D59, Active #1B263B.
    #[derive(Clone, Copy)]
    struct Rgba {
        r: u8,
        g: u8,
        b: u8,
        a: u8,
    }

    impl Rgba {
        const fn new(r: u8, g: u8, b: u8, a: u8) -> Self {
            Self { r, g, b, a }
        }

        const fn rgb(r: u8, g: u8, b: u8) -> Self {
            Self { r, g, b, a: 255 }
        }

        const fn colorref(self) -> COLORREF {
            COLORREF((self.r as u32) | ((self.g as u32) << 8) | ((self.b as u32) << 16))
        }
    }

    const RGB_SHELL_BASE: Rgba = Rgba::rgb(0x0E, 0x14, 0x20);
    const RGB_CARD_BG: Rgba = Rgba::new(0x18, 0x22, 0x34, 0xEC);
    const RGB_CARD_BORDER: Rgba = Rgba::new(0x4E, 0x67, 0x8A, 0xB8);
    const RGB_CARD_TOP_EDGE: Rgba = Rgba::new(0x88, 0xA8, 0xD4, 0x60);
    const RGB_GLASS_RIM: Rgba = Rgba::new(0x6B, 0x85, 0xA8, 0xE8);
    const RGB_GLASS_HIGHLIGHT: Rgba = Rgba::new(0x9D, 0xB8, 0xDE, 0x90);
    const RGB_TEXT: Rgba = Rgba::rgb(0xF4, 0xF7, 0xFB);
    const RGB_MUTED: Rgba = Rgba::rgb(0xA7, 0xB8, 0xCF);
    const RGB_PATH_TEXT: Rgba = Rgba::rgb(0xCB, 0xD9, 0xEC);
    const RGB_SAPPHIRE: Rgba = Rgba::rgb(0x25, 0x63, 0xEB);
    const RGB_GLACIER: Rgba = Rgba::rgb(0x38, 0xBD, 0xF8);
    const RGB_ICE_BLUE: Rgba = Rgba::rgb(0x7D, 0xD3, 0xFC);
    const RGB_CHAMPAGNE: Rgba = Rgba::rgb(0xF5, 0xC4, 0x69);
    const RGB_ROSE: Rgba = Rgba::rgb(0xFB, 0x71, 0x85);
    const RGB_BTN_REST: Rgba = Rgba::rgb(0x22, 0x30, 0x47);
    const RGB_BTN_HOVER: Rgba = Rgba::rgb(0x2C, 0x3D, 0x59);
    const RGB_BTN_ACTIVE: Rgba = Rgba::rgb(0x1B, 0x26, 0x3B);
    const RGB_BTN_BORDER: Rgba = Rgba::rgb(0x7B, 0x95, 0xB8);
    const RGB_BTN_BORDER_HOVER: Rgba = Rgba::rgb(0xA7, 0xC7, 0xEE);
    const RGB_TRACK: Rgba = Rgba::rgb(0x55, 0x6D, 0x91);

    #[repr(C)]
    struct AccentPolicy {
        accent_state: u32,
        accent_flags: u32,
        gradient_color: u32,
        animation_id: u32,
    }

    #[repr(C)]
    struct WindowCompositionAttribData {
        attrib: u32,
        pv_data: *mut c_void,
        cb_data: usize,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetModuleHandleW(lp_module_name: *const u16) -> isize;
        fn GetProcAddress(h_module: isize, lp_proc_name: *const u8) -> *const c_void;
    }

    fn enable_windows_acrylic_backdrop(hwnd: HWND) -> bool {
        type SetWcaFn = unsafe extern "system" fn(HWND, *mut WindowCompositionAttribData) -> i32;
        const WCA_ACCENT_POLICY: u32 = 19;
        const ACCENT_ENABLE_ACRYLICBLURBEHIND: u32 = 4;
        const ACCENT_ENABLE_BLURBEHIND: u32 = 3;

        let user32_name = to_wide("user32.dll");
        let hmod = unsafe { GetModuleHandleW(user32_name.as_ptr()) };
        if hmod == 0 {
            return false;
        }
        let proc =
            unsafe { GetProcAddress(hmod, c"SetWindowCompositionAttribute".as_ptr().cast::<u8>()) };
        if proc.is_null() {
            return false;
        }
        let set_wca: SetWcaFn = unsafe { core::mem::transmute(proc) };

        // GradientColor format is 0xAABBGGRR -> #0E1420 at 0xD2 (82%) opacity.
        let mut policy = AccentPolicy {
            accent_state: ACCENT_ENABLE_ACRYLICBLURBEHIND,
            accent_flags: 2,
            gradient_color: 0xD220_140E,
            animation_id: 0,
        };
        let mut data = WindowCompositionAttribData {
            attrib: WCA_ACCENT_POLICY,
            pv_data: (&raw mut policy).cast::<c_void>(),
            cb_data: size_of::<AccentPolicy>(),
        };
        let ok = unsafe { set_wca(hwnd, &mut data) };
        if ok != 0 {
            return true;
        }

        let mut blur_policy = AccentPolicy {
            accent_state: ACCENT_ENABLE_BLURBEHIND,
            accent_flags: 0,
            gradient_color: 0,
            animation_id: 0,
        };
        let mut blur_data = WindowCompositionAttribData {
            attrib: WCA_ACCENT_POLICY,
            pv_data: (&raw mut blur_policy).cast::<c_void>(),
            cb_data: size_of::<AccentPolicy>(),
        };
        unsafe { set_wca(hwnd, &mut blur_data) != 0 }
    }

    struct OverlayState {
        parent: HWND,
        hwnd: HWND,
        hooks: TransferUiHooks,
        items: Vec<TransferItemView>,
        geometry: Option<OverlayGeometry>,
        hovered_action: Option<RowButtonAction>,
        pressed_action: Option<RowButtonAction>,
        tracking_leave: bool,
        hover_paused: bool,
        acrylic_active: bool,
        last_rgn_size: (i32, i32),
    }

    pub struct Win32TransferOverlay {
        state: Rc<RefCell<OverlayState>>,
    }

    impl std::fmt::Debug for Win32TransferOverlay {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.debug_struct("Win32TransferOverlay")
                .finish_non_exhaustive()
        }
    }

    fn to_wide(s: &str) -> Vec<u16> {
        OsStr::new(s)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    fn class_name_wide() -> Vec<u16> {
        to_wide("MiravrynTransferOverlay")
    }

    fn ensure_class_registered(hinstance: HINSTANCE) {
        static REGISTERED: std::sync::Once = std::sync::Once::new();
        REGISTERED.call_once(|| unsafe {
            let cls_name = class_name_wide();
            let wc = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(overlay_wnd_proc),
                hInstance: hinstance,
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                lpszClassName: PCWSTR(cls_name.as_ptr()),
                ..zeroed()
            };
            let _ = RegisterClassExW(&wc);
        });
    }

    impl Win32TransferOverlay {
        pub fn new(parent: HWND, hooks: TransferUiHooks) -> Option<Self> {
            unsafe {
                let hinstance = HINSTANCE(GetWindowLongPtrW(parent, GWLP_HINSTANCE) as *mut _);
                ensure_class_registered(hinstance);

                let state = Rc::new(RefCell::new(OverlayState {
                    parent,
                    hwnd: HWND::default(),
                    hooks,
                    items: Vec::new(),
                    geometry: None,
                    hovered_action: None,
                    pressed_action: None,
                    tracking_leave: false,
                    hover_paused: false,
                    acrylic_active: false,
                    last_rgn_size: (0, 0),
                }));

                let cls_name = class_name_wide();
                let title = to_wide(tr("transfer.window_title"));
                let ptr = Rc::into_raw(Rc::clone(&state));
                let hwnd = match CreateWindowExW(
                    WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                    PCWSTR(cls_name.as_ptr()),
                    PCWSTR(title.as_ptr()),
                    WS_POPUP,
                    0,
                    0,
                    380,
                    118,
                    parent,
                    None,
                    hinstance,
                    Some(ptr as *const _),
                ) {
                    Ok(h) => h,
                    Err(e) => {
                        let _ = Rc::from_raw(ptr);
                        warn!("Failed to create transfer overlay window: {e}");
                        return None;
                    }
                };

                let acrylic_active = enable_windows_acrylic_backdrop(hwnd);
                {
                    let mut st = state.borrow_mut();
                    st.hwnd = hwnd;
                    st.acrylic_active = acrylic_active;
                }

                let corner_pref = DWMWCP_ROUND;
                let _ = DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_WINDOW_CORNER_PREFERENCE,
                    &corner_pref as *const _ as *const _,
                    size_of::<windows::Win32::Graphics::Dwm::DWM_WINDOW_CORNER_PREFERENCE>() as u32,
                );

                Some(Self { state })
            }
        }

        pub fn refresh(&self) -> bool {
            let (hwnd, hooks) = {
                let st = self.state.borrow();
                (st.hwnd, st.hooks.clone())
            };
            if hwnd.0.is_null() {
                return false;
            }
            let items = (hooks.snapshot)();
            let has_items = !items.is_empty();
            let release_hover = {
                let mut st = self.state.borrow_mut();
                let dpi = unsafe { GetDpiForWindow(hwnd).max(96) };
                st.geometry = compute_overlay_geometry(&items, dpi);
                st.items = items;
                if let (Some(hovered), Some(geo)) = (st.hovered_action, st.geometry.as_ref()) {
                    if !geo.hitboxes.iter().any(|h| h.action == hovered) {
                        st.hovered_action = None;
                    }
                } else {
                    st.hovered_action = None;
                }
                if let (Some(pressed), Some(geo)) = (st.pressed_action, st.geometry.as_ref()) {
                    if !geo.hitboxes.iter().any(|h| h.action == pressed) {
                        st.pressed_action = None;
                    }
                } else {
                    st.pressed_action = None;
                }
                if !has_items && st.hover_paused {
                    st.hover_paused = false;
                    st.tracking_leave = false;
                    true
                } else {
                    false
                }
            };
            if release_hover {
                (hooks.set_hover_paused)(false);
            }
            self.reposition_and_redraw();
            has_items
        }

        pub fn reposition_and_redraw(&self) {
            unsafe {
                let (hwnd, parent, geo_opt, last_rgn_size) = {
                    let st = self.state.borrow();
                    (st.hwnd, st.parent, st.geometry.clone(), st.last_rgn_size)
                };
                if hwnd.0.is_null() || !IsWindow(hwnd).as_bool() {
                    return;
                }
                let Some(geo) = geo_opt else {
                    if IsWindowVisible(hwnd).as_bool() {
                        let _ = ShowWindow(hwnd, SW_HIDE);
                    }
                    return;
                };
                if !IsWindow(parent).as_bool()
                    || !IsWindowVisible(parent).as_bool()
                    || IsIconic(parent).as_bool()
                {
                    if IsWindowVisible(hwnd).as_bool() {
                        let _ = ShowWindow(hwnd, SW_HIDE);
                    }
                    return;
                }

                let mut client = RECT::default();
                if GetClientRect(parent, &mut client).is_err() {
                    return;
                }
                let mut pt_tl = POINT {
                    x: client.left,
                    y: client.top,
                };
                let mut pt_br = POINT {
                    x: client.right,
                    y: client.bottom,
                };
                if !ClientToScreen(parent, &mut pt_tl).as_bool()
                    || !ClientToScreen(parent, &mut pt_br).as_bool()
                {
                    return;
                }

                let dpi = GetDpiForWindow(parent).max(96);
                let scale = dpi as f32 / 96.0;
                let margin = ((14.0 * scale).round() as i32).max(10);

                let mut x = pt_br.x - geo.width - margin;
                let mut y = pt_br.y - geo.height - margin;

                let monitor = MonitorFromWindow(parent, MONITOR_DEFAULTTONEAREST);
                let mut mi = MONITORINFO {
                    cbSize: size_of::<MONITORINFO>() as u32,
                    ..zeroed()
                };
                if GetMonitorInfoW(monitor, &mut mi).as_bool() {
                    let work = mi.rcWork;
                    x = x.clamp(
                        work.left + margin,
                        (work.right - geo.width - margin).max(work.left + margin),
                    );
                    y = y.clamp(
                        work.top + margin,
                        (work.bottom - geo.height - margin).max(work.top + margin),
                    );
                }

                if last_rgn_size != (geo.width, geo.height) {
                    let radius = ((14.0 * scale).round() as i32).max(10);
                    let rgn: HRGN = CreateRoundRectRgn(
                        0,
                        0,
                        geo.width + 1,
                        geo.height + 1,
                        radius * 2,
                        radius * 2,
                    );
                    if !rgn.0.is_null() {
                        // Windows takes ownership of `rgn` when `SetWindowRgn` succeeds.
                        if SetWindowRgn(hwnd, rgn, true) == 0 {
                            let _ = DeleteObject(HGDIOBJ(rgn.0));
                        }
                    }
                    self.state.borrow_mut().last_rgn_size = (geo.width, geo.height);
                }

                let _ = SetWindowPos(
                    hwnd,
                    HWND_TOP,
                    x,
                    y,
                    geo.width,
                    geo.height,
                    SWP_NOACTIVATE | SWP_NOZORDER,
                );
                if !IsWindowVisible(hwnd).as_bool() {
                    let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                }
                let _ = InvalidateRect(hwnd, None, false);
            }
        }

        pub fn hide(&self) {
            unsafe {
                let hwnd = self.state.borrow().hwnd;
                if !hwnd.0.is_null() && IsWindow(hwnd).as_bool() {
                    let _ = ShowWindow(hwnd, SW_HIDE);
                }
            }
        }
    }

    impl Drop for Win32TransferOverlay {
        fn drop(&mut self) {
            unsafe {
                let hwnd = self.state.borrow().hwnd;
                if !hwnd.0.is_null() && IsWindow(hwnd).as_bool() {
                    let _ = DestroyWindow(hwnd);
                }
                self.state.borrow_mut().hwnd = HWND::default();
            }
        }
    }

    struct ArgbCanvas {
        w: i32,
        h: i32,
        pixels: Vec<u32>,
    }

    impl ArgbCanvas {
        fn new(w: i32, h: i32) -> Self {
            Self {
                w: w.max(1),
                h: h.max(1),
                pixels: vec![0; (w.max(1) as usize) * (h.max(1) as usize)],
            }
        }

        #[inline]
        fn blend_px(&mut self, x: i32, y: i32, color: Rgba, cov: f32) {
            if x < 0 || y < 0 || x >= self.w || y >= self.h || cov <= 0.001 {
                return;
            }
            let sa = ((color.a as f32) / 255.0 * cov.clamp(0.0, 1.0)).clamp(0.0, 1.0);
            if sa <= 0.001 {
                return;
            }
            let idx = (y as usize) * (self.w as usize) + (x as usize);
            let dst = self.pixels[idx];
            let da = ((dst >> 24) & 0xFF) as f32 / 255.0;
            let dr = ((dst >> 16) & 0xFF) as f32;
            let dg = ((dst >> 8) & 0xFF) as f32;
            let db = (dst & 0xFF) as f32;

            // Premultiplied source-over blend
            let inv = 1.0 - sa;
            let oa = sa + da * inv;
            let or = (color.r as f32) * sa + dr * inv;
            let og = (color.g as f32) * sa + dg * inv;
            let ob = (color.b as f32) * sa + db * inv;

            self.pixels[idx] = ((oa * 255.0).round().clamp(0.0, 255.0) as u32) << 24
                | ((or.round().clamp(0.0, 255.0)) as u32) << 16
                | ((og.round().clamp(0.0, 255.0)) as u32) << 8
                | ((ob.round().clamp(0.0, 255.0)) as u32);
        }

        fn fill_round_rect(
            &mut self,
            x0: i32,
            y0: i32,
            x1: i32,
            y1: i32,
            radius: f32,
            color: Rgba,
        ) {
            self.fill_round_rect_gradient(x0, y0, x1, y1, radius, color, color);
        }

        #[allow(clippy::too_many_arguments)]
        fn fill_round_rect_gradient(
            &mut self,
            x0: i32,
            y0: i32,
            x1: i32,
            y1: i32,
            radius: f32,
            left_col: Rgba,
            right_col: Rgba,
        ) {
            if x1 <= x0 || y1 <= y0 {
                return;
            }
            let r = radius
                .min((x1 - x0) as f32 * 0.5)
                .min((y1 - y0) as f32 * 0.5)
                .max(0.0);
            let cx_min = x0 as f32 + r;
            let cx_max = x1 as f32 - r;
            let cy_min = y0 as f32 + r;
            let cy_max = y1 as f32 - r;
            let span_x = (x1 - x0).max(1) as f32;

            for py in y0.max(0)..y1.min(self.h) {
                let fy = py as f32 + 0.5;
                let dy = if fy < cy_min {
                    cy_min - fy
                } else if fy > cy_max {
                    fy - cy_max
                } else {
                    0.0
                };
                for px in x0.max(0)..x1.min(self.w) {
                    let fx = px as f32 + 0.5;
                    let dx = if fx < cx_min {
                        cx_min - fx
                    } else if fx > cx_max {
                        fx - cx_max
                    } else {
                        0.0
                    };
                    let sdf = (dx * dx + dy * dy).sqrt() - r;
                    let cov = (0.5 - sdf).clamp(0.0, 1.0);
                    if cov > 0.001 {
                        let t = ((fx - x0 as f32) / span_x).clamp(0.0, 1.0);
                        let c = lerp_rgba(left_col, right_col, t);
                        self.blend_px(px, py, c, cov);
                    }
                }
            }
        }

        #[allow(clippy::too_many_arguments)]
        fn stroke_round_rect(
            &mut self,
            x0: i32,
            y0: i32,
            x1: i32,
            y1: i32,
            radius: f32,
            thickness: f32,
            color: Rgba,
        ) {
            if x1 <= x0 || y1 <= y0 {
                return;
            }
            let r = radius
                .min((x1 - x0) as f32 * 0.5)
                .min((y1 - y0) as f32 * 0.5)
                .max(0.0);
            let cx_min = x0 as f32 + r;
            let cx_max = x1 as f32 - r;
            let cy_min = y0 as f32 + r;
            let cy_max = y1 as f32 - r;
            let half_t = (thickness * 0.5).max(0.45);

            for py in y0.max(0)..y1.min(self.h) {
                let fy = py as f32 + 0.5;
                let dy = if fy < cy_min {
                    cy_min - fy
                } else if fy > cy_max {
                    fy - cy_max
                } else {
                    0.0
                };
                for px in x0.max(0)..x1.min(self.w) {
                    let fx = px as f32 + 0.5;
                    let dx = if fx < cx_min {
                        cx_min - fx
                    } else if fx > cx_max {
                        fx - cx_max
                    } else {
                        0.0
                    };
                    // Distance from outer rect boundary (inside is negative)
                    let outer = if dx > 0.0 && dy > 0.0 {
                        (dx * dx + dy * dy).sqrt() - r
                    } else {
                        let edge_x = (fx - x0 as f32).min(x1 as f32 - fx);
                        let edge_y = (fy - y0 as f32).min(y1 as f32 - fy);
                        -(edge_x.min(edge_y))
                    };
                    let ring_dist = (outer + half_t).abs() - half_t;
                    let cov = (0.5 - ring_dist).clamp(0.0, 1.0);
                    if cov > 0.001 {
                        self.blend_px(px, py, color, cov);
                    }
                }
            }
        }

        fn draw_segment(
            &mut self,
            x0: f32,
            y0: f32,
            x1: f32,
            y1: f32,
            thickness: f32,
            color: Rgba,
        ) {
            let half_t = (thickness * 0.5).max(0.5);
            let min_x = (x0.min(x1) - half_t - 1.5).floor().max(0.0) as i32;
            let max_x = (x0.max(x1) + half_t + 1.5).ceil().min(self.w as f32) as i32;
            let min_y = (y0.min(y1) - half_t - 1.5).floor().max(0.0) as i32;
            let max_y = (y0.max(y1) + half_t + 1.5).ceil().min(self.h as f32) as i32;

            let vx = x1 - x0;
            let vy = y1 - y0;
            let len_sq = vx * vx + vy * vy;

            for py in min_y..max_y {
                let fy = py as f32 + 0.5;
                for px in min_x..max_x {
                    let fx = px as f32 + 0.5;
                    let t = if len_sq > 0.0001 {
                        (((fx - x0) * vx + (fy - y0) * vy) / len_sq).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    let proj_x = x0 + t * vx;
                    let proj_y = y0 + t * vy;
                    let d = ((fx - proj_x).powi(2) + (fy - proj_y).powi(2)).sqrt() - half_t;
                    let cov = (0.5 - d).clamp(0.0, 1.0);
                    if cov > 0.001 {
                        self.blend_px(px, py, color, cov);
                    }
                }
            }
        }

        fn draw_diamond_emblem(&mut self, cx: f32, cy: f32, radius: f32) {
            let min_x = (cx - radius - 2.0).floor().max(0.0) as i32;
            let max_x = (cx + radius + 2.0).ceil().min(self.w as f32) as i32;
            let min_y = (cy - radius - 2.0).floor().max(0.0) as i32;
            let max_y = (cy + radius + 2.0).ceil().min(self.h as f32) as i32;
            let inv_sqrt2 = core::f32::consts::FRAC_1_SQRT_2;

            for py in min_y..max_y {
                let fy = py as f32 + 0.5 - cy;
                for px in min_x..max_x {
                    let fx = px as f32 + 0.5 - cx;
                    let d = ((fx.abs() + fy.abs()) - radius) * inv_sqrt2;
                    let cov = (0.5 - d).clamp(0.0, 1.0);
                    if cov > 0.001 {
                        let t = ((fx / radius + 1.0) * 0.5).clamp(0.0, 1.0);
                        let col = lerp_rgba(RGB_SAPPHIRE, RGB_GLACIER, t);
                        self.blend_px(px, py, col, cov);
                    }
                }
            }
            // Crisp inner facet accent
            let inner = radius * 0.45;
            self.draw_segment(cx - inner, cy, cx, cy - inner, 1.3, RGB_TEXT);
            self.draw_segment(cx, cy - inner, cx + inner, cy, 1.3, RGB_ICE_BLUE);
        }
    }

    fn lerp_rgba(a: Rgba, b: Rgba, t: f32) -> Rgba {
        let u = 1.0 - t;
        Rgba {
            r: ((a.r as f32) * u + (b.r as f32) * t).round() as u8,
            g: ((a.g as f32) * u + (b.g as f32) * t).round() as u8,
            b: ((a.b as f32) * u + (b.b as f32) * t).round() as u8,
            a: ((a.a as f32) * u + (b.a as f32) * t).round() as u8,
        }
    }

    fn tint_on_card(col: Rgba, alpha: u8) -> Rgba {
        Rgba::new(col.r, col.g, col.b, alpha)
    }

    unsafe fn blit_argb_canvas(hdc: HDC, canvas: &ArgbCanvas) {
        unsafe {
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: canvas.w,
                    biHeight: -canvas.h,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..zeroed()
                },
                ..zeroed()
            };
            let mem_dc = CreateCompatibleDC(hdc);
            let mut bits: *mut c_void = core::ptr::null_mut();
            let dib = CreateDIBSection(mem_dc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
                .unwrap_or_default();
            if !dib.0.is_null() && !bits.is_null() {
                let dst_slice =
                    core::slice::from_raw_parts_mut(bits.cast::<u32>(), canvas.pixels.len());
                dst_slice.copy_from_slice(&canvas.pixels);
                let old_bmp = SelectObject(mem_dc, HGDIOBJ(dib.0));
                let _ = BitBlt(hdc, 0, 0, canvas.w, canvas.h, mem_dc, 0, 0, SRCCOPY);
                SelectObject(mem_dc, old_bmp);
                let _ = DeleteObject(HGDIOBJ(dib.0));
            }
            let _ = DeleteDC(mem_dc);
        }
    }

    /// Renders ClearType GDI text onto a solid RGB scratch DIB matching the local card/shell
    /// color, then transfers every glyph pixel to the main premultiplied ARGB buffer at `alpha=255`
    /// so text remains crisp and 100% opaque above Windows Acrylic blur.
    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_crisp_text(
        canvas: &mut ArgbCanvas,
        ref_hdc: HDC,
        font: HFONT,
        text: &str,
        rect: RECT,
        fg: Rgba,
        local_bg: Rgba,
        flags: windows::Win32::Graphics::Gdi::DRAW_TEXT_FORMAT,
    ) {
        let tw = (rect.right - rect.left).max(0);
        let th = (rect.bottom - rect.top).max(0);
        if tw == 0 || th == 0 || text.is_empty() {
            return;
        }
        unsafe {
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: tw,
                    biHeight: -th,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..zeroed()
                },
                ..zeroed()
            };
            let scratch_dc = CreateCompatibleDC(ref_hdc);
            let mut bits: *mut c_void = core::ptr::null_mut();
            let dib = CreateDIBSection(scratch_dc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
                .unwrap_or_default();
            if !dib.0.is_null() && !bits.is_null() {
                let total = (tw as usize) * (th as usize);
                let px_slice = core::slice::from_raw_parts_mut(bits.cast::<u32>(), total);
                let bg_word =
                    ((local_bg.r as u32) << 16) | ((local_bg.g as u32) << 8) | (local_bg.b as u32);
                px_slice.fill(bg_word);

                let old_bmp = SelectObject(scratch_dc, HGDIOBJ(dib.0));
                let old_font = SelectObject(scratch_dc, HGDIOBJ(font.0));
                let _ = SetBkMode(scratch_dc, TRANSPARENT);
                let _ = SetTextColor(scratch_dc, fg.colorref());

                let mut local_rect = RECT {
                    left: 0,
                    top: 0,
                    right: tw,
                    bottom: th,
                };
                let mut wide: Vec<u16> = OsStr::new(text).encode_wide().collect();
                if !wide.is_empty() {
                    let _ = DrawTextW(scratch_dc, &mut wide, &mut local_rect, flags);
                }

                for y in 0..th {
                    let dy = rect.top + y;
                    if dy < 0 || dy >= canvas.h {
                        continue;
                    }
                    let src_row = (y as usize) * (tw as usize);
                    let dst_row = (dy as usize) * (canvas.w as usize);
                    for x in 0..tw {
                        let dx = rect.left + x;
                        if dx < 0 || dx >= canvas.w {
                            continue;
                        }
                        let raw = px_slice[src_row + (x as usize)] & 0x00FF_FFFF;
                        if raw != bg_word {
                            canvas.pixels[dst_row + (dx as usize)] = 0xFF00_0000 | raw;
                        }
                    }
                }

                SelectObject(scratch_dc, old_font);
                SelectObject(scratch_dc, old_bmp);
                let _ = DeleteObject(HGDIOBJ(dib.0));
            }
            let _ = DeleteDC(scratch_dc);
        }
    }

    fn draw_phase_glyph(
        canvas: &mut ArgbCanvas,
        cx: f32,
        cy: f32,
        s_scale: f32,
        item: &TransferItemView,
        accent: Rgba,
    ) {
        let box_half = (13.0 * s_scale).round() as i32;
        let x0 = cx.round() as i32 - box_half;
        let y0 = cy.round() as i32 - box_half;
        let x1 = cx.round() as i32 + box_half;
        let y1 = cy.round() as i32 + box_half;
        let r = 7.0 * s_scale;
        canvas.fill_round_rect(x0, y0, x1, y1, r, tint_on_card(accent, 0x26));
        canvas.stroke_round_rect(x0, y0, x1, y1, r, 1.0, tint_on_card(accent, 0x88));

        let stroke = (1.8 * s_scale).max(1.4);
        match &item.phase {
            TransferPhaseView::Completed { .. } => {
                // Vector checkmark (zero emoji)
                canvas.draw_segment(
                    cx - 5.0 * s_scale,
                    cy + 0.5 * s_scale,
                    cx - 1.2 * s_scale,
                    cy + 4.3 * s_scale,
                    stroke,
                    accent,
                );
                canvas.draw_segment(
                    cx - 1.2 * s_scale,
                    cy + 4.3 * s_scale,
                    cx + 5.5 * s_scale,
                    cy - 3.8 * s_scale,
                    stroke,
                    accent,
                );
            }
            TransferPhaseView::Installing => {
                // Package / APK diamond + core bar
                let u = 4.8 * s_scale;
                canvas.draw_segment(cx, cy - u, cx + u, cy, stroke * 0.85, accent);
                canvas.draw_segment(cx + u, cy, cx, cy + u, stroke * 0.85, accent);
                canvas.draw_segment(cx, cy + u, cx - u, cy, stroke * 0.85, accent);
                canvas.draw_segment(cx - u, cy, cx, cy - u, stroke * 0.85, accent);
            }
            TransferPhaseView::Failed { .. } => {
                // Vector alert mark
                canvas.draw_segment(
                    cx,
                    cy - 5.0 * s_scale,
                    cx,
                    cy + 1.4 * s_scale,
                    stroke,
                    accent,
                );
                canvas.draw_segment(
                    cx,
                    cy + 4.2 * s_scale,
                    cx,
                    cy + 4.6 * s_scale,
                    stroke * 1.1,
                    accent,
                );
            }
            TransferPhaseView::Cancelled => {
                // Neutral slash
                canvas.draw_segment(
                    cx - 4.2 * s_scale,
                    cy + 4.2 * s_scale,
                    cx + 4.2 * s_scale,
                    cy - 4.2 * s_scale,
                    stroke,
                    accent,
                );
            }
            TransferPhaseView::Queued | TransferPhaseView::Transferring => {
                // Upward send arrow
                canvas.draw_segment(
                    cx,
                    cy + 5.0 * s_scale,
                    cx,
                    cy - 4.5 * s_scale,
                    stroke,
                    accent,
                );
                canvas.draw_segment(
                    cx,
                    cy - 4.5 * s_scale,
                    cx - 3.8 * s_scale,
                    cy - 0.5 * s_scale,
                    stroke,
                    accent,
                );
                canvas.draw_segment(
                    cx,
                    cy - 4.5 * s_scale,
                    cx + 3.8 * s_scale,
                    cy - 0.5 * s_scale,
                    stroke,
                    accent,
                );
            }
        }
    }

    unsafe fn paint_overlay(hwnd: HWND, st: &OverlayState) {
        unsafe {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            if hdc.0.is_null() {
                return;
            }

            let mut client = RECT::default();
            if GetClientRect(hwnd, &mut client).is_err() {
                let _ = EndPaint(hwnd, &ps);
                return;
            }
            let w = (client.right - client.left).max(1);
            let h = (client.bottom - client.top).max(1);

            let mut canvas = ArgbCanvas::new(w, h);
            let dpi = GetDpiForWindow(hwnd).max(96) as i32;
            let scale = dpi as f32 / 96.0;
            let s = |px: i32| -> i32 { ((px as f32) * scale).round().max(1.0) as i32 };

            let shell_radius = s(14) as f32;
            let shell_fill = if st.acrylic_active {
                Rgba::new(0x14, 0x1E, 0x30, 0x26)
            } else {
                Rgba::new(RGB_SHELL_BASE.r, RGB_SHELL_BASE.g, RGB_SHELL_BASE.b, 0xF5)
            };
            canvas.fill_round_rect(0, 0, w, h, shell_radius, shell_fill);
            canvas.stroke_round_rect(0, 0, w, h, shell_radius, 1.2, RGB_GLASS_RIM);
            // Specular top frosted highlight strip
            canvas.draw_segment(
                shell_radius,
                1.0,
                w as f32 - shell_radius,
                1.0,
                1.0,
                RGB_GLASS_HIGHLIGHT,
            );

            if let Some(ref geo) = st.geometry {
                let title_font = create_ui_font(dpi, 10, true);
                let body_font = create_ui_font(dpi, 9, true);
                let meta_font = create_ui_font(dpi, 8, false);

                // Geometric Miravryn diamond mark beside header title (zero emoji)
                let hdr_cy = (geo.padding + geo.header_height / 2) as f32;
                let emblem_cx = (geo.padding + s(8)) as f32;
                canvas.draw_diamond_emblem(emblem_cx, hdr_cy, 7.0 * scale);

                let active_count = st.items.iter().filter(|i| i.phase.is_active()).count();
                let header_text = if active_count == 0 {
                    tr("transfer.title").to_owned()
                } else if active_count == 1 {
                    tr("transfer.title_single").to_owned()
                } else {
                    count(
                        "transfer.title_active_one",
                        "transfer.title_active",
                        active_count as u64,
                    )
                };
                let any_paused = st.hover_paused || st.items.iter().any(|i| i.dismiss_paused);
                let title_left = geo.padding + s(22);
                let title_right = if any_paused {
                    geo.width - geo.padding - s(76)
                } else {
                    geo.width - geo.padding
                };
                draw_crisp_text(
                    &mut canvas,
                    hdc,
                    title_font,
                    &header_text,
                    RECT {
                        left: title_left,
                        top: geo.padding,
                        right: title_right,
                        bottom: geo.padding + geo.header_height,
                    },
                    RGB_TEXT,
                    RGB_SHELL_BASE,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                );

                if any_paused {
                    draw_crisp_text(
                        &mut canvas,
                        hdc,
                        meta_font,
                        tr("transfer.pinned"),
                        RECT {
                            left: title_right,
                            top: geo.padding,
                            right: geo.width - geo.padding,
                            bottom: geo.padding + geo.header_height,
                        },
                        RGB_ICE_BLUE,
                        RGB_SHELL_BASE,
                        DT_RIGHT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                    );
                }

                let mut y = geo.padding + geo.header_height + s(8);
                let card_bg_opaque = Rgba::rgb(RGB_CARD_BG.r, RGB_CARD_BG.g, RGB_CARD_BG.b);

                for (idx, item) in st.items.iter().take(geo.visible_count).enumerate() {
                    let card_l = geo.padding;
                    let card_t = y;
                    let card_r = geo.width - geo.padding;
                    let card_b = y + geo.row_height;
                    let card_radius = s(10) as f32;

                    canvas.fill_round_rect(
                        card_l,
                        card_t,
                        card_r,
                        card_b,
                        card_radius,
                        RGB_CARD_BG,
                    );
                    canvas.stroke_round_rect(
                        card_l,
                        card_t,
                        card_r,
                        card_b,
                        card_radius,
                        1.0,
                        RGB_CARD_BORDER,
                    );
                    canvas.draw_segment(
                        card_l as f32 + card_radius,
                        card_t as f32 + 1.0,
                        card_r as f32 - card_radius,
                        card_t as f32 + 1.0,
                        1.0,
                        RGB_CARD_TOP_EDGE,
                    );

                    let (badge_text, subtitle) = format_item_status_lines(item);
                    let accent = match item.phase {
                        TransferPhaseView::Transferring => RGB_GLACIER,
                        TransferPhaseView::Installing => RGB_CHAMPAGNE,
                        TransferPhaseView::Completed { .. } => RGB_ICE_BLUE,
                        TransferPhaseView::Failed { .. } => RGB_ROSE,
                        TransferPhaseView::Queued | TransferPhaseView::Cancelled => RGB_MUTED,
                    };

                    // Left icon badge
                    let icon_cx = (card_l + s(22)) as f32;
                    let icon_cy = (card_t + s(24)) as f32;
                    draw_phase_glyph(&mut canvas, icon_cx, icon_cy, scale, item, accent);

                    let hitbox = &geo.hitboxes[idx];
                    let btn_hovered = st.hovered_action == Some(hitbox.action);
                    let btn_pressed = st.pressed_action == Some(hitbox.action);

                    let text_left = card_l + s(44);
                    let badge_w = s(64);
                    draw_crisp_text(
                        &mut canvas,
                        hdc,
                        body_font,
                        &item.file_name,
                        RECT {
                            left: text_left,
                            top: card_t + s(8),
                            right: hitbox.rect.left - badge_w - s(6),
                            bottom: card_t + s(32),
                        },
                        RGB_TEXT,
                        card_bg_opaque,
                        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
                    );

                    draw_crisp_text(
                        &mut canvas,
                        hdc,
                        meta_font,
                        &badge_text,
                        RECT {
                            left: hitbox.rect.left - badge_w - s(4),
                            top: card_t + s(8),
                            right: hitbox.rect.left - s(8),
                            bottom: card_t + s(32),
                        },
                        accent,
                        card_bg_opaque,
                        DT_RIGHT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                    );

                    // Interactive Cancel / Close button with rest/hover/active states
                    let btn_fill = if btn_pressed {
                        RGB_BTN_ACTIVE
                    } else if btn_hovered {
                        RGB_BTN_HOVER
                    } else {
                        RGB_BTN_REST
                    };
                    let btn_border = if btn_hovered || btn_pressed {
                        RGB_BTN_BORDER_HOVER
                    } else {
                        RGB_BTN_BORDER
                    };
                    let btn_r = s(7) as f32;
                    canvas.fill_round_rect(
                        hitbox.rect.left,
                        hitbox.rect.top,
                        hitbox.rect.right,
                        hitbox.rect.bottom,
                        btn_r,
                        btn_fill,
                    );
                    canvas.stroke_round_rect(
                        hitbox.rect.left,
                        hitbox.rect.top,
                        hitbox.rect.right,
                        hitbox.rect.bottom,
                        btn_r,
                        1.0,
                        btn_border,
                    );
                    let btn_label = if item.phase.is_active() {
                        tr("ui.cancel")
                    } else {
                        "×"
                    };
                    draw_crisp_text(
                        &mut canvas,
                        hdc,
                        meta_font,
                        btn_label,
                        RECT {
                            left: hitbox.rect.left,
                            top: hitbox.rect.top,
                            right: hitbox.rect.right,
                            bottom: hitbox.rect.bottom,
                        },
                        RGB_TEXT,
                        btn_fill,
                        DT_CENTER_SINGLELINE_FLAGS(),
                    );

                    // Pill progress track + gradient fill
                    let bar_l = text_left;
                    let bar_r = card_r - s(10);
                    let bar_t = card_t + s(38);
                    let bar_b = bar_t + s(6);
                    let bar_radius = s(3) as f32;
                    canvas.fill_round_rect(bar_l, bar_t, bar_r, bar_b, bar_radius, RGB_TRACK);

                    let ratio = item.progress_ratio();
                    let fill_w = (((bar_r - bar_l) as f32) * ratio).round() as i32;
                    if fill_w > 0 {
                        let fill_right = (bar_l + fill_w).min(bar_r);
                        let (grad_l, grad_r) = match item.phase {
                            TransferPhaseView::Transferring => (RGB_SAPPHIRE, RGB_GLACIER),
                            TransferPhaseView::Completed { .. } => (RGB_GLACIER, RGB_ICE_BLUE),
                            _ => (accent, accent),
                        };
                        canvas.fill_round_rect_gradient(
                            bar_l, bar_t, fill_right, bar_b, bar_radius, grad_l, grad_r,
                        );
                    }

                    // Subtitle line (transfer metrics, destination path, or error)
                    let sub_color = match item.phase {
                        TransferPhaseView::Failed { .. } => RGB_ROSE,
                        TransferPhaseView::Completed { .. } => RGB_PATH_TEXT,
                        _ => RGB_MUTED,
                    };
                    let sub_ellipsis = if matches!(item.phase, TransferPhaseView::Completed { .. })
                    {
                        DT_PATH_ELLIPSIS
                    } else {
                        DT_END_ELLIPSIS
                    };
                    draw_crisp_text(
                        &mut canvas,
                        hdc,
                        meta_font,
                        &subtitle,
                        RECT {
                            left: text_left,
                            top: card_t + s(48),
                            right: card_r - s(10),
                            bottom: card_b - s(6),
                        },
                        sub_color,
                        card_bg_opaque,
                        DT_LEFT | DT_VCENTER | DT_SINGLELINE | sub_ellipsis | DT_NOPREFIX,
                    );

                    // Subtle bottom auto-dismiss countdown hairline on finished cards
                    if let Some(rem) = item.remaining_dismiss_ratio {
                        let clamped = rem.clamp(0.0, 1.0);
                        let inset = s(10);
                        let span = ((card_r - inset) - (card_l + inset)).max(1);
                        let line_w = ((span as f32) * clamped).round() as i32;
                        if line_w > 1 {
                            canvas.fill_round_rect(
                                card_l + inset,
                                card_b - s(3),
                                card_l + inset + line_w,
                                card_b - s(1),
                                1.0,
                                tint_on_card(accent, 0xCC),
                            );
                        }
                    }

                    y += geo.row_height + geo.row_gap;
                }

                if geo.extra_queued > 0 {
                    draw_crisp_text(
                        &mut canvas,
                        hdc,
                        meta_font,
                        &message("transfer.more", &[("count", &geo.extra_queued.to_string())]),
                        RECT {
                            left: geo.padding,
                            top: geo.height - geo.padding - geo.footer_height,
                            right: geo.width - geo.padding,
                            bottom: geo.height - geo.padding,
                        },
                        RGB_MUTED,
                        RGB_SHELL_BASE,
                        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                    );
                }

                let _ = DeleteObject(HGDIOBJ(title_font.0));
                let _ = DeleteObject(HGDIOBJ(body_font.0));
                let _ = DeleteObject(HGDIOBJ(meta_font.0));
            }

            blit_argb_canvas(hdc, &canvas);
            let _ = EndPaint(hwnd, &ps);
        }
    }

    #[allow(non_snake_case)]
    const fn DT_CENTER_SINGLELINE_FLAGS() -> windows::Win32::Graphics::Gdi::DRAW_TEXT_FORMAT {
        windows::Win32::Graphics::Gdi::DRAW_TEXT_FORMAT(
            windows::Win32::Graphics::Gdi::DT_CENTER.0
                | DT_VCENTER.0
                | DT_SINGLELINE.0
                | DT_NOPREFIX.0,
        )
    }

    unsafe fn create_ui_font(dpi: i32, pt_size: i32, bold: bool) -> HFONT {
        let height = -((pt_size as f32 * dpi as f32) / 72.0).round() as i32;
        let face = to_wide(
            if miravryn_i18n::locale() == miravryn_i18n::Locale::Chinese {
                "Microsoft YaHei UI"
            } else {
                "Segoe UI"
            },
        );
        let mut face_buf = [0u16; 32];
        let copy_len = face.len().min(32);
        face_buf[..copy_len].copy_from_slice(&face[..copy_len]);
        unsafe {
            CreateFontW(
                height,
                0,
                0,
                0,
                if bold { 600 } else { 400 },
                0,
                0,
                0,
                0,
                0,
                0,
                CLEARTYPE_QUALITY.0 as u32,
                0,
                PCWSTR(face_buf.as_ptr()),
            )
        }
    }

    unsafe extern "system" fn overlay_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        unsafe {
            if msg == windows::Win32::UI::WindowsAndMessaging::WM_NCCREATE {
                let cs =
                    &*(lparam.0 as *const windows::Win32::UI::WindowsAndMessaging::CREATESTRUCTW);
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
                return DefWindowProcW(hwnd, msg, wparam, lparam);
            }

            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<OverlayState>;
            if ptr.is_null() {
                return DefWindowProcW(hwnd, msg, wparam, lparam);
            }

            if msg == windows::Win32::UI::WindowsAndMessaging::WM_NCDESTROY {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                let _ = Rc::from_raw(ptr);
                return DefWindowProcW(hwnd, msg, wparam, lparam);
            }

            let st_cell = &*ptr;
            match msg {
                WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
                WM_ERASEBKGND => LRESULT(1),
                WM_PAINT => {
                    let st = st_cell.borrow();
                    paint_overlay(hwnd, &st);
                    LRESULT(0)
                }
                WM_MOUSEMOVE => {
                    let x = (lparam.0 & 0xFFFF) as i16 as i32;
                    let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                    let (changed, needs_track, enter_pause, over_btn, hooks) = {
                        let mut st = st_cell.borrow_mut();
                        let action = st.geometry.as_ref().and_then(|g| hit_test_overlay(g, x, y));
                        let changed = st.hovered_action != action || !st.hover_paused;
                        st.hovered_action = action;
                        let needs_track = !st.tracking_leave;
                        st.tracking_leave = true;
                        let enter_pause = !st.hover_paused;
                        st.hover_paused = true;
                        (
                            changed,
                            needs_track,
                            enter_pause,
                            action.is_some(),
                            st.hooks.clone(),
                        )
                    };
                    if enter_pause {
                        (hooks.set_hover_paused)(true);
                    }
                    if needs_track {
                        let mut tme = TRACKMOUSEEVENT {
                            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                            dwFlags: TME_LEAVE,
                            hwndTrack: hwnd,
                            dwHoverTime: 0,
                        };
                        let _ = TrackMouseEvent(&mut tme);
                    }
                    let cursor_id = if over_btn { IDC_HAND } else { IDC_ARROW };
                    if let Ok(cur) = LoadCursorW(None, cursor_id) {
                        SetCursor(cur);
                    }
                    if changed {
                        let _ = InvalidateRect(hwnd, None, false);
                    }
                    LRESULT(0)
                }
                WM_MOUSELEAVE_MSG => {
                    let (changed, was_paused, hooks) = {
                        let mut st = st_cell.borrow_mut();
                        st.tracking_leave = false;
                        let was_paused = st.hover_paused;
                        st.hover_paused = false;
                        let was = st.hovered_action.is_some()
                            || st.pressed_action.is_some()
                            || was_paused;
                        st.hovered_action = None;
                        st.pressed_action = None;
                        (was, was_paused, st.hooks.clone())
                    };
                    if was_paused {
                        (hooks.set_hover_paused)(false);
                    }
                    if changed {
                        let _ = InvalidateRect(hwnd, None, false);
                    }
                    LRESULT(0)
                }
                WM_LBUTTONDOWN => {
                    let x = (lparam.0 & 0xFFFF) as i16 as i32;
                    let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                    let changed = {
                        let mut st = st_cell.borrow_mut();
                        let action = st.geometry.as_ref().and_then(|g| hit_test_overlay(g, x, y));
                        let changed = st.pressed_action != action;
                        st.pressed_action = action;
                        changed
                    };
                    if changed {
                        let _ = InvalidateRect(hwnd, None, false);
                    }
                    LRESULT(0)
                }
                WM_LBUTTONUP => {
                    let x = (lparam.0 & 0xFFFF) as i16 as i32;
                    let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                    let (act_opt, hooks, had_pressed) = {
                        let mut st = st_cell.borrow_mut();
                        let had = st.pressed_action.take();
                        let action = st.geometry.as_ref().and_then(|g| hit_test_overlay(g, x, y));
                        let fire = action.filter(|a| had.is_none() || had == Some(*a));
                        (fire, st.hooks.clone(), had.is_some())
                    };
                    if let Some(act) = act_opt {
                        match act {
                            RowButtonAction::Cancel(id) => (hooks.cancel)(id),
                            RowButtonAction::Dismiss(id) => (hooks.dismiss)(id),
                        }
                    } else if had_pressed {
                        let _ = InvalidateRect(hwnd, None, false);
                    }
                    LRESULT(0)
                }
                WM_NCHITTEST => LRESULT(windows::Win32::UI::WindowsAndMessaging::HTCLIENT as isize),
                _ => DefWindowProcW(hwnd, msg, wparam, lparam),
            }
        }
    }
}

#[cfg(windows)]
pub use win32_impl::Win32TransferOverlay;

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_item(id: u64, phase: TransferPhaseView) -> TransferItemView {
        TransferItemView {
            id,
            file_name: format!("sample_{id}.bin"),
            is_apk: false,
            bytes_transferred: 512 * 1024,
            total_bytes: 1024 * 1024,
            bytes_per_sec: 2.5 * 1024.0 * 1024.0,
            eta_seconds: Some(12),
            phase,
            remaining_dismiss_ratio: None,
            dismiss_paused: false,
        }
    }

    #[test]
    fn progress_formatting_and_eta_are_accurate() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(1536), "1.5 KB");
        assert_eq!(format_bytes(5 * 1024 * 1024), "5.0 MB");
        assert_eq!(format_speed(2.0 * 1024.0 * 1024.0), "2.0 MB/s");
        assert_eq!(format_eta(Some(0)), "<1s left");
        assert_eq!(format_eta(Some(65)), "1m 05s left");

        let item = sample_item(1, TransferPhaseView::Transferring);
        assert_eq!(item.percentage(), 50);
        let (badge, sub) = format_item_status_lines(&item);
        assert_eq!(badge, "50%");
        assert!(sub.contains("512.0 KB / 1.0 MB"));
        assert!(sub.contains("2.5 MB/s"));
        assert!(sub.contains("12s left"));
    }

    #[test]
    fn overlay_geometry_caps_rows_and_hit_tests_buttons() {
        let items = vec![
            sample_item(1, TransferPhaseView::Transferring),
            sample_item(2, TransferPhaseView::Queued),
            sample_item(
                3,
                TransferPhaseView::Completed {
                    detail: "/sdcard/Download/a.bin".to_owned(),
                },
            ),
            sample_item(4, TransferPhaseView::Queued),
        ];
        let geo = compute_overlay_geometry(&items, 96).expect("non-empty geometry");
        assert_eq!(geo.visible_count, 3);
        assert_eq!(geo.extra_queued, 1);
        assert_eq!(geo.hitboxes.len(), 3);
        assert_eq!(geo.hitboxes[0].action, RowButtonAction::Cancel(1));
        assert_eq!(geo.hitboxes[1].action, RowButtonAction::Cancel(2));
        assert_eq!(geo.hitboxes[2].action, RowButtonAction::Dismiss(3));

        let hb0 = geo.hitboxes[0].rect;
        assert_eq!(
            hit_test_overlay(&geo, hb0.left + 2, hb0.top + 2),
            Some(RowButtonAction::Cancel(1))
        );
        assert_eq!(hit_test_overlay(&geo, 5, 5), None);
    }
}
