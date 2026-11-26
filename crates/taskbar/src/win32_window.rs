use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::Win32::Foundation::{HWND, LPARAM, NO_ERROR, RECT};
use windows::Win32::Graphics::Dwm::{
    DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_WRITE, REG_OPTION_NON_VOLATILE, REG_SZ, RRF_RT_REG_DWORD,
    RRF_RT_REG_SZ, RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegGetValueW, RegSetValueExW,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Shell::{
    ABM_GETSTATE, ABS_AUTOHIDE, APPBARDATA, QUNS_BUSY, QUNS_PRESENTATION_MODE,
    QUNS_RUNNING_D3D_FULL_SCREEN, SHAppBarMessage, SHQueryUserNotificationState,
};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, FindWindowW, GetWindowRect, IsIconic, IsWindowVisible, SPI_GETWORKAREA, SW_HIDE,
    SW_RESTORE, SW_SHOW, SWP_NOACTIVATE, SWP_NOZORDER, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    SetForegroundWindow, SetWindowPos, ShowWindow, SystemParametersInfoW,
};
use windows::core::{PCWSTR, w};

/// Opaque handle to a native Win32 window (`HWND` value).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NativeWindowHandle(pub isize);

impl NativeWindowHandle {
    fn as_hwnd(self) -> HWND {
        HWND(self.0 as *mut core::ffi::c_void)
    }
}

/// Extracts a [`NativeWindowHandle`] from any window implementing `HasWindowHandle`.
pub fn extract_hwnd(window: &impl HasWindowHandle) -> Option<NativeWindowHandle> {
    let handle = window.window_handle().ok()?;
    match handle.as_raw() {
        RawWindowHandle::Win32(win32) => Some(NativeWindowHandle(win32.hwnd.get())),
        _ => None,
    }
}

/// Hides a window without closing or destroying its GPUI loop.
pub fn hide_window(handle: NativeWindowHandle) {
    unsafe {
        let _ = ShowWindow(handle.as_hwnd(), SW_HIDE);
    }
}

/// Shows, restores (if minimized), and brings a window to the foreground.
pub fn show_and_focus_window(handle: NativeWindowHandle) {
    let hwnd = handle.as_hwnd();
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        } else {
            let _ = ShowWindow(hwnd, SW_SHOW);
        }
        let _ = SetForegroundWindow(hwnd);
    }
}

/// Returns whether the native Win32 window is currently visible.
pub fn is_window_visible(handle: NativeWindowHandle) -> bool {
    unsafe { IsWindowVisible(handle.as_hwnd()).as_bool() }
}

/// Positions and resizes a window in physical screen coordinates.
pub fn set_window_bounds_px(handle: NativeWindowHandle, x: i32, y: i32, width: i32, height: i32) {
    unsafe {
        let _ = SetWindowPos(
            handle.as_hwnd(),
            None,
            x,
            y,
            width,
            height,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

/// Returns the primary display work area `(left, top, right, bottom)` excluding the taskbar.
pub fn query_work_area() -> (i32, i32, i32, i32) {
    let mut rect = RECT::default();
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some((&raw mut rect).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .is_ok()
    };
    if ok {
        (rect.left, rect.top, rect.right, rect.bottom)
    } else {
        (0, 0, 1920, 1032)
    }
}

/// Checks whether DevDock is configured in Windows HKCU Run startup entries.
pub fn is_start_with_windows_enabled() -> bool {
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Run"),
            w!("DevDock"),
            RRF_RT_REG_SZ,
            None,
            None,
            None,
        )
    };
    status.is_ok()
}

/// Adds or removes DevDock from HKCU Windows startup (`Run` registry key).
pub fn set_start_with_windows(enabled: bool) -> Result<(), String> {
    let mut key = HKEY::default();
    let open_status = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Run"),
            None,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &raw mut key,
            None,
        )
    };
    if open_status != NO_ERROR {
        return Err(format!(
            "failed to open HKCU Run registry key (code {})",
            open_status.0
        ));
    }

    let result = if enabled {
        let exe_path = std::env::current_exe()
            .map_err(|err| format!("failed to resolve current executable path: {err}"))?;
        let quoted = format!("\"{}\"", exe_path.display());
        let wide: Vec<u16> = quoted.encode_utf16().chain(std::iter::once(0)).collect();
        let bytes =
            unsafe { std::slice::from_raw_parts(wide.as_ptr().cast::<u8>(), wide.len() * 2) };
        let set_status = unsafe { RegSetValueExW(key, w!("DevDock"), None, REG_SZ, Some(bytes)) };
        if set_status == NO_ERROR {
            Ok(())
        } else {
            Err(format!(
                "failed to write startup registry value (code {})",
                set_status.0
            ))
        }
    } else {
        let del_status = unsafe { RegDeleteValueW(key, w!("DevDock")) };
        if del_status == NO_ERROR || del_status.0 == 2 {
            Ok(())
        } else {
            Err(format!(
                "failed to remove startup registry value (code {})",
                del_status.0
            ))
        }
    };

    unsafe {
        let _ = RegCloseKey(key);
    }
    result
}

