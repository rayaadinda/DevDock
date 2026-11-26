use crate::config::{
    HealthProbe, QuickAction, QuickActionKind, ServiceMode, ServiceSpec, TaskbarPinConfig,
    UrlSource, WatchedPort,
};
use crate::model::TaskbarMetricKind;

/// Stack-agnostic starter templates offered in the "Add from template..." workflow.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ServiceTemplateKind {
    DotnetRun,
    NodeDevServer,
    MetroBundler,
    NgrokTunnel,
    PythonUvicorn,
    CargoRun,
    DockerCompose,
    CustomScriptBundle,
    ExternalMonitor,
}

impl ServiceTemplateKind {
    /// Returns every built-in starter template in recommended display order.
    pub fn all() -> &'static [Self] {
        &[
            Self::DotnetRun,
            Self::NodeDevServer,
            Self::MetroBundler,
            Self::NgrokTunnel,
            Self::PythonUvicorn,
            Self::CargoRun,
            Self::DockerCompose,
            Self::CustomScriptBundle,
            Self::ExternalMonitor,
        ]
    }

    /// Concise display name for template lists.
    pub fn label(self) -> &'static str {
        match self {
            Self::DotnetRun => ".NET API (`dotnet run`)",
            Self::NodeDevServer => "Node dev server (`npm run dev`)",
            Self::MetroBundler => "React Native Metro bundler",
            Self::NgrokTunnel => "ngrok HTTP tunnel",
            Self::PythonUvicorn => "Python FastAPI / Uvicorn",
            Self::CargoRun => "Rust (`cargo run`)",
            Self::DockerCompose => "Docker Compose stack",
            Self::CustomScriptBundle => "Custom launcher script (Bundle)",
            Self::ExternalMonitor => "External TCP port monitor",
        }
    }

    /// Short description explaining what the template pre-populates.
    pub fn description(self) -> &'static str {
        match self {
            Self::DotnetRun => "Managed .NET service with HTTP health probe and Swagger URL.",
            Self::NodeDevServer => "Managed Node/Vite dev script with stdout URL detection.",
            Self::MetroBundler => "Managed Metro server on :8081 with reload (`r`) quick action.",
            Self::NgrokTunnel => "Managed ngrok tunnel reading forwarding URL from :4040 API.",
            Self::PythonUvicorn => "Managed Uvicorn server on :8000 with HTTP /health check.",
            Self::CargoRun => "Managed Rust binary with CPU/memory telemetry pinning.",
            Self::DockerCompose => "Managed `docker compose up` service group.",
            Self::CustomScriptBundle => {
                "Wraps an existing .bat/.ps1 script and tails a log folder."
            }
            Self::ExternalMonitor => "Monitors an already-running local database or IDE process.",
        }
    }

    /// Builds a ready-to-customize `ServiceSpec` from this template.
    pub fn build(self, id: impl Into<String>, custom_name: Option<&str>) -> ServiceSpec {
        let id = id.into();
        let display_name = |default_name: &str| {
            custom_name
                .filter(|name| !name.trim().is_empty())
                .unwrap_or(default_name)
                .to_string()
        };

        match self {
            Self::DotnetRun => ServiceSpec::new(id, display_name(".NET API"), ServiceMode::Managed)
                .with_command("dotnet", vec!["run".into()])
                .with_port(5000)
                .with_health_check(HealthProbe::Http {
                    url: "http://127.0.0.1:5000/health".into(),
                    expected_status: 200,
                })
                .with_url_source(UrlSource::Static {
                    url: "http://127.0.0.1:5000/swagger".into(),
                })
                .with_taskbar(TaskbarPinConfig::pinned("API").with_metric(TaskbarMetricKind::Port)),

            Self::NodeDevServer => {
                ServiceSpec::new(id, display_name("Web App"), ServiceMode::Managed)
                    .with_command("npm", vec!["run".into(), "dev".into()])
                    .with_port(5173)
                    .with_health_check(HealthProbe::TcpPort { port: 5173 })
                    .with_url_source(UrlSource::StdoutRegex {
                        pattern: r"https?://localhost:\d+".into(),
                    })
                    .with_taskbar(
                        TaskbarPinConfig::pinned("Web").with_metric(TaskbarMetricKind::Port),
                    )
            }

            Self::MetroBundler => {
                ServiceSpec::new(id, display_name("Metro Bundler"), ServiceMode::Managed)
                    .with_command("npx", vec!["react-native".into(), "start".into()])
                    .with_port(8081)
                    .with_health_check(HealthProbe::TcpPort { port: 8081 })
                    .with_quick_action(QuickAction::new(
                        "Reload (r)",
                        QuickActionKind::Stdin {
                            input: "r\n".into(),
                        },
                    ))
                    .with_quick_action(QuickAction::new(
                        "Dev menu (d)",
                        QuickActionKind::Stdin {
                            input: "d\n".into(),
                        },
                    ))
                    .with_taskbar(
                        TaskbarPinConfig::pinned("Metro").with_metric(TaskbarMetricKind::Port),
                    )
            }

            Self::NgrokTunnel => {
                ServiceSpec::new(id, display_name("ngrok Tunnel"), ServiceMode::Managed)
                    .with_command("ngrok", vec!["http".into(), "8080".into()])
                    .with_port(4040)
                    .with_health_check(HealthProbe::Http {
                        url: "http://127.0.0.1:4040/api/tunnels".into(),
                        expected_status: 200,
                    })
                    .with_url_source(UrlSource::NgrokApi {
                        api_url: "http://127.0.0.1:4040/api/tunnels".into(),
                    })
                    .with_taskbar(
                        TaskbarPinConfig::pinned("Tunnel").with_metric(TaskbarMetricKind::Latency),
                    )
            }

            Self::PythonUvicorn => {
                ServiceSpec::new(id, display_name("FastAPI Service"), ServiceMode::Managed)
                    .with_command(
                        "uvicorn",
                        vec![
                            "main:app".into(),
                            "--reload".into(),
                            "--port".into(),
                            "8000".into(),
                        ],
                    )
                    .with_port(8000)
                    .with_health_check(HealthProbe::Http {
                        url: "http://127.0.0.1:8000/health".into(),
                        expected_status: 200,
                    })
                    .with_taskbar(
                        TaskbarPinConfig::pinned("FastAPI").with_metric(TaskbarMetricKind::Port),
                    )
            }

            Self::CargoRun => {
                ServiceSpec::new(id, display_name("Rust Service"), ServiceMode::Managed)
                    .with_command("cargo", vec!["run".into()])
                    .with_health_check(HealthProbe::ProcessAlive)
                    .with_taskbar(
                        TaskbarPinConfig::pinned("Rust").with_metric(TaskbarMetricKind::Memory),
                    )
            }

            Self::DockerCompose => {
                ServiceSpec::new(id, display_name("Docker Compose"), ServiceMode::Managed)
                    .with_command("docker", vec!["compose".into(), "up".into()])
                    .with_quick_action(QuickAction::new(
                        "Compose ps",
                        QuickActionKind::Shell {
                            command: "docker".into(),
                            args: vec!["compose".into(), "ps".into()],
                        },
                    ))
                    .with_taskbar(
                        TaskbarPinConfig::pinned("Docker").with_metric(TaskbarMetricKind::Cpu),
                    )
            }

            Self::CustomScriptBundle => {
                ServiceSpec::new(id, display_name("Launcher Bundle"), ServiceMode::Bundle)
                    .with_command("cmd", vec!["/C".into(), "start-services.bat".into()])
                    .with_watched_ports(vec![
                        WatchedPort::new("Service A", 7001),
                        WatchedPort::new("Service B", 7002),
                    ])
                    .with_log_dir("./logs")
                    .with_taskbar(
                        TaskbarPinConfig::pinned("Stack").with_metric(TaskbarMetricKind::Count),
                    )
            }

            Self::ExternalMonitor => {
                ServiceSpec::new(id, display_name("PostgreSQL"), ServiceMode::MonitorOnly)
                    .with_port(5432)
                    .with_health_check(HealthProbe::TcpPort { port: 5432 })
                    .with_taskbar(
                        TaskbarPinConfig::pinned("DB").with_metric(TaskbarMetricKind::Port),
                    )
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::WorkspaceConfig;

    #[test]
    fn every_template_round_trips_through_toml() {
        let mut config = WorkspaceConfig::new("Template Smoke");
        for (idx, kind) in ServiceTemplateKind::all().iter().enumerate() {
            let spec = kind.build(format!("svc-{idx}"), None);
            assert!(!kind.label().is_empty());
            assert!(!kind.description().is_empty());
            config.services.push(spec);
        }

        let toml_text = config.to_toml_string().expect("serialize templates");
        let parsed = WorkspaceConfig::from_toml_str(&toml_text).expect("parse templates");
        assert_eq!(config, parsed);
    }
}
