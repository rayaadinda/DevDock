use std::cmp::Ordering;
use std::collections::HashMap;

use devdock_core::{
    GroupId, ServiceHealth, ServiceId, ServiceMode, ServiceSpec, ServiceTelemetry, WorkspaceConfig,
};

/// Active column used to sort the main services table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SortColumn {
    #[default]
    Status,
    Name,
    Port,
    Pid,
    Ram,
    Cpu,
    Uptime,
}

/// Sort direction for the services table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SortDirection {
    #[default]
    Ascending,
    Descending,
}

impl SortDirection {
    /// Toggles Ascending <-> Descending.
    pub fn toggled(self) -> Self {
        match self {
            Self::Ascending => Self::Descending,
            Self::Descending => Self::Ascending,
        }
    }
}

/// Sidebar filter limiting which services appear in the main table.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum GroupFilter {
    #[default]
    All,
    Group(GroupId),
    Ungrouped,
}

/// Paired spec + telemetry row model rendered in the service table.
#[non_exhaustive]
#[derive(Clone, Debug)]
pub struct ServiceRowViewModel {
    pub spec: ServiceSpec,
    pub telemetry: ServiceTelemetry,
    pub group_name: Option<String>,
}

impl ServiceRowViewModel {
    /// Creates a table row view model.
    pub fn new(spec: ServiceSpec, telemetry: ServiceTelemetry, group_name: Option<String>) -> Self {
        Self {
            spec,
            telemetry,
            group_name,
        }
    }
}

/// User actions emitted by `render_service_table`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ServiceTableAction {
    Select(ServiceId),
    ToggleStartStop(ServiceId),
    Restart(ServiceId),
    ViewLogs(ServiceId),
    TogglePin(ServiceId),
    Edit(ServiceId),
    CopyUrl(String),
    KillExternal {
        pid: u32,
        port: Option<u16>,
        name: String,
    },
    Remove {
        service_id: ServiceId,
        name: String,
    },
    SortBy(SortColumn),
}

/// Builds row view models from workspace config and the latest telemetry map.
pub fn build_row_view_models(
    config: &WorkspaceConfig,
    telemetry: &HashMap<ServiceId, ServiceTelemetry>,
) -> Vec<ServiceRowViewModel> {
    let group_names: HashMap<&GroupId, &str> = config
        .groups
        .iter()
        .map(|g| (&g.id, g.name.as_str()))
        .collect();

    config
        .services
        .iter()
        .map(|spec| {
            let tel = telemetry
                .get(&spec.id)
                .cloned()
                .unwrap_or_else(|| ServiceTelemetry::stopped(spec.id.clone()));
            let group_name = spec
                .group
                .as_ref()
                .and_then(|gid| group_names.get(gid).map(|name| (*name).to_string()));
            ServiceRowViewModel::new(spec.clone(), tel, group_name)
        })
        .collect()
}

/// Filters rows by sidebar group and search text, then sorts deterministically.
pub fn filter_and_sort_rows(
    mut rows: Vec<ServiceRowViewModel>,
    filter: &GroupFilter,
    search_query: &str,
    sort_col: SortColumn,
    sort_dir: SortDirection,
) -> Vec<ServiceRowViewModel> {
    let needle = search_query.trim().to_ascii_lowercase();

    rows.retain(|row| {
        let group_ok = match filter {
            GroupFilter::All => true,
            GroupFilter::Group(gid) => row.spec.group.as_ref() == Some(gid),
            GroupFilter::Ungrouped => row.spec.group.is_none(),
        };
        if !group_ok {
            return false;
        }
        if needle.is_empty() {
            return true;
        }
        let port_match = row
            .spec
            .ports
            .iter()
            .chain(row.telemetry.active_ports.iter())
            .any(|p| p.to_string().contains(&needle));
        row.spec.name.to_ascii_lowercase().contains(&needle)
            || row.spec.id.as_str().to_ascii_lowercase().contains(&needle)
            || row.spec.command.to_ascii_lowercase().contains(&needle)
            || port_match
    });

    rows.sort_by(|a, b| {
        let ord = match sort_col {
            SortColumn::Status => health_sort_key(a.telemetry.health)
                .cmp(&health_sort_key(b.telemetry.health))
                .then_with(|| {
                    a.spec
                        .name
                        .to_ascii_lowercase()
                        .cmp(&b.spec.name.to_ascii_lowercase())
                }),
            SortColumn::Name => a
                .spec
                .name
                .to_ascii_lowercase()
                .cmp(&b.spec.name.to_ascii_lowercase()),
            SortColumn::Port => primary_port(a).cmp(&primary_port(b)),
            SortColumn::Pid => a
                .telemetry
                .pid
                .unwrap_or(u32::MAX)
                .cmp(&b.telemetry.pid.unwrap_or(u32::MAX)),
            SortColumn::Ram => a
                .telemetry
                .ram_mb
                .partial_cmp(&b.telemetry.ram_mb)
                .unwrap_or(Ordering::Equal),
            SortColumn::Cpu => a
                .telemetry
                .cpu_pct
                .partial_cmp(&b.telemetry.cpu_pct)
                .unwrap_or(Ordering::Equal),
            SortColumn::Uptime => a
                .telemetry
                .uptime_secs
                .unwrap_or(0)
                .cmp(&b.telemetry.uptime_secs.unwrap_or(0)),
        };

        match sort_dir {
            SortDirection::Ascending => ord,
            SortDirection::Descending => ord.reverse(),
        }
    });

    rows
}