/// Reads Windows' `SystemUsesLightTheme` registry setting to match taskbar text contrast.
pub fn system_uses_light_theme() -> bool {
    let mut value: u32 = 0;
    let mut size = std::mem::size_of::<u32>() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("SystemUsesLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut value as *mut u32 as *mut core::ffi::c_void),
            Some(&mut size),
        )
    };
    if status.is_ok() { value != 0 } else { false }
}

/// Returns `true` when Windows reports a fullscreen game, presentation, or D3D app.
pub fn is_fullscreen_app_active() -> bool {
    let Ok(state) = (unsafe { SHQueryUserNotificationState() }) else {
        return false;
    };
    matches!(
        state,
        QUNS_BUSY | QUNS_RUNNING_D3D_FULL_SCREEN | QUNS_PRESENTATION_MODE
    )
}

/// Physical screen coordinates and DPI of the primary Windows 11 taskbar and notification tray.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TaskbarGeometry {
    pub taskbar_left: i32,
    pub taskbar_top: i32,
    pub taskbar_right: i32,
    pub taskbar_bottom: i32,
    pub tray_left: i32,
    pub tray_top: i32,
    pub tray_right: i32,
    pub tray_bottom: i32,
    pub dpi: u32,
}

impl TaskbarGeometry {
    /// Creates a [`TaskbarGeometry`] explicitly (also useful in tests).
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        taskbar_left: i32,
        taskbar_top: i32,
        taskbar_right: i32,
        taskbar_bottom: i32,
        tray_left: i32,
        tray_top: i32,
        tray_right: i32,
        tray_bottom: i32,
        dpi: u32,
    ) -> Self {
        Self {
            taskbar_left,
            taskbar_top,
            taskbar_right,
            taskbar_bottom,
            tray_left,
            tray_top,
            tray_right,
            tray_bottom,
            dpi: dpi.max(96),
        }
    }

    pub fn taskbar_height(&self) -> i32 {
        (self.taskbar_bottom - self.taskbar_top).max(1)
    }

    pub fn scale_factor(&self) -> f32 {
        self.dpi.max(96) as f32 / 96.0
    }
}

/// Returns `true` when Windows "Automatically hide the taskbar" is enabled.
pub fn is_taskbar_auto_hide_enabled() -> bool {
    let mut abd = APPBARDATA {
        cbSize: std::mem::size_of::<APPBARDATA>() as u32,
        hWnd: HWND(std::ptr::null_mut()),
        uCallbackMessage: 0,
        uEdge: 0,
        rc: RECT::default(),
        lParam: LPARAM(0),
    };
    let state = unsafe { SHAppBarMessage(ABM_GETSTATE, &raw mut abd) };
    (state & (ABS_AUTOHIDE as usize)) != 0
}

fn rect_tuple(rect: RECT) -> (i32, i32, i32, i32) {
    (rect.left, rect.top, rect.right, rect.bottom)
}

fn rect_intersection_size(rect: (i32, i32, i32, i32), bounds: (i32, i32, i32, i32)) -> (i32, i32) {
    let left = rect.0.max(bounds.0);
    let top = rect.1.max(bounds.1);
    let right = rect.2.min(bounds.2);
    let bottom = rect.3.min(bounds.3);
    ((right - left).max(0), (bottom - top).max(0))
}

