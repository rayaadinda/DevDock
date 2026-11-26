use std::rc::Rc;

use devdock_core::{
    HealthProbe, QuickAction, QuickActionKind, ServiceId, ServiceMode, ServiceSpec,
    ServiceTemplateKind, TaskbarMetricKind, TaskbarPinConfig, UrlSource,
};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::form::{Field, Form};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::radio::RadioGroup;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{
    ActiveTheme as _, IconName, Sizable as _, StyledExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, Styled as _, Window, div,
};

type SaveServiceCallback =
    Rc<dyn Fn(ServiceSpec, Option<ServiceId>, &mut Window, &mut App) + 'static>;
type CancelCallback = Rc<dyn Fn(&mut Window, &mut App) + 'static>;

/// Modal/sheet view for adding or editing any `ServiceSpec` or picking a starter template.
pub struct ServiceEditorView {
    editing_id: Option<ServiceId>,
    existing_ids: Vec<ServiceId>,
    preserved: Option<ServiceSpec>,
    mode: ServiceMode,
    metric: TaskbarMetricKind,
    pin_to_taskbar: bool,
    auto_start: bool,
    restart_on_crash: bool,
    validation_error: Option<String>,
    id_input: Entity<InputState>,
    name_input: Entity<InputState>,
    group_input: Entity<InputState>,
    command_input: Entity<InputState>,
    args_input: Entity<InputState>,
    cwd_input: Entity<InputState>,
    ports_input: Entity<InputState>,
    depends_on_input: Entity<InputState>,
    health_url_input: Entity<InputState>,
    url_source_input: Entity<InputState>,
    log_dir_input: Entity<InputState>,
    quick_label_input: Entity<InputState>,
    quick_stdin_input: Entity<InputState>,
    pin_label_input: Entity<InputState>,
    on_save: SaveServiceCallback,
    on_cancel: CancelCallback,
}

