use async_channel::Sender;
use devdock_core::{ServiceHealth, TaskbarDisplayStyle, TaskbarEvent};
use muda::{CheckMenuItem, Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

const TRAY_ICON_SIZE: u32 = 32;

const MENU_OPEN_DASHBOARD: &str = "open_dashboard";
const MENU_START_ALL: &str = "start_all";
const MENU_STOP_ALL: &str = "stop_all";
const MENU_PRESET_1: &str = "preset_1";
const MENU_PRESET_2: &str = "preset_2";
const MENU_PRESET_3: &str = "preset_3";
const MENU_QUIT: &str = "quit";

/// Generates a crisp 32x32 anti-aliased RGBA system tray icon reflecting aggregate health.
pub fn render_tray_icon_rgba(health: ServiceHealth, light_taskbar: bool) -> Vec<u8> {
    let size = TRAY_ICON_SIZE as usize;
    let mut rgba = vec![0u8; size * size * 4];

    let (ring_r, ring_g, ring_b): (u8, u8, u8) = if light_taskbar {
        (36, 41, 47)
    } else {
        (229, 231, 235)
    };

    let (dot_r, dot_g, dot_b): (u8, u8, u8) = match health {
        ServiceHealth::Up | ServiceHealth::External => (34, 197, 94),
        ServiceHealth::Starting | ServiceHealth::Unhealthy => (245, 158, 11),
        ServiceHealth::Crashed => (239, 68, 68),
        ServiceHealth::Stopped => (148, 163, 184),
    };

    let center = (size as f32 - 1.0) * 0.5;
    let outer_r = 12.5_f32;
    let inner_r = 9.2_f32;
    let core_r = 5.4_f32;

    for y in 0..size {
        for x in 0..size {
            let dx = x as f32 - center;
            let dy = y as f32 - center;
            let dist = (dx * dx + dy * dy).sqrt();
            let idx = (y * size + x) * 4;

            let ring_alpha = ((outer_r + 0.7 - dist).clamp(0.0, 1.0))
                * ((dist - (inner_r - 0.7)).clamp(0.0, 1.0));
            let core_alpha = (core_r + 0.7 - dist).clamp(0.0, 1.0);

            if core_alpha > 0.01 {
                rgba[idx] = dot_r;
                rgba[idx + 1] = dot_g;
                rgba[idx + 2] = dot_b;
                rgba[idx + 3] = (core_alpha * 255.0).round() as u8;
            } else if ring_alpha > 0.01 {
                rgba[idx] = ring_r;
                rgba[idx + 1] = ring_g;
                rgba[idx + 2] = ring_b;
                rgba[idx + 3] = (ring_alpha * 235.0).round() as u8;
            }
        }
    }

    rgba
}

/// Manages the fallback Windows system tray icon and shared native context menu.
pub struct TrayFallback {
    tray_icon: TrayIcon,
    menu: Menu,
    preset_1: CheckMenuItem,
    preset_2: CheckMenuItem,
    preset_3: CheckMenuItem,
    last_health: ServiceHealth,
    last_light: bool,
}

impl TrayFallback {
    /// Creates the system tray icon + native menu on the Win32 UI thread.
    pub fn new(
        initial_health: ServiceHealth,
        initial_style: TaskbarDisplayStyle,
        light_taskbar: bool,
        tooltip: &str,
        tx: Sender<TaskbarEvent>,
    ) -> anyhow::Result<Self> {
        let menu = Menu::new();
        let open_item = MenuItem::with_id(
            MenuId::new(MENU_OPEN_DASHBOARD),
            "Open dashboard",
            true,
            None,
        );
        let start_item = MenuItem::with_id(MenuId::new(MENU_START_ALL), "Start all", true, None);
        let stop_item = MenuItem::with_id(MenuId::new(MENU_STOP_ALL), "Stop all", true, None);

        let preset_1 = CheckMenuItem::with_id(
            MenuId::new(MENU_PRESET_1),
            "Preset 1: Label and metric",
            true,
            initial_style == TaskbarDisplayStyle::LabelAndMetric,
            None,
        );
        let preset_2 = CheckMenuItem::with_id(
            MenuId::new(MENU_PRESET_2),
            "Preset 2: Compact value",
            true,
            initial_style == TaskbarDisplayStyle::IconAndValue,
            None,
        );
        let preset_3 = CheckMenuItem::with_id(
            MenuId::new(MENU_PRESET_3),
            "Preset 3: Single summary",
            true,
            initial_style == TaskbarDisplayStyle::SingleSummary,
            None,
        );
        let quit_item = MenuItem::with_id(MenuId::new(MENU_QUIT), "Quit", true, None);

        menu.append_items(&[
            &open_item,
            &PredefinedMenuItem::separator(),
            &start_item,
            &stop_item,
            &PredefinedMenuItem::separator(),
            &preset_1,
            &preset_2,
            &preset_3,
            &PredefinedMenuItem::separator(),
            &quit_item,
        ])?;

        let tx_tray = tx.clone();
        TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                let _ = tx_tray.try_send(TaskbarEvent::ToggleDashboard);
            }
        }));

        MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
            let mapped = match event.id.0.as_str() {
                MENU_OPEN_DASHBOARD => Some(TaskbarEvent::OpenDashboard),
                MENU_START_ALL => Some(TaskbarEvent::StartAll),
                MENU_STOP_ALL => Some(TaskbarEvent::StopAll),
                MENU_PRESET_1 => Some(TaskbarEvent::SetDisplayStyle(
                    TaskbarDisplayStyle::LabelAndMetric,
                )),
                MENU_PRESET_2 => Some(TaskbarEvent::SetDisplayStyle(
                    TaskbarDisplayStyle::IconAndValue,
                )),
                MENU_PRESET_3 => Some(TaskbarEvent::SetDisplayStyle(
                    TaskbarDisplayStyle::SingleSummary,
                )),
                MENU_QUIT => Some(TaskbarEvent::Quit),
                _ => None,
            };
            if let Some(ev) = mapped {
                let _ = tx.try_send(ev);
            }
        }));

        let rgba = render_tray_icon_rgba(initial_health, light_taskbar);
        let icon = Icon::from_rgba(rgba, TRAY_ICON_SIZE, TRAY_ICON_SIZE)?;
        let tray_icon = TrayIconBuilder::new()
            .with_id("devdock-tray")
            .with_menu(Box::new(menu.clone()))
            .with_menu_on_left_click(false)
            .with_tooltip(tooltip)
            .with_icon(icon)
            .build()?;

        Ok(Self {
            tray_icon,
            menu,
            preset_1,
            preset_2,
            preset_3,
            last_health: initial_health,
            last_light: light_taskbar,
        })
    }

    /// Updates tray icon appearance, tooltip, and checked preset items when changed.
    pub fn sync(
        &mut self,
        health: ServiceHealth,
        style: TaskbarDisplayStyle,
        light_taskbar: bool,
        tooltip: &str,
    ) {
        self.preset_1
            .set_checked(style == TaskbarDisplayStyle::LabelAndMetric);
        self.preset_2
            .set_checked(style == TaskbarDisplayStyle::IconAndValue);
        self.preset_3
            .set_checked(style == TaskbarDisplayStyle::SingleSummary);

        let _ = self.tray_icon.set_tooltip(Some(tooltip));
        if self.last_health != health || self.last_light != light_taskbar {
            let rgba = render_tray_icon_rgba(health, light_taskbar);
            if let Ok(icon) = Icon::from_rgba(rgba, TRAY_ICON_SIZE, TRAY_ICON_SIZE) {
                let _ = self.tray_icon.set_icon(Some(icon));
                self.last_health = health;
                self.last_light = light_taskbar;
            }
        }
    }

    /// Displays the shared native context menu at the cursor over the taskbar strip window.
    pub fn show_context_menu(&self, hwnd: isize) {
        use muda::ContextMenu as _;
        unsafe {
            let _ = self.menu.show_context_menu_for_hwnd(hwnd, None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_icon_rgba_has_exact_dimensions_and_transparent_corners() {
        for health in [
            ServiceHealth::Stopped,
            ServiceHealth::Starting,
            ServiceHealth::Up,
            ServiceHealth::External,
            ServiceHealth::Unhealthy,
            ServiceHealth::Crashed,
        ] {
            for light in [false, true] {
                let rgba = render_tray_icon_rgba(health, light);
                assert_eq!(rgba.len(), 32 * 32 * 4);
                // Top-left corner pixel must be transparent.
                assert_eq!(rgba[3], 0);
                // Center pixel (16, 16) must be opaque status color.
                let center_idx = (16 * 32 + 16) * 4;
                assert!(rgba[center_idx + 3] > 200);
            }
        }
    }
}
