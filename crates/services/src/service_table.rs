use std::rc::Rc;

use devdock_core::{ServiceHealth, ServiceId, ServiceMode};
use gpui_kit::component::badge::Badge;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenuItem};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IconName, Sizable as _, StyledExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window, div, px, rems,
};

use crate::state::{
    ServiceRowViewModel, ServiceTableAction, SortColumn, SortDirection, format_cpu_pct,
    format_ports, format_ram_mb, format_uptime, is_start_stop_disabled,
};

/// Props passed into [`render_service_table`] without triggering clippy argument limits.
#[non_exhaustive]
pub struct ServiceTableProps<'a> {
    pub rows: &'a [ServiceRowViewModel],
    pub selected_id: Option<&'a ServiceId>,
    pub sort_col: SortColumn,
    pub sort_dir: SortDirection,
    pub on_action: Rc<dyn Fn(ServiceTableAction, &mut Window, &mut App) + 'static>,
}

impl<'a> ServiceTableProps<'a> {
    /// Constructs props for rendering the main service telemetry table.
    pub fn new(
        rows: &'a [ServiceRowViewModel],
        selected_id: Option<&'a ServiceId>,
        sort_col: SortColumn,
        sort_dir: SortDirection,
        on_action: Rc<dyn Fn(ServiceTableAction, &mut Window, &mut App) + 'static>,
    ) -> Self {
        Self {
            rows,
            selected_id,
            sort_col,
            sort_dir,
            on_action,
        }
    }
}

/// Renders the sortable telemetry table with inline Start/Stop, Copy URL chips, and ContextMenus.
pub fn render_service_table(props: ServiceTableProps<'_>, cx: &App) -> impl IntoElement + use<> {
    let header = render_table_header(props.sort_col, props.sort_dir, &props.on_action, cx);

    v_flex()
        .id("service-table")
        .size_full()
        .min_w_0()
        .min_h_0()
        .child(header)
        .child(
            v_flex()
                .id("service-table-body")
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_y_scrollbar()
                .children(props.rows.iter().map(|row| {
                    let is_selected = props.selected_id == Some(&row.spec.id);
                    render_service_row(row, is_selected, &props.on_action, cx)
                })),
        )
}

fn render_table_header(
    sort_col: SortColumn,
    sort_dir: SortDirection,
    on_action: &Rc<dyn Fn(ServiceTableAction, &mut Window, &mut App) + 'static>,
    cx: &App,
) -> impl IntoElement + use<> {
    h_flex()
        .w_full()
        .px_4()
        .py_2()
        .gap_3()
        .items_center()
        .border_b_1()
        .border_color(cx.theme().border)
        .bg(cx.theme().group_box)
        .child(
            sort_button(
                "sort-status",
                "Status",
                SortColumn::Status,
                sort_col,
                sort_dir,
                false,
                on_action,
            )
            .w(rems(6.5)),
        )
        .child(
            sort_button(
                "sort-name",
                "Service",
                SortColumn::Name,
                sort_col,
                sort_dir,
                false,
                on_action,
            )
            .flex_1()
            .min_w_0(),
        )
        .child(
            sort_button(
                "sort-port",
                "Port",
                SortColumn::Port,
                sort_col,
                sort_dir,
                true,
                on_action,
            )
            .w(rems(5.5)),
        )
        .child(
            sort_button(
                "sort-pid",
                "PID",
                SortColumn::Pid,
                sort_col,
                sort_dir,
                true,
                on_action,
            )
            .w(rems(4.5)),
        )
        .child(
            sort_button(
                "sort-ram",
                "RAM",
                SortColumn::Ram,
                sort_col,
                sort_dir,
                true,
                on_action,
            )
            .w(rems(5.5)),
        )
        .child(
            sort_button(
                "sort-cpu",
                "CPU",
                SortColumn::Cpu,
                sort_col,
                sort_dir,
                true,
                on_action,
            )
            .w(rems(4.25)),
        )
        .child(
            sort_button(
                "sort-uptime",
                "Uptime",
                SortColumn::Uptime,
                sort_col,
                sort_dir,
                true,
                on_action,
            )
            .w(rems(4.75)),
        )
        .child(
            div()
                .w(rems(5.5))
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .text_right()
                .child("Action"),
        )
}

fn sort_button(
    id: &'static str,
    label: &'static str,
    col: SortColumn,
    active_col: SortColumn,
    dir: SortDirection,
    right_align: bool,
    on_action: &Rc<dyn Fn(ServiceTableAction, &mut Window, &mut App) + 'static>,
) -> Button {
    let on_action = Rc::clone(on_action);
    let mut btn = Button::new(id)
        .ghost()
        .xsmall()
        .label(label)
        .on_click(move |_, window, cx| on_action(ServiceTableAction::SortBy(col), window, cx));

    if active_col == col {
        btn = btn.icon(match dir {
            SortDirection::Ascending => IconName::SortAscending,
            SortDirection::Descending => IconName::SortDescending,
        });
    }
    if right_align {
        btn = btn.justify_end();
    } else {
        btn = btn.justify_start();
    }
    btn
}