impl ServiceEditorView {
    /// Creates a persistent sheet editor initialized from `initial` (or blank when adding).
    pub fn new(
        initial: Option<&ServiceSpec>,
        existing_ids: Vec<ServiceId>,
        window: &mut Window,
        cx: &mut Context<Self>,
        on_save: impl Fn(ServiceSpec, Option<ServiceId>, &mut Window, &mut App) + 'static,
        on_cancel: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        let base = initial.cloned();

        let id_str = base
            .as_ref()
            .map(|s| s.id.as_str().to_string())
            .unwrap_or_default();
        let name_str = base.as_ref().map(|s| s.name.clone()).unwrap_or_default();
        let group_str = base
            .as_ref()
            .and_then(|s| s.group.as_ref().map(|g| g.as_str().to_string()))
            .unwrap_or_default();
        let command_str = base.as_ref().map(|s| s.command.clone()).unwrap_or_default();
        let args_str = base.as_ref().map(|s| s.args.join(" ")).unwrap_or_default();
        let cwd_str = base
            .as_ref()
            .and_then(|s| s.cwd.as_ref().map(|p| p.to_string_lossy().into_owned()))
            .unwrap_or_default();
        let ports_str = base
            .as_ref()
            .map(|s| {
                s.ports
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_default();
        let deps_str = base
            .as_ref()
            .map(|s| {
                s.depends_on
                    .iter()
                    .map(|d| d.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_default();
        let health_str = base
            .as_ref()
            .and_then(|s| s.health_check.as_ref())
            .map(|probe| match probe {
                HealthProbe::Http { url, .. } => url.clone(),
                HealthProbe::StdoutRegex { pattern } => format!("regex:{pattern}"),
                HealthProbe::TcpPort { port } => format!("tcp:{port}"),
                HealthProbe::ProcessAlive => "process".to_string(),
            })
            .unwrap_or_default();
        let url_src_str = base
            .as_ref()
            .and_then(|s| s.url_source.as_ref())
            .map(|src| match src {
                UrlSource::Static { url } => url.clone(),
                UrlSource::StdoutRegex { pattern } => pattern.clone(),
                UrlSource::NgrokApi { api_url } => format!("ngrok:{api_url}"),
            })
            .unwrap_or_default();
        let log_dir_str = base
            .as_ref()
            .and_then(|s| s.log_dir.as_ref().map(|p| p.to_string_lossy().into_owned()))
            .unwrap_or_default();
        let (quick_label_str, quick_stdin_str) = base
            .as_ref()
            .and_then(|s| s.quick_actions.first())
            .map(|qa| {
                let stdin_text = match &qa.kind {
                    QuickActionKind::Stdin { input } => input.replace('\n', "\\n"),
                    QuickActionKind::Shell { command, args } => {
                        format!("{command} {}", args.join(" ")).trim().to_string()
                    }
                    QuickActionKind::OpenUrl { url } => url.clone(),
                };
                (qa.label.clone(), stdin_text)
            })
            .unwrap_or_default();
        let pin_label_str = base
            .as_ref()
            .and_then(|s| s.taskbar.short_label.clone())
            .unwrap_or_default();

        let id_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("api-service")
                .default_value(id_str)
        });
        let name_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Backend API")
                .default_value(name_str)
        });
        let group_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("backend (optional)")
                .default_value(group_str)
        });
        let command_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("dotnet, npx, ngrok, python…")
                .default_value(command_str)
        });
        let args_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("run --project ./Api")
                .default_value(args_str)
        });
        let cwd_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("./api")
                .default_value(cwd_str)
        });
        let ports_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("8080, 7001")
                .default_value(ports_str)
        });
        let depends_on_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("postgres, redis (comma-separated service IDs)")
                .default_value(deps_str)
        });
        let health_url_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("http://127.0.0.1:8080/health (or blank for auto TCP port)")
                .default_value(health_str)
        });
        let url_source_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Static URL, stdout regex, or ngrok:http://127.0.0.1:4040/api/tunnels")
                .default_value(url_src_str)
        });
        let log_dir_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("./logs (used by Bundle mode)")
                .default_value(log_dir_str)
        });
        let quick_label_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Reload (r)")
                .default_value(quick_label_str)
        });
        let quick_stdin_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(r"r\n")
                .default_value(quick_stdin_str)
        });
        let pin_label_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("API")
                .default_value(pin_label_str)
        });

        let editing_id = base.as_ref().map(|s| s.id.clone());
        let mode = base.as_ref().map_or(ServiceMode::Managed, |s| s.mode);
        let metric = base
            .as_ref()
            .map_or(TaskbarMetricKind::Auto, |s| s.taskbar.metric);
        let pin_to_taskbar = base.as_ref().is_some_and(|s| s.taskbar.pinned);
        let auto_start = base.as_ref().is_some_and(|s| s.auto_start);
        let restart_on_crash = base.as_ref().is_some_and(|s| s.restart_on_crash);

        Self {
            editing_id,
            existing_ids,
            preserved: base,
            mode,
            metric,
            pin_to_taskbar,
            auto_start,
            restart_on_crash,
            validation_error: None,
            id_input,
            name_input,
            group_input,
            command_input,
            args_input,
            cwd_input,
            ports_input,
            depends_on_input,
            health_url_input,
            url_source_input,
            log_dir_input,
            quick_label_input,
            quick_stdin_input,
            pin_label_input,
            on_save: Rc::new(on_save),
            on_cancel: Rc::new(on_cancel),
        }
    }

    /// Populates form inputs from a built-in [`ServiceTemplateKind`].
    pub fn apply_template(
        &mut self,
        template: ServiceTemplateKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let suggested_id = match template {
            ServiceTemplateKind::DotnetRun => "dotnet-api",
            ServiceTemplateKind::NodeDevServer => "web-app",
            ServiceTemplateKind::MetroBundler => "metro",
            ServiceTemplateKind::NgrokTunnel => "tunnel",
            ServiceTemplateKind::PythonUvicorn => "fastapi",
            ServiceTemplateKind::CargoRun => "rust-svc",
            ServiceTemplateKind::DockerCompose => "compose",
            ServiceTemplateKind::CustomScriptBundle => "launcher-bundle",
            ServiceTemplateKind::ExternalMonitor => "postgres",
        };
        let spec = template.build(suggested_id, None);
        self.mode = spec.mode;
        self.metric = spec.taskbar.metric;
        self.pin_to_taskbar = spec.taskbar.pinned;
        self.validation_error = None;

        if self.editing_id.is_none() {
            self.id_input
                .update(cx, |s, cx| s.set_value(spec.id.as_str(), window, cx));
        }
        self.name_input
            .update(cx, |s, cx| s.set_value(spec.name.clone(), window, cx));
        self.command_input
            .update(cx, |s, cx| s.set_value(spec.command.clone(), window, cx));
        self.args_input
            .update(cx, |s, cx| s.set_value(spec.args.join(" "), window, cx));
        let ports_str = spec
            .ports
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        self.ports_input
            .update(cx, |s, cx| s.set_value(ports_str, window, cx));

        let health_str = match &spec.health_check {
            Some(HealthProbe::Http { url, .. }) => url.clone(),
            _ => String::new(),
        };
        self.health_url_input
            .update(cx, |s, cx| s.set_value(health_str, window, cx));

        let url_str = match &spec.url_source {
            Some(UrlSource::Static { url }) => url.clone(),
            Some(UrlSource::StdoutRegex { pattern }) => pattern.clone(),
            Some(UrlSource::NgrokApi { api_url }) => format!("ngrok:{api_url}"),
            None => String::new(),
        };
        self.url_source_input
            .update(cx, |s, cx| s.set_value(url_str, window, cx));

        let log_dir_str = spec
            .log_dir
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        self.log_dir_input
            .update(cx, |s, cx| s.set_value(log_dir_str, window, cx));

        if let Some(qa) = spec.quick_actions.first() {
            self.quick_label_input
                .update(cx, |s, cx| s.set_value(qa.label.clone(), window, cx));
            let val = match &qa.kind {
                QuickActionKind::Stdin { input } => input.replace('\n', "\\n"),
                _ => String::new(),
            };
            self.quick_stdin_input
                .update(cx, |s, cx| s.set_value(val, window, cx));
        } else {
            self.quick_label_input
                .update(cx, |s, cx| s.set_value("", window, cx));
            self.quick_stdin_input
                .update(cx, |s, cx| s.set_value("", window, cx));
        }

        self.pin_label_input.update(cx, |s, cx| {
            s.set_value(
                spec.taskbar.short_label.clone().unwrap_or_default(),
                window,
                cx,
            )
        });

        cx.notify();
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.try_build_spec(cx) {
            Ok(spec) => {
                self.validation_error = None;
                let prev = self.editing_id.clone();
                (self.on_save)(spec, prev, window, cx);
            }
            Err(err) => {
                self.validation_error = Some(err);
                cx.notify();
            }
        }
    }

    fn try_build_spec(&self, cx: &App) -> Result<ServiceSpec, String> {
        let id_raw = self.id_input.read(cx).value().trim().to_string();
        let name_raw = self.name_input.read(cx).value().trim().to_string();
        if id_raw.is_empty() {
            return Err("Service ID is required.".to_string());
        }
        if name_raw.is_empty() {
            return Err("Service name is required.".to_string());
        }
        if id_raw.contains(char::is_whitespace) {
            return Err("Service ID cannot contain spaces.".to_string());
        }

        let new_id = ServiceId::new(id_raw);
        let id_changed = self.editing_id.as_ref() != Some(&new_id);
        if id_changed && self.existing_ids.contains(&new_id) {
            return Err(format!("Service ID `{new_id}` already exists."));
        }

        let command_raw = self.command_input.read(cx).value().trim().to_string();
        if self.mode != ServiceMode::MonitorOnly && command_raw.is_empty() {
            return Err("Command is required for Managed and Bundle services.".to_string());
        }

        let args_raw = self.args_input.read(cx).value().trim().to_string();
        let args = split_args(&args_raw);

        let mut ports = Vec::new();
        for token in self
            .ports_input
            .read(cx)
            .value()
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let port: u16 = token
                .parse()
                .map_err(|_| format!("Invalid port number: `{token}`."))?;
            if port == 0 {
                return Err("Port number must be between 1 and 65535.".to_string());
            }
            if !ports.contains(&port) {
                ports.push(port);
            }
        }

        let mut depends_on = Vec::new();
        for token in self
            .depends_on_input
            .read(cx)
            .value()
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let dep_id = ServiceId::new(token);
            if dep_id == new_id {
                return Err("A service cannot depend on itself.".to_string());
            }
            if !depends_on.contains(&dep_id) {
                depends_on.push(dep_id);
            }
        }

        let mut spec = self
            .preserved
            .clone()
            .unwrap_or_else(|| ServiceSpec::new(new_id.clone(), name_raw.clone(), self.mode));
        spec.id = new_id;
        spec.name = name_raw;
        spec.mode = self.mode;
        spec.command = command_raw;
        spec.args = args;
        spec.ports = ports.clone();
        spec.depends_on = depends_on;
        spec.auto_start = self.auto_start;
        spec.restart_on_crash = self.restart_on_crash;

        let group_raw = self.group_input.read(cx).value().trim().to_string();
        spec.group = (!group_raw.is_empty()).then(|| group_raw.into());

        let cwd_raw = self.cwd_input.read(cx).value().trim().to_string();
        spec.cwd = (!cwd_raw.is_empty()).then(|| cwd_raw.into());

        let log_dir_raw = self.log_dir_input.read(cx).value().trim().to_string();
        spec.log_dir = (!log_dir_raw.is_empty()).then(|| log_dir_raw.into());

        let health_raw = self.health_url_input.read(cx).value().trim().to_string();
        spec.health_check = if !health_raw.is_empty() {
            if health_raw.starts_with("http://") || health_raw.starts_with("https://") {
                Some(HealthProbe::Http {
                    url: health_raw,
                    expected_status: 200,
                })
            } else if let Some(pattern) = health_raw.strip_prefix("regex:") {
                Some(HealthProbe::StdoutRegex {
                    pattern: pattern.to_string(),
                })
            } else if let Some(port_str) = health_raw.strip_prefix("tcp:") {
                let p: u16 = port_str
                    .trim()
                    .parse()
                    .map_err(|_| format!("Invalid tcp: probe port `{port_str}`."))?;
                Some(HealthProbe::TcpPort { port: p })
            } else if health_raw.eq_ignore_ascii_case("process") {
                Some(HealthProbe::ProcessAlive)
            } else {
                Some(HealthProbe::StdoutRegex {
                    pattern: health_raw,
                })
            }
        } else if let Some(&first_port) = ports.first() {
            Some(HealthProbe::TcpPort { port: first_port })
        } else if self.mode != ServiceMode::MonitorOnly {
            Some(HealthProbe::ProcessAlive)
        } else {
            None
        };

        let url_raw = self.url_source_input.read(cx).value().trim().to_string();
        spec.url_source = if url_raw.is_empty() {
            None
        } else if let Some(api_url) = url_raw.strip_prefix("ngrok:") {
            Some(UrlSource::NgrokApi {
                api_url: api_url.trim().to_string(),
            })
        } else if url_raw.eq_ignore_ascii_case("ngrok") {
            Some(UrlSource::NgrokApi {
                api_url: "http://127.0.0.1:4040/api/tunnels".to_string(),
            })
        } else if url_raw.starts_with("http://") || url_raw.starts_with("https://") {
            Some(UrlSource::Static { url: url_raw })
        } else {
            Some(UrlSource::StdoutRegex { pattern: url_raw })
        };

        let q_label = self.quick_label_input.read(cx).value().trim().to_string();
        let q_input = self.quick_stdin_input.read(cx).value().to_string();
        if !q_label.is_empty() && !q_input.is_empty() {
            let unescaped = q_input.replace("\\n", "\n");
            let qa = QuickAction::new(q_label, QuickActionKind::Stdin { input: unescaped });
            if spec.quick_actions.is_empty() {
                spec.quick_actions.push(qa);
            } else {
                spec.quick_actions[0] = qa;
            }
        } else if q_label.is_empty()
            && spec
                .quick_actions
                .first()
                .is_some_and(|q| matches!(q.kind, QuickActionKind::Stdin { .. }))
        {
            spec.quick_actions.remove(0);
        }

        let pin_label = self.pin_label_input.read(cx).value().trim().to_string();
        let mut pin = TaskbarPinConfig::default().with_metric(self.metric);
        pin.pinned = self.pin_to_taskbar;
        pin.short_label = (!pin_label.is_empty()).then_some(pin_label);
        spec.taskbar = pin;

        Ok(spec)
    }
}

