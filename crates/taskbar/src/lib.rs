//! Native Windows 11 live taskbar strip, fallback system tray icon, and HWND seam.

mod strip_renderer;
mod strip_window;
mod tray_fallback;
pub mod win32_window;

pub use strip_window::TaskbarController;
pub use tray_fallback::render_tray_icon_rgba;
pub use win32_window::{
    NativeWindowHandle, TaskbarGeometry, compute_strip_origin, extract_hwnd, hide_window,
    is_fullscreen_app_active, is_start_with_windows_enabled, is_taskbar_auto_hide_enabled,
    is_taskbar_visible_on_monitor, is_window_visible, query_taskbar_geometry, query_work_area,
    set_start_with_windows, set_window_bounds_px, show_and_focus_window, system_uses_light_theme,
};
