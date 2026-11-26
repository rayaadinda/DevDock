use std::path::PathBuf;
use std::rc::Rc;

use devdock_core::{LogEntry, LogStream, ServiceId, ServiceMode, ServiceSpec};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IconName, Sizable as _, StyledExt as _,
    VirtualListScrollHandle, h_flex, v_flex, v_virtual_list,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, TestSupportExt as _, Window, div, px, rems, size,
};

/// Log severity / origin filter tabs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum LogLevelFilter {
    #[default]
    All,
    Stdout,
    Stderr,
    ExternalFile,
    System,
}

impl LogLevelFilter {
    /// Tab index for `TabBar`.
    pub fn index(self) -> usize {
        match self {
            Self::All => 0,
            Self::Stdout => 1,
            Self::Stderr => 2,
            Self::ExternalFile => 3,
            Self::System => 4,
        }
    }

    /// Resolves a `TabBar` index back to [`LogLevelFilter`].
    pub fn from_index(ix: usize) -> Self {
        match ix {
            0 => Self::All,
            1 => Self::Stdout,
            2 => Self::Stderr,
            3 => Self::ExternalFile,
            _ => Self::System,
        }
    }
}

/// User actions emitted by [`LogPanelView`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LogPanelAction {
    Clear(ServiceId),
    CopyLogs(String),
    OpenLogFolder(PathBuf),
    RunQuickAction {
        service_id: ServiceId,
        action_index: usize,
    },
    SendStdin {
        service_id: ServiceId,
        input: String,
    },
}

type LogPanelActionHandler = Rc<dyn Fn(LogPanelAction, &mut Window, &mut App) + 'static>;

/// Virtualized log stream viewer + generic quick-action & stdin bar for the selected service.
pub struct LogPanelView {
    service: Option<ServiceSpec>,
    is_running: bool,
    entries: Vec<LogEntry>,
    filtered: Vec<LogEntry>,
    level_filter: LogLevelFilter,
    auto_scroll: bool,
    search_input: Entity<InputState>,
    stdin_input: Entity<InputState>,
    scroll_handle: VirtualListScrollHandle,
    on_action: LogPanelActionHandler,
    _subscriptions: Vec<Subscription>,
}

