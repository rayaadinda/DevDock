use std::collections::HashMap;
use std::rc::Rc;

use devdock_core::{
    AnchorRect, ServiceHealth, ServiceId, ServiceMode, ServiceSpec, ServiceTelemetry,
    WorkspaceConfig, format_ram_compact,
};
use gpui_kit::component::badge::Badge;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IconName, Sizable as _, StyledExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, Context, InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    Styled as _, Window, div, px,
};

/// Actions triggered from the anchored taskbar flyout popover.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FlyoutAction {
    StartAll,
    StopAll,
    StartService(ServiceId),
    StopService(ServiceId),
    RestartService(ServiceId),
    RunQuickAction {
        service_id: ServiceId,
        action_index: usize,
    },
    CopyUrl(String),
    OpenDiscover,
    OpenDashboard,
    CloseFlyout,
}

/// Computes `(x, y)` physical screen coordinates for anchoring the flyout above a clicked taskbar pill.
pub fn compute_flyout_bounds(
    anchor: AnchorRect,
    work_area: (i32, i32, i32, i32),
    width_px: i32,
    height_px: i32,
) -> (i32, i32) {
    let (wa_left, wa_top, wa_right, wa_bottom) = work_area;
    let margin = 8;

    let anchor_center_x = (anchor.left + anchor.right) / 2;
    let desired_x = anchor_center_x - (width_px / 2);
    let min_x = wa_left + margin;
    let max_x = (wa_right - width_px - margin).max(min_x);
    let x = desired_x.clamp(min_x, max_x);

    let desired_y = anchor.top - height_px - margin;
    let min_y = wa_top + margin;
    let max_y = (wa_bottom - height_px - margin).max(min_y);
    let y = desired_y.clamp(min_y, max_y);

    (x, y)
}

type FlyoutActionHandler = Rc<dyn Fn(FlyoutAction, &mut Window, &mut App) + 'static>;

/// Compact GPUI popover anchored near the clicked Windows 11 taskbar pill.
pub struct FlyoutView {
    config: WorkspaceConfig,
    telemetry: HashMap<ServiceId, ServiceTelemetry>,
    focused_pill_id: Option<String>,
    on_action: FlyoutActionHandler,
}

impl FlyoutView {
    /// Creates the compact flyout view.
    pub fn new(on_action: impl Fn(FlyoutAction, &mut Window, &mut App) + 'static) -> Self {
        Self {
            config: WorkspaceConfig::default(),
            telemetry: HashMap::new(),
            focused_pill_id: None,
            on_action: Rc::new(on_action),
        }
    }

    /// Updates live workspace data shown in the flyout.
    pub fn sync_state(
        &mut self,
        config: WorkspaceConfig,
        telemetry: HashMap<ServiceId, ServiceTelemetry>,
        focused_pill_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.config = config;
        self.telemetry = telemetry;
        self.focused_pill_id = focused_pill_id;
        cx.notify();
    }

    fn visible_services(&self) -> Vec<&ServiceSpec> {
        let mut selected: Vec<&ServiceSpec> = Vec::new();
        if let Some(pill_id) = &self.focused_pill_id {
            if let Some(group_id) = pill_id.strip_prefix("group:") {
                selected.extend(
                    self.config
                        .services
                        .iter()
                        .filter(|s| s.group.as_ref().is_some_and(|gid| gid.as_str() == group_id)),
                );
            } else if let Some(svc_id) = pill_id.strip_prefix("service:")
                && let Some(svc) = self
                    .config
                    .services
                    .iter()
                    .find(|s| s.id.as_str() == svc_id)
            {
                selected.push(svc);
            }
        }

        if selected.is_empty() {
            selected.extend(self.config.services.iter().filter(|s| s.taskbar.pinned));
        }
        if selected.is_empty() {
            selected.extend(self.config.services.iter().take(6));
        }
        selected
    }
}