/// Validates that both taskbar and tray rects represent an actively shown taskbar inside `monitor_rect`.
pub fn is_taskbar_visible_on_monitor(
    tb_rect: (i32, i32, i32, i32),
    tray_rect: (i32, i32, i32, i32),
    monitor_rect: (i32, i32, i32, i32),
    dpi: u32,
    auto_hide: bool,
) -> bool {
    let tb_w = tb_rect.2 - tb_rect.0;
    let tb_h = tb_rect.3 - tb_rect.1;
    let tr_w = tray_rect.2 - tray_rect.0;
    let tr_h = tray_rect.3 - tray_rect.1;
    if tb_w <= 0 || tb_h <= 0 || tr_w <= 0 || tr_h <= 0 {
        return false;
    }

    let (vis_tb_w, vis_tb_h) = rect_intersection_size(tb_rect, monitor_rect);
    let (vis_tr_w, vis_tr_h) = rect_intersection_size(tray_rect, monitor_rect);

    let scale = dpi.max(96) as f32 / 96.0;
    let min_tb_h = (28.0 * scale).round() as i32;
    let min_tb_w = (120.0 * scale).round() as i32;
    let min_tray_size = (16.0 * scale).round() as i32;

    if vis_tb_h < min_tb_h
        || vis_tb_w < min_tb_w
        || vis_tr_h < min_tray_size
        || vis_tr_w < min_tray_size
    {
        return false;
    }

    if auto_hide {
        let tol = (4.0 * scale).round() as i32;
        return vis_tb_h >= tb_h - tol
            && vis_tr_h >= tr_h - tol
            && vis_tb_w >= tb_w - tol
            && vis_tr_w >= tr_w - tol;
    }

    true
}

/// Queries `Shell_TrayWnd` and its child `TrayNotifyWnd` from Windows Explorer, returning `None` when hidden or sliding off-screen.
pub fn query_taskbar_geometry() -> Option<TaskbarGeometry> {
    unsafe {
        let taskbar = FindWindowW(w!("Shell_TrayWnd"), None).ok()?;
        let tray = FindWindowExW(Some(taskbar), None, w!("TrayNotifyWnd"), None).ok()?;

        if !IsWindowVisible(taskbar).as_bool() || !IsWindowVisible(tray).as_bool() {
            return None;
        }

        let mut cloaked: u32 = 0;
        if DwmGetWindowAttribute(
            taskbar,
            DWMWA_CLOAKED,
            (&raw mut cloaked).cast(),
            std::mem::size_of::<u32>() as u32,
        )
        .is_ok()
            && cloaked != 0
        {
            return None;
        }

        let mut tb_rect = RECT::default();
        let mut tray_rect = RECT::default();
        GetWindowRect(taskbar, &mut tb_rect).ok()?;
        GetWindowRect(tray, &mut tray_rect).ok()?;

        let mut ext_rect = RECT::default();
        let has_ext = DwmGetWindowAttribute(
            taskbar,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&raw mut ext_rect).cast(),
            std::mem::size_of::<RECT>() as u32,
        )
        .is_ok()
            && ext_rect.right > ext_rect.left
            && ext_rect.bottom > ext_rect.top;

        let raw_dpi = GetDpiForWindow(taskbar);
        let dpi = if raw_dpi == 0 { 96 } else { raw_dpi };
        let auto_hide = is_taskbar_auto_hide_enabled();

        let hmon = MonitorFromWindow(taskbar, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            rcMonitor: RECT::default(),
            rcWork: RECT::default(),
            dwFlags: 0,
        };

        if GetMonitorInfoW(hmon, &raw mut mi).as_bool() {
            let mon = rect_tuple(mi.rcMonitor);
            if !is_taskbar_visible_on_monitor(
                rect_tuple(tb_rect),
                rect_tuple(tray_rect),
                mon,
                dpi,
                auto_hide,
            ) {
                return None;
            }
            if has_ext
                && !is_taskbar_visible_on_monitor(
                    rect_tuple(ext_rect),
                    rect_tuple(tray_rect),
                    mon,
                    dpi,
                    auto_hide,
                )
            {
                return None;
            }
        } else {
            let min_tb_h = (28.0 * (dpi.max(96) as f32 / 96.0)).round() as i32;
            if (tb_rect.bottom - tb_rect.top) < min_tb_h {
                return None;
            }
        }

        let final_tb = if has_ext { ext_rect } else { tb_rect };

        Some(TaskbarGeometry::new(
            final_tb.left,
            final_tb.top,
            final_tb.right,
            final_tb.bottom,
            tray_rect.left,
            tray_rect.top,
            tray_rect.right,
            tray_rect.bottom,
            dpi,
        ))
    }
}

