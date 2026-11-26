use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use anyhow::Context as _;
use async_channel::{Receiver, Sender};
use devdock_core::{
    AnchorRect, RenderedPill, ServiceHealth, TaskbarEvent, TaskbarPill, TaskbarSettings,
    build_rendered_pills, format_tray_tooltip,
};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, MOD_ALT, MOD_NOREPEAT, MOD_SHIFT, RegisterHotKey, ReleaseCapture, SetCapture,
    TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, UnregisterHotKey, VK_MENU,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GWLP_USERDATA, GetCursorPos,
    GetMessageW, GetWindowLongPtrW, HWND_TOPMOST, IDC_ARROW, KillTimer, LoadCursorW, MSG,
    PostMessageW, PostQuitMessage, RegisterClassW, RegisterWindowMessageW, SW_HIDE,
    SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetTimer, SetWindowLongPtrW,
    SetWindowPos, ShowWindow, TranslateMessage, WM_APP, WM_DESTROY, WM_HOTKEY, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MBUTTONUP, WM_MOUSEMOVE, WM_RBUTTONUP, WM_TIMER, WNDCLASSW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::w;

use crate::strip_renderer::{PillHitBox, StripRenderer};
use crate::tray_fallback::TrayFallback;
use crate::win32_window::{
    TaskbarGeometry, compute_strip_origin, is_fullscreen_app_active, query_taskbar_geometry,
    system_uses_light_theme,
};

const WM_APP_SYNC: u32 = WM_APP + 1;
const WM_APP_QUIT: u32 = WM_APP + 2;
const WM_APP_SET_HOTKEY: u32 = WM_APP + 3;
const HOTKEY_TOGGLE_ID: i32 = 1;
const WM_MOUSELEAVE_MSG: u32 = 0x02A3;
const TIMER_POLL_ID: usize = 1;
const TIMER_POLL_MS: u32 = 80;
const SLOW_ENV_POLL_STRIDE: u32 = 6;

#[derive(Clone)]
struct SharedStripModel {
    settings: TaskbarSettings,
    pills: Vec<TaskbarPill>,
    total_up: usize,
    total_count: usize,
    total_ram_mb: f32,
    hotkey_enabled: bool,
}

/// Controller for the Windows 11 live taskbar strip and fallback system tray icon.
pub struct TaskbarController {
    hwnd_raw: isize,
    shared: Arc<Mutex<SharedStripModel>>,
    thread: Option<JoinHandle<()>>,
}

impl TaskbarController {
    /// Starts the dedicated Win32 UI thread for the live taskbar strip and tray icon.
    pub fn start(
        initial_settings: TaskbarSettings,
        initial_pills: Vec<TaskbarPill>,
    ) -> anyhow::Result<(Self, Receiver<TaskbarEvent>)> {
        let (tx, rx) = async_channel::unbounded();
        let total_up = initial_pills
            .iter()
            .filter(|p| p.health.is_active())
            .count();
        let total_count = initial_pills.len();
        let shared = Arc::new(Mutex::new(SharedStripModel {
            settings: initial_settings,
            pills: initial_pills,
            total_up,
            total_count,
            total_ram_mb: 0.0,
            hotkey_enabled: true,
        }));

        let (ready_tx, ready_rx) = std::sync::mpsc::channel::<anyhow::Result<isize>>();
        let thread_shared = Arc::clone(&shared);

        let thread = std::thread::Builder::new()
            .name("devdock-taskbar".to_string())
            .spawn(move || run_win32_loop(thread_shared, tx, ready_tx))
            .context("failed to spawn taskbar thread")?;

        let hwnd_raw = ready_rx
            .recv()
            .context("taskbar thread terminated before reporting HWND")??;

        Ok((
            Self {
                hwnd_raw,
                shared,
                thread: Some(thread),
            },
            rx,
        ))
    }

    /// Updates pinned pills and aggregate counts, re-rendering the taskbar strip and tray icon.
    pub fn update_pills(
        &self,
        pills: Vec<TaskbarPill>,
        total_up: usize,
        total_count: usize,
        total_ram_mb: f32,
    ) {
        if let Ok(mut guard) = self.shared.lock() {
            guard.pills = pills;
            guard.total_up = total_up;
            guard.total_count = total_count;
            guard.total_ram_mb = total_ram_mb;
        }
        self.post(WM_APP_SYNC);
    }

    /// Updates taskbar strip settings (preset, x-offset, max pills, visibility) live.
    pub fn update_settings(&self, settings: TaskbarSettings) {
        if let Ok(mut guard) = self.shared.lock() {
            guard.settings = settings;
        }
        self.post(WM_APP_SYNC);
    }

