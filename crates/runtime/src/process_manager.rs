use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};
use std::sync::{
    Arc, RwLock,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;

use async_channel::{Receiver, Sender};
use devdock_core::{
    GroupId, HealthProbe, LogEntry, LogStream, QuickActionKind, RuntimeCommand, RuntimeEvent,
    ServiceHealth, ServiceId, ServiceMode, ServiceSpec, UrlSource, WorkspaceConfig,
    plan_startup_waves, plan_subset_waves,
};
use regex::Regex;
use thiserror::Error;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWriteExt, BufReader};
use tokio::process::{ChildStdin, Command};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tokio::time::MissedTickBehavior;
use tracing::{debug, info, warn};
use windows::Win32::System::Threading::CREATE_NO_WINDOW;

use crate::discovery::{discover_running_services, kill_process_by_pid};
use crate::file_tailer::spawn_dir_tailer;
use crate::job_object::{JobError, ProcessJob};
use crate::log_buffer::LogHub;
use crate::telemetry::{StreamProbeState, TelemetryCollector};
use crate::url_extract::extract_url_with_regex;

const TELEMETRY_INTERVAL: Duration = Duration::from_secs(2);

/// Errors returned by `RuntimeHandle` command dispatch.
#[derive(Debug, Error)]
pub enum RuntimeError {
    #[error("process manager command channel is closed")]
    ChannelClosed,
}

/// Cloneable UI/caller handle for driving the background `ProcessManager`.
#[derive(Clone)]
pub struct RuntimeHandle {
    cmd_tx: mpsc::UnboundedSender<RuntimeCommand>,
    events_rx: Receiver<RuntimeEvent>,
    logs: LogHub,
}

impl RuntimeHandle {
    /// Spawns a new `ProcessManager` on the current Tokio runtime.
    pub fn spawn() -> Self {
        Self::spawn_with_handle(&tokio::runtime::Handle::current())
    }

    /// Spawns a new `ProcessManager` onto an explicit Tokio runtime handle.
    pub fn spawn_with_handle(runtime: &tokio::runtime::Handle) -> Self {
        let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
        let (events_tx, events_rx) = async_channel::unbounded();
        let logs = LogHub::default();

        let manager = ProcessManager::new(cmd_rx, events_tx, logs.clone());
        runtime.spawn(manager.run());

        Self {
            cmd_tx,
            events_rx,
            logs,
        }
    }

    /// Sends one runtime command asynchronously without blocking the UI thread.
    pub fn send(&self, cmd: RuntimeCommand) -> Result<(), RuntimeError> {
        self.cmd_tx
            .send(cmd)
            .map_err(|_| RuntimeError::ChannelClosed)
    }

    /// Returns the event stream emitted by `ProcessManager`.
    pub fn events(&self) -> &Receiver<RuntimeEvent> {
        &self.events_rx
    }

    /// Returns the shared bounded log store.
    pub fn logs(&self) -> &LogHub {
        &self.logs
    }
}

struct RunningService {
    run_id: u64,
    spec: ServiceSpec,
    pid: Option<u32>,
    job: ProcessJob,
    stdin: Option<ChildStdin>,
    expected_stop: Arc<AtomicBool>,
    tailer_stop: Option<watch::Sender<bool>>,
    tailer_task: Option<JoinHandle<()>>,
}

struct InternalExit {
    service_id: ServiceId,
    run_id: u64,
    status: Option<ExitStatus>,
    expected: bool,
}

struct OutputReaderSpec {
    service_id: ServiceId,
    stream: LogStream,
    log_hub: LogHub,
    events: Sender<RuntimeEvent>,
    stream_states: Arc<RwLock<HashMap<ServiceId, StreamProbeState>>>,
    url_regex: Option<Regex>,
    health_regex: Option<Regex>,
}

