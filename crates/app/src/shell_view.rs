use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use devdock_core::{
    DiscoveredProcess, PillMiddleClickAction, RuntimeCommand, RuntimeEvent, ServiceGroup,
    ServiceHealth, ServiceId, ServiceSpec, ServiceTelemetry, TaskbarDisplayStyle, TaskbarEvent,
    TaskbarMetricKind, TaskbarPill, TaskbarSettings, ThemePreference, WorkspaceConfig,
    build_taskbar_pills, format_ram_compact,
};
use devdock_logs::{LogPanelAction, LogPanelView};
use devdock_runtime::RuntimeHandle;
use devdock_services::{
    DiscoverSheetView, GroupFilter, ServiceEditorView, ServiceTableAction, ServiceTableProps,
    SortColumn, SortDirection, build_row_view_models, confirm_kill_external_process,
    confirm_remove_service, filter_and_sort_rows, render_empty_state, render_service_table,
};
use devdock_taskbar::{
    NativeWindowHandle, TaskbarController, hide_window, is_start_with_windows_enabled,
    set_start_with_windows,
};
use gpui_kit::component::badge::Badge;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::form::{Field, Form};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::radio::RadioGroup;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::sidebar::{
    Sidebar, SidebarCollapsible, SidebarFooter, SidebarGroup, SidebarHeader, SidebarMenu,
    SidebarMenuItem,
};
use gpui_kit::component::status_bar::StatusBar;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _, StyledExt as _, Theme,
    ThemeMode, TitleBar, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, FocusHandle, Focusable as _, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, Role, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, TestSupportExt as _, WeakEntity, Window, div, rems,
};

use crate::actions::{
    CycleTheme, DiscoverServices, FocusLogsSearch, HideWindow, NewService, SHELL_KEY_CONTEXT,
    StartAllServices, StopAllServices,
};

/// Top-level navigation destinations inside the DevDock workspace sidebar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NavSection {
    #[default]
    Services,
    TaskbarStrip,
}

/// Primary desktop control-center view for DevDock.
pub struct ShellView {
    focus_handle: FocusHandle,
    config: WorkspaceConfig,
    active_workspace_path: Option<PathBuf>,
    telemetry: HashMap<ServiceId, ServiceTelemetry>,
    selected_nav: NavSection,
    group_filter: GroupFilter,
    selected_service: Option<ServiceId>,
    sort_col: SortColumn,
    sort_dir: SortDirection,
    preview_sample_pills: bool,
    start_with_windows: bool,
    search_input: Entity<InputState>,
    log_panel: Entity<LogPanelView>,
    open_discover_sheet: Option<WeakEntity<DiscoverSheetView>>,
    last_discovered: Vec<DiscoveredProcess>,
    runtime: Option<RuntimeHandle>,
    taskbar: Option<TaskbarController>,
    window_hwnd: Option<NativeWindowHandle>,
    quitting: Arc<AtomicBool>,
    _subscriptions: Vec<Subscription>,
}

impl ShellView {
    /// Creates a new `ShellView` and synchronizes theme appearance with Windows.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle().tab_stop(true);
        let config = WorkspaceConfig::default();
        apply_theme_preference(config.theme, Some(window), cx);

        let appearance_sub = cx.observe_window_appearance(window, |this, window, cx| {
            if this.config.theme == ThemePreference::System {
                Theme::sync_system_appearance(Some(window), cx);
                cx.notify();
            }
        });

        let search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Filter services or port…"));
        let search_sub = cx.subscribe_in(&search_input, window, |_, _, ev: &InputEvent, _, cx| {
            if matches!(ev, InputEvent::Change) {
                cx.notify();
            }
        });

        let weak_for_logs = cx.weak_entity();
        let log_panel = cx.new(|cx| {
            LogPanelView::new(window, cx, move |action, window, cx| {
                let _ = weak_for_logs.update(cx, |this, cx| {
                    this.handle_log_action(action, window, cx);
                });
            })
        });

