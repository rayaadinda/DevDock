use std::path::PathBuf;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::config::{HealthProbe, ServiceMode, ServiceSpec, TaskbarPinConfig, WorkspaceConfig};
use crate::model::{GroupId, ServiceHealth, ServiceId, TaskbarMetricKind};

/// Origin stream of a captured log line.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LogStream {
    Stdout,
    Stderr,
    ExternalFile,
    System,
}

/// One structured log line retained in `LogHub` and streamed to the UI.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogEntry {
    pub service_id: ServiceId,
    pub timestamp: DateTime<Utc>,
    pub stream: LogStream,
    pub line: String,
    pub source_file: Option<String>,
}

impl LogEntry {
    /// Creates a timestamped log entry.
    pub fn new(
        service_id: impl Into<ServiceId>,
        stream: LogStream,
        line: impl Into<String>,
    ) -> Self {
        Self {
            service_id: service_id.into(),
            timestamp: Utc::now(),
            stream,
            line: line.into(),
            source_file: None,
        }
    }

    /// Attaches a source filename (used when tailing external log directories).
    pub fn with_source_file(mut self, file: impl Into<String>) -> Self {
        self.source_file = Some(file.into());
        self
    }
}

/// Listening process discovered on the local machine for one-click adoption.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct DiscoveredProcess {
    pub pid: u32,
    pub name: String,
    pub ports: Vec<u16>,
    pub command_line: String,
    pub exe_path: Option<PathBuf>,
    pub cwd: Option<PathBuf>,
    pub ram_mb: f32,
    pub cpu_pct: f32,
}

impl DiscoveredProcess {
    /// Creates a discovered process record for `pid` and `name`.
    pub fn new(pid: u32, name: impl Into<String>) -> Self {
        Self {
            pid,
            name: name.into(),
            ports: Vec::new(),
            command_line: String::new(),
            exe_path: None,
            cwd: None,
            ram_mb: 0.0,
            cpu_pct: 0.0,
        }
    }

    /// Sets listening TCP ports owned by this process.
    pub fn with_ports(mut self, ports: Vec<u16>) -> Self {
        self.ports = ports;
        self
    }

    /// Sets the inspected command line string.
    pub fn with_command_line(mut self, cmd: impl Into<String>) -> Self {
        self.command_line = cmd.into();
        self
    }

    /// Sets the executable path on disk when known.
    pub fn with_exe_path(mut self, exe: Option<PathBuf>) -> Self {
        self.exe_path = exe;
        self
    }

    /// Sets the process working directory when known.
    pub fn with_cwd(mut self, cwd: Option<PathBuf>) -> Self {
        self.cwd = cwd;
        self
    }

    /// Sets resident RAM usage in megabytes.
    pub fn with_ram_mb(mut self, ram_mb: f32) -> Self {
        self.ram_mb = ram_mb;
        self
    }

    /// Sets sampled CPU utilization percentage.
    pub fn with_cpu_pct(mut self, cpu_pct: f32) -> Self {
        self.cpu_pct = cpu_pct;
        self
    }

    /// Converts this discovered process into a `MonitorOnly` service specification.
    pub fn to_monitor_spec(&self) -> ServiceSpec {
        let base_name = clean_process_display_name(&self.name);
        let id = build_discovered_id(&base_name, self.ports.first().copied(), self.pid);
        let mut spec = ServiceSpec::new(id, base_name.clone(), ServiceMode::MonitorOnly);
        spec.ports = self.ports.clone();
        if let Some(&port) = self.ports.first() {
            spec = spec.with_health_check(HealthProbe::TcpPort { port });
        } else {
            spec = spec.with_health_check(HealthProbe::ProcessAlive);
        }
        spec = spec.with_taskbar(
            TaskbarPinConfig::pinned(short_label(&base_name)).with_metric(TaskbarMetricKind::Port),
        );
        spec
    }