struct ProcessManager {
    config: WorkspaceConfig,
    cmd_rx: mpsc::UnboundedReceiver<RuntimeCommand>,
    events_tx: Sender<RuntimeEvent>,
    exit_tx: mpsc::UnboundedSender<InternalExit>,
    exit_rx: mpsc::UnboundedReceiver<InternalExit>,
    logs: LogHub,
    running: HashMap<ServiceId, RunningService>,
    last_terminal_health: HashMap<ServiceId, ServiceHealth>,
    stream_states: Arc<RwLock<HashMap<ServiceId, StreamProbeState>>>,
    last_emitted_urls: HashMap<ServiceId, String>,
    telemetry: TelemetryCollector,
    next_run_id: u64,
}

impl ProcessManager {
    fn new(
        cmd_rx: mpsc::UnboundedReceiver<RuntimeCommand>,
        events_tx: Sender<RuntimeEvent>,
        logs: LogHub,
    ) -> Self {
        let (exit_tx, exit_rx) = mpsc::unbounded_channel();
        Self {
            config: WorkspaceConfig::default(),
            cmd_rx,
            events_tx,
            exit_tx,
            exit_rx,
            logs,
            running: HashMap::new(),
            last_terminal_health: HashMap::new(),
            stream_states: Arc::new(RwLock::new(HashMap::new())),
            last_emitted_urls: HashMap::new(),
            telemetry: TelemetryCollector::new(),
            next_run_id: 1,
        }
    }

    async fn run(mut self) {
        let mut ticker = tokio::time::interval(TELEMETRY_INTERVAL);
        ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);