    /// Registers or unregisters the global `Alt+Shift+D` dashboard hotkey.
    pub fn set_hotkey_enabled(&self, enabled: bool) {
        if let Ok(mut guard) = self.shared.lock() {
            guard.hotkey_enabled = enabled;
        }
        self.post(WM_APP_SET_HOTKEY);
    }

    /// Cleanly destroys the Win32 strip window and tray icon and joins the OS thread.
    pub fn shutdown(&mut self) {
        if self.hwnd_raw != 0 {
            self.post(WM_APP_QUIT);
            self.hwnd_raw = 0;
        }
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }

    fn post(&self, msg: u32) {
        if self.hwnd_raw != 0 {
            let hwnd = HWND(self.hwnd_raw as *mut core::ffi::c_void);
            unsafe {
                let _ = PostMessageW(Some(hwnd), msg, WPARAM(0), LPARAM(0));
            }
        }
    }
}

impl Drop for TaskbarController {
    fn drop(&mut self) {
        self.shutdown();
    }
}

struct WindowState {
    hwnd: HWND,
    shared: Arc<Mutex<SharedStripModel>>,
    tx: Sender<TaskbarEvent>,
    renderer: StripRenderer,
    tray: TrayFallback,
    taskbar_created_msg: u32,
    rendered_pills: Vec<RenderedPill>,
    hit_boxes: Vec<PillHitBox>,
    hovered_id: Option<String>,
    tracking_leave: bool,
    is_dragging: bool,
    drag_start_cursor_x: i32,
    drag_start_offset_px: i32,
    last_geo: Option<TaskbarGeometry>,
    last_light: bool,
    last_fullscreen: bool,
    poll_ticks: u32,
    strip_pos: (i32, i32),
    strip_size: (i32, i32),
}

impl WindowState {
    fn hide_strip(&mut self) {
        self.hovered_id = None;
        self.tracking_leave = false;
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
    }

    fn sync_all(&mut self) {
        let model = match self.shared.lock() {
            Ok(guard) => guard.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        };

        let light = system_uses_light_theme();
        let fullscreen = is_fullscreen_app_active();
        let geo = query_taskbar_geometry();

        let rendered = build_rendered_pills(
            &model.pills,
            &model.settings,
            model.total_up,
            model.total_count,
            model.total_ram_mb,
        );
        let overall_health = devdock_core::taskbar::aggregate_health(model.pills.iter());
        let active_tunnels = model
            .pills
            .iter()
            .filter(|p| p.latency_ms.is_some() && p.health.is_active())
            .count();
        let tooltip = format_tray_tooltip(
            model.total_up,
            model.total_count,
            model.total_ram_mb,
            active_tunnels,
        );

        self.tray.sync(
            overall_health,
            model.settings.display_style,
            light,
            &tooltip,
        );

        self.rendered_pills = rendered;
        self.last_light = light;
        self.last_fullscreen = fullscreen;
        self.last_geo = geo;

        if !model.settings.strip_enabled || fullscreen {
            self.hide_strip();
            return;
        }

        let Some(geo) = geo else {
            self.hide_strip();
            return;
        };

        if let Ok((w, h, _)) = self.renderer.measure_strip(&self.rendered_pills, geo.dpi) {
            let (x, y) = compute_strip_origin(&geo, w, h, model.settings.x_offset_px);
            if let Ok((rw, rh, boxes)) = self.renderer.render_and_present(
                self.hwnd,
                x,
                y,
                geo.dpi,
                light,
                self.hovered_id.as_deref(),
                &self.rendered_pills,
            ) {
                self.strip_pos = (x, y);
                self.strip_size = (rw, rh);
                self.hit_boxes = boxes;
                unsafe {
                    let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                    let _ = SetWindowPos(
                        self.hwnd,
                        Some(HWND_TOPMOST),
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                    );
                }
            }
        }
    }

    fn redraw_only(&mut self) {
        let Some(geo) = self.last_geo else {
            return;
        };
        if !self.last_fullscreen
            && let Ok((rw, rh, boxes)) = self.renderer.render_and_present(
                self.hwnd,
                self.strip_pos.0,
                self.strip_pos.1,
                geo.dpi,
                self.last_light,
                self.hovered_id.as_deref(),
                &self.rendered_pills,
            )
        {
            self.strip_size = (rw, rh);
            self.hit_boxes = boxes;
        }
    }

    fn poll_environment(&mut self) {
        if self.is_dragging {
            return;
        }
        let geo = query_taskbar_geometry();
        self.poll_ticks = self.poll_ticks.saturating_add(1);
        let (light, fullscreen) = if self.poll_ticks >= SLOW_ENV_POLL_STRIDE {
            self.poll_ticks = 0;
            (system_uses_light_theme(), is_fullscreen_app_active())
        } else {
            (self.last_light, self.last_fullscreen)
        };
        if light != self.last_light || fullscreen != self.last_fullscreen || geo != self.last_geo {
            self.sync_all();
        }
    }

