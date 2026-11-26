use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::model::{GroupId, PillMiddleClickAction, ServiceId, TaskbarMetricKind, ThemePreference};
use crate::taskbar::TaskbarSettings;

/// Errors returned when loading, validating, or saving a workspace TOML configuration.
#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("failed to access config file {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("failed to parse workspace TOML: {0}")]
    Parse(#[from] toml::de::Error),
    #[error("failed to serialize workspace TOML: {0}")]
    Serialize(#[from] toml::ser::Error),
    #[error("invalid workspace configuration: {0}")]
    Validation(String),
}

/// Root configuration persisted under `<ConfigDir>/DevDock/workspace.toml`.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkspaceConfig {
    pub name: String,
    pub theme: ThemePreference,
    pub taskbar: TaskbarSettings,
    pub start_with_windows: bool,
    #[serde(default = "default_true")]
    pub global_hotkey_enabled: bool,
    #[serde(default = "default_true")]
    pub crash_notifications: bool,
    pub groups: Vec<ServiceGroup>,
    pub services: Vec<ServiceSpec>,
}

fn default_true() -> bool {
    true
}

impl Default for WorkspaceConfig {
    fn default() -> Self {
        Self {
            name: "DevDock Workspace".to_string(),
            theme: ThemePreference::System,
            taskbar: TaskbarSettings::default(),
            start_with_windows: false,
            global_hotkey_enabled: true,
            crash_notifications: true,
            groups: Vec::new(),
            services: Vec::new(),
        }
    }
}

impl WorkspaceConfig {
    /// Creates an empty named workspace with system theme and default taskbar settings.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            ..Self::default()
        }
    }

    /// Returns the platform-standard path for the active DevDock workspace file.
    pub fn default_path() -> Option<PathBuf> {
        dirs::config_dir().map(|dir| dir.join("DevDock").join("workspace.toml"))
    }

    /// Returns the folder holding saved multi-workspace `.toml` profiles.
    pub fn workspaces_dir() -> Option<PathBuf> {
        dirs::config_dir().map(|dir| dir.join("DevDock").join("workspaces"))
    }

    /// Lists saved `.toml` workspace files under `workspaces_dir()`, sorted by filename.
    pub fn list_workspace_files() -> Vec<PathBuf> {
        let Some(dir) = Self::workspaces_dir() else {
            return Vec::new();
        };
        let Ok(entries) = fs::read_dir(dir) else {
            return Vec::new();
        };
        let mut paths: Vec<PathBuf> = entries
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| {
                path.is_file()
                    && path
                        .extension()
                        .and_then(|ext| ext.to_str())
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("toml"))
            })
            .collect();
        paths.sort();
        paths
    }

    /// Returns an ASCII filename-safe slug derived from this workspace's `name`.
    pub fn slug(&self) -> String {
        let mut slug = String::new();
        for ch in self.name.chars() {
            if ch.is_ascii_alphanumeric() {
                slug.push(ch.to_ascii_lowercase());
            } else if (ch == '-' || ch == '_' || ch.is_whitespace())
                && !slug.ends_with('-')
                && !slug.is_empty()
            {
                slug.push('-');
            }
        }
        let trimmed = slug.trim_matches('-');
        if trimmed.is_empty() {
            "workspace".to_string()
        } else {
            trimmed.to_string()
        }
    }

    /// Parses and validates a workspace configuration from TOML text.
    pub fn from_toml_str(input: &str) -> Result<Self, ConfigError> {
        let config: Self = toml::from_str(input)?;
        config.validate()?;
        Ok(config)
    }

    /// Validates and serializes this workspace configuration to pretty TOML.
    pub fn to_toml_string(&self) -> Result<String, ConfigError> {
        self.validate()?;
        Ok(toml::to_string_pretty(self)?)
    }

    pub fn load_from_path(path: impl AsRef<Path>) -> Result<Self, ConfigError> {
        let path = path.as_ref();
        let text = fs::read_to_string(path).map_err(|source| ConfigError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        Self::from_toml_str(&text)
    }

    pub fn save_to_path(&self, path: impl AsRef<Path>) -> Result<(), ConfigError> {
        let path = path.as_ref();
        let toml_text = self.to_toml_string()?;
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent).map_err(|source| ConfigError::Io {
                path: parent.to_path_buf(),
                source,
            })?;
        }
        fs::write(path, toml_text).map_err(|source| ConfigError::Io {
            path: path.to_path_buf(),
            source,
        })
    }

    pub fn validate(&self) -> Result<(), ConfigError> {
        let mut group_ids = HashSet::new();
        for group in &self.groups {
            let raw = group.id.as_str().trim();
            if raw.is_empty() {
                return Err(ConfigError::Validation(
                    "group id must not be empty".to_string(),
                ));
            }
            if !group_ids.insert(group.id.clone()) {
                return Err(ConfigError::Validation(format!(
                    "duplicate group id `{}`",
                    group.id
                )));
            }
        }
        let mut service_ids = HashSet::new();
        for service in &self.services {
            let raw = service.id.as_str().trim();
            if raw.is_empty() {
                return Err(ConfigError::Validation(
                    "service id must not be empty".to_string(),
                ));
            }
            if !service_ids.insert(service.id.clone()) {
                return Err(ConfigError::Validation(format!(
                    "duplicate service id `{}`",
                    service.id
                )));
            }
        }
        Ok(())
    }

    pub fn with_taskbar(mut self, taskbar: TaskbarSettings) -> Self {
        self.taskbar = taskbar;
        self
    }

    pub fn with_group(mut self, group: ServiceGroup) -> Self {
        self.groups.push(group);
        self
    }

    pub fn with_service(mut self, service: ServiceSpec) -> Self {
        self.services.push(service);
        self
    }
}