fn render_service_row(
    row: &ServiceRowViewModel,
    is_selected: bool,
    on_action: &Rc<dyn Fn(ServiceTableAction, &mut Window, &mut App) + 'static>,
    cx: &App,
) -> impl IntoElement + use<> {
    let health = row.telemetry.health;
    let status_color = match health {
        ServiceHealth::Up => cx.theme().success,
        ServiceHealth::External => cx.theme().info,
        ServiceHealth::Starting | ServiceHealth::Unhealthy => cx.theme().warning,
        ServiceHealth::Crashed => cx.theme().danger,
        ServiceHealth::Stopped => cx.theme().muted_foreground,
    };

    let service_id = row.spec.id.clone();
    let row_name = row.spec.name.clone();
    let is_running = row.spec.mode != ServiceMode::MonitorOnly
        && matches!(
            health,
            ServiceHealth::Starting | ServiceHealth::Up | ServiceHealth::Unhealthy
        );
    let disabled = is_start_stop_disabled(&row.spec, health);
    let row_id: SharedString = format!("service-row-{}", service_id).into();
    let action_btn_id: SharedString = format!("service-toggle-{}", service_id).into();

    let port_text = format_ports(&row.spec, &row.telemetry);
    let pid_text = row
        .telemetry
        .pid
        .map_or_else(|| "—".to_string(), |p| p.to_string());
    let ram_text = format_ram_mb(row.telemetry.ram_mb);
    let cpu_text = format_cpu_pct(row.telemetry.cpu_pct, health.is_active());
    let uptime_text = format_uptime(row.telemetry.uptime_secs);
    let mono_font = cx.theme().mono_font_family.clone();

    let url_chip = row.telemetry.discovered_url.clone().map(|url| {
        let copy_id: SharedString = format!("service-copy-url-{}", service_id).into();
        let copy_cb = Rc::clone(on_action);
        let url_clone = url.clone();
        Button::new(copy_id)
            .ghost()
            .xsmall()
            .icon(IconName::Copy)
            .label(url)
            .tooltip("Copy service URL")
            .on_click(move |_, window, cx| {
                copy_cb(ServiceTableAction::CopyUrl(url_clone.clone()), window, cx);
            })
    });

    let select_cb = Rc::clone(on_action);
    let select_id = service_id.clone();
    let toggle_cb = Rc::clone(on_action);
    let toggle_id = service_id.clone();

    let menu_cb = Rc::clone(on_action);
    let menu_spec = row.spec.clone();
    let menu_tel = row.telemetry.clone();
    let menu_name = row_name.clone();

    h_flex()
        .id(row_id)
        .test_support()
        .w_full()
        .min_w_0()
        .px_4()
        .py_2p5()
        .gap_3()
        .items_center()
        .border_b_1()
        .border_color(cx.theme().border)
        .bg(if is_selected {
            cx.theme().list_active
        } else {
            cx.theme().background
        })
        .hover(|style| style.bg(cx.theme().list_hover))
        .on_click(move |_, window, cx| {
            select_cb(ServiceTableAction::Select(select_id.clone()), window, cx);
        })
        .context_menu(move |menu, _, _| {
            let mut popup = menu;
            if menu_spec.mode != ServiceMode::MonitorOnly {
                let cb = Rc::clone(&menu_cb);
                let id = menu_spec.id.clone();
                popup = popup.item(
                    PopupMenuItem::new("Restart")
                        .icon(IconName::RotateCw)
                        .on_click(move |_, window, cx| {
                            cb(ServiceTableAction::Restart(id.clone()), window, cx);
                        }),
                );
            }

            {
                let cb = Rc::clone(&menu_cb);
                let id = menu_spec.id.clone();
                popup = popup.item(
                    PopupMenuItem::new("View logs")
                        .icon(IconName::SquareTerminal)
                        .on_click(move |_, window, cx| {
                            cb(ServiceTableAction::ViewLogs(id.clone()), window, cx);
                        }),
                );
            }

            {
                let cb = Rc::clone(&menu_cb);
                let id = menu_spec.id.clone();
                let pin_label = if menu_spec.taskbar.pinned {
                    "Unpin from taskbar"
                } else {
                    "Pin to taskbar"
                };
                let pin_icon = if menu_spec.taskbar.pinned {
                    IconName::StarOff
                } else {
                    IconName::StarFill
                };
                popup = popup.item(PopupMenuItem::new(pin_label).icon(pin_icon).on_click(
                    move |_, window, cx| {
                        cb(ServiceTableAction::TogglePin(id.clone()), window, cx);
                    },
                ));
            }

            {
                let cb = Rc::clone(&menu_cb);
                let id = menu_spec.id.clone();
                popup = popup.item(
                    PopupMenuItem::new("Edit…")
                        .icon(IconName::Settings2)
                        .on_click(move |_, window, cx| {
                            cb(ServiceTableAction::Edit(id.clone()), window, cx);
                        }),
                );
            }

            if let Some(ext_pid) = menu_tel.pid
                && menu_tel.health == ServiceHealth::External
            {
                let cb = Rc::clone(&menu_cb);
                let ext_port = menu_tel.active_ports.first().copied();
                let name = menu_name.clone();
                popup = popup.separator().item(
                    PopupMenuItem::new("Kill external process…")
                        .icon(IconName::Close)
                        .on_click(move |_, window, cx| {
                            cb(
                                ServiceTableAction::KillExternal {
                                    pid: ext_pid,
                                    port: ext_port,
                                    name: name.clone(),
                                },
                                window,
                                cx,
                            );
                        }),
                );
            }

            let cb = Rc::clone(&menu_cb);
            let id = menu_spec.id.clone();
            let name = menu_name.clone();
            popup.separator().item(
                PopupMenuItem::new("Remove…")
                    .icon(IconName::Delete)
                    .on_click(move |_, window, cx| {
                        cb(
                            ServiceTableAction::Remove {
                                service_id: id.clone(),
                                name: name.clone(),
                            },
                            window,
                            cx,
                        );
                    }),
            )
        })
        .child(
            h_flex()
                .w(rems(6.5))
                .gap_2()
                .items_center()
                .child(Badge::new().dot().xsmall().color(status_color))
                .child(
                    div()
                        .text_xs()
                        .font_medium()
                        .text_color(
                            if matches!(health, ServiceHealth::Crashed | ServiceHealth::Unhealthy) {
                                status_color
                            } else {
                                cx.theme().foreground
                            },
                        )
                        .child(health.label()),
                ),
        )
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_0p5()
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .min_w_0()
                        .child(
                            div()
                                .text_sm()
                                .font_medium()
                                .text_color(cx.theme().foreground)
                                .truncate()
                                .child(row.spec.name.clone()),
                        )
                        .child(
                            div()
                                .px_1p5()
                                .py(px(1.))
                                .rounded(cx.theme().radius_tokens().sm)
                                .bg(cx.theme().secondary)
                                .text_xs()
                                .text_color(cx.theme().secondary_foreground)
                                .child(row.spec.mode.label()),
                        )
                        .when_some(row.group_name.clone(), |this, group| {
                            this.child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(group),
                            )
                        }),
                )
                .when_some(url_chip, |this, chip| this.child(chip)),
        )
        .child(mono_cell(rems(5.5), port_text, mono_font.clone(), cx))
        .child(mono_cell(rems(4.5), pid_text, mono_font.clone(), cx))
        .child(mono_cell(rems(5.5), ram_text, mono_font.clone(), cx))
        .child(mono_cell(rems(4.25), cpu_text, mono_font.clone(), cx))
        .child(mono_cell(rems(4.75), uptime_text, mono_font, cx))
        .child(h_flex().w(rems(5.5)).justify_end().child({
            let mut btn = Button::new(action_btn_id).xsmall().disabled(disabled);
            if row.spec.mode == ServiceMode::MonitorOnly {
                btn = btn
                    .ghost()
                    .label("External")
                    .tooltip("Monitor-only services are started outside DevDock");
            } else if health == ServiceHealth::Starting {
                btn = btn.outline().label("Starting…");
            } else if is_running {
                btn = btn.outline().icon(IconName::Square).label("Stop").on_click(
                    move |_, window, cx| {
                        toggle_cb(
                            ServiceTableAction::ToggleStartStop(toggle_id.clone()),
                            window,
                            cx,
                        );
                    },
                );
            } else {
                btn = btn.primary().icon(IconName::Play).label("Start").on_click(
                    move |_, window, cx| {
                        toggle_cb(
                            ServiceTableAction::ToggleStartStop(toggle_id.clone()),
                            window,
                            cx,
                        );
                    },
                );
            }
            btn
        }))
}

fn mono_cell(
    width: gpui_kit::Rems,
    text: String,
    mono_font: SharedString,
    cx: &App,
) -> impl IntoElement + use<> {
    div()
        .w(width)
        .text_xs()
        .text_right()
        .font_family(mono_font)
        .text_color(cx.theme().foreground)
        .truncate()
        .child(text)
}
