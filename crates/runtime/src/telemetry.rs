use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use devdock_core::{
    RuntimeSnapshot, ServiceHealth, ServiceId, ServiceMode, ServiceSpec, ServiceTelemetry,
    UrlSource, WorkspaceConfig,
};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};

use crate::health::run_health_probe;
use crate::ports::list_listening_tcp_ports;
use crate::url_extract::query_ngrok_api;

/// Shared stdout-derived probe flags updated asynchronously from log stream readers.
#[derive(Clone, Debug, Default)]
pub struct StreamProbeState {
    pub discovered_url: Option<String>,
    pub health_matched: bool,
}

/// Samples CPU, RAM, TCP port ownership, health checks, and live URLs for a workspace.
pub struct TelemetryCollector {
    sys: Option<System>,
    http: reqwest::Client,
    up_since: HashMap<ServiceId, Instant>,
}

impl Default for TelemetryCollector {
    fn default() -> Self {
        Self::new()
    }
}

impl TelemetryCollector {
    /// Creates a reusable collector retaining `sysinfo` state across 2-second ticks.
    pub fn new() -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_millis(1200))
            .danger_accept_invalid_certs(true)
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());

        Self {
            sys: System::new().ok(),
            http,
            up_since: HashMap::new(),
        }
    }

    /// Samples all configured services in `config` once and returns a workspace snapshot.
    pub async fn sample_workspace(
        &mut self,
        config: &WorkspaceConfig,
        managed_states: &HashMap<ServiceId, (Option<u32>, ServiceHealth)>,
        stream_states: &HashMap<ServiceId, StreamProbeState>,
    ) -> RuntimeSnapshot {
        let listeners = list_listening_tcp_ports();
        let mut pids_by_port: HashMap<u16, Vec<u32>> = HashMap::new();
        let mut ports_by_pid: HashMap<u32, Vec<u16>> = HashMap::new();
        for entry in &listeners {
            let pid_list = pids_by_port.entry(entry.port).or_default();
            if !pid_list.contains(&entry.pid) {
                pid_list.push(entry.pid);
            }
            let port_list = ports_by_pid.entry(entry.pid).or_default();
            if !port_list.contains(&entry.port) {
                port_list.push(entry.port);
            }
        }

        let target_pids = collect_relevant_pids(config, managed_states, &pids_by_port);
        if let Some(sys) = &mut self.sys
            && !target_pids.is_empty()
        {
            let sys_pids: Vec<Pid> = target_pids.iter().copied().map(Pid::from_u32).collect();
            let kind = ProcessRefreshKind::nothing().with_memory().with_cpu();
            sys.refresh_processes_specifics(ProcessesToUpdate::Some(&sys_pids), true, kind);
        }

        let mut results = Vec::with_capacity(config.services.len());
        for spec in &config.services {
            let tel = self
                .sample_single_service(
                    spec,
                    managed_states.get(&spec.id).copied(),
                    stream_states.get(&spec.id),
                    &pids_by_port,
                    &ports_by_pid,
                )
                .await;
            results.push(tel);
        }

        // Remove stale uptime entries for deleted services.
        let active_ids: HashSet<&ServiceId> = config.services.iter().map(|s| &s.id).collect();
        self.up_since.retain(|id, _| active_ids.contains(id));

        RuntimeSnapshot::new(results)
    }

    async fn sample_single_service(
        &mut self,
        spec: &ServiceSpec,
        managed: Option<(Option<u32>, ServiceHealth)>,
        stream_state: Option<&StreamProbeState>,
        pids_by_port: &HashMap<u16, Vec<u32>>,
        ports_by_pid: &HashMap<u32, Vec<u16>>,
    ) -> ServiceTelemetry {
        let configured_ports = configured_port_set(spec);
        let mut active_ports: Vec<u16> = configured_ports
            .iter()
            .copied()
            .filter(|port| pids_by_port.contains_key(port))
            .collect();

        let (managed_pid, managed_health) = managed.unwrap_or((None, ServiceHealth::Stopped));
        let is_managed_running = matches!(
            managed_health,
            ServiceHealth::Starting | ServiceHealth::Up | ServiceHealth::Unhealthy
        );

        let mut related_pids = HashSet::new();
        if let Some(pid) = managed_pid {
            related_pids.insert(pid);
            if let Some(owned) = ports_by_pid.get(&pid) {
                for &port in owned {
                    if !active_ports.contains(&port) {
                        active_ports.push(port);
                    }
                }
            }
        }
        for &port in &active_ports {
            if let Some(owners) = pids_by_port.get(&port) {
                for &owner_pid in owners {
                    if owner_pid > 4 {
                        related_pids.insert(owner_pid);
                    }
                }
            }
        }
        active_ports.sort_unstable();

        let primary_pid = managed_pid.or_else(|| {
            active_ports
                .iter()
                .find_map(|port| pids_by_port.get(port).and_then(|v| v.first().copied()))
        });

        let (ram_mb, cpu_pct) = self.sum_process_usage(&related_pids);

        let mut health = match spec.mode {
            ServiceMode::MonitorOnly => {
                if !active_ports.is_empty() {
                    ServiceHealth::External
                } else {
                    ServiceHealth::Stopped
                }
            }
            ServiceMode::Managed | ServiceMode::Bundle => {
                if is_managed_running {
                    managed_health
                } else if !active_ports.is_empty() {
                    ServiceHealth::External
                } else if managed_health == ServiceHealth::Crashed {
                    ServiceHealth::Crashed
                } else {
                    ServiceHealth::Stopped
                }
            }
        };

        let mut latency_ms = None;
        if let Some(probe) = &spec.health_check {
            let should_probe = is_managed_running
                || spec.mode == ServiceMode::MonitorOnly
                || health == ServiceHealth::External;
            if should_probe {
                let stdout_matched = stream_state.is_some_and(|st| st.health_matched);
                let outcome =
                    run_health_probe(&self.http, probe, is_managed_running, stdout_matched).await;
                latency_ms = outcome.latency_ms;
                health = if outcome.healthy {
                    if is_managed_running {
                        ServiceHealth::Up
                    } else {
                        ServiceHealth::External
                    }
                } else if is_managed_running {
                    if managed_health == ServiceHealth::Starting {
                        ServiceHealth::Starting
                    } else {
                        ServiceHealth::Unhealthy
                    }
                } else if !active_ports.is_empty() {
                    ServiceHealth::Unhealthy
                } else {
                    health
                };
            }
        }

        let mut discovered_url = None;
        if health.is_active()
            && let Some(source) = &spec.url_source
        {
            match source {
                UrlSource::Static { url } => {
                    if !url.trim().is_empty() {
                        discovered_url = Some(url.clone());
                    }
                }
                UrlSource::StdoutRegex { .. } => {
                    discovered_url = stream_state.and_then(|st| st.discovered_url.clone());
                }
                UrlSource::NgrokApi { api_url } => {
                    if let Some(extracted) = query_ngrok_api(&self.http, api_url).await {
                        discovered_url = Some(extracted.url);
                        if latency_ms.is_none() {
                            latency_ms = extracted.latency_ms;
                        }
                    }
                }
            }
        }

        let uptime_secs = if health.is_active() {
            let started = self
                .up_since
                .entry(spec.id.clone())
                .or_insert_with(Instant::now);
            Some(started.elapsed().as_secs())
        } else {
            self.up_since.remove(&spec.id);
            None
        };

        ServiceTelemetry::stopped(spec.id.clone())
            .with_health(health)
            .with_pid(primary_pid)
            .with_ram_mb(ram_mb)
            .with_cpu_pct(cpu_pct)
            .with_uptime_secs(uptime_secs)
            .with_latency_ms(latency_ms)
            .with_active_ports(active_ports)
            .with_discovered_url(discovered_url)
    }

    fn sum_process_usage(&self, pids: &HashSet<u32>) -> (f32, f32) {
        let Some(sys) = &self.sys else {
            return (0.0, 0.0);
        };
        let mut ram_mb = 0.0f32;
        let mut cpu_pct = 0.0f32;
        for &pid in pids {
            if let Some(proc_info) = sys.process(Pid::from_u32(pid)) {
                ram_mb += proc_info.memory() as f32 / (1024.0 * 1024.0);
                cpu_pct += proc_info.cpu_usage();
            }
        }
        (ram_mb, cpu_pct)
    }
}

fn configured_port_set(spec: &ServiceSpec) -> Vec<u16> {
    let mut ports = spec.ports.clone();
    for watched in &spec.watched_ports {
        if !ports.contains(&watched.port) {
            ports.push(watched.port);
        }
    }
    ports
}

fn collect_relevant_pids(
    config: &WorkspaceConfig,
    managed_states: &HashMap<ServiceId, (Option<u32>, ServiceHealth)>,
    pids_by_port: &HashMap<u16, Vec<u32>>,
) -> Vec<u32> {
    let mut set = HashSet::new();
    for (pid_opt, _) in managed_states.values() {
        if let Some(pid) = pid_opt
            && *pid > 4
        {
            set.insert(*pid);
        }
    }
    for svc in &config.services {
        for port in configured_port_set(svc) {
            if let Some(owners) = pids_by_port.get(&port) {
                for &pid in owners {
                    if pid > 4 {
                        set.insert(pid);
                    }
                }
            }
        }
    }
    set.into_iter().collect()
}