        loop {
            tokio::select! {
                cmd = self.cmd_rx.recv() => {
                    match cmd {
                        Some(RuntimeCommand::Shutdown) | None => {
                            self.stop_all().await;
                            break;
                        }
                        Some(other) => self.handle_command(other).await,
                    }
                }
                Some(exit) = self.exit_rx.recv() => {
                    self.handle_child_exit(exit);
                }
                _ = ticker.tick() => {
                    if !self.config.services.is_empty() {
                        self.sample_and_emit_telemetry().await;
                    }
                }
            }
        }
    }

    async fn handle_command(&mut self, cmd: RuntimeCommand) {
        match cmd {
            RuntimeCommand::ApplyConfig(new_config) => {
                self.apply_config(new_config).await;
            }
            RuntimeCommand::StartAll => {
                self.start_all().await;
            }
            RuntimeCommand::StopAll => {
                self.stop_all().await;
            }
            RuntimeCommand::StartGroup(group_id) => {
                self.start_group(&group_id).await;
            }
            RuntimeCommand::StopGroup(group_id) => {
                self.stop_group(&group_id).await;
            }
            RuntimeCommand::StartService(service_id) => {
                self.start_service(&service_id).await;
            }
            RuntimeCommand::StopService(service_id) => {
                self.stop_service(&service_id).await;
            }
            RuntimeCommand::RestartService(service_id) => {
                self.restart_service(&service_id).await;
            }
            RuntimeCommand::SendStdin { service_id, input } => {
                self.send_stdin(&service_id, &input).await;
            }
            RuntimeCommand::RunQuickAction {
                service_id,
                action_index,
            } => {
                self.run_quick_action(&service_id, action_index).await;
            }
            RuntimeCommand::ScanDiscoveredProcesses => {
                self.scan_discovered_processes().await;
            }
            RuntimeCommand::KillExternalProcess { pid, port } => {
                self.kill_external_process(pid, port).await;
            }
            RuntimeCommand::Shutdown => {}
        }
    }

    async fn apply_config(&mut self, new_config: WorkspaceConfig) {
        let remaining_ids: HashSet<&ServiceId> =
            new_config.services.iter().map(|s| &s.id).collect();
        let removed: Vec<ServiceId> = self
            .running
            .keys()
            .filter(|id| !remaining_ids.contains(id))
            .cloned()
            .collect();

        for id in removed {
            self.stop_service(&id).await;
        }
        self.last_terminal_health
            .retain(|id, _| remaining_ids.contains(id));
        self.last_emitted_urls
            .retain(|id, _| remaining_ids.contains(id));
        if let Ok(mut guard) = self.stream_states.write() {
            guard.retain(|id, _| remaining_ids.contains(id));
        }

        self.config = new_config;
        if !self.config.services.is_empty() {
            self.sample_and_emit_telemetry().await;
        }
    }

    async fn sample_and_emit_telemetry(&mut self) {
        let mut managed_states: HashMap<ServiceId, (Option<u32>, ServiceHealth)> = HashMap::new();
        for (id, run) in &self.running {
            managed_states.insert(id.clone(), (run.pid, ServiceHealth::Up));
        }
        for (id, health) in &self.last_terminal_health {
            managed_states.entry(id.clone()).or_insert((None, *health));
        }

        let stream_copy = self
            .stream_states
            .read()
            .unwrap_or_else(|err| err.into_inner())
            .clone();

        let snapshot = self
            .telemetry
            .sample_workspace(&self.config, &managed_states, &stream_copy)
            .await;

        for svc in &snapshot.services {
            if let Some(url) = &svc.discovered_url {
                let changed = self
                    .last_emitted_urls
                    .get(&svc.service_id)
                    .is_none_or(|prev| prev != url);
                if changed {
                    self.last_emitted_urls
                        .insert(svc.service_id.clone(), url.clone());
                    self.emit(RuntimeEvent::UrlDiscovered {
                        service_id: svc.service_id.clone(),
                        url: url.clone(),
                    });
                }
            }
        }

        self.emit(RuntimeEvent::TelemetrySnapshot(snapshot));
    }

    async fn scan_discovered_processes(&self) {
        let events = self.events_tx.clone();
        match tokio::task::spawn_blocking(discover_running_services).await {
            Ok(list) => {
                let _ = events.send(RuntimeEvent::DiscoveredProcesses(list)).await;
            }
            Err(err) => {
                let _ = events
                    .send(RuntimeEvent::Error {
                        service_id: None,
                        message: format!("failed to scan listening ports: {err}"),
                    })
                    .await;
            }
        }
    }

    async fn kill_external_process(&mut self, pid: u32, port: Option<u16>) {
        let result = tokio::task::spawn_blocking(move || kill_process_by_pid(pid)).await;
        match result {
            Ok(Ok(())) => {
                let port_note = port.map(|p| format!(" on port {p}")).unwrap_or_default();
                info!(pid, port = ?port, "terminated external process");
                self.sample_and_emit_telemetry().await;
                self.emit_error_or_info(format!("Terminated PID {pid}{port_note}"));
            }
            Ok(Err(msg)) => self.emit_error(None, msg),
            Err(err) => self.emit_error(None, format!("kill task panicked: {err}")),
        }
    }

    async fn start_all(&mut self) {
        let waves = match plan_startup_waves(&self.config.services) {
            Ok(waves) => waves,
            Err(err) => {
                self.emit_error(None, err.to_string());
                return;
            }
        };

        for wave in waves {
            for id in wave {
                if self
                    .find_spec(&id)
                    .is_some_and(|spec| spec.mode != ServiceMode::MonitorOnly)
                {
                    self.spawn_service(&id).await;
                }
            }
        }
    }

    async fn stop_all(&mut self) {
        if let Ok(waves) = plan_startup_waves(&self.config.services) {
            for wave in waves.into_iter().rev() {
                for id in wave {
                    self.stop_service(&id).await;
                }
            }
        }

        let leftovers: Vec<ServiceId> = self.running.keys().cloned().collect();
        for id in leftovers {
            self.stop_service(&id).await;
        }
    }

    async fn start_group(&mut self, group_id: &GroupId) {
        let targets: Vec<ServiceId> = self
            .config
            .services
            .iter()
            .filter(|svc| {
                svc.group.as_ref() == Some(group_id) && svc.mode != ServiceMode::MonitorOnly
            })
            .map(|svc| svc.id.clone())
            .collect();

        if targets.is_empty() {
            return;
        }

        let waves = match plan_subset_waves(&self.config.services, &targets) {
            Ok(waves) => waves,
            Err(err) => {
                self.emit_error(None, err.to_string());
                return;
            }
        };

        for wave in waves {
            for id in wave {
                if self
                    .find_spec(&id)
                    .is_some_and(|spec| spec.mode != ServiceMode::MonitorOnly)
                {
                    self.spawn_service(&id).await;
                }
            }
        }
    }

    async fn stop_group(&mut self, group_id: &GroupId) {
        let mut to_stop: Vec<ServiceId> = Vec::new();
        if let Ok(waves) = plan_startup_waves(&self.config.services) {
            for wave in waves.into_iter().rev() {
                for id in wave {
                    let matches_group = self
                        .running
                        .get(&id)
                        .is_some_and(|run| run.spec.group.as_ref() == Some(group_id));
                    if matches_group {
                        to_stop.push(id);
                    }
                }
            }
        }

        for id in to_stop {
            self.stop_service(&id).await;
        }

        let remaining: Vec<ServiceId> = self
            .running
            .iter()
            .filter(|(_, run)| run.spec.group.as_ref() == Some(group_id))
            .map(|(id, _)| id.clone())
            .collect();
        for id in remaining {
            self.stop_service(&id).await;
        }
    }

    async fn start_service(&mut self, service_id: &ServiceId) {
        let Some(spec) = self.find_spec(service_id).cloned() else {
            self.emit_error(
                Some(service_id.clone()),
                format!("unknown service `{service_id}`"),
            );
            return;
        };

        if spec.mode == ServiceMode::MonitorOnly {
            self.emit_error(
                Some(service_id.clone()),
                "monitor-only service cannot be started by DevDock",
            );
            return;
        }

        let waves = match plan_subset_waves(&self.config.services, std::slice::from_ref(service_id))
        {
            Ok(waves) => waves,
            Err(err) => {
                self.emit_error(Some(service_id.clone()), err.to_string());
                return;
            }
        };

        for wave in waves {
            for id in wave {
                if self
                    .find_spec(&id)
                    .is_some_and(|s| s.mode != ServiceMode::MonitorOnly)
                {
                    self.spawn_service(&id).await;
                }
            }
        }
    }

    async fn restart_service(&mut self, service_id: &ServiceId) {
        self.stop_service(service_id).await;
        tokio::time::sleep(Duration::from_millis(50)).await;
        self.start_service(service_id).await;
    }

    async fn spawn_service(&mut self, service_id: &ServiceId) {
        if self.running.contains_key(service_id) {
            return;
        }

        let Some(spec) = self.find_spec(service_id).cloned() else {
            return;
        };

        if spec.command.trim().is_empty() {
            self.emit_error(
                Some(spec.id.clone()),
                "cannot start service: command is empty",
            );
            return;
        }

        self.last_terminal_health.remove(&spec.id);
        self.last_emitted_urls.remove(&spec.id);
        if let Ok(mut guard) = self.stream_states.write() {
            guard.remove(&spec.id);
        }

        self.emit(RuntimeEvent::StateChanged {
            service_id: spec.id.clone(),
            health: ServiceHealth::Starting,
            pid: None,
        });

        let job = match ProcessJob::new() {
            Ok(job) => job,
            Err(err) => {
                self.mark_launch_failed(&spec.id, err.to_string());
                return;
            }
        };

        let resolved_program = resolve_command_path(&spec.command);
        let mut cmd = Command::new(&resolved_program);
        cmd.args(&spec.args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .creation_flags(CREATE_NO_WINDOW.0);

        if let Some(cwd) = &spec.cwd {
            cmd.current_dir(cwd);
        }
        if !spec.env.is_empty() {
            cmd.envs(&spec.env);
        }

        let mut child = match cmd.spawn() {
            Ok(child) => child,
            Err(err) => {
                self.mark_launch_failed(
                    &spec.id,
                    format!("failed to spawn `{}`: {err}", resolved_program.display()),
                );
                return;
            }
        };

        let pid = child.id();
        if let Some(pid_val) = pid
            && let Err(err) = job.assign_pid(pid_val)
        {
            match err {
                JobError::OpenProcess { .. } => {
                    debug!(service = %spec.id, pid = pid_val, "process exited before job assignment");
                }
                other => {
                    warn!(service = %spec.id, error = %other, "job assignment warning");
                }
            }
        }

        let run_id = self.next_run_id;
        self.next_run_id += 1;

        let url_regex = spec.url_source.as_ref().and_then(|src| match src {
            UrlSource::StdoutRegex { pattern } => Regex::new(pattern).ok(),
            _ => None,
        });
        let health_regex = spec.health_check.as_ref().and_then(|probe| match probe {
            HealthProbe::StdoutRegex { pattern } => Regex::new(pattern).ok(),
            _ => None,
        });

        let stdin = child.stdin.take();
        let stdout_task = child.stdout.take().map(|out| {
            spawn_output_reader(
                OutputReaderSpec {
                    service_id: spec.id.clone(),
                    stream: LogStream::Stdout,
                    log_hub: self.logs.clone(),
                    events: self.events_tx.clone(),
                    stream_states: Arc::clone(&self.stream_states),
                    url_regex: url_regex.clone(),
                    health_regex: health_regex.clone(),
                },
                out,
            )
        });
        let stderr_task = child.stderr.take().map(|err_pipe| {
            spawn_output_reader(
                OutputReaderSpec {
                    service_id: spec.id.clone(),
                    stream: LogStream::Stderr,
                    log_hub: self.logs.clone(),
                    events: self.events_tx.clone(),
                    stream_states: Arc::clone(&self.stream_states),
                    url_regex,
                    health_regex,
                },
                err_pipe,
            )
        });

        let expected_stop = Arc::new(AtomicBool::new(false));
        let exit_flag = Arc::clone(&expected_stop);
        let exit_tx = self.exit_tx.clone();
        let exit_service_id = spec.id.clone();

        tokio::spawn(async move {
            let status = child.wait().await.ok();
            if let Some(handle) = stdout_task {
                let _ = tokio::time::timeout(Duration::from_millis(250), handle).await;
            }
            if let Some(handle) = stderr_task {
                let _ = tokio::time::timeout(Duration::from_millis(250), handle).await;
            }
            let expected = exit_flag.load(Ordering::SeqCst);
            let _ = exit_tx.send(InternalExit {
                service_id: exit_service_id,
                run_id,
                status,
                expected,
            });
        });

        let (tailer_stop, tailer_task) = if spec.mode == ServiceMode::Bundle
            && let Some(log_dir) = &spec.log_dir
        {
            let (stop_tx, stop_rx) = watch::channel(false);
            let handle = spawn_dir_tailer(
                spec.id.clone(),
                log_dir.clone(),
                self.logs.clone(),
                self.events_tx.clone(),
                stop_rx,
            );
            (Some(stop_tx), Some(handle))
        } else {
            (None, None)
        };

        let id = spec.id.clone();
        self.running.insert(
            id.clone(),
            RunningService {
                run_id,
                spec,
                pid,
                job,
                stdin,
                expected_stop,
                tailer_stop,
                tailer_task,
            },
        );

        info!(service = %id, pid = ?pid, "started service");
        self.emit(RuntimeEvent::StateChanged {
            service_id: id,
            health: ServiceHealth::Up,
            pid,
        });
    }

    async fn stop_service(&mut self, service_id: &ServiceId) {
        let Some(mut running) = self.running.remove(service_id) else {
            return;
        };

        info!(service = %service_id, pid = ?running.pid, "stopping service");
        running.expected_stop.store(true, Ordering::SeqCst);
        self.last_terminal_health
            .insert(service_id.clone(), ServiceHealth::Stopped);
        self.last_emitted_urls.remove(service_id);
        if let Ok(mut guard) = self.stream_states.write() {
            guard.remove(service_id);
        }
        drop(running.stdin.take());

        if let Some(stop_tx) = running.tailer_stop.take() {
            let _ = stop_tx.send(true);
        }
        if let Some(handle) = running.tailer_task.take() {
            let _ = handle.await;
        }

        if let Err(err) = running.job.terminate() {
            warn!(service = %service_id, error = %err, "failed to terminate job object cleanly");
        }
        drop(running.job);

        self.emit(RuntimeEvent::StateChanged {
            service_id: service_id.clone(),
            health: ServiceHealth::Stopped,
            pid: None,
        });
    }

    fn handle_child_exit(&mut self, exit: InternalExit) {
        let is_current = self
            .running
            .get(&exit.service_id)
            .is_some_and(|run| run.run_id == exit.run_id);

        if is_current && let Some(mut stopped) = self.running.remove(&exit.service_id) {
            if let Some(stop_tx) = stopped.tailer_stop.take() {
                let _ = stop_tx.send(true);
            }
            let exit_code = exit.status.and_then(|st| st.code());
            let health = if exit.expected || exit_code == Some(0) {
                ServiceHealth::Stopped
            } else {
                ServiceHealth::Crashed
            };
            self.last_terminal_health
                .insert(exit.service_id.clone(), health);

            self.emit(RuntimeEvent::ProcessExited {
                service_id: exit.service_id.clone(),
                exit_code,
                expected: exit.expected,
            });
            self.emit(RuntimeEvent::StateChanged {
                service_id: exit.service_id,
                health,
                pid: None,
            });
            return;
        }

        if exit.expected {
            self.emit(RuntimeEvent::ProcessExited {
                service_id: exit.service_id,
                exit_code: exit.status.and_then(|st| st.code()),
                expected: true,
            });
        }
    }

    async fn send_stdin(&mut self, service_id: &ServiceId, input: &str) {
        let Some(running) = self.running.get_mut(service_id) else {
            self.emit_error(
                Some(service_id.clone()),
                format!("cannot send stdin: `{service_id}` is not running"),
            );
            return;
        };

        let Some(stdin) = running.stdin.as_mut() else {
            self.emit_error(
                Some(service_id.clone()),
                format!("stdin pipe is closed for `{service_id}`"),
            );
            return;
        };

        if let Err(err) = stdin.write_all(input.as_bytes()).await {
            self.emit_error(
                Some(service_id.clone()),
                format!("failed to write stdin to `{service_id}`: {err}"),
            );
            return;
        }
        if let Err(err) = stdin.flush().await {
            self.emit_error(
                Some(service_id.clone()),
                format!("failed to flush stdin to `{service_id}`: {err}"),
            );
        }
    }

    async fn run_quick_action(&mut self, service_id: &ServiceId, action_index: usize) {
        let Some(spec) = self.find_spec(service_id).cloned() else {
            self.emit_error(
                Some(service_id.clone()),
                format!("unknown service `{service_id}`"),
            );
            return;
        };

        let Some(action) = spec.quick_actions.get(action_index).cloned() else {
            self.emit_error(
                Some(service_id.clone()),
                format!("quick action index {action_index} out of bounds"),
            );
            return;
        };

        match action.kind {
            QuickActionKind::Stdin { input } => {
                self.send_stdin(service_id, &input).await;
            }
            QuickActionKind::Shell { command, args } => {
                self.spawn_one_shot_action(spec.id, spec.cwd, action.label, command, args);
            }
            QuickActionKind::OpenUrl { url } => {
                if !url.starts_with("http://") && !url.starts_with("https://") {
                    self.emit_error(
                        Some(service_id.clone()),
                        format!("refusing to open non-HTTP URL `{url}`"),
                    );
                    return;
                }
                // `rundll32 url.dll,FileProtocolHandler` launches URLs directly without cmd.exe shell parsing.
                if let Err(err) = Command::new("rundll32")
                    .args(["url.dll,FileProtocolHandler", &url])
                    .creation_flags(CREATE_NO_WINDOW.0)
                    .spawn()
                {
                    self.emit_error(
                        Some(service_id.clone()),
                        format!("failed to open `{url}`: {err}"),
                    );
                }
            }
        }
    }

    fn spawn_one_shot_action(
        &self,
        service_id: ServiceId,
        cwd: Option<PathBuf>,
        label: String,
        command: String,
        args: Vec<String>,
    ) {
        let logs = self.logs.clone();
        let events = self.events_tx.clone();
        let program = resolve_command_path(&command);

        tokio::spawn(async move {
            let start_entry = LogEntry::new(
                service_id.clone(),
                LogStream::System,
                format!(
                    "Running quick action `{label}`: {command} {}",
                    args.join(" ")
                ),
            );
            logs.push(start_entry.clone());
            let _ = events.send(RuntimeEvent::LogAppended(start_entry)).await;

            let mut cmd = Command::new(&program);
            cmd.args(&args)
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .creation_flags(CREATE_NO_WINDOW.0);
            if let Some(dir) = cwd {
                cmd.current_dir(dir);
            }

            match cmd.output().await {
                Ok(output) => {
                    for line in String::from_utf8_lossy(&output.stdout).lines() {
                        let entry =
                            LogEntry::new(service_id.clone(), LogStream::Stdout, line.to_string());
                        logs.push(entry.clone());
                        let _ = events.send(RuntimeEvent::LogAppended(entry)).await;
                    }
                    for line in String::from_utf8_lossy(&output.stderr).lines() {
                        let entry =
                            LogEntry::new(service_id.clone(), LogStream::Stderr, line.to_string());
                        logs.push(entry.clone());
                        let _ = events.send(RuntimeEvent::LogAppended(entry)).await;
                    }
                }
                Err(err) => {
                    let _ = events
                        .send(RuntimeEvent::Error {
                            service_id: Some(service_id),
                            message: format!("quick action `{label}` failed: {err}"),
                        })
                        .await;
                }
            }
        });
    }

    fn mark_launch_failed(&mut self, service_id: &ServiceId, message: String) {
        self.last_terminal_health
            .insert(service_id.clone(), ServiceHealth::Crashed);
        self.emit_error(Some(service_id.clone()), message);
        self.emit(RuntimeEvent::StateChanged {
            service_id: service_id.clone(),
            health: ServiceHealth::Crashed,
            pid: None,
        });
    }

    fn emit_error_or_info(&self, message: String) {
        debug!("{message}");
    }

    fn emit_error(&self, service_id: Option<ServiceId>, message: impl Into<String>) {
        self.emit(RuntimeEvent::Error {
            service_id,
            message: message.into(),
        });
    }

    fn emit(&self, event: RuntimeEvent) {
        let _ = self.events_tx.try_send(event);
    }

    fn find_spec(&self, service_id: &ServiceId) -> Option<&ServiceSpec> {
        self.config
            .services
            .iter()
            .find(|service| &service.id == service_id)
    }
}