impl LogPanelView {
    /// Creates a new log panel bound to `window`.
    pub fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        on_action: impl Fn(LogPanelAction, &mut Window, &mut App) + 'static,
    ) -> Self {
        let search_input = cx.new(|cx| InputState::new(window, cx).placeholder("Filter logs…"));
        let stdin_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Send input to stdin (Enter)…"));

        let search_sub =
            cx.subscribe_in(&search_input, window, |this, _, ev: &InputEvent, _, cx| {
                if matches!(ev, InputEvent::Change) {
                    this.recompute_filtered(cx);
                    cx.notify();
                }
            });

        let stdin_sub = cx.subscribe_in(
            &stdin_input,
            window,
            |this, state, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    let text = state.read(cx).value().to_string();
                    if !text.is_empty()
                        && let Some(spec) = &this.service
                    {
                        let id = spec.id.clone();
                        state.update(cx, |s, cx| s.set_value("", window, cx));
                        (this.on_action)(
                            LogPanelAction::SendStdin {
                                service_id: id,
                                input: format!("{text}\n"),
                            },
                            window,
                            cx,
                        );
                    }
                }
            },
        );

        Self {
            service: None,
            is_running: false,
            entries: Vec::new(),
            filtered: Vec::new(),
            level_filter: LogLevelFilter::All,
            auto_scroll: true,
            search_input,
            stdin_input,
            scroll_handle: VirtualListScrollHandle::new(),
            on_action: Rc::new(on_action),
            _subscriptions: vec![search_sub, stdin_sub],
        }
    }

    /// Replaces the currently inspected service and its retained log lines.
    pub fn set_service(
        &mut self,
        service: Option<ServiceSpec>,
        is_running: bool,
        entries: Vec<LogEntry>,
        cx: &mut Context<Self>,
    ) {
        self.service = service;
        self.is_running = is_running;
        self.entries = entries;
        self.recompute_filtered(cx);
        if self.auto_scroll && !self.filtered.is_empty() {
            self.scroll_handle.scroll_to_bottom();
        }
        cx.notify();
    }

    /// Updates running state without reloading the full log history.
    pub fn set_running(&mut self, is_running: bool, cx: &mut Context<Self>) {
        if self.is_running != is_running {
            self.is_running = is_running;
            cx.notify();
        }
    }

    /// Appends one incoming live log entry for the currently selected service.
    pub fn push_entry(&mut self, entry: LogEntry, cx: &mut Context<Self>) {
        let Some(spec) = &self.service else {
            return;
        };
        if entry.service_id != spec.id {
            return;
        }
        if self.entries.len() >= 5_000 {
            self.entries.remove(0);
        }
        let query = self
            .search_input
            .read(cx)
            .value()
            .trim()
            .to_ascii_lowercase();
        if entry_matches(&entry, self.level_filter, &query) {
            if self.filtered.len() >= 5_000 {
                self.filtered.remove(0);
            }
            self.filtered.push(entry.clone());
            if self.auto_scroll {
                self.scroll_handle.scroll_to_bottom();
            }
        }
        self.entries.push(entry);
        cx.notify();
    }

    /// Clears currently displayed logs in the view.
    pub fn clear_entries(&mut self, cx: &mut Context<Self>) {
        self.entries.clear();
        self.filtered.clear();
        cx.notify();
    }

    /// Sets the active stream filter programmatically (also used in tests).
    pub fn set_level_filter(&mut self, filter: LogLevelFilter, cx: &mut Context<Self>) {
        if self.level_filter != filter {
            self.level_filter = filter;
            self.recompute_filtered(cx);
            if self.auto_scroll && !self.filtered.is_empty() {
                self.scroll_handle.scroll_to_bottom();
            }
            cx.notify();
        }
    }

    /// Returns filtered entries currently displayed.
    pub fn filtered_entries(&self) -> &[LogEntry] {
        &self.filtered
    }

    fn recompute_filtered(&mut self, cx: &App) {
        let query = self.search_input.read(cx).value().to_string();
        self.filtered = filter_log_entries(&self.entries, self.level_filter, &query);
    }

    fn copy_filtered(&self, window: &mut Window, cx: &mut App) {
        let combined = self
            .filtered
            .iter()
            .map(|entry| format!("[{}] {}", entry.timestamp.format("%H:%M:%S"), entry.line))
            .collect::<Vec<_>>()
            .join("\n");
        (self.on_action)(LogPanelAction::CopyLogs(combined), window, cx);
    }
}