        Self {
            focus_handle,
            config,
            active_workspace_path: WorkspaceConfig::default_path(),
            telemetry: HashMap::new(),
            selected_nav: NavSection::Services,
            group_filter: GroupFilter::All,
            selected_service: None,
            sort_col: SortColumn::Status,
            sort_dir: SortDirection::Ascending,
            preview_sample_pills: false,
            start_with_windows: is_start_with_windows_enabled(),
            search_input,
            log_panel,
            open_discover_sheet: None,
            last_discovered: Vec::new(),
            runtime: None,
            taskbar: None,
            window_hwnd: None,
            quitting: Arc::new(AtomicBool::new(false)),
            _subscriptions: vec![appearance_sub, search_sub],
        }
    }

    /// Attaches the live Windows 11 taskbar controller and native HWND for hide-to-tray.
    pub fn attach_platform(
        &mut self,
        taskbar: TaskbarController,
        hwnd: Option<NativeWindowHandle>,
        quitting: Arc<AtomicBool>,
    ) {
        self.taskbar = Some(taskbar);
        self.window_hwnd = hwnd;
        self.quitting = quitting;
        self.sync_taskbar();
    }

    /// Attaches the Tokio runtime handle and loads initial workspace configuration.
    pub fn attach_runtime(
        &mut self,
        runtime: RuntimeHandle,
        config: WorkspaceConfig,
        active_path: Option<PathBuf>,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        self.runtime = Some(runtime);
        if let Some(path) = active_path {
            self.active_workspace_path = Some(path);
        }
        self.set_workspace_config(config, window, cx);
    }

    /// Replaces the active workspace configuration and refreshes derived panel & taskbar state.
    pub fn set_workspace_config(
        &mut self,
        config: WorkspaceConfig,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        self.config = config;
        self.selected_service = self.config.services.first().map(|s| s.id.clone());
        apply_theme_preference(self.config.theme, window, cx);
        if let Some(ctrl) = &self.taskbar {
            ctrl.set_hotkey_enabled(self.config.global_hotkey_enabled);
        }
        self.refresh_log_panel_selection(cx);
        self.sync_taskbar();
        cx.notify();
    }

    /// Returns the currently selected navigation section.
    pub fn selected_nav(&self) -> NavSection {
        self.selected_nav
    }

    /// Returns the current theme preference.
    pub fn theme_preference(&self) -> ThemePreference {
        self.config.theme
    }

    /// Returns the current taskbar strip settings.
    pub fn taskbar_settings(&self) -> &TaskbarSettings {
        &self.config.taskbar
    }

    /// Returns the active workspace configuration.
    pub fn config(&self) -> &WorkspaceConfig {
        &self.config
    }

    /// Returns a cloned snapshot of live telemetry per service.
    pub fn telemetry_snapshot(&self) -> HashMap<ServiceId, ServiceTelemetry> {
        self.telemetry.clone()
    }

    /// Returns whether sample preview pills are active on the taskbar.
    pub fn is_previewing_sample_pills(&self) -> bool {
        self.preview_sample_pills
    }

    /// Starts all launchable services in topological dependency order.
    pub fn start_all(&self) {
        if let Some(rt) = &self.runtime {
            let _ = rt.send(RuntimeCommand::StartAll);
        }
    }

    /// Stops all active managed/bundle services.
    pub fn stop_all(&self) {
        if let Some(rt) = &self.runtime {
            let _ = rt.send(RuntimeCommand::StopAll);
        }
    }

    /// Sends one direct service command to the background runtime.
    pub fn send_runtime_command(&self, cmd: RuntimeCommand) {
        if let Some(rt) = &self.runtime {
            let _ = rt.send(cmd);
        }
    }

    /// Copies text to Windows clipboard and optionally shows a toast when a window is supplied.
    pub fn copy_to_clipboard(&self, text: &str, window: Option<&mut Window>, cx: &mut App) {
        let ok = copy_text_to_system_clipboard(text);
        if let Some(window) = window {
            if ok {
                window.push_notification(Notification::success("Copied to clipboard"), cx);
            } else {
                window.push_notification(
                    Notification::error("Unable to access system clipboard"),
                    cx,
                );
            }
        }
    }

    /// Opens the "Discover running services" modal sheet and triggers a scan.
    pub fn open_discover_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(rt) = &self.runtime {
            let _ = rt.send(RuntimeCommand::ScanDiscoveredProcesses);
        }

        let weak = cx.weak_entity();
        let runtime_clone = self.runtime.clone();
        let sheet_entity = cx.new(|cx| {
            let weak_adopt = weak.clone();
            DiscoverSheetView::new(
                self.last_discovered.clone(),
                window,
                cx,
                move |_, _| {
                    if let Some(rt) = &runtime_clone {
                        let _ = rt.send(RuntimeCommand::ScanDiscoveredProcesses);
                    }
                },
                move |specs, window, cx| {
                    window.close_sheet(cx);
                    let _ = weak_adopt.update(cx, |this, cx| {
                        this.adopt_discovered_services(specs, window, cx);
                    });
                },
                move |window, cx| {
                    window.close_sheet(cx);
                },
            )
        });

        self.open_discover_sheet = Some(sheet_entity.downgrade());
        window.open_sheet(cx, move |sheet, _, _| {
            sheet
                .size(rems(44.))
                .title("Discover running services")
                .child(sheet_entity.clone())
        });
    }

    /// Handles events coming back from the live Windows 11 taskbar strip and tray menu.
    pub fn handle_taskbar_event(
        &mut self,
        event: TaskbarEvent,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        match event {
            TaskbarEvent::SetDisplayStyle(style) => {
                self.config.taskbar.display_style = style;
                self.persist_config();
                self.sync_taskbar();
                cx.notify();
            }
            TaskbarEvent::OffsetChanged { x_offset_px } => {
                self.config.taskbar = self.config.taskbar.clone().with_x_offset_px(x_offset_px);
                self.persist_config();
                cx.notify();
            }
            TaskbarEvent::StartAll => {
                if self.config.services.is_empty() {
                    if !self.preview_sample_pills {
                        self.preview_sample_pills = true;
                        self.sync_taskbar();
                        cx.notify();
                    }
                } else {
                    self.start_all();
                }
            }
            TaskbarEvent::StopAll => {
                if self.config.services.is_empty() {
                    if self.preview_sample_pills {
                        self.preview_sample_pills = false;
                        self.sync_taskbar();
                        cx.notify();
                    }
                } else {
                    self.stop_all();
                }
            }
            TaskbarEvent::PillMiddleClicked { id } => {
                self.handle_pill_middle_click(&id, window, cx);
            }
            TaskbarEvent::PillClicked { .. }
            | TaskbarEvent::ToggleDashboard
            | TaskbarEvent::OpenDashboard
            | TaskbarEvent::Quit => {}
        }
    }

    /// Handles live lifecycle, telemetry, log, crash, and discovery events from `devdock-runtime`.
    pub fn handle_runtime_event(
        &mut self,
        event: RuntimeEvent,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        match event {
            RuntimeEvent::StateChanged {
                service_id,
                health,
                pid,
            } => {
                let entry = self
                    .telemetry
                    .entry(service_id.clone())
                    .or_insert_with(|| ServiceTelemetry::stopped(service_id.clone()));
                entry.health = health;
                entry.pid = pid;
                if self.selected_service.as_ref() == Some(&service_id) {
                    let running = matches!(
                        health,
                        ServiceHealth::Starting | ServiceHealth::Up | ServiceHealth::Unhealthy
                    );
                    self.log_panel
                        .update(cx, |p, cx| p.set_running(running, cx));
                }
                self.sync_taskbar();
                cx.notify();
            }
            RuntimeEvent::TelemetrySnapshot(snapshot) => {
                self.telemetry.clear();
                for item in snapshot.services {
                    self.telemetry.insert(item.service_id.clone(), item);
                }
                if let Some(selected) = &self.selected_service {
                    let is_running = self.telemetry.get(selected).is_some_and(|t| {
                        matches!(
                            t.health,
                            ServiceHealth::Starting | ServiceHealth::Up | ServiceHealth::Unhealthy
                        )
                    });
                    self.log_panel
                        .update(cx, |p, cx| p.set_running(is_running, cx));
                }
                self.sync_taskbar();
                cx.notify();
            }
            RuntimeEvent::LogAppended(entry) => {
                if self.selected_service.as_ref() == Some(&entry.service_id) {
                    self.log_panel.update(cx, |p, cx| p.push_entry(entry, cx));
                }
            }
            RuntimeEvent::ProcessExited {
                service_id,
                exit_code,
                expected,
            } => {
                if !expected
                    && exit_code != Some(0)
                    && self.config.crash_notifications
                    && let Some(window) = window
                {
                    let name = self
                        .config
                        .services
                        .iter()
                        .find(|s| s.id == service_id)
                        .map_or_else(|| service_id.as_str().to_string(), |s| s.name.clone());
                    let detail = exit_code
                        .map(|c| format!(" (exit code {c})"))
                        .unwrap_or_default();
                    window.push_notification(
                        Notification::error(format!("{name} exited unexpectedly{detail}."))
                            .title("Service crashed"),
                        cx,
                    );
                }
            }
            RuntimeEvent::DiscoveredProcesses(list) => {
                self.last_discovered = list.clone();
                if let Some(weak) = &self.open_discover_sheet {
                    let _ = weak.update(cx, |sheet, cx| sheet.set_processes(list, cx));
                }
            }
            RuntimeEvent::UrlDiscovered { service_id, url } => {
                let entry = self
                    .telemetry
                    .entry(service_id.clone())
                    .or_insert_with(|| ServiceTelemetry::stopped(service_id));
                entry.discovered_url = Some(url);
                self.sync_taskbar();
                cx.notify();
            }
            RuntimeEvent::Error { message, .. } => {
                if let Some(window) = window {
                    window.push_notification(Notification::warning(message), cx);
                }
            }
        }
    }

    /// Shuts down the taskbar controller cleanly prior to application exit.
    pub fn shutdown_taskbar(&mut self) {
        self.quitting.store(true, Ordering::SeqCst);
        if let Some(mut controller) = self.taskbar.take() {
            controller.shutdown();
        }
    }

    fn handle_pill_middle_click(
        &mut self,
        pill_id: &str,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        let Some(raw_id) = pill_id.strip_prefix("service:") else {
            return;
        };
        let service_id = ServiceId::new(raw_id);
        let Some(spec) = self
            .config
            .services
            .iter()
            .find(|s| s.id == service_id)
            .cloned()
        else {
            return;
        };
        let tel = self.telemetry.get(&service_id).cloned();

        match spec.taskbar.middle_click {
            PillMiddleClickAction::CopyUrl => {
                if let Some(url) = tel.and_then(|t| t.discovered_url) {
                    self.copy_to_clipboard(&url, window, cx);
                }
            }
            PillMiddleClickAction::OpenUrl => {
                if let Some(url) = tel.and_then(|t| t.discovered_url)
                    && (url.starts_with("http://") || url.starts_with("https://"))
                {
                    cx.open_url(&url);
                }
            }
            PillMiddleClickAction::Restart => {
                self.send_runtime_command(RuntimeCommand::RestartService(service_id));
            }
            PillMiddleClickAction::ToggleStartStop => {
                let running = tel.is_some_and(|t| {
                    matches!(
                        t.health,
                        ServiceHealth::Starting | ServiceHealth::Up | ServiceHealth::Unhealthy
                    )
                });
                if running {
                    self.send_runtime_command(RuntimeCommand::StopService(service_id));
                } else {
                    self.send_runtime_command(RuntimeCommand::StartService(service_id));
                }
            }
            PillMiddleClickAction::None => {}
        }
    }

    fn sync_taskbar(&self) {
        let Some(ref controller) = self.taskbar else {
            return;
        };
        controller.update_settings(self.config.taskbar.clone());

        if self.config.services.is_empty() && self.preview_sample_pills {
            let sample = sample_preview_pills();
            controller.update_pills(sample, 17, 17, 1280.0);
        } else {
            let (pills, up, total, ram_mb) = build_taskbar_pills(&self.config, &self.telemetry);
            controller.update_pills(pills, up, total, ram_mb);
        }
    }

    fn persist_config(&self) {
        if let Some(path) = &self.active_workspace_path
            && let Err(err) = self.config.save_to_path(path)
        {
            tracing::warn!(error = %err, "failed to save workspace TOML");
        }
    }

    fn apply_and_save_config(&mut self, window: Option<&mut Window>, cx: &mut Context<Self>) {
        self.persist_config();
        if let Some(rt) = &self.runtime {
            let _ = rt.send(RuntimeCommand::ApplyConfig(self.config.clone()));
        }
        apply_theme_preference(self.config.theme, window, cx);
        if let Some(ctrl) = &self.taskbar {
            ctrl.set_hotkey_enabled(self.config.global_hotkey_enabled);
        }
        self.refresh_log_panel_selection(cx);
        self.sync_taskbar();
        cx.notify();
    }

    fn adopt_discovered_services(
        &mut self,
        specs: Vec<ServiceSpec>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut added = 0usize;
        for mut spec in specs {
            if self.config.services.iter().any(|s| s.id == spec.id) {
                let mut suffix = 2usize;
                loop {
                    let candidate = ServiceId::new(format!("{}-{suffix}", spec.id));
                    if !self.config.services.iter().any(|s| s.id == candidate) {
                        spec.id = candidate;
                        break;
                    }
                    suffix += 1;
                }
            }
            if self.selected_service.is_none() {
                self.selected_service = Some(spec.id.clone());
            }
            self.config.services.push(spec);
            added += 1;
        }
        if added > 0 {
            self.selected_nav = NavSection::Services;
            self.apply_and_save_config(Some(window), cx);
            window.push_notification(
                Notification::success(format!("Added {added} discovered service(s).")),
                cx,
            );
        }
    }

    fn open_service_editor(
        &mut self,
        editing: Option<ServiceSpec>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_editing = editing.is_some();
        let existing_ids: Vec<ServiceId> =
            self.config.services.iter().map(|s| s.id.clone()).collect();
        let weak = cx.weak_entity();
        let editor = cx.new(|cx| {
            ServiceEditorView::new(
                editing.as_ref(),
                existing_ids,
                window,
                cx,
                move |spec, previous_id, window, cx| {
                    window.close_sheet(cx);
                    let _ = weak.update(cx, |this, cx| {
                        this.save_service_spec(spec, previous_id, window, cx);
                    });
                },
                move |window, cx| {
                    window.close_sheet(cx);
                },
            )
        });

        let title = if is_editing {
            "Edit service"
        } else {
            "Add service"
        };
        window.open_sheet(cx, move |sheet, _, _| {
            sheet.size(rems(42.)).title(title).child(editor.clone())
        });
    }

    fn save_service_spec(
        &mut self,
        spec: ServiceSpec,
        previous_id: Option<ServiceId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(group_id) = &spec.group
            && !self.config.groups.iter().any(|g| &g.id == group_id)
        {
            self.config
                .groups
                .push(ServiceGroup::new(group_id.clone(), group_id.as_str()));
        }

        if let Some(old_id) = previous_id
            && let Some(slot) = self.config.services.iter_mut().find(|s| s.id == old_id)
        {
            *slot = spec.clone();
        } else {
            self.config.services.push(spec.clone());
        }

        self.selected_service = Some(spec.id.clone());
        self.selected_nav = NavSection::Services;
        self.apply_and_save_config(Some(window), cx);
        window.push_notification(
            Notification::success(format!("Saved \"{}\".", spec.name)),
            cx,
        );
    }

    fn open_import_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let initial_path = self
            .active_workspace_path
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|| "examples/web-fullstack.toml".to_string());
        let path_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(r"C:\path\to\workspace.toml")
                .default_value(initial_path)
        });
        let weak = cx.weak_entity();

        window.open_dialog(cx, move |dialog, _, _| {
            let input_ref = path_input.clone();
            let weak_ok = weak.clone();
            let submit: Rc<dyn Fn(&mut Window, &mut App) -> bool> = Rc::new(move |window, cx| {
                let raw = input_ref.read(cx).value().trim().to_string();
                if raw.is_empty() {
                    return false;
                }
                let path = PathBuf::from(raw);
                match WorkspaceConfig::load_from_path(&path) {
                    Ok(loaded) => {
                        let _ = weak_ok.update(cx, |this, cx| {
                            this.config = loaded;
                            this.selected_service =
                                this.config.services.first().map(|s| s.id.clone());
                            this.selected_nav = NavSection::Services;
                            this.apply_and_save_config(Some(window), cx);
                        });
                        window.push_notification(
                            Notification::success(format!(
                                "Imported workspace from {}",
                                path.display()
                            )),
                            cx,
                        );
                        true
                    }
                    Err(err) => {
                        window.push_notification(
                            Notification::error(format!("Import failed: {err}")),
                            cx,
                        );
                        false
                    }
                }
            });
            let submit_ok = Rc::clone(&submit);
            let submit_btn = Rc::clone(&submit);

            dialog
                .title("Import workspace TOML")
                .child(
                    v_flex().gap_2().child(
                        Field::new()
                            .label("TOML file path")
                            .description("Replaces the active workspace with the imported file.")
                            .child(Input::new(&path_input).small()),
                    ),
                )
                .on_ok(move |_, window, cx| submit_ok(window, cx))
                .footer(
                    DialogFooter::new()
                        .child(
                            Button::new("import-cancel")
                                .ghost()
                                .label("Cancel")
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .child(
                            Button::new("import-confirm")
                                .primary()
                                .label("Import")
                                .on_click(move |_, window, cx| {
                                    if submit_btn(window, cx) {
                                        window.close_dialog(cx);
                                    }
                                }),
                        ),
                )
        });
    }

    fn open_export_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let suggested = format!("{}.toml", self.config.slug());
        let path_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(r"C:\path\to\devdock.toml")
                .default_value(suggested)
        });
        let config_clone = self.config.clone();

        window.open_dialog(cx, move |dialog, _, _| {
            let input_ref = path_input.clone();
            let cfg = config_clone.clone();
            let submit: Rc<dyn Fn(&mut Window, &mut App) -> bool> = Rc::new(move |window, cx| {
                let raw = input_ref.read(cx).value().trim().to_string();
                if raw.is_empty() {
                    return false;
                }
                let dest = PathBuf::from(raw);
                match cfg.save_to_path(&dest) {
                    Ok(()) => {
                        window.push_notification(
                            Notification::success(format!("Exported to {}", dest.display())),
                            cx,
                        );
                        true
                    }
                    Err(err) => {
                        window.push_notification(
                            Notification::error(format!("Export failed: {err}")),
                            cx,
                        );
                        false
                    }
                }
            });
            let submit_ok = Rc::clone(&submit);
            let submit_btn = Rc::clone(&submit);

            dialog
                .title("Export workspace TOML")
                .child(
                    v_flex().gap_2().child(
                        Field::new()
                            .label("Destination file path")
                            .description("Writes clean portable TOML you can commit or share.")
                            .child(Input::new(&path_input).small()),
                    ),
                )
                .on_ok(move |_, window, cx| submit_ok(window, cx))
                .footer(
                    DialogFooter::new()
                        .child(
                            Button::new("export-cancel")
                                .ghost()
                                .label("Cancel")
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .child(
                            Button::new("export-confirm")
                                .primary()
                                .label("Export")
                                .on_click(move |_, window, cx| {
                                    if submit_btn(window, cx) {
                                        window.close_dialog(cx);
                                    }
                                }),
                        ),
                )
        });
    }

    fn save_as_workspace_profile(&self, window: &mut Window, cx: &mut App) {
        let Some(dir) = WorkspaceConfig::workspaces_dir() else {
            return;
        };
        let path = dir.join(format!("{}.toml", self.config.slug()));
        match self.config.save_to_path(&path) {
            Ok(()) => {
                window.push_notification(
                    Notification::success(format!("Saved profile \"{}\".", self.config.name)),
                    cx,
                );
            }
            Err(err) => {
                window.push_notification(
                    Notification::error(format!("Failed to save profile: {err}")),
                    cx,
                );
            }
        }
    }

    fn load_workspace_profile(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        match WorkspaceConfig::load_from_path(path) {
            Ok(loaded) => {
                self.config = loaded;
                self.selected_service = self.config.services.first().map(|s| s.id.clone());
                self.group_filter = GroupFilter::All;
                self.selected_nav = NavSection::Services;
                self.apply_and_save_config(Some(window), cx);
                window.push_notification(
                    Notification::success(format!("Switched to \"{}\".", self.config.name)),
                    cx,
                );
            }
            Err(err) => {
                window.push_notification(
                    Notification::error(format!("Failed to open profile: {err}")),
                    cx,
                );
            }
        }
    }

    fn handle_table_action(
        &mut self,
        action: ServiceTableAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            ServiceTableAction::Select(id) => {
                self.selected_service = Some(id);
                self.refresh_log_panel_selection(cx);
                cx.notify();
            }
            ServiceTableAction::ViewLogs(id) => {
                self.selected_service = Some(id);
                self.refresh_log_panel_selection(cx);
                cx.notify();
            }
            ServiceTableAction::ToggleStartStop(id) => {
                let running = self.telemetry.get(&id).is_some_and(|t| {
                    matches!(
                        t.health,
                        ServiceHealth::Starting | ServiceHealth::Up | ServiceHealth::Unhealthy
                    )
                });
                if running {
                    self.send_runtime_command(RuntimeCommand::StopService(id));
                } else {
                    self.send_runtime_command(RuntimeCommand::StartService(id));
                }
            }
            ServiceTableAction::Restart(id) => {
                self.send_runtime_command(RuntimeCommand::RestartService(id));
            }
            ServiceTableAction::TogglePin(id) => {
                if let Some(svc) = self.config.services.iter_mut().find(|s| s.id == id) {
                    svc.taskbar.pinned = !svc.taskbar.pinned;
                    self.apply_and_save_config(Some(window), cx);
                }
            }
            ServiceTableAction::Edit(id) => {
                let spec = self.config.services.iter().find(|s| s.id == id).cloned();
                self.open_service_editor(spec, window, cx);
            }
            ServiceTableAction::CopyUrl(url) => {
                self.copy_to_clipboard(&url, Some(window), cx);
            }
            ServiceTableAction::KillExternal { pid, port, name } => {
                let rt = self.runtime.clone();
                confirm_kill_external_process(window, cx, pid, port, name, move |_, _| {
                    if let Some(runtime) = &rt {
                        let _ = runtime.send(RuntimeCommand::KillExternalProcess { pid, port });
                    }
                });
            }
            ServiceTableAction::Remove { service_id, name } => {
                let weak = cx.weak_entity();
                confirm_remove_service(window, cx, name, move |window, cx| {
                    let _ = weak.update(cx, |this, cx| {
                        this.send_runtime_command(RuntimeCommand::StopService(service_id.clone()));
                        this.config.services.retain(|s| s.id != service_id);
                        if this.selected_service.as_ref() == Some(&service_id) {
                            this.selected_service =
                                this.config.services.first().map(|s| s.id.clone());
                        }
                        this.apply_and_save_config(Some(window), cx);
                    });
                });
            }
            ServiceTableAction::SortBy(col) => {
                if self.sort_col == col {
                    self.sort_dir = self.sort_dir.toggled();
                } else {
                    self.sort_col = col;
                    self.sort_dir = SortDirection::Ascending;
                }
                cx.notify();
            }
        }
    }

    fn handle_log_action(
        &mut self,
        action: LogPanelAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            LogPanelAction::Clear(id) => {
                if let Some(rt) = &self.runtime {
                    rt.logs().clear(&id);
                }
            }
            LogPanelAction::CopyLogs(text) => {
                self.copy_to_clipboard(&text, Some(window), cx);
            }
            LogPanelAction::OpenLogFolder(path) => {
                let target = path.to_string_lossy().into_owned();
                let _ = std::process::Command::new("explorer").arg(&target).spawn();
            }
            LogPanelAction::RunQuickAction {
                service_id,
                action_index,
            } => {
                self.send_runtime_command(RuntimeCommand::RunQuickAction {
                    service_id,
                    action_index,
                });
            }
            LogPanelAction::SendStdin { service_id, input } => {
                self.send_runtime_command(RuntimeCommand::SendStdin { service_id, input });
            }
        }
    }

    fn refresh_log_panel_selection(&self, cx: &mut Context<Self>) {
        let spec = self
            .selected_service
            .as_ref()
            .and_then(|id| self.config.services.iter().find(|s| &s.id == id))
            .cloned();
        let is_running = spec.as_ref().is_some_and(|s| {
            self.telemetry.get(&s.id).is_some_and(|t| {
                matches!(
                    t.health,
                    ServiceHealth::Starting | ServiceHealth::Up | ServiceHealth::Unhealthy
                )
            })
        });
        let entries = match (&spec, &self.runtime) {
            (Some(s), Some(rt)) => rt.logs().snapshot(&s.id),
            _ => Vec::new(),
        };
        self.log_panel.update(cx, |panel, cx| {
            panel.set_service(spec, is_running, entries, cx);
        });
    }

    fn on_cycle_theme(&mut self, _: &CycleTheme, window: &mut Window, cx: &mut Context<Self>) {
        self.config.theme = self.config.theme.next();
        self.apply_and_save_config(Some(window), cx);
    }

    fn on_hide_window(&mut self, _: &HideWindow, _window: &mut Window, _cx: &mut Context<Self>) {
        if let Some(hwnd) = self.window_hwnd {
            hide_window(hwnd);
        }
    }

    fn on_new_service(&mut self, _: &NewService, window: &mut Window, cx: &mut Context<Self>) {
        self.open_service_editor(None, window, cx);
    }

    fn on_discover_services(
        &mut self,
        _: &DiscoverServices,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_discover_sheet(window, cx);
    }

    fn on_start_all_action(
        &mut self,
        _: &StartAllServices,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
        self.start_all();
    }

    fn on_stop_all_action(
        &mut self,
        _: &StopAllServices,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
        self.stop_all();
    }

    fn on_focus_search(
        &mut self,
        _: &FocusLogsSearch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selected_nav = NavSection::Services;
        self.search_input.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    fn set_nav(&mut self, nav: NavSection, cx: &mut Context<Self>) {
        if self.selected_nav != nav {
            self.selected_nav = nav;
            cx.notify();
        }
    }

    fn set_display_style(&mut self, style: TaskbarDisplayStyle, cx: &mut Context<Self>) {
        self.config.taskbar.display_style = style;
        self.persist_config();
        self.sync_taskbar();
        cx.notify();
    }

    fn adjust_offset(&mut self, delta_px: i32, cx: &mut Context<Self>) {
        let next = self.config.taskbar.x_offset_px + delta_px;
        self.config.taskbar = self.config.taskbar.clone().with_x_offset_px(next);
        self.persist_config();
        self.sync_taskbar();
        cx.notify();
    }

    fn adjust_max_pills(&mut self, delta: i32, cx: &mut Context<Self>) {
        let current = self.config.taskbar.max_pills as i32;
        let next = (current + delta).clamp(1, 8) as usize;
        self.config.taskbar = self.config.taskbar.clone().with_max_pills(next);
        self.persist_config();
        self.sync_taskbar();
        cx.notify();
    }

    fn render_title_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme_icon = match self.config.theme {
            ThemePreference::System => IconName::Palette,
            ThemePreference::Light => IconName::Sun,
            ThemePreference::Dark => IconName::Moon,
        };
        let theme_label: SharedString = format!("Theme: {}", self.config.theme.label()).into();

        TitleBar::new().child(
            h_flex()
                .w_full()
                .justify_between()
                .items_center()
                .pr_2()
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(Icon::new(IconName::SquareTerminal).small())
                        .child(
                            div()
                                .text_sm()
                                .font_semibold()
                                .text_color(cx.theme().foreground)
                                .child("DevDock"),
                        ),
                )
                .child(
                    Button::new("theme-cycle")
                        .ghost()
                        .xsmall()
                        .icon(theme_icon)
                        .label(theme_label)
                        .tooltip("Cycle theme (System / Light / Dark)")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.config.theme = this.config.theme.next();
                            this.apply_and_save_config(Some(window), cx);
                        })),
                ),
        )
    }

    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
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

        let saved_profiles = WorkspaceConfig::list_workspace_files();
        let weak_menu = cx.weak_entity();
        let has_ungrouped = self.config.services.iter().any(|s| s.group.is_none());

        Sidebar::new("workspace-sidebar")
            .collapsible(SidebarCollapsible::None)
            .w(rems(14.5))
            .header(
                SidebarHeader::new().child(
                    Button::new("workspace-switcher")
                        .ghost()
                        .xsmall()
                        .w_full()
                        .justify_between()
                        .icon(IconName::Network)
                        .label(self.config.name.clone())
                        .dropdown_menu(move |menu, _, _| {
                            let mut popup = menu;
                            for path in &saved_profiles {
                                let label = path
                                    .file_stem()
                                    .and_then(|s| s.to_str())
                                    .unwrap_or("workspace")
                                    .to_string();
                                let p = path.clone();
                                let weak = weak_menu.clone();
                                popup = popup.item(
                                    PopupMenuItem::new(label).icon(IconName::Folder).on_click(
                                        move |_, window, cx| {
                                            let _ = weak.update(cx, |this, cx| {
                                                this.load_workspace_profile(&p, window, cx);
                                            });
                                        },
                                    ),
                                );
                            }
                            if !saved_profiles.is_empty() {
                                popup = popup.separator();
                            }

                            let w_save = weak_menu.clone();
                            let w_import = weak_menu.clone();
                            let w_export = weak_menu.clone();
                            popup
                                .item(
                                    PopupMenuItem::new("Save profile snapshot")
                                        .icon(IconName::Check)
                                        .on_click(move |_, window, cx| {
                                            let _ = w_save.update(cx, |this, cx| {
                                                this.save_as_workspace_profile(window, cx);
                                            });
                                        }),
                                )
                                .item(
                                    PopupMenuItem::new("Import devdock.toml…")
                                        .icon(IconName::FolderOpen)
                                        .on_click(move |_, window, cx| {
                                            let _ = w_import.update(cx, |this, cx| {
                                                this.open_import_dialog(window, cx);
                                            });
                                        }),
                                )
                                .item(
                                    PopupMenuItem::new("Export devdock.toml…")
                                        .icon(IconName::Copy)
                                        .on_click(move |_, window, cx| {
                                            let _ = w_export.update(cx, |this, cx| {
                                                this.open_export_dialog(window, cx);
                                            });
                                        }),
                                )
                        }),
                ),
            )
            .child(SidebarGroup::new("Workspace").child({
                let mut menu_items = Vec::new();
                menu_items.push(
                    SidebarMenuItem::new(format!("All services ({up}/{total})"))
                        .icon(IconName::LayoutDashboard)
                        .active(
                            self.selected_nav == NavSection::Services
                                && self.group_filter == GroupFilter::All,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.selected_nav = NavSection::Services;
                            this.group_filter = GroupFilter::All;
                            cx.notify();
                        })),
                );
                menu_items.extend(self.config.groups.iter().map(|group| {
                    let g_id = group.id.clone();
                    let g_members: Vec<&ServiceSpec> = self
                        .config
                        .services
                        .iter()
                        .filter(|s| s.group.as_ref() == Some(&g_id))
                        .collect();
                    let g_total = g_members.len();
                    let g_up = g_members
                        .iter()
                        .filter(|s| {
                            self.telemetry
                                .get(&s.id)
                                .is_some_and(|t| t.health.is_active())
                        })
                        .count();
                    let active = self.selected_nav == NavSection::Services
                        && self.group_filter == GroupFilter::Group(g_id.clone());
                    let click_id = g_id.clone();
                    let weak_grp = cx.weak_entity();
                    let menu_gid = g_id.clone();
                    let pinned = group.pin_to_taskbar;

                    SidebarMenuItem::new(format!("{} ({g_up}/{g_total})", group.name))
                        .icon(IconName::FolderClosed)
                        .active(active)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.selected_nav = NavSection::Services;
                            this.group_filter = GroupFilter::Group(click_id.clone());
                            cx.notify();
                        }))
                        .context_menu(move |menu, _, _| {
                            let w1 = weak_grp.clone();
                            let w2 = weak_grp.clone();
                            let w3 = weak_grp.clone();
                            let g1 = menu_gid.clone();
                            let g2 = menu_gid.clone();
                            let g3 = menu_gid.clone();
                            menu.item(
                                PopupMenuItem::new("Start group")
                                    .icon(IconName::Play)
                                    .on_click(move |_, _, cx| {
                                        let _ = w1.update(cx, |this, _| {
                                            this.send_runtime_command(RuntimeCommand::StartGroup(
                                                g1.clone(),
                                            ));
                                        });
                                    }),
                            )
                            .item(
                                PopupMenuItem::new("Stop group")
                                    .icon(IconName::Square)
                                    .on_click(move |_, _, cx| {
                                        let _ = w2.update(cx, |this, _| {
                                            this.send_runtime_command(RuntimeCommand::StopGroup(
                                                g2.clone(),
                                            ));
                                        });
                                    }),
                            )
                            .separator()
                            .item(
                                PopupMenuItem::new(if pinned {
                                    "Unpin group from taskbar"
                                } else {
                                    "Pin group to taskbar"
                                })
                                .icon(if pinned {
                                    IconName::StarOff
                                } else {
                                    IconName::StarFill
                                })
                                .on_click(move |_, window, cx| {
                                    let _ = w3.update(cx, |this, cx| {
                                        if let Some(grp) =
                                            this.config.groups.iter_mut().find(|g| g.id == g3)
                                        {
                                            grp.pin_to_taskbar = !grp.pin_to_taskbar;
                                            this.apply_and_save_config(Some(window), cx);
                                        }
                                    });
                                }),
                            )
                        })
                }));
                if has_ungrouped && !self.config.groups.is_empty() {
                    menu_items.push(
                        SidebarMenuItem::new("Ungrouped")
                            .icon(IconName::Folder)
                            .active(
                                self.selected_nav == NavSection::Services
                                    && self.group_filter == GroupFilter::Ungrouped,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.selected_nav = NavSection::Services;
                                this.group_filter = GroupFilter::Ungrouped;
                                cx.notify();
                            })),
                    );
                }
                menu_items.push(
                    SidebarMenuItem::new("Taskbar & settings")
                        .icon(IconName::Settings)
                        .active(self.selected_nav == NavSection::TaskbarStrip)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.set_nav(NavSection::TaskbarStrip, cx);
                        })),
                );
                SidebarMenu::new().children(menu_items)
            }))
            .footer(
                SidebarFooter::new().child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child("v0.1.0 · MIT"),
                ),
            )
    }

    fn render_services_workspace(&self, cx: &mut Context<Self>) -> impl IntoElement {
        if self.config.services.is_empty() {
            let weak_add = cx.weak_entity();
            let weak_disc = cx.weak_entity();
            let weak_imp = cx.weak_entity();
            return render_empty_state(
                move |window, cx| {
                    let _ = weak_add.update(cx, |this, cx| {
                        this.open_service_editor(None, window, cx);
                    });
                },
                move |window, cx| {
                    let _ = weak_disc.update(cx, |this, cx| {
                        this.open_discover_sheet(window, cx);
                    });
                },
                move |window, cx| {
                    let _ = weak_imp.update(cx, |this, cx| {
                        this.open_import_dialog(window, cx);
                    });
                },
            )
            .into_any_element();
        }

        let query = self.search_input.read(cx).value().to_string();
        let all_rows = build_row_view_models(&self.config, &self.telemetry);
        let filtered_rows = filter_and_sort_rows(
            all_rows,
            &self.group_filter,
            &query,
            self.sort_col,
            self.sort_dir,
        );

        let any_running = self.telemetry.values().any(|t| {
            matches!(
                t.health,
                ServiceHealth::Starting | ServiceHealth::Up | ServiceHealth::Unhealthy
            )
        });
        let total_ram_mb: f32 = self.telemetry.values().map(|t| t.ram_mb).sum();
        let weak_table = cx.weak_entity();
        let on_table_action: Rc<dyn Fn(ServiceTableAction, &mut Window, &mut App) + 'static> =
            Rc::new(move |action, window, cx| {
                let _ = weak_table.update(cx, |this, cx| {
                    this.handle_table_action(action, window, cx);
                });
            });

        v_flex()
            .size_full()
            .min_w_0()
            .min_h_0()
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .px_4()
                    .py_2p5()
                    .gap_2()
                    .items_center()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        div()
                            .w(rems(16.))
                            .min_w_0()
                            .child(Input::new(&self.search_input).small().cleanable(true)),
                    )
                    .child(
                        div()
                            .text_xs()
                            .font_family(cx.theme().mono_font_family.clone())
                            .text_color(cx.theme().muted_foreground)
                            .when(total_ram_mb > 0.0, |d| {
                                d.child(format!("RAM {}", format_ram_compact(total_ram_mb)))
                            }),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("toolbar-add-service")
                            .outline()
                            .small()
                            .icon(IconName::Plus)
                            .label("Add service…")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_service_editor(None, window, cx);
                            })),
                    )
                    .child(
                        Button::new("toolbar-discover")
                            .outline()
                            .small()
                            .icon(IconName::Search)
                            .label("Discover running…")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_discover_sheet(window, cx);
                            })),
                    )
                    .child(
                        Button::new("toolbar-start-all")
                            .primary()
                            .small()
                            .icon(IconName::Play)
                            .label("Start all")
                            .on_click(cx.listener(|this, _, _, _| {
                                this.start_all();
                            })),
                    )
                    .child(
                        Button::new("toolbar-stop-all")
                            .outline()
                            .small()
                            .disabled(!any_running)
                            .icon(IconName::Square)
                            .label("Stop all")
                            .on_click(cx.listener(|this, _, _, _| {
                                this.stop_all();
                            })),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .w_full()
                    .child(render_service_table(
                        ServiceTableProps::new(
                            &filtered_rows,
                            self.selected_service.as_ref(),
                            self.sort_col,
                            self.sort_dir,
                            on_table_action,
                        ),
                        cx,
                    )),
            )
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .h(rems(16.5))
                    .child(self.log_panel.clone()),
            )
            .into_any_element()
    }

    fn render_taskbar_settings(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let preset_ix = match self.config.taskbar.display_style {
            TaskbarDisplayStyle::LabelAndMetric => 0,
            TaskbarDisplayStyle::IconAndValue => 1,
            TaskbarDisplayStyle::SingleSummary => 2,
        };
        let theme_ix = match self.config.theme {
            ThemePreference::System => 0,
            ThemePreference::Light => 1,
            ThemePreference::Dark => 2,
        };

        let preview_items: Vec<SharedString> = if !self.config.services.is_empty() {
            let (pills, up, total, ram) = build_taskbar_pills(&self.config, &self.telemetry);
            devdock_core::build_rendered_pills(&pills, &self.config.taskbar, up, total, ram)
                .into_iter()
                .map(|p| SharedString::from(p.text))
                .collect()
        } else if self.preview_sample_pills {
            match self.config.taskbar.display_style {
                TaskbarDisplayStyle::LabelAndMetric => {
                    vec![
                        "API 15/15".into(),
                        "Metro :8081".into(),
                        "Tunnel 23ms".into(),
                    ]
                }
                TaskbarDisplayStyle::IconAndValue => {
                    vec!["A 15/15".into(), "M :8081".into(), "T 23ms".into()]
                }
                TaskbarDisplayStyle::SingleSummary => vec!["17/17 · 1.2G".into()],
            }
        } else {
            vec!["DevDock 0/0".into()]
        };

        let is_active_preview = self.preview_sample_pills || !self.config.services.is_empty();

        v_flex()
            .size_full()
            .min_w_0()
            .min_h_0()
            .p_6()
            .gap_6()
            .overflow_y_scrollbar()
            .child(
                v_flex()
                    .gap_1()
                    .child(
                        div()
                            .text_base()
                            .font_semibold()
                            .text_color(cx.theme().foreground)
                            .child("Taskbar & settings"),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(
                                "Configure how DevDock renders on the Windows 11 taskbar, startup behavior, and portable workspace TOML.",
                            ),
                    ),
            )
            .child(
                v_flex()
                    .gap_2()
                    .p_4()
                    .rounded(cx.theme().radius_tokens().lg)
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().group_box)
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child("Live preview"),
                    )
                    .child(
                        h_flex()
                            .id("taskbar-preview-bar")
                            .test_support()
                            .gap_3()
                            .flex_wrap()
                            .items_center()
                            .children(preview_items.into_iter().enumerate().map(|(ix, text)| {
                                h_flex()
                                    .id(("preview-pill", ix))
                                    .gap_1p5()
                                    .items_center()
                                    .px_2()
                                    .py_1()
                                    .rounded(cx.theme().radius_tokens().sm)
                                    .bg(cx.theme().muted)
                                    .child(
                                        Badge::new()
                                            .dot()
                                            .xsmall()
                                            .color(if is_active_preview {
                                                cx.theme().success
                                            } else {
                                                cx.theme().muted_foreground
                                            }),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_medium()
                                            .text_color(cx.theme().foreground)
                                            .child(text),
                                    )
                            })),
                    ),
            )
            .child(
                Form::new()
                    .gap_4()
                    .child(
                        Field::new()
                            .label("Readout format")
                            .description(
                                "Preset 1 stays readable during active debugging; Preset 3 saves space.",
                            )
                            .child(
                                RadioGroup::vertical("taskbar-preset")
                                    .selected_index(Some(preset_ix))
                                    .children([
                                        "Preset 1: Label and metric (API 15/15 · Metro :8081)",
                                        "Preset 2: Compact value (A 15/15 · M :8081)",
                                        "Preset 3: Single summary (17/17 · 1.2G)",
                                    ])
                                    .on_change(cx.listener(|this, ix, _, cx| {
                                        let style = match *ix {
                                            0 => TaskbarDisplayStyle::LabelAndMetric,
                                            1 => TaskbarDisplayStyle::IconAndValue,
                                            _ => TaskbarDisplayStyle::SingleSummary,
                                        };
                                        this.set_display_style(style, cx);
                                    })),
                            ),
                    )
                    .child(
                        Field::new()
                            .label("Sample preview")
                            .label_indent(false)
                            .description(
                                "When no services exist yet, render sample pills on the Windows 11 taskbar.",
                            )
                            .child(
                                Switch::new("preview-sample-pills")
                                    .checked(self.preview_sample_pills)
                                    .label("Preview sample pills on taskbar")
                                    .on_change(cx.listener(|this, checked, _, cx| {
                                        this.preview_sample_pills = *checked;
                                        this.sync_taskbar();
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        Field::new()
                            .label("Show aggregate memory")
                            .label_indent(false)
                            .child(
                                Switch::new("show-total-ram")
                                    .checked(self.config.taskbar.show_total_ram)
                                    .label("Append total RAM pill in Presets 1 and 2")
                                    .on_change(cx.listener(|this, checked, _, cx| {
                                        this.config.taskbar =
                                            this.config.taskbar.clone().with_show_total_ram(*checked);
                                        this.persist_config();
                                        this.sync_taskbar();
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        Field::new()
                            .label("Maximum taskbar pills")
                            .description("Extra pinned services fold into a compact +N pill.")
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        Button::new("max-pills-decrease")
                                            .outline()
                                            .small()
                                            .icon(IconName::Minus)
                                            .accessibility_label("Decrease max pills")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.adjust_max_pills(-1, cx);
                                            })),
                                    )
                                    .child(
                                        div()
                                            .min_w(rems(3.5))
                                            .text_center()
                                            .text_sm()
                                            .font_family(cx.theme().mono_font_family.clone())
                                            .child(format!("{}", self.config.taskbar.max_pills)),
                                    )
                                    .child(
                                        Button::new("max-pills-increase")
                                            .outline()
                                            .small()
                                            .icon(IconName::Plus)
                                            .accessibility_label("Increase max pills")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.adjust_max_pills(1, cx);
                                            })),
                                    ),
                            ),
                    )
                    .child(
                        Field::new()
                            .label("Horizontal offset from tray")
                            .description(
                                "Hold Alt and drag the taskbar pills directly, or fine-tune here to avoid overlapping other taskbar widgets.",
                            )
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        Button::new("offset-decrease")
                                            .outline()
                                            .small()
                                            .icon(IconName::Minus)
                                            .accessibility_label("Decrease taskbar offset")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.adjust_offset(-12, cx);
                                            })),
                                    )
                                    .child(
                                        div()
                                            .id("offset-value")
                                            .test_support()
                                            .min_w(rems(4.5))
                                            .text_center()
                                            .text_sm()
                                            .font_family(cx.theme().mono_font_family.clone())
                                            .child(format!("{} px", self.config.taskbar.x_offset_px)),
                                    )
                                    .child(
                                        Button::new("offset-increase")
                                            .outline()
                                            .small()
                                            .icon(IconName::Plus)
                                            .accessibility_label("Increase taskbar offset")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.adjust_offset(12, cx);
                                            })),
                                    ),
                            ),
                    )
                    .child(
                        Field::new()
                            .label("Enable live taskbar strip")
                            .label_indent(false)
                            .child(
                                Switch::new("enable-taskbar-strip")
                                    .checked(self.config.taskbar.strip_enabled)
                                    .label("Show pinned pills on the Windows 11 taskbar")
                                    .on_change(cx.listener(|this, checked, _, cx| {
                                        this.config.taskbar =
                                            this.config.taskbar.clone().with_strip_enabled(*checked);
                                        this.persist_config();
                                        this.sync_taskbar();
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        Field::new()
                            .label("Appearance")
                            .child(
                                RadioGroup::horizontal("settings-theme")
                                    .selected_index(Some(theme_ix))
                                    .children(["Follow Windows", "Light", "Dark"])
                                    .on_change(cx.listener(|this, ix, window, cx| {
                                        this.config.theme = match *ix {
                                            0 => ThemePreference::System,
                                            1 => ThemePreference::Light,
                                            _ => ThemePreference::Dark,
                                        };
                                        this.apply_and_save_config(Some(window), cx);
                                    })),
                            ),
                    )
                    .child(
                        Field::new()
                            .label("Windows integration")
                            .label_indent(false)
                            .child(
                                v_flex()
                                    .gap_2()
                                    .child(
                                        Switch::new("settings-start-with-windows")
                                            .checked(self.start_with_windows)
                                            .label("Start DevDock when signing in to Windows")
                                            .on_change(cx.listener(|this, checked, window, cx| {
                                                match set_start_with_windows(*checked) {
                                                    Ok(()) => {
                                                        this.start_with_windows = *checked;
                                                        this.config.start_with_windows = *checked;
                                                        this.persist_config();
                                                    }
                                                    Err(err) => {
                                                        window.push_notification(
                                                            Notification::error(err),
                                                            cx,
                                                        );
                                                    }
                                                }
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Switch::new("settings-global-hotkey")
                                            .checked(self.config.global_hotkey_enabled)
                                            .label("Global dashboard hotkey (Alt+Shift+D)")
                                            .on_change(cx.listener(|this, checked, window, cx| {
                                                this.config.global_hotkey_enabled = *checked;
                                                this.apply_and_save_config(Some(window), cx);
                                            })),
                                    )
                                    .child(
                                        Switch::new("settings-crash-alerts")
                                            .checked(self.config.crash_notifications)
                                            .label("Show notification when a service crashes")
                                            .on_change(cx.listener(|this, checked, window, cx| {
                                                this.config.crash_notifications = *checked;
                                                this.apply_and_save_config(Some(window), cx);
                                            })),
                                    ),
                            ),
                    )
                    .child(
                        Field::new()
                            .label("Portable workspace TOML")
                            .child(
                                h_flex()
                                    .gap_2()
                                    .child(
                                        Button::new("settings-import-toml")
                                            .outline()
                                            .small()
                                            .icon(IconName::FolderOpen)
                                            .label("Import devdock.toml…")
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.open_import_dialog(window, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("settings-export-toml")
                                            .outline()
                                            .small()
                                            .icon(IconName::Copy)
                                            .label("Export devdock.toml…")
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.open_export_dialog(window, cx);
                                            })),
                                    ),
                            ),
                    ),
            )
    }

    fn render_status_bar(&self, _cx: &mut Context<Self>) -> impl IntoElement {
        let strip_status = if self.config.taskbar.strip_enabled {
            "Taskbar strip active · Alt + drag pills to position"
        } else {
            "Taskbar strip hidden (system tray active)"
        };
        let right_info: SharedString = format!(
            "{} · Theme: {}",
            self.config.taskbar.display_style.label(),
            self.config.theme.label()
        )
        .into();

        StatusBar::new()
            .left(
                div()
                    .id("shell-status-left")
                    .role(Role::Status)
                    .test_support()
                    .aria_label(strip_status)
                    .child(strip_status),
            )
            .right(right_info)
    }
}

impl Render for ShellView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .key_context(SHELL_KEY_CONTEXT)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::on_cycle_theme))
            .on_action(cx.listener(Self::on_hide_window))
            .on_action(cx.listener(Self::on_new_service))
            .on_action(cx.listener(Self::on_discover_services))
            .on_action(cx.listener(Self::on_start_all_action))
            .on_action(cx.listener(Self::on_stop_all_action))
            .on_action(cx.listener(Self::on_focus_search))
            .child(self.render_title_bar(cx))
            .child(
                h_flex()
                    .items_stretch()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(self.render_sidebar(cx))
                    .child(div().flex_1().min_w_0().min_h_0().h_full().child(
                        match self.selected_nav {
                            NavSection::Services => {
                                self.render_services_workspace(cx).into_any_element()
                            }
                            NavSection::TaskbarStrip => {
                                self.render_taskbar_settings(cx).into_any_element()
                            }
                        },
                    )),
            )
            .child(self.render_status_bar(cx))
    }
}