    /// Converts this discovered process into a pre-filled `Managed` service specification.
    pub fn to_managed_spec(&self) -> ServiceSpec {
        let base_name = clean_process_display_name(&self.name);
        let id = build_discovered_id(&base_name, self.ports.first().copied(), self.pid);
        let parts = split_windows_command_line(&self.command_line);
        let (command, args) = if let Some(exe) = &self.exe_path {
            let cmd = exe.to_string_lossy().into_owned();
            let rest = if parts.len() > 1 {
                parts[1..].to_vec()
            } else {
                Vec::new()
            };
            (cmd, rest)
        } else if let Some((head, tail)) = parts.split_first() {
            (head.clone(), tail.to_vec())
        } else {
            (self.name.clone(), Vec::new())
        };

        let mut spec = ServiceSpec::new(id, base_name.clone(), ServiceMode::Managed)
            .with_command(command, args);
        spec.ports = self.ports.clone();
        if let Some(cwd) = &self.cwd {
            spec = spec.with_cwd(cwd.clone());
        }
        if let Some(&port) = self.ports.first() {
            spec = spec.with_health_check(HealthProbe::TcpPort { port });
        } else {
            spec = spec.with_health_check(HealthProbe::ProcessAlive);
        }
        spec = spec.with_taskbar(
            TaskbarPinConfig::pinned(short_label(&base_name)).with_metric(TaskbarMetricKind::Port),
        );
        spec
    }
}

/// Live telemetry snapshot for one configured service.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct ServiceTelemetry {
    pub service_id: ServiceId,
    pub health: ServiceHealth,
    pub pid: Option<u32>,
    pub ram_mb: f32,
    pub cpu_pct: f32,
    pub uptime_secs: Option<u64>,
    pub latency_ms: Option<u32>,
    pub active_ports: Vec<u16>,
    pub discovered_url: Option<String>,
}

impl ServiceTelemetry {
    /// Creates a stopped telemetry baseline for `service_id`.
    pub fn stopped(service_id: impl Into<ServiceId>) -> Self {
        Self {
            service_id: service_id.into(),
            health: ServiceHealth::Stopped,
            pid: None,
            ram_mb: 0.0,
            cpu_pct: 0.0,
            uptime_secs: None,
            latency_ms: None,
            active_ports: Vec::new(),
            discovered_url: None,
        }
    }

    /// Sets health state.
    pub fn with_health(mut self, health: ServiceHealth) -> Self {
        self.health = health;
        self
    }

    /// Sets process ID.
    pub fn with_pid(mut self, pid: Option<u32>) -> Self {
        self.pid = pid;
        self
    }

    /// Sets resident RAM usage in MB.
    pub fn with_ram_mb(mut self, ram_mb: f32) -> Self {
        self.ram_mb = ram_mb;
        self
    }

    /// Sets CPU percentage.
    pub fn with_cpu_pct(mut self, cpu_pct: f32) -> Self {
        self.cpu_pct = cpu_pct;
        self
    }

    /// Sets uptime in seconds.
    pub fn with_uptime_secs(mut self, uptime_secs: Option<u64>) -> Self {
        self.uptime_secs = uptime_secs;
        self
    }

    /// Sets latest probe latency in milliseconds.
    pub fn with_latency_ms(mut self, latency_ms: Option<u32>) -> Self {
        self.latency_ms = latency_ms;
        self
    }

    /// Sets confirmed listening ports.
    pub fn with_active_ports(mut self, ports: Vec<u16>) -> Self {
        self.active_ports = ports;
        self
    }

    /// Sets discovered URL when available.
    pub fn with_discovered_url(mut self, url: Option<String>) -> Self {
        self.discovered_url = url;
        self
    }
}

/// Aggregated workspace telemetry snapshot emitted periodically by `devdock-runtime`.
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RuntimeSnapshot {
    pub services: Vec<ServiceTelemetry>,
    pub total_ram_mb: f32,
    pub total_up: usize,
    pub total_count: usize,
}