impl Render for LogPanelView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(spec) = self.service.clone() else {
            return v_flex()
                .id("log-panel-empty")
                .size_full()
                .items_center()
                .justify_center()
                .p_6()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child("Select a service to inspect logs and quick actions.")
                .into_any_element();
        };

        let row_heights = Rc::new(vec![size(px(1200.), px(22.)); self.filtered.len()]);
        let mono_font = cx.theme().mono_font_family.clone();
        let can_send_stdin = self.is_running && spec.mode != ServiceMode::MonitorOnly;
        let has_quick_bar = !spec.quick_actions.is_empty() || can_send_stdin;

        v_flex()
            .id("log-panel")
            .size_full()
            .min_w_0()
            .min_h_0()
            .border_t_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().background)
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .px_4()
                    .py_2()
                    .gap_2()
                    .flex_wrap()
                    .items_center()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().group_box)
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .text_sm()
                                    .font_semibold()
                                    .text_color(cx.theme().foreground)
                                    .child(format!("{} logs", spec.name)),
                            )
                            .child({
                                let count_label = format!("{} lines", self.filtered.len());
                                div()
                                    .id("log-line-count")
                                    .test_support()
                                    .aria_label(count_label.clone())
                                    .text_xs()
                                    .font_family(mono_font.clone())
                                    .text_color(cx.theme().muted_foreground)
                                    .child(count_label)
                            }),
                    )
                    .child(
                        TabBar::new("log-stream-tabs")
                            .segmented()
                            .xsmall()
                            .selected_index(self.level_filter.index())
                            .child(Tab::new().label("All"))
                            .child(Tab::new().label("Stdout"))
                            .child(Tab::new().label("Stderr"))
                            .child(Tab::new().label("Files"))
                            .child(Tab::new().label("System"))
                            .on_click(cx.listener(|this, ix, _, cx| {
                                this.set_level_filter(LogLevelFilter::from_index(*ix), cx);
                            })),
                    )
                    .child(
                        div()
                            .w(rems(13.))
                            .min_w_0()
                            .child(Input::new(&self.search_input).xsmall().cleanable(true)),
                    )
                    .child(div().flex_1())
                    .child(
                        Switch::new("log-auto-scroll")
                            .xsmall()
                            .checked(self.auto_scroll)
                            .label("Follow")
                            .on_change(cx.listener(|this, checked, _, cx| {
                                this.auto_scroll = *checked;
                                if *checked && !this.filtered.is_empty() {
                                    this.scroll_handle.scroll_to_bottom();
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("log-copy")
                            .ghost()
                            .xsmall()
                            .icon(IconName::Copy)
                            .label("Copy")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.copy_filtered(window, cx);
                            })),
                    )
                    .when_some(spec.log_dir.clone(), |this, log_dir| {
                        let on_action = Rc::clone(&self.on_action);
                        this.child(
                            Button::new("log-open-folder")
                                .ghost()
                                .xsmall()
                                .icon(IconName::FolderOpen)
                                .label("Log folder")
                                .on_click(move |_, window, cx| {
                                    on_action(
                                        LogPanelAction::OpenLogFolder(log_dir.clone()),
                                        window,
                                        cx,
                                    );
                                }),
                        )
                    })
                    .child(
                        Button::new("log-clear")
                            .ghost()
                            .xsmall()
                            .icon(IconName::Delete)
                            .label("Clear")
                            .on_click(cx.listener(|this, _, window, cx| {
                                if let Some(s) = &this.service {
                                    let id = s.id.clone();
                                    this.clear_entries(cx);
                                    (this.on_action)(LogPanelAction::Clear(id), window, cx);
                                }
                            })),
                    ),
            )
            .when(has_quick_bar, |this| {
                let svc_id = spec.id.clone();
                let actions = spec.quick_actions.clone();
                this.child(
                    h_flex()
                        .id("quick-actions-bar")
                        .w_full()
                        .min_w_0()
                        .px_4()
                        .py_1p5()
                        .gap_2()
                        .flex_wrap()
                        .items_center()
                        .border_b_1()
                        .border_color(cx.theme().border)
                        .children(actions.into_iter().enumerate().map(|(ix, qa)| {
                            let id = svc_id.clone();
                            let on_action = Rc::clone(&self.on_action);
                            Button::new(("quick-action", ix))
                                .outline()
                                .xsmall()
                                .label(qa.label)
                                .on_click(move |_, window, cx| {
                                    on_action(
                                        LogPanelAction::RunQuickAction {
                                            service_id: id.clone(),
                                            action_index: ix,
                                        },
                                        window,
                                        cx,
                                    );
                                })
                        }))
                        .when(can_send_stdin, |bar| {
                            bar.child(
                                h_flex()
                                    .flex_1()
                                    .min_w(rems(12.))
                                    .max_w(rems(22.))
                                    .gap_1p5()
                                    .items_center()
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .child(Input::new(&self.stdin_input).xsmall()),
                                    )
                                    .child(
                                        Button::new("log-send-stdin")
                                            .outline()
                                            .xsmall()
                                            .disabled(!self.is_running)
                                            .label("Send")
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                let text =
                                                    this.stdin_input.read(cx).value().to_string();
                                                if !text.is_empty()
                                                    && let Some(s) = &this.service
                                                {
                                                    let id = s.id.clone();
                                                    this.stdin_input.update(cx, |st, cx| {
                                                        st.set_value("", window, cx)
                                                    });
                                                    (this.on_action)(
                                                        LogPanelAction::SendStdin {
                                                            service_id: id,
                                                            input: format!("{text}\n"),
                                                        },
                                                        window,
                                                        cx,
                                                    );
                                                }
                                            })),
                                    ),
                            )
                        }),
                )
            })
            .child(if self.filtered.is_empty() {
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .items_center()
                    .justify_center()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("No log lines captured yet.")
                    .into_any_element()
            } else {
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .px_4()
                    .py_2()
                    .child(
                        v_virtual_list(
                            cx.entity().clone(),
                            "log-virtual-list",
                            row_heights,
                            move |this, range, _, cx| {
                                let mono = cx.theme().mono_font_family.clone();
                                range
                                    .filter_map(|ix| this.filtered.get(ix).map(|e| (ix, e)))
                                    .map(|(ix, entry)| render_log_row(ix, entry, mono.clone(), cx))
                                    .collect()
                            },
                        )
                        .track_scroll(&self.scroll_handle),
                    )
                    .into_any_element()
            })
            .into_any_element()
    }
}