/// Computes `(x, y)` in physical screen pixels to place the strip left of `TrayNotifyWnd`.
pub fn compute_strip_origin(
    geometry: &TaskbarGeometry,
    strip_width: i32,
    strip_height: i32,
    x_offset_px: i32,
) -> (i32, i32) {
    let scale = geometry.scale_factor();
    let scaled_offset = (x_offset_px.max(0) as f32 * scale).round() as i32;
    let margin = (8.0 * scale).round() as i32;

    let min_x = geometry.taskbar_left + margin;
    let max_x = (geometry.taskbar_right - strip_width - margin).max(min_x);
    let desired_x = geometry.tray_left - scaled_offset - strip_width;
    let x = desired_x.clamp(min_x, max_x);

    let y = geometry.taskbar_top + (geometry.taskbar_height() - strip_height) / 2;
    (x, y)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_origin_anchors_left_of_tray_with_dpi_scaling() {
        let geo = TaskbarGeometry::new(0, 1368, 2560, 1440, 2240, 1368, 2560, 1440, 144); // 150% DPI
        let (x, y) = compute_strip_origin(&geo, 300, 42, 20);
        // 20 * 1.5 = 30px offset -> 2240 - 30 - 300 = 1910
        assert_eq!(x, 1910);
        // taskbar height = 72 -> 1368 + (72 - 42)/2 = 1383
        assert_eq!(y, 1383);
    }

    #[test]
    fn strip_origin_clamps_to_taskbar_bounds() {
        let geo = TaskbarGeometry::new(0, 1032, 1920, 1080, 1650, 1032, 1920, 1080, 96);
        let (x, _) = compute_strip_origin(&geo, 400, 32, 2000);
        assert_eq!(x, 8);
    }

    #[test]
    fn taskbar_visibility_detects_visible_collapsed_offscreen_and_sliding_states() {
        let monitor = (0, 0, 1920, 1080);

        // Normal visible bottom taskbar (auto-hide off).
        assert!(is_taskbar_visible_on_monitor(
            (0, 1032, 1920, 1080),
            (1650, 1032, 1920, 1080),
            monitor,
            96,
            false,
        ));

        // Auto-hide collapsed 2px sliver.
        assert!(!is_taskbar_visible_on_monitor(
            (0, 1078, 1920, 1080),
            (1650, 1078, 1920, 1080),
            monitor,
            96,
            true,
        ));

        // Auto-hide translated off-screen (full 48px height, pushed past bottom).
        assert!(!is_taskbar_visible_on_monitor(
            (0, 1078, 1920, 1126),
            (1650, 1078, 1920, 1126),
            monitor,
            96,
            true,
        ));

        // Auto-hide mid-slide-down animation (8px pushed below monitor bottom).
        assert!(!is_taskbar_visible_on_monitor(
            (0, 1040, 1920, 1088),
            (1650, 1040, 1920, 1088),
            monitor,
            96,
            true,
        ));

        // Auto-hide fully popped open.
        assert!(is_taskbar_visible_on_monitor(
            (0, 1032, 1920, 1080),
            (1650, 1032, 1920, 1080),
            monitor,
            96,
            true,
        ));

        // Multi-monitor setup with negative X coordinates.
        assert!(is_taskbar_visible_on_monitor(
            (-1920, 1032, 0, 1080),
            (-270, 1032, 0, 1080),
            (-1920, 0, 0, 1080),
            96,
            true,
        ));
    }
}