/// Logical folder or stack grouping related services in the UI and taskbar.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceGroup {
    pub id: GroupId,
    pub name: String,
    #[serde(default)]
    pub pin_to_taskbar: bool,
    #[serde(default)]
    pub collapse_by_default: bool,
}

impl ServiceGroup {
    /// Creates a new service group with the given ID and display name.
    pub fn new(id: impl Into<GroupId>, name: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            pin_to_taskbar: false,
            collapse_by_default: false,
        }
    }

    pub fn with_pin_to_taskbar(mut self, pin: bool) -> Self {
        self.pin_to_taskbar = pin;
        self
    }

    pub fn with_collapse_by_default(mut self, collapse: bool) -> Self {
        self.collapse_by_default = collapse;
        self
    }
}

#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchedPort {
    pub name: String,
    pub port: u16,
}

impl WatchedPort {
    /// Creates a watched port entry.
    pub fn new(name: impl Into<String>, port: u16) -> Self {
        Self {
            name: name.into(),
            port,
        }
    }
}

/// How DevDock launches or observes a service.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServiceMode {
    /// DevDock spawns the command directly in a Job Object and captures stdout/stderr.
    #[default]
    Managed,
    /// DevDock wraps an external launcher script, watches ports, and tails its log folder.
    Bundle,
    /// DevDock never spawns this service; it only probes an already-running port or URL.
    MonitorOnly,
}
impl ServiceMode {
    /// Sentence-case label suitable for badges and form pickers.
    pub fn label(self) -> &'static str {
        match self {
            Self::Managed => "Managed",
            Self::Bundle => "Bundle",
            Self::MonitorOnly => "Monitor only",
        }
    }
}
/// Strategy used to verify whether a running service is healthy.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum HealthProbe {
    TcpPort {
        port: u16,
    },
    Http {
        url: String,
        #[serde(default = "default_ok_status")]
        expected_status: u16,
    },
    StdoutRegex {
        pattern: String,
    },
    ProcessAlive,
}
fn default_ok_status() -> u16 {
    200
}
/// Strategy used to discover a clickable/copyable local or tunnel URL for a service.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum UrlSource {
    Static {
        url: String,
    },
    StdoutRegex {
        pattern: String,
    },
    NgrokApi {
        #[serde(default = "default_ngrok_api_url")]
        api_url: String,
    },
}
fn default_ngrok_api_url() -> String {
    "http://127.0.0.1:4040/api/tunnels".to_string()
}
/// Execution target behind a custom quick-action button.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum QuickActionKind {
    Stdin { input: String },
    Shell { command: String, args: Vec<String> },
    OpenUrl { url: String },
}
/// User-configured shortcut button displayed for a service (e.g., reload, flush cache, open docs).
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuickAction {
    pub label: String,
    pub kind: QuickActionKind,
}
impl QuickAction {
    /// Creates a new quick action with a label and execution kind.
    pub fn new(label: impl Into<String>, kind: QuickActionKind) -> Self {
        Self {
            label: label.into(),
            kind,
        }
    }
}
/// Per-service taskbar strip pinning configuration.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TaskbarPinConfig {
    pub pinned: bool,
    pub short_label: Option<String>,
    pub metric: TaskbarMetricKind,
    pub middle_click: PillMiddleClickAction,
}
impl Default for TaskbarPinConfig {
    fn default() -> Self {
        Self {
            pinned: false,
            short_label: None,
            metric: TaskbarMetricKind::Auto,
            middle_click: PillMiddleClickAction::CopyUrl,
        }
    }
}
impl TaskbarPinConfig {
    /// Pins this service to the taskbar strip using a concise display label.
    pub fn pinned(short_label: impl Into<String>) -> Self {
        Self {
            pinned: true,
            short_label: Some(short_label.into()),
            metric: TaskbarMetricKind::Auto,
            middle_click: PillMiddleClickAction::CopyUrl,
        }
    }
    /// Sets which metric the pinned taskbar pill emphasizes.
    pub fn with_metric(mut self, metric: TaskbarMetricKind) -> Self {
        self.metric = metric;
        self
    }
    /// Sets the action triggered on middle-click.
    pub fn with_middle_click(mut self, action: PillMiddleClickAction) -> Self {
        self.middle_click = action;
        self
    }
}
/// Universal specification for any managed process, launcher bundle, or external monitor.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ServiceSpec {
    pub id: ServiceId,
    pub name: String,
    pub group: Option<GroupId>,
    pub mode: ServiceMode,
    pub command: String,
    pub args: Vec<String>,
    pub cwd: Option<PathBuf>,
    pub env: BTreeMap<String, String>,
    pub ports: Vec<u16>,
    pub watched_ports: Vec<WatchedPort>,
    pub depends_on: Vec<ServiceId>,
    pub log_dir: Option<PathBuf>,
    pub health_check: Option<HealthProbe>,
    pub url_source: Option<UrlSource>,
    pub quick_actions: Vec<QuickAction>,
    pub taskbar: TaskbarPinConfig,
    pub auto_start: bool,
    pub restart_on_crash: bool,
}
impl Default for ServiceSpec {
    fn default() -> Self {
        Self {
            id: ServiceId::new(""),
            name: String::new(),
            group: None,
            mode: ServiceMode::Managed,
            command: String::new(),
            args: Vec::new(),
            cwd: None,
            env: BTreeMap::new(),
            ports: Vec::new(),
            watched_ports: Vec::new(),
            depends_on: Vec::new(),
            log_dir: None,
            health_check: None,
            url_source: None,
            quick_actions: Vec::new(),
            taskbar: TaskbarPinConfig::default(),
            auto_start: false,
            restart_on_crash: false,
        }
    }
}
impl ServiceSpec {
    /// Creates a new service definition with sensible defaults.
    pub fn new(id: impl Into<ServiceId>, name: impl Into<String>, mode: ServiceMode) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            mode,
            ..Self::default()
        }
    }
    /// Assigns this service to a group.
    pub fn with_group(mut self, group: impl Into<GroupId>) -> Self {
        self.group = Some(group.into());
        self
    }
    /// Sets the executable command and argument list.
    pub fn with_command(mut self, command: impl Into<String>, args: Vec<String>) -> Self {
        self.command = command.into();
        self.args = args;
        self
    }
    /// Sets the working directory used when spawning.
    pub fn with_cwd(mut self, cwd: impl Into<PathBuf>) -> Self {
        self.cwd = Some(cwd.into());
        self
    }
    /// Inserts or overrides one environment variable.
    pub fn with_env(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.env.insert(key.into(), value.into());
        self
    }
    /// Appends a primary listening port for this service.
    pub fn with_port(mut self, port: u16) -> Self {
        self.ports.push(port);
        self
    }
    /// Sets named sub-service ports watched for a `Bundle` script.
    pub fn with_watched_ports(mut self, watched: Vec<WatchedPort>) -> Self {
        self.watched_ports = watched;
        self
    }
    /// Sets prerequisite service IDs that must start before this service.
    pub fn with_depends_on(mut self, deps: Vec<ServiceId>) -> Self {
        self.depends_on = deps;
        self
    }
    /// Sets an external directory whose `.log` / `.txt` files will be tailed.
    pub fn with_log_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.log_dir = Some(dir.into());
        self
    }
    /// Sets the active health check probe.
    pub fn with_health_check(mut self, probe: HealthProbe) -> Self {
        self.health_check = Some(probe);
        self
    }
    /// Sets how DevDock discovers an HTTP/HTTPS URL for this service.
    pub fn with_url_source(mut self, source: UrlSource) -> Self {
        self.url_source = Some(source);
        self
    }
    /// Appends one custom quick action.
    pub fn with_quick_action(mut self, action: QuickAction) -> Self {
        self.quick_actions.push(action);
        self
    }
    /// Configures taskbar pinning for this service.
    pub fn with_taskbar(mut self, taskbar: TaskbarPinConfig) -> Self {
        self.taskbar = taskbar;
        self
    }
    /// Enables or disables automatic launch with the workspace.
    pub fn with_auto_start(mut self, auto_start: bool) -> Self {
        self.auto_start = auto_start;
        self
    }
    /// Enables or disables crash restart policy metadata.
    pub fn with_restart_on_crash(mut self, restart: bool) -> Self {
        self.restart_on_crash = restart;
        self
    }
    /// Returns the preferred short taskbar label or falls back to the service name.
    pub fn resolved_taskbar_label(&self) -> &str {
        self.taskbar
            .short_label
            .as_deref()
            .filter(|label| !label.is_empty())
            .unwrap_or(&self.name)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn toml_round_trip_preserves_all_three_service_modes() {
        let managed = ServiceSpec::new("api", "Backend API", ServiceMode::Managed)
            .with_group("backend")
            .with_command("dotnet", vec!["run".into()])
            .with_cwd("./api")
            .with_env("ASPNETCORE_ENVIRONMENT", "Development")
            .with_port(5000)
            .with_health_check(HealthProbe::Http {
                url: "http://127.0.0.1:5000/health".into(),
                expected_status: 200,
            })
            .with_url_source(UrlSource::Static {
                url: "http://127.0.0.1:5000/swagger".into(),
            })
            .with_quick_action(QuickAction::new(
                "Open Swagger",
                QuickActionKind::OpenUrl {
                    url: "http://127.0.0.1:5000/swagger".into(),
                },
            ))
            .with_taskbar(TaskbarPinConfig::pinned("API").with_metric(TaskbarMetricKind::Port))
            .with_auto_start(true);
        let bundle = ServiceSpec::new("stack", "Service Bundle", ServiceMode::Bundle)
            .with_group("backend")
            .with_command("cmd", vec!["/C".into(), "launch.bat".into()])
            .with_watched_ports(vec![
                WatchedPort::new("Auth gRPC", 7001),
                WatchedPort::new("Orders gRPC", 7002),
            ])
            .with_log_dir("./logs")
            .with_quick_action(QuickAction::new(
                "Stop stack",
                QuickActionKind::Stdin { input: "\n".into() },
            ));
        let monitor = ServiceSpec::new("postgres", "PostgreSQL", ServiceMode::MonitorOnly)
            .with_port(5432)
            .with_health_check(HealthProbe::TcpPort { port: 5432 })
            .with_taskbar(TaskbarPinConfig::pinned("DB").with_metric(TaskbarMetricKind::Port));
        let original = WorkspaceConfig::new("Demo Stack")
            .with_group(ServiceGroup::new("backend", "Backend").with_pin_to_taskbar(true))
            .with_service(monitor)
            .with_service(managed)
            .with_service(bundle);
        let encoded = original.to_toml_string().expect("serialize workspace");
        let decoded = WorkspaceConfig::from_toml_str(&encoded).expect("parse workspace");
        assert_eq!(original, decoded);
    }
    #[test]
    fn duplicate_service_id_fails_validation() {
        let config = WorkspaceConfig::new("Invalid")
            .with_service(ServiceSpec::new("dup", "One", ServiceMode::MonitorOnly))
            .with_service(ServiceSpec::new("dup", "Two", ServiceMode::MonitorOnly));
        let err = config.validate().expect_err("duplicate id must fail");
        assert!(matches!(err, ConfigError::Validation(_)));
    }
}
