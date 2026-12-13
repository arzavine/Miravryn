//! Windows Launcher chrome. The overlapped HWND retains the OS sizing frame,
//! system menu, keyboard shortcuts and Snap behavior.
pub const HEIGHT: f32 = 37.0;
pub const BUTTON: f32 = 45.0;

#[cfg(windows)]
mod win32 {
    use iced::window::{self, raw_window_handle::RawWindowHandle};
    use windows::Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::Gdi::{
            GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromRect, ScreenToClient,
        },
        UI::{
            HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi},
            Input::KeyboardAndMouse::{TME_LEAVE, TME_NONCLIENT, TRACKMOUSEEVENT, TrackMouseEvent},
            Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
            WindowsAndMessaging::*,
        },
    };

    const SUBCLASS_ID: usize = 1;
    const WM_MOUSELEAVE: u32 = 0x02A3;

    pub fn install(window: &dyn window::Window) -> bool {
        let Ok(handle) = window.window_handle() else {
            return false;
        };
        let RawWindowHandle::Win32(raw) = handle.as_raw() else {
            return false;
        };
        let hwnd = HWND(raw.hwnd.get() as *mut _);
        // iced runs this callback on the HWND's owning GUI thread.
        unsafe {
            let mut client = RECT::default();
            let mut outer = RECT::default();
            if GetClientRect(hwnd, &mut client).is_err() || GetWindowRect(hwnd, &mut outer).is_err()
            {
                return false;
            }
            if !SetWindowSubclass(hwnd, Some(dispatch), SUBCLASS_ID, 0).as_bool() {
                return false;
            }
            let mut left = outer.left + (outer.right - outer.left - client.right) / 2;
            let mut top = outer.top + (outer.bottom - outer.top - client.bottom) / 2;
            if let Some(work) = work_area(&outer) {
                left = left.min(work.right - client.right).max(work.left);
                top = top.min(work.bottom - client.bottom).max(work.top);
            }
            if SetWindowPos(
                hwnd,
                HWND::default(),
                left,
                top,
                client.right,
                client.bottom,
                SWP_FRAMECHANGED | SWP_NOZORDER | SWP_NOACTIVATE,
            )
            .is_err()
            {
                let _ = RemoveWindowSubclass(hwnd, Some(dispatch), SUBCLASS_ID);
                return false;
            }
            true
        }
    }

    unsafe extern "system" fn dispatch(
        hwnd: HWND,
        message: u32,
        w: WPARAM,
        l: LPARAM,
        _: usize,
        pressed: usize,
    ) -> LRESULT {
        // The host window proc owns all messages other than the custom nonclient area.
        unsafe {
            match message {
                WM_NCCALCSIZE if w.0 != 0 && l.0 != 0 => {
                    // The first member of NCCALCSIZE_PARAMS is the proposed client rectangle.
                    let bounds = &mut *(l.0 as *mut RECT);
                    if IsZoomed(hwnd).as_bool()
                        && let Some(work) = work_area(bounds)
                    {
                        bounds.left = bounds.left.max(work.left);
                        bounds.top = bounds.top.max(work.top);
                        bounds.right = bounds.right.min(work.right);
                        bounds.bottom = bounds.bottom.min(work.bottom);
                    }
                    return LRESULT(0);
                }
                WM_NCHITTEST => {
                    if let Some(hit) = hit_test(hwnd, l) {
                        return LRESULT(hit as isize);
                    }
                }
                WM_NCMOUSEMOVE if w.0 == HTMAXBUTTON as usize => {
                    let mut track = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE | TME_NONCLIENT,
                        hwndTrack: hwnd,
                        ..Default::default()
                    };
                    let _ = TrackMouseEvent(&mut track);
                    relay_maximize(hwnd, WM_MOUSEMOVE, l);
                    // The shell also receives caption hover for Windows 11 Snap Layouts.
                }
                WM_NCMOUSELEAVE => {
                    if pressed != 0 {
                        let _ = SetWindowSubclass(hwnd, Some(dispatch), SUBCLASS_ID, 0);
                    }
                    DefSubclassProc(hwnd, WM_MOUSELEAVE, WPARAM(0), LPARAM(0));
                }
                WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK if w.0 == HTMAXBUTTON as usize => {
                    let _ = SetWindowSubclass(hwnd, Some(dispatch), SUBCLASS_ID, 1);
                    return LRESULT(0);
                }
                WM_NCLBUTTONUP if w.0 == HTMAXBUTTON as usize => {
                    if pressed != 0 {
                        let _ = SetWindowSubclass(hwnd, Some(dispatch), SUBCLASS_ID, 0);
                        let command = if IsZoomed(hwnd).as_bool() {
                            SC_RESTORE
                        } else {
                            SC_MAXIMIZE
                        };
                        let _ = PostMessageW(hwnd, WM_SYSCOMMAND, WPARAM(command as usize), l);
                    }
                    return LRESULT(0);
                }
                WM_NCDESTROY => {
                    let _ = RemoveWindowSubclass(hwnd, Some(dispatch), SUBCLASS_ID);
                }
                _ => {}
            }
            DefSubclassProc(hwnd, message, w, l)
        }
    }

    unsafe fn work_area(bounds: &RECT) -> Option<RECT> {
        unsafe {
            let monitor = MonitorFromRect(bounds, MONITOR_DEFAULTTONEAREST);
            let mut info = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            GetMonitorInfoW(monitor, &mut info)
                .as_bool()
                .then_some(info.rcWork)
        }
    }

    fn screen_point(l: LPARAM) -> POINT {
        POINT {
            x: (l.0 as u16 as i16).into(),
            y: ((l.0 >> 16) as u16 as i16).into(),
        }
    }

    unsafe fn relay_maximize(hwnd: HWND, message: u32, l: LPARAM) {
        unsafe {
            let mut point = screen_point(l);
            if ScreenToClient(hwnd, &mut point).as_bool() {
                let packed = u32::from(point.x as u16) | (u32::from(point.y as u16) << 16);
                DefSubclassProc(hwnd, message, WPARAM(0), LPARAM(packed as isize));
            }
        }
    }

    unsafe fn hit_test(hwnd: HWND, l: LPARAM) -> Option<u32> {
        unsafe {
            let mut point = screen_point(l);
            let mut client = RECT::default();
            if !ScreenToClient(hwnd, &mut point).as_bool()
                || GetClientRect(hwnd, &mut client).is_err()
            {
                return None;
            }
            let dpi = GetDpiForWindow(hwnd);
            if dpi == 0 {
                return None;
            }
            if !IsZoomed(hwnd).as_bool() {
                let pad = GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi);
                let x = GetSystemMetricsForDpi(SM_CXSIZEFRAME, dpi) + pad;
                let y = GetSystemMetricsForDpi(SM_CYSIZEFRAME, dpi) + pad;
                let left = point.x < x;
                let right = point.x >= client.right - x;
                let top = point.y < y;
                let bottom = point.y >= client.bottom - y;
                match (left, right, top, bottom) {
                    (true, _, true, _) => return Some(HTTOPLEFT),
                    (_, true, true, _) => return Some(HTTOPRIGHT),
                    (true, _, _, true) => return Some(HTBOTTOMLEFT),
                    (_, true, _, true) => return Some(HTBOTTOMRIGHT),
                    (true, _, _, _) => return Some(HTLEFT),
                    (_, true, _, _) => return Some(HTRIGHT),
                    (_, _, true, _) => return Some(HTTOP),
                    (_, _, _, true) => return Some(HTBOTTOM),
                    _ => {}
                }
            }
            let scale = dpi as f32 / 96.0;
            if (0..(super::HEIGHT * scale).round() as i32).contains(&point.y) {
                let from_right = (client.right - point.x - 1) as f32 / scale;
                if from_right >= super::BUTTON * 3.0 {
                    return Some(HTCAPTION);
                }
                if (super::BUTTON..2.0 * super::BUTTON).contains(&from_right) {
                    return Some(HTMAXBUTTON);
                }
            }
            Some(HTCLIENT)
        }
    }
}

#[cfg(windows)]
pub use win32::install;