fn copy_text_to_system_clipboard(text: &str) -> bool {
    arboard::Clipboard::new()
        .and_then(|mut clipboard| clipboard.set_text(text.to_string()))
        .is_ok()
}

fn apply_theme_preference(pref: ThemePreference, window: Option<&mut Window>, cx: &mut App) {
    match pref {
        ThemePreference::System => Theme::sync_system_appearance(window, cx),
        ThemePreference::Light => Theme::change(ThemeMode::Light, window, cx),
        ThemePreference::Dark => Theme::change(ThemeMode::Dark, window, cx),
    }
}

fn sample_preview_pills() -> Vec<TaskbarPill> {
    vec![
        TaskbarPill::new("sample-api", "API", ServiceHealth::Up)
            .with_metric_kind(TaskbarMetricKind::Count)
            .with_running_count(15, 15)
            .with_ram_mb(1080.0)
            .with_tooltip("API Services — 15/15 up · 1.05 GB"),
        TaskbarPill::new("sample-metro", "Metro", ServiceHealth::Up)
            .with_metric_kind(TaskbarMetricKind::Port)
            .with_port(8081)
            .with_ram_mb(160.0)
            .with_tooltip("Metro Bundler — Port 8081 up"),
        TaskbarPill::new("sample-tunnel", "Tunnel", ServiceHealth::Up)
            .with_metric_kind(TaskbarMetricKind::Latency)
            .with_latency_ms(23)
            .with_middle_click(PillMiddleClickAction::CopyUrl)
            .with_tooltip("Tunnel — 23ms · Middle-click to copy URL"),
    ]
}