    fn pill_at(&self, local_x: i32, local_y: i32) -> Option<&PillHitBox> {
        self.hit_boxes.iter().find(|b| b.contains(local_x, local_y))
    }

    fn on_mouse_move(&mut self, local_x: i32, local_y: i32) {
        if self.is_dragging {
            let mut pt = POINT::default();
            if unsafe { GetCursorPos(&mut pt).is_ok() } {
                let scale = self.last_geo.map(|g| g.scale_factor()).unwrap_or(1.0);
                let delta_screen = pt.x - self.drag_start_cursor_x;
                let next_offset = (self.drag_start_offset_px as f32 - (delta_screen as f32 / scale))
                    .round() as i32;
                let clamped = next_offset.clamp(0, 1200);
                if let Ok(mut guard) = self.shared.lock() {
                    guard.settings.x_offset_px = clamped;
                }
                self.sync_all();
            }
            return;
        }

        if !self.tracking_leave {
            let mut tme = TRACKMOUSEEVENT {
                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: self.hwnd,
                dwHoverTime: 0,
            };
            unsafe {
                let _ = TrackMouseEvent(&mut tme);
            }
            self.tracking_leave = true;
        }

        let next_hover = self.pill_at(local_x, local_y).map(|b| b.id.clone());
        if next_hover != self.hovered_id {
            self.hovered_id = next_hover;
            self.redraw_only();
        }
    }

    fn on_mouse_leave(&mut self) {
        self.tracking_leave = false;
        if self.hovered_id.take().is_some() {
            self.redraw_only();
        }
    }

    fn on_left_down(&mut self) {
        let alt_down = unsafe { (GetKeyState(VK_MENU.0 as i32) as u16 & 0x8000) != 0 };
        if alt_down {
            let mut pt = POINT::default();
            if unsafe { GetCursorPos(&mut pt).is_ok() } {
                self.is_dragging = true;
                self.drag_start_cursor_x = pt.x;
                self.drag_start_offset_px = self
                    .shared
                    .lock()
                    .map(|g| g.settings.x_offset_px)
                    .unwrap_or(12);
                unsafe {
                    SetCapture(self.hwnd);
                }
            }
        }
    }

    fn on_left_up(&mut self, local_x: i32, local_y: i32) {
        if self.is_dragging {
            self.is_dragging = false;
            unsafe {
                let _ = ReleaseCapture();
            }
            if let Ok(guard) = self.shared.lock() {
                let _ = self.tx.try_send(TaskbarEvent::OffsetChanged {
                    x_offset_px: guard.settings.x_offset_px,
                });
            }
            return;
        }

        if let Some(hit) = self.pill_at(local_x, local_y) {
            let anchor = AnchorRect::new(
                self.strip_pos.0 + hit.left,
                self.strip_pos.1 + hit.top,
                self.strip_pos.0 + hit.right,
                self.strip_pos.1 + hit.bottom,
            );
            let _ = self.tx.try_send(TaskbarEvent::PillClicked {
                id: hit.id.clone(),
                anchor,
            });
        }
    }

    fn on_middle_up(&self, local_x: i32, local_y: i32) {
        if let Some(hit) = self.pill_at(local_x, local_y) {
            let _ = self
                .tx
                .try_send(TaskbarEvent::PillMiddleClicked { id: hit.id.clone() });
        }
    }

    fn on_right_up(&self) {
        self.tray.show_context_menu(self.hwnd.0 as isize);
    }
}