fn spawn_output_reader<R>(spec: OutputReaderSpec, reader: R) -> JoinHandle<()>
where
    R: AsyncRead + Unpin + Send + 'static,
{
    tokio::spawn(async move {
        let mut lines = BufReader::new(reader).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            if let Some(re) = &spec.url_regex
                && let Some(url) = extract_url_with_regex(re, &line)
            {
                let mut should_emit = false;
                if let Ok(mut guard) = spec.stream_states.write() {
                    let st = guard.entry(spec.service_id.clone()).or_default();
                    if st.discovered_url.as_deref() != Some(url.as_str()) {
                        st.discovered_url = Some(url.clone());
                        should_emit = true;
                    }
                }
                if should_emit {
                    let _ = spec
                        .events
                        .send(RuntimeEvent::UrlDiscovered {
                            service_id: spec.service_id.clone(),
                            url,
                        })
                        .await;
                }
            }

            if let Some(re) = &spec.health_regex
                && re.is_match(&line)
                && let Ok(mut guard) = spec.stream_states.write()
            {
                let st = guard.entry(spec.service_id.clone()).or_default();
                st.health_matched = true;
            }

            let entry = LogEntry::new(spec.service_id.clone(), spec.stream, line);
            spec.log_hub.push(entry.clone());
            let _ = spec.events.send(RuntimeEvent::LogAppended(entry)).await;
        }
    })
}