impl Render for FlyoutView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let total = self.config.services.len();
        let up = self
            .config
            .services
            .iter()
            .filter(|s| {
                self.telemetry
                    .get(&s.id)
                    .is_some_and(|t| t.health.is_active())
            })
            .count();
        let total_ram_mb: f32 = self.telemetry.values().map(|t| t.ram_mb).sum();
        let mono_font = cx.theme().mono_font_family.clone();

        let active_urls: Vec<(String, String)> = self
            .config
            .services
            .iter()
            .filter_map(|svc| {
                self.telemetry.get(&svc.id).and_then(|t| {
                    t.discovered_url
                        .as_ref()
                        .map(|u| (svc.name.clone(), u.clone()))
                })
            })
            .collect();

        let visible_rows: Vec<(ServiceSpec, ServiceTelemetry)> = self
            .visible_services()
            .into_iter()
            .take(8)
            .map(|spec| {
                let tel = self
                    .telemetry
                    .get(&spec.id)
                    .cloned()
                    .unwrap_or_else(|| ServiceTelemetry::stopped(spec.id.clone()));
                (spec.clone(), tel)
            })
            .collect();

        let on_start_all = Rc::clone(&self.on_action);
        let on_stop_all = Rc::clone(&self.on_action);
        let on_discover = Rc::clone(&self.on_action);
        let on_dashboard = Rc::clone(&self.on_action);

        v_flex()
            .id("flyout-root")
            .size_full()
            .min_w_0()
            .min_h_0()
            .bg(cx.theme().popover)
            .text_color(cx.theme().popover_foreground)
            .border_1()
            .border_color(cx.theme().border)
            .rounded(cx.theme().radius_tokens().lg)
            .p_3()
            .gap_3()
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .justify_between()
                    .items_center()
                    .pb_2()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        v_flex()
                            .gap_0p5()
                            .min_w_0()
                            .child(
                                div()
                                    .text_sm()
                                    .font_semibold()
                                    .truncate()
                                    .child(self.config.name.clone()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .font_family(mono_font.clone())
                                    .text_color(cx.theme().muted_foreground)
                                    .child(if total_ram_mb > 0.0 {
                                        format!(
                                            "{up}/{total} up · {}",
                                            format_ram_compact(total_ram_mb)
                                        )
                                    } else {
                                        format!("{up}/{total} up")
                                    }),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_1p5()
                            .child(
                                Button::new("flyout-start-all")
                                    .primary()
                                    .xsmall()
                                    .disabled(total == 0)
                                    .icon(IconName::Play)
                                    .label("Start all")
                                    .on_click(move |_, window, cx| {
                                        on_start_all(FlyoutAction::StartAll, window, cx);
                                    }),
                            )
                            .child(
                                Button::new("flyout-stop-all")
                                    .outline()
                                    .xsmall()
                                    .disabled(up == 0)
                                    .icon(IconName::Square)
                                    .label("Stop")
                                    .on_click(move |_, window, cx| {
                                        on_stop_all(FlyoutAction::StopAll, window, cx);
                                    }),
                            ),
                    ),
            )
            .when(!active_urls.is_empty(), |this| {
                this.child(
                    v_flex()
                        .gap_1()
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child("Active URLs"),
                        )
                        .children(active_urls.into_iter().enumerate().map(|(ix, (name, url))| {
                            let on_copy = Rc::clone(&self.on_action);
                            let url_copy = url.clone();
                            h_flex()
                                .w_full()
                                .min_w_0()
                                .px_2()
                                .py_1()
                                .gap_2()
                                .items_center()
                                .justify_between()
                                .rounded(cx.theme().radius_tokens().sm)
                                .bg(cx.theme().group_box)
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_medium()
                                                .truncate()
                                                .child(name),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_family(mono_font.clone())
                                                .text_color(cx.theme().info)
                                                .truncate()
                                                .child(url),
                                        ),
                                )
                                .child(
                                    Button::new(("flyout-copy-url", ix))
                                        .ghost()
                                        .xsmall()
                                        .icon(IconName::Copy)
                                        .accessibility_label("Copy URL")
                                        .on_click(move |_, window, cx| {
                                            on_copy(
                                                FlyoutAction::CopyUrl(url_copy.clone()),
                                                window,
                                                cx,
                                            );
                                        }),
                                )
                        })),
                )
            })
            .child(
                v_flex()
                    .id("flyout-service-list")
                    .flex_1()
                    .min_h_0()
                    .gap_1()
                    .overflow_y_scrollbar()
                    .when(visible_rows.is_empty(), |list| {
                        list.child(
                            div()
                                .py_4()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child("No services configured yet. Open dashboard to add or discover services."),
                        )
                    })
                    .children(visible_rows.into_iter().map(|(spec, tel)| {
                        let health = tel.health;
                        let dot_color = match health {
                            ServiceHealth::Up => cx.theme().success,
                            ServiceHealth::External => cx.theme().info,
                            ServiceHealth::Starting | ServiceHealth::Unhealthy => {
                                cx.theme().warning
                            }
                            ServiceHealth::Crashed => cx.theme().danger,
                            ServiceHealth::Stopped => cx.theme().muted_foreground,
                        };
                        let is_running = spec.mode != ServiceMode::MonitorOnly
                            && matches!(
                                health,
                                ServiceHealth::Starting | ServiceHealth::Up | ServiceHealth::Unhealthy
                            );
                        let id = spec.id.clone();
                        let on_toggle = Rc::clone(&self.on_action);
                        let on_restart = Rc::clone(&self.on_action);
                        let first_quick = spec.quick_actions.first().cloned();
                        let on_quick = Rc::clone(&self.on_action);
                        let port_hint = tel
                            .active_ports
                            .first()
                            .copied()
                            .or_else(|| spec.ports.first().copied())
                            .map(|p| format!(":{p}"))
                            .unwrap_or_default();

                        h_flex()
                            .w_full()
                            .min_w_0()
                            .px_2()
                            .py_1p5()
                            .gap_2()
                            .items_center()
                            .rounded(cx.theme().radius_tokens().sm)
                            .hover(|s| s.bg(cx.theme().list_hover))
                            .child(Badge::new().dot().xsmall().color(dot_color))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_medium()
                                            .truncate()
                                            .child(spec.name.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_family(mono_font.clone())
                                            .text_color(cx.theme().muted_foreground)
                                            .child(if port_hint.is_empty() {
                                                health.label().to_string()
                                            } else {
                                                format!("{} · {port_hint}", health.label())
                                            }),
                                    ),
                            )
                            .when_some(first_quick, |row, qa| {
                                let q_id = id.clone();
                                row.child(
                                    Button::new(SharedString::from(format!("flyout-qa-{id}")))
                                        .ghost()
                                        .xsmall()
                                        .label(qa.label)
                                        .on_click(move |_, window, cx| {
                                            on_quick(
                                                FlyoutAction::RunQuickAction {
                                                    service_id: q_id.clone(),
                                                    action_index: 0,
                                                },
                                                window,
                                                cx,
                                            );
                                        }),
                                )
                            })
                            .when(spec.mode != ServiceMode::MonitorOnly, |row| {
                                let toggle_id = id.clone();
                                let restart_id = id.clone();
                                row.child(
                                    Button::new(SharedString::from(format!(
                                        "flyout-restart-{id}"
                                    )))
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::RotateCw)
                                    .disabled(health == ServiceHealth::Starting)
                                    .accessibility_label("Restart service")
                                    .on_click(move |_, window, cx| {
                                        on_restart(
                                            FlyoutAction::RestartService(restart_id.clone()),
                                            window,
                                            cx,
                                        );
                                    }),
                                )
                                .child(
                                    Button::new(SharedString::from(format!("flyout-toggle-{id}")))
                                        .outline()
                                        .xsmall()
                                        .disabled(health == ServiceHealth::Starting)
                                        .accessibility_label(if is_running {
                                            "Stop service"
                                        } else {
                                            "Start service"
                                        })
                                        .icon(if is_running {
                                            IconName::Square
                                        } else {
                                            IconName::Play
                                        })
                                        .on_click(move |_, window, cx| {
                                            let act = if is_running {
                                                FlyoutAction::StopService(toggle_id.clone())
                                            } else {
                                                FlyoutAction::StartService(toggle_id.clone())
                                            };
                                            on_toggle(act, window, cx);
                                        }),
                                )
                            })
                    })),
            )
            .child(
                h_flex()
                    .w_full()
                    .pt_2()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .justify_between()
                    .gap_2()
                    .child(
                        Button::new("flyout-discover")
                            .ghost()
                            .xsmall()
                            .icon(IconName::Search)
                            .label("Discover running…")
                            .on_click(move |_, window, cx| {
                                on_discover(FlyoutAction::OpenDiscover, window, cx);
                            }),
                    )
                    .child(
                        Button::new("flyout-open-dashboard")
                            .primary()
                            .xsmall()
                            .icon(IconName::LayoutDashboard)
                            .label("Open dashboard")
                            .on_click(move |_, window, cx| {
                                on_dashboard(FlyoutAction::OpenDashboard, window, cx);
                            }),
                    ),
            )
            .pb(px(2.))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flyout_anchors_above_pill_and_clamps_within_work_area() {
        let anchor = AnchorRect::new(1500, 1032, 1600, 1068);
        let work_area = (0, 0, 1920, 1032);
        let (x, y) = compute_flyout_bounds(anchor, work_area, 380, 420);

        // Centered around 1550 -> 1360; clamped at <= 1920 - 380 - 8 = 1532.
        assert_eq!(x, 1360);
        // Placed above anchor.top (1032 - 420 - 8 = 604).
        assert_eq!(y, 604);

        // Near right edge clamp test:
        let edge_anchor = AnchorRect::new(1880, 1032, 1915, 1068);
        let (edge_x, _) = compute_flyout_bounds(edge_anchor, work_area, 380, 420);
        assert_eq!(edge_x, 1532);
    }
}