impl Render for ServiceEditorView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mode_ix = match self.mode {
            ServiceMode::Managed => 0,
            ServiceMode::Bundle => 1,
            ServiceMode::MonitorOnly => 2,
        };
        let metric_ix = match self.metric {
            TaskbarMetricKind::Auto => 0,
            TaskbarMetricKind::Port => 1,
            TaskbarMetricKind::Count => 2,
            TaskbarMetricKind::Latency => 3,
            TaskbarMetricKind::Memory => 4,
            TaskbarMetricKind::Cpu => 5,
            TaskbarMetricKind::StatusOnly => 6,
        };

        let on_cancel = Rc::clone(&self.on_cancel);

        v_flex()
            .size_full()
            .min_w_0()
            .min_h_0()
            .gap_4()
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .gap_4()
                    .overflow_y_scrollbar()
                    .child(
                        v_flex()
                            .gap_2()
                            .child(
                                div()
                                    .text_xs()
                                    .font_medium()
                                    .text_color(cx.theme().muted_foreground)
                                    .child("Starter templates"),
                            )
                            .child(
                                h_flex()
                                    .gap_1p5()
                                    .flex_wrap()
                                    .children(ServiceTemplateKind::all().iter().enumerate().map(
                                        |(ix, kind)| {
                                            let kind = *kind;
                                            Button::new(("editor-tpl", ix))
                                                .outline()
                                                .xsmall()
                                                .label(kind.label())
                                                .tooltip(kind.description())
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.apply_template(kind, window, cx);
                                                }))
                                        },
                                    )),
                            ),
                    )
                    .when_some(self.validation_error.clone(), |this, err| {
                        this.child(
                            div()
                                .id("editor-validation-error")
                                .p_2p5()
                                .rounded(cx.theme().radius_tokens().md)
                                .border_1()
                                .border_color(cx.theme().danger)
                                .bg(cx.theme().group_box)
                                .text_xs()
                                .text_color(cx.theme().danger)
                                .child(err),
                        )
                    })
                    .child(
                        Form::new()
                            .columns(2)
                            .gap_3()
                            .child(
                                Field::new()
                                    .label("Mode")
                                    .col_span(2)
                                    .child(
                                        RadioGroup::horizontal("editor-mode")
                                            .selected_index(Some(mode_ix))
                                            .children(["Managed", "Bundle", "Monitor only"])
                                            .on_change(cx.listener(|this, ix, _, cx| {
                                                this.mode = match *ix {
                                                    0 => ServiceMode::Managed,
                                                    1 => ServiceMode::Bundle,
                                                    _ => ServiceMode::MonitorOnly,
                                                };
                                                cx.notify();
                                            })),
                                    ),
                            )
                            .child(
                                Field::new()
                                    .label("Service ID")
                                    .child(Input::new(&self.id_input).small()),
                            )
                            .child(
                                Field::new()
                                    .label("Display name")
                                    .child(Input::new(&self.name_input).small()),
                            )
                            .child(
                                Field::new()
                                    .label("Group ID")
                                    .child(Input::new(&self.group_input).small()),
                            )
                            .child(
                                Field::new()
                                    .label("Ports")
                                    .child(Input::new(&self.ports_input).small()),
                            )
                            .when(self.mode != ServiceMode::MonitorOnly, |this| {
                                this.child(
                                    Field::new()
                                        .label("Command")
                                        .child(Input::new(&self.command_input).small()),
                                )
                                .child(
                                    Field::new()
                                        .label("Arguments")
                                        .child(Input::new(&self.args_input).small()),
                                )
                                .child(
                                    Field::new()
                                        .label("Working directory")
                                        .child(Input::new(&self.cwd_input).small()),
                                )
                                .child(
                                    Field::new()
                                        .label("Depends on")
                                        .child(Input::new(&self.depends_on_input).small()),
                                )
                            })
                            .when(self.mode == ServiceMode::Bundle, |this| {
                                this.child(
                                    Field::new()
                                        .label("External log directory")
                                        .col_span(2)
                                        .description(
                                            "Tails appended .log and .txt files emitted by launcher scripts.",
                                        )
                                        .child(Input::new(&self.log_dir_input).small()),
                                )
                            })
                            .child(
                                Field::new()
                                    .label("Health check")
                                    .col_span(2)
                                    .child(Input::new(&self.health_url_input).small()),
                            )
                            .child(
                                Field::new()
                                    .label("URL discovery")
                                    .col_span(2)
                                    .child(Input::new(&self.url_source_input).small()),
                            )
                            .child(
                                Field::new()
                                    .label("Quick action label")
                                    .child(Input::new(&self.quick_label_input).small()),
                            )
                            .child(
                                Field::new()
                                    .label("Stdin payload")
                                    .child(Input::new(&self.quick_stdin_input).small()),
                            )
                            .child(
                                Field::new()
                                    .label("Taskbar strip")
                                    .label_indent(false)
                                    .col_span(2)
                                    .child(
                                        v_flex()
                                            .gap_2()
                                            .child(
                                                Switch::new("editor-pin-switch")
                                                    .checked(self.pin_to_taskbar)
                                                    .label("Pin pill to Windows 11 taskbar strip")
                                                    .on_change(cx.listener(|this, checked, _, cx| {
                                                        this.pin_to_taskbar = *checked;
                                                        cx.notify();
                                                    })),
                                            )
                                            .when(self.pin_to_taskbar, |inner| {
                                                inner
                                                    .child(
                                                        Field::new()
                                                            .label("Short pill label")
                                                            .child(Input::new(&self.pin_label_input).small()),
                                                    )
                                                    .child(
                                                        RadioGroup::horizontal("editor-metric")
                                                            .selected_index(Some(metric_ix))
                                                            .children([
                                                                "Auto",
                                                                "Port",
                                                                "Count",
                                                                "Latency",
                                                                "RAM",
                                                                "CPU",
                                                                "Dot only",
                                                            ])
                                                            .on_change(cx.listener(|this, ix, _, cx| {
                                                                this.metric = match *ix {
                                                                    0 => TaskbarMetricKind::Auto,
                                                                    1 => TaskbarMetricKind::Port,
                                                                    2 => TaskbarMetricKind::Count,
                                                                    3 => TaskbarMetricKind::Latency,
                                                                    4 => TaskbarMetricKind::Memory,
                                                                    5 => TaskbarMetricKind::Cpu,
                                                                    _ => TaskbarMetricKind::StatusOnly,
                                                                };
                                                                cx.notify();
                                                            })),
                                                    )
                                            }),
                                    ),
                            )
                            .child(
                                Field::new()
                                    .label("Lifecycle")
                                    .label_indent(false)
                                    .col_span(2)
                                    .child(
                                        h_flex()
                                            .gap_4()
                                            .child(
                                                Switch::new("editor-auto-start")
                                                    .checked(self.auto_start)
                                                    .label("Start automatically")
                                                    .on_change(cx.listener(|this, checked, _, cx| {
                                                        this.auto_start = *checked;
                                                        cx.notify();
                                                    })),
                                            )
                                            .child(
                                                Switch::new("editor-restart-crash")
                                                    .checked(self.restart_on_crash)
                                                    .label("Flag crash alerts")
                                                    .on_change(cx.listener(|this, checked, _, cx| {
                                                        this.restart_on_crash = *checked;
                                                        cx.notify();
                                                    })),
                                            ),
                                    ),
                            ),
                    ),
            )
            .child(
                h_flex()
                    .w_full()
                    .pt_3()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("editor-cancel")
                            .ghost()
                            .label("Cancel")
                            .on_click(move |_, window, cx| on_cancel(window, cx)),
                    )
                    .child(
                        Button::new("editor-save")
                            .primary()
                            .icon(IconName::Check)
                            .label("Save service")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.save(window, cx);
                            })),
                    ),
            )
    }
}

fn split_args(input: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    for ch in input.chars() {
        match ch {
            '"' => in_quotes = !in_quotes,
            c if c.is_whitespace() && !in_quotes => {
                if !current.is_empty() {
                    out.push(std::mem::take(&mut current));
                }
            }
            c => current.push(c),
        }
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}