fn resolve_command_path(command: &str) -> PathBuf {
    let candidate = Path::new(command);
    if candidate.components().count() > 1 || candidate.extension().is_some() {
        return candidate.to_path_buf();
    }

    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            for ext in ["exe", "cmd", "bat"] {
                let with_ext = dir.join(format!("{command}.{ext}"));
                if with_ext.is_file() {
                    return with_ext;
                }
            }
        }
    }

    candidate.to_path_buf()
}

#[cfg(test)]
mod tests {
    use devdock_core::{QuickAction, QuickActionKind};
    use tokio::time::timeout;

    use super::*;

    #[tokio::test]
    async fn captures_stdout_and_emits_exit_events() {
        let handle = RuntimeHandle::spawn();
        let id = ServiceId::from("echo");

        let config = WorkspaceConfig::new("Echo Test").with_service(
            ServiceSpec::new(id.clone(), "Echo", ServiceMode::Managed).with_command(
                "cmd",
                vec![
                    "/C".into(),
                    "echo hello-stdout & echo hello-stderr 1>&2".into(),
                ],
            ),
        );

        handle
            .send(RuntimeCommand::ApplyConfig(config))
            .expect("apply config");
        handle
            .send(RuntimeCommand::StartService(id.clone()))
            .expect("start service");

        let mut exited_zero = false;
        while !exited_zero {
            let evt = timeout(Duration::from_secs(5), handle.events().recv())
                .await
                .expect("timely exit event")
                .expect("open events channel");
            if let RuntimeEvent::ProcessExited {
                service_id,
                exit_code,
                expected,
            } = evt
                && service_id == id
            {
                assert_eq!(exit_code, Some(0));
                assert!(!expected);
                exited_zero = true;
            }
        }

        let captured = handle.logs().snapshot(&id);
        assert!(
            captured
                .iter()
                .any(|entry| entry.stream == LogStream::Stdout
                    && entry.line.contains("hello-stdout"))
        );
        assert!(
            captured
                .iter()
                .any(|entry| entry.stream == LogStream::Stderr
                    && entry.line.contains("hello-stderr"))
        );

        handle.send(RuntimeCommand::Shutdown).expect("shutdown");
    }