impl RuntimeSnapshot {
    /// Builds a snapshot and computes aggregate totals from `services`.
    pub fn new(services: Vec<ServiceTelemetry>) -> Self {
        let total_count = services.len();
        let total_up = services.iter().filter(|s| s.health.is_active()).count();
        let total_ram_mb = services.iter().map(|s| s.ram_mb).sum();
        Self {
            services,
            total_ram_mb,
            total_up,
            total_count,
        }
    }
}

/// Commands sent from the UI or tests into `devdock-runtime`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RuntimeCommand {
    ApplyConfig(WorkspaceConfig),
    StartAll,
    StopAll,
    StartGroup(GroupId),
    StopGroup(GroupId),
    StartService(ServiceId),
    StopService(ServiceId),
    RestartService(ServiceId),
    SendStdin {
        service_id: ServiceId,
        input: String,
    },
    RunQuickAction {
        service_id: ServiceId,
        action_index: usize,
    },
    ScanDiscoveredProcesses,
    KillExternalProcess {
        pid: u32,
        port: Option<u16>,
    },
    Shutdown,
}

/// Lifecycle, telemetry, discovery, log, and URL notifications emitted by `devdock-runtime`.
#[derive(Clone, Debug, PartialEq)]
pub enum RuntimeEvent {
    StateChanged {
        service_id: ServiceId,
        health: ServiceHealth,
        pid: Option<u32>,
    },
    TelemetrySnapshot(RuntimeSnapshot),
    DiscoveredProcesses(Vec<DiscoveredProcess>),
    LogAppended(LogEntry),
    ProcessExited {
        service_id: ServiceId,
        exit_code: Option<i32>,
        expected: bool,
    },
    UrlDiscovered {
        service_id: ServiceId,
        url: String,
    },
    Error {
        service_id: Option<ServiceId>,
        message: String,
    },
}

fn clean_process_display_name(raw: &str) -> String {
    let trimmed = raw.trim();
    let stripped = trimmed
        .strip_suffix(".exe")
        .or_else(|| trimmed.strip_suffix(".EXE"))
        .unwrap_or(trimmed);
    if stripped.is_empty() {
        "service".to_string()
    } else {
        stripped.to_string()
    }
}

fn short_label(name: &str) -> String {
    name.chars().take(10).collect()
}

fn build_discovered_id(base: &str, primary_port: Option<u16>, pid: u32) -> ServiceId {
    let mut slug = String::new();
    for ch in base.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
        } else if (ch == '-' || ch == '_' || ch == ' ') && !slug.ends_with('-') && !slug.is_empty()
        {
            slug.push('-');
        }
    }
    let slug = slug.trim_matches('-');
    let head = if slug.is_empty() { "service" } else { slug };
    if let Some(port) = primary_port {
        ServiceId::new(format!("{head}-{port}"))
    } else {
        ServiceId::new(format!("{head}-{pid}"))
    }
}

fn split_windows_command_line(input: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;

    for ch in input.chars() {
        match ch {
            '"' => {
                in_quotes = !in_quotes;
            }
            c if c.is_whitespace() && !in_quotes => {
                if !current.is_empty() {
                    tokens.push(std::mem::take(&mut current));
                }
            }
            c => current.push(c),
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovered_process_builds_monitor_and_managed_specs() {
        let proc_info = DiscoveredProcess::new(4321, "node.exe")
            .with_ports(vec![3000])
            .with_command_line("\"C:\\Program Files\\nodejs\\node.exe\" server.js --watch")
            .with_exe_path(Some(PathBuf::from("C:\\Program Files\\nodejs\\node.exe")))
            .with_cwd(Some(PathBuf::from("./web")));

        let monitor = proc_info.to_monitor_spec();
        assert_eq!(monitor.id.as_str(), "node-3000");
        assert_eq!(monitor.mode, ServiceMode::MonitorOnly);
        assert_eq!(monitor.ports, vec![3000]);

        let managed = proc_info.to_managed_spec();
        assert_eq!(managed.mode, ServiceMode::Managed);
        assert_eq!(managed.command, "C:\\Program Files\\nodejs\\node.exe");
        assert_eq!(managed.args, vec!["server.js", "--watch"]);
    }
}