fn render_log_row(
    ix: usize,
    entry: &LogEntry,
    mono_font: SharedString,
    cx: &App,
) -> impl IntoElement + use<> {
    let (stream_tag, tag_color) = match entry.stream {
        LogStream::Stdout => ("OUT", cx.theme().muted_foreground),
        LogStream::Stderr => ("ERR", cx.theme().danger),
        LogStream::ExternalFile => ("FILE", cx.theme().info),
        LogStream::System => ("SYS", cx.theme().warning),
    };
    let line_color = match entry.stream {
        LogStream::Stderr => cx.theme().danger,
        LogStream::System => cx.theme().warning,
        LogStream::Stdout | LogStream::ExternalFile => cx.theme().foreground,
    };

    h_flex()
        .id(("log-row", ix))
        .w_full()
        .min_w_0()
        .h(px(22.))
        .gap_2()
        .items_center()
        .font_family(mono_font)
        .text_xs()
        .child(
            div()
                .w(rems(4.5))
                .flex_shrink_0()
                .text_color(cx.theme().muted_foreground)
                .child(entry.timestamp.format("%H:%M:%S").to_string()),
        )
        .child(
            div()
                .w(rems(2.75))
                .flex_shrink_0()
                .font_medium()
                .text_color(tag_color)
                .child(stream_tag),
        )
        .when_some(entry.source_file.clone(), |this, source| {
            this.child(
                div()
                    .max_w(rems(8.))
                    .flex_shrink_0()
                    .truncate()
                    .text_color(cx.theme().muted_foreground)
                    .child(format!("[{source}]")),
            )
        })
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(line_color)
                .child(entry.line.clone()),
        )
}

/// Filters log entries by stream kind and case-insensitive substring query.
pub fn filter_log_entries(
    entries: &[LogEntry],
    filter: LogLevelFilter,
    query: &str,
) -> Vec<LogEntry> {
    let needle = query.trim().to_ascii_lowercase();
    entries
        .iter()
        .filter(|entry| entry_matches(entry, filter, &needle))
        .cloned()
        .collect()
}

fn entry_matches(entry: &LogEntry, filter: LogLevelFilter, needle_lower: &str) -> bool {
    let stream_ok = match filter {
        LogLevelFilter::All => true,
        LogLevelFilter::Stdout => entry.stream == LogStream::Stdout,
        LogLevelFilter::Stderr => entry.stream == LogStream::Stderr,
        LogLevelFilter::ExternalFile => entry.stream == LogStream::ExternalFile,
        LogLevelFilter::System => entry.stream == LogStream::System,
    };
    if !stream_ok {
        return false;
    }
    if needle_lower.is_empty() {
        return true;
    }
    entry.line.to_ascii_lowercase().contains(needle_lower)
        || entry
            .source_file
            .as_deref()
            .is_some_and(|file| file.to_ascii_lowercase().contains(needle_lower))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter_log_entries_handles_stream_and_case_insensitive_search() {
        let entries = vec![
            LogEntry::new("api", LogStream::Stdout, "Listening on :8080"),
            LogEntry::new("api", LogStream::Stderr, "Connection refused"),
            LogEntry::new("api", LogStream::ExternalFile, "Worker started")
                .with_source_file("auth.log"),
        ];

        assert_eq!(
            filter_log_entries(&entries, LogLevelFilter::Stderr, "").len(),
            1
        );
        assert_eq!(
            filter_log_entries(&entries, LogLevelFilter::All, "auth.log").len(),
            1
        );
        assert_eq!(
            filter_log_entries(&entries, LogLevelFilter::All, "REFUSED").len(),
            1
        );
    }
}