fn run_win32_loop(
    shared: Arc<Mutex<SharedStripModel>>,
    tx: Sender<TaskbarEvent>,
    ready_tx: std::sync::mpsc::Sender<anyhow::Result<isize>>,
) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }

    let setup_result = (|| -> anyhow::Result<Box<WindowState>> {
        let hinstance = unsafe { GetModuleHandleW(None)? };
        let class_name = w!("DevDockTaskbarStripClass");

        let wnd_class = WNDCLASSW {
            lpfnWndProc: Some(wnd_proc),
            hInstance: hinstance.into(),
            hCursor: unsafe { LoadCursorW(None, IDC_ARROW)? },
            lpszClassName: class_name,
            ..Default::default()
        };
        let _ = unsafe { RegisterClassW(&wnd_class) };

        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_LAYERED | WS_EX_NOACTIVATE,
                class_name,
                w!("DevDock Taskbar Strip"),
                WS_POPUP,
                0,
                0,
                16,
                34,
                None,
                None,
                Some(hinstance.into()),
                None,
            )
        }
        .context("CreateWindowExW failed for taskbar strip")?;

        let initial_geo = query_taskbar_geometry();
        let initial_dpi = initial_geo.map(|g| g.dpi).unwrap_or(96);
        let light = system_uses_light_theme();
        let model = shared.lock().expect("shared lock").clone();
        let tooltip = format_tray_tooltip(model.total_up, model.total_count, model.total_ram_mb, 0);

        let renderer = StripRenderer::new(initial_dpi)?;
        let tray = TrayFallback::new(
            ServiceHealth::Stopped,
            model.settings.display_style,
            light,
            &tooltip,
            tx.clone(),
        )?;

        let taskbar_created_msg = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };

        let mut state = Box::new(WindowState {
            hwnd,
            shared,
            tx,
            renderer,
            tray,
            taskbar_created_msg,
            rendered_pills: Vec::new(),
            hit_boxes: Vec::new(),
            hovered_id: None,
            tracking_leave: false,
            is_dragging: false,
            drag_start_cursor_x: 0,
            drag_start_offset_px: 12,
            last_geo: initial_geo,
            last_light: light,
            last_fullscreen: false,
            poll_ticks: 0,
            strip_pos: (0, 0),
            strip_size: (16, 34),
        });

        let state_ptr = (&mut *state) as *mut WindowState as isize;
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, state_ptr);
            let _ = SetTimer(Some(hwnd), TIMER_POLL_ID, TIMER_POLL_MS, None);
        }

        state.sync_all();
        apply_hotkey_setting(&state);
        Ok(state)
    })();

    let state = match setup_result {
        Ok(state) => {
            let _ = ready_tx.send(Ok(state.hwnd.0 as isize));
            state
        }
        Err(err) => {
            tracing::error!("Failed to initialize taskbar strip: {err:?}");
            let _ = ready_tx.send(Err(err));
            unsafe {
                CoUninitialize();
            }
            return;
        }
    };

    let mut msg = MSG::default();
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        let _ = UnregisterHotKey(Some(state.hwnd), HOTKEY_TOGGLE_ID);
        let _ = KillTimer(Some(state.hwnd), TIMER_POLL_ID);
        SetWindowLongPtrW(state.hwnd, GWLP_USERDATA, 0);
    }

    drop(state);
    unsafe {
        CoUninitialize();
    }
}

fn apply_hotkey_setting(state: &WindowState) {
    let enabled = state
        .shared
        .lock()
        .map(|guard| guard.hotkey_enabled)
        .unwrap_or(true);
    unsafe {
        let _ = UnregisterHotKey(Some(state.hwnd), HOTKEY_TOGGLE_ID);
        if enabled {
            let _ = RegisterHotKey(
                Some(state.hwnd),
                HOTKEY_TOGGLE_ID,
                MOD_ALT | MOD_SHIFT | MOD_NOREPEAT,
                u32::from(b'D'),
            );
        }
    }
}

fn signed_loword(lparam: LPARAM) -> i32 {
    (lparam.0 & 0xFFFF) as i16 as i32
}

fn signed_hiword(lparam: LPARAM) -> i32 {
    ((lparam.0 >> 16) & 0xFFFF) as i16 as i32
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut WindowState;
    if !ptr.is_null() {
        let state = unsafe { &mut *ptr };
        if state.taskbar_created_msg != 0 && msg == state.taskbar_created_msg {
            state.sync_all();
            return LRESULT(0);
        }

        match msg {
            WM_APP_SYNC => {
                state.sync_all();
                return LRESULT(0);
            }
            WM_APP_SET_HOTKEY => {
                apply_hotkey_setting(state);
                return LRESULT(0);
            }
            WM_HOTKEY => {
                if wparam.0 as i32 == HOTKEY_TOGGLE_ID {
                    let _ = state.tx.try_send(TaskbarEvent::ToggleDashboard);
                }
                return LRESULT(0);
            }
            WM_APP_QUIT => {
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
                return LRESULT(0);
            }
            WM_TIMER => {
                if wparam.0 == TIMER_POLL_ID {
                    state.poll_environment();
                }
                return LRESULT(0);
            }
            WM_MOUSEMOVE => {
                state.on_mouse_move(signed_loword(lparam), signed_hiword(lparam));
                return LRESULT(0);
            }
            WM_MOUSELEAVE_MSG => {
                state.on_mouse_leave();
                return LRESULT(0);
            }
            WM_LBUTTONDOWN => {
                state.on_left_down();
                return LRESULT(0);
            }
            WM_LBUTTONUP => {
                state.on_left_up(signed_loword(lparam), signed_hiword(lparam));
                return LRESULT(0);
            }
            WM_MBUTTONUP => {
                state.on_middle_up(signed_loword(lparam), signed_hiword(lparam));
                return LRESULT(0);
            }
            WM_RBUTTONUP => {
                state.on_right_up();
                return LRESULT(0);
            }
            WM_DESTROY => {
                unsafe {
                    PostQuitMessage(0);
                }
                return LRESULT(0);
            }
            _ => {}
        }
    }

    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}