    #[tokio::test]
    async fn sends_stdin_quick_action_to_running_process() {
        let handle = RuntimeHandle::spawn();
        let id = ServiceId::from("stdin-test");

        let ps_script = "$line = [Console]::In.ReadLine(); Write-Output ('got:' + $line); [Console]::Out.Flush()";
        let config = WorkspaceConfig::new("Stdin Test").with_service(
            ServiceSpec::new(id.clone(), "Interactive", ServiceMode::Managed)
                .with_command(
                    "powershell",
                    vec![
                        "-NoProfile".into(),
                        "-NonInteractive".into(),
                        "-Command".into(),
                        ps_script.into(),
                    ],
                )
                .with_quick_action(QuickAction::new(
                    "Send reload",
                    QuickActionKind::Stdin {
                        input: "reload\n".into(),
                    },
                )),
        );

        handle
            .send(RuntimeCommand::ApplyConfig(config))
            .expect("apply config");
        handle
            .send(RuntimeCommand::StartService(id.clone()))
            .expect("start service");

        loop {
            let evt = timeout(Duration::from_secs(5), handle.events().recv())
                .await
                .expect("timely Up event")
                .expect("open events channel");
            if matches!(
                evt,
                RuntimeEvent::StateChanged {
                    health: ServiceHealth::Up,
                    ..
                }
            ) {
                break;
            }
        }

        handle
            .send(RuntimeCommand::RunQuickAction {
                service_id: id.clone(),
                action_index: 0,
            })
            .expect("send quick action");

        let mut received_reply = false;
        while !received_reply {
            let evt = timeout(Duration::from_secs(5), handle.events().recv())
                .await
                .expect("timely stdout echo")
                .expect("open events channel");
            if let RuntimeEvent::LogAppended(entry) = evt
                && entry.line.contains("got:reload")
            {
                received_reply = true;
            }
        }

        assert!(received_reply);
        handle.send(RuntimeCommand::Shutdown).expect("shutdown");
    }
}
