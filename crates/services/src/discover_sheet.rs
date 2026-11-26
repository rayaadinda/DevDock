use std::collections::HashSet;
use std::rc::Rc;

use devdock_core::{DiscoveredProcess, ServiceSpec};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IconName, Sizable as _, StyledExt as _, h_flex, v_flex,
};
use gpui_kit::{
    App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Subscription, Window, div, rems,
};

use crate::state::format_ram_mb;

type WindowCallback = Rc<dyn Fn(&mut Window, &mut App) + 'static>;
type AdoptServicesCallback = Rc<dyn Fn(Vec<ServiceSpec>, &mut Window, &mut App) + 'static>;

/// Sheet view scanning active TCP listeners on Windows for 2-click adoption.
pub struct DiscoverSheetView {
    processes: Vec<DiscoveredProcess>,
    selected_pids: HashSet<u32>,
    scanning: bool,
    filter_input: Entity<InputState>,
    on_refresh: WindowCallback,
    on_adopt: AdoptServicesCallback,
    on_close: WindowCallback,
    _subscriptions: Vec<Subscription>,
}

impl DiscoverSheetView {
    /// Creates a discovery sheet initialized with `processes`.
    pub fn new(
        processes: Vec<DiscoveredProcess>,
        window: &mut Window,
        cx: &mut Context<Self>,
        on_refresh: impl Fn(&mut Window, &mut App) + 'static,
        on_adopt: impl Fn(Vec<ServiceSpec>, &mut Window, &mut App) + 'static,
        on_close: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        let filter_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Filter by port, name, or PID…"));
        let filter_sub = cx.subscribe_in(&filter_input, window, |_, _, ev: &InputEvent, _, cx| {
            if matches!(ev, InputEvent::Change) {
                cx.notify();
            }
        });
        Self {
            processes,
            selected_pids: HashSet::new(),
            scanning: true,
            filter_input,
            on_refresh: Rc::new(on_refresh),
            on_adopt: Rc::new(on_adopt),
            on_close: Rc::new(on_close),
            _subscriptions: vec![filter_sub],
        }
    }

    /// Replaces the displayed process snapshot after a background scan completes.
    pub fn set_processes(&mut self, processes: Vec<DiscoveredProcess>, cx: &mut Context<Self>) {
        self.processes = processes;
        self.scanning = false;
        let valid_pids: HashSet<u32> = self.processes.iter().map(|p| p.pid).collect();
        self.selected_pids.retain(|pid| valid_pids.contains(pid));
        cx.notify();
    }

    fn toggle_pid(&mut self, pid: u32, checked: bool, cx: &mut Context<Self>) {
        if checked {
            self.selected_pids.insert(pid);
        } else {
            self.selected_pids.remove(&pid);
        }
        cx.notify();
    }

    fn adopt_selected(&self, managed: bool, window: &mut Window, cx: &mut Context<Self>) {
        let specs: Vec<ServiceSpec> = self
            .processes
            .iter()
            .filter(|proc_info| self.selected_pids.contains(&proc_info.pid))
            .map(|proc_info| {
                if managed {
                    proc_info.to_managed_spec()
                } else {
                    proc_info.to_monitor_spec()
                }
            })
            .collect();
        if !specs.is_empty() {
            (self.on_adopt)(specs, window, cx);
        }
    }
}

impl Render for DiscoverSheetView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let query = self
            .filter_input
            .read(cx)
            .value()
            .trim()
            .to_ascii_lowercase();
        let filtered: Vec<DiscoveredProcess> = self
            .processes
            .iter()
            .filter(|p| {
                if query.is_empty() {
                    return true;
                }
                let port_hit = p.ports.iter().any(|port| port.to_string().contains(&query));
                p.name.to_ascii_lowercase().contains(&query)
                    || p.pid.to_string().contains(&query)
                    || p.command_line.to_ascii_lowercase().contains(&query)
                    || port_hit
            })
            .cloned()
            .collect();

        let selected_count = self.selected_pids.len();
        let on_refresh = Rc::clone(&self.on_refresh);
        let on_close = Rc::clone(&self.on_close);
        let mono = cx.theme().mono_font_family.clone();

        v_flex()
            .size_full()
            .min_w_0()
            .min_h_0()
            .gap_3()
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&self.filter_input).small()),
                    )
                    .child(
                        Button::new("discover-refresh")
                            .outline()
                            .small()
                            .icon(IconName::RefreshCw)
                            .label(if self.scanning {
                                "Scanning…"
                            } else {
                                "Refresh"
                            })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.scanning = true;
                                cx.notify();
                                on_refresh(window, cx);
                            })),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(format!(
                        "{} listening process(es) · {} selected",
                        filtered.len(),
                        selected_count
                    )),
            )
            .child(
                v_flex()
                    .id("discover-process-list")
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .border_1()
                    .border_color(cx.theme().border)
                    .rounded(cx.theme().radius_tokens().md)
                    .overflow_y_scrollbar()
                    .children(filtered.into_iter().map(|proc_info| {
                        let pid = proc_info.pid;
                        let checked = self.selected_pids.contains(&pid);
                        let ports_str = proc_info
                            .ports
                            .iter()
                            .map(|p| format!(":{p}"))
                            .collect::<Vec<_>>()
                            .join(", ");
                        let ram_str = format_ram_mb(proc_info.ram_mb);
                        let check_id: SharedString = format!("discover-pid-{pid}").into();

                        h_flex()
                            .w_full()
                            .min_w_0()
                            .px_3()
                            .py_2()
                            .gap_3()
                            .items_center()
                            .border_b_1()
                            .border_color(cx.theme().border)
                            .hover(|s| s.bg(cx.theme().list_hover))
                            .child(
                                Checkbox::new(check_id)
                                    .checked(checked)
                                    .accessibility_label(format!(
                                        "Select {} PID {pid}",
                                        proc_info.name
                                    ))
                                    .on_change(cx.listener(move |this, next, _, cx| {
                                        this.toggle_pid(pid, *next, cx);
                                    })),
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
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .font_medium()
                                                    .text_color(cx.theme().foreground)
                                                    .truncate()
                                                    .child(proc_info.name.clone()),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_family(mono.clone())
                                                    .text_color(cx.theme().info)
                                                    .child(ports_str),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .truncate()
                                            .child(if proc_info.command_line.is_empty() {
                                                format!("PID {pid}")
                                            } else {
                                                proc_info.command_line.clone()
                                            }),
                                    ),
                            )
                            .child(
                                div()
                                    .w(rems(4.5))
                                    .text_xs()
                                    .text_right()
                                    .font_family(mono.clone())
                                    .text_color(cx.theme().muted_foreground)
                                    .child(format!("PID {pid}")),
                            )
                            .child(
                                div()
                                    .w(rems(5.0))
                                    .text_xs()
                                    .text_right()
                                    .font_family(mono.clone())
                                    .text_color(cx.theme().foreground)
                                    .child(ram_str),
                            )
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
                        Button::new("discover-close")
                            .ghost()
                            .label("Close")
                            .on_click(move |_, window, cx| on_close(window, cx)),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                Button::new("discover-adopt-monitor")
                                    .outline()
                                    .disabled(selected_count == 0)
                                    .label("Adopt as monitor-only")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.adopt_selected(false, window, cx);
                                    })),
                            )
                            .child(
                                Button::new("discover-adopt-managed")
                                    .primary()
                                    .disabled(selected_count == 0)
                                    .label("Adopt as managed")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.adopt_selected(true, window, cx);
                                    })),
                            ),
                    ),
            )
    }
}