fn health_sort_key(health: ServiceHealth) -> u8 {
    match health {
        ServiceHealth::Crashed => 0,
        ServiceHealth::Unhealthy => 1,
        ServiceHealth::Starting => 2,
        ServiceHealth::Up => 3,
        ServiceHealth::External => 4,
        ServiceHealth::Stopped => 5,
    }
}

fn primary_port(row: &ServiceRowViewModel) -> u16 {
    row.telemetry
        .active_ports
        .first()
        .copied()
        .or_else(|| row.spec.ports.first().copied())
        .or_else(|| row.spec.watched_ports.first().map(|w| w.port))
        .unwrap_or(u16::MAX)
}

/// Formats port column concisely (`:8080`, `:7001 +14`, or `—`).
pub fn format_ports(spec: &ServiceSpec, tel: &ServiceTelemetry) -> String {
    let mut ports: Vec<u16> = if !tel.active_ports.is_empty() {
        tel.active_ports.clone()
    } else if !spec.ports.is_empty() {
        spec.ports.clone()
    } else {
        spec.watched_ports.iter().map(|w| w.port).collect()
    };
    ports.sort_unstable();
    ports.dedup();

    match ports.as_slice() {
        [] => "—".to_string(),
        [only] => format!(":{only}"),
        [first, rest @ ..] => format!(":{first} +{}", rest.len()),
    }
}

/// Formats RAM in MB with tabular unit suffix.
pub fn format_ram_mb(ram_mb: f32) -> String {
    if !ram_mb.is_finite() || ram_mb <= 0.0 {
        return "—".to_string();
    }
    if ram_mb >= 1024.0 {
        format!("{:.2} GB", ram_mb / 1024.0)
    } else {
        format!("{:.1} MB", ram_mb)
    }
}

/// Formats CPU percentage cleanly.
pub fn format_cpu_pct(cpu_pct: f32, active: bool) -> String {
    if !active || !cpu_pct.is_finite() {
        return "—".to_string();
    }
    format!("{:.1}%", cpu_pct.max(0.0))
}

/// Formats elapsed uptime seconds into compact duration strings (`42s`, `12m`, `2h 15m`).
pub fn format_uptime(uptime_secs: Option<u64>) -> String {
    let Some(secs) = uptime_secs else {
        return "—".to_string();
    };
    if secs < 60 {
        return format!("{secs}s");
    }
    let mins = secs / 60;
    if mins < 60 {
        return format!("{mins}m");
    }
    let hours = mins / 60;
    let rem_mins = mins % 60;
    format!("{hours}h {rem_mins:02}m")
}

/// Returns whether primary Start/Stop controls should be disabled for this row.
pub fn is_start_stop_disabled(spec: &ServiceSpec, health: ServiceHealth) -> bool {
    health == ServiceHealth::Starting || spec.mode == ServiceMode::MonitorOnly
}

#[cfg(test)]
mod tests {
    use super::*;
    use devdock_core::WatchedPort;

    #[test]
    fn filter_and_sort_orders_crashed_first_and_filters_by_port() {
        let s1 = ServiceSpec::new("api", "Backend API", ServiceMode::Managed).with_port(8080);
        let s2 = ServiceSpec::new("web", "Frontend Web", ServiceMode::Managed).with_port(5173);
        let rows = vec![
            ServiceRowViewModel::new(
                s1,
                ServiceTelemetry::stopped("api").with_health(ServiceHealth::Up),
                None,
            ),
            ServiceRowViewModel::new(
                s2,
                ServiceTelemetry::stopped("web").with_health(ServiceHealth::Crashed),
                None,
            ),
        ];

        let sorted = filter_and_sort_rows(
            rows.clone(),
            &GroupFilter::All,
            "",
            SortColumn::Status,
            SortDirection::Ascending,
        );
        assert_eq!(sorted[0].spec.id.as_str(), "web");

        let by_port = filter_and_sort_rows(
            rows,
            &GroupFilter::All,
            "8080",
            SortColumn::Name,
            SortDirection::Ascending,
        );
        assert_eq!(by_port.len(), 1);
        assert_eq!(by_port[0].spec.id.as_str(), "api");
    }

    #[test]
    fn formatting_helpers_handle_bundles_and_durations() {
        let mut bundle = ServiceSpec::new("grpc", "gRPC Stack", ServiceMode::Bundle);
        bundle.watched_ports = vec![WatchedPort::new("A", 7001), WatchedPort::new("B", 7002)];
        assert_eq!(
            format_ports(&bundle, &ServiceTelemetry::stopped("grpc")),
            ":7001 +1"
        );
        assert_eq!(format_ram_mb(1536.0), "1.50 GB");
        assert_eq!(format_uptime(Some(3665)), "1h 01m");
    }
}
