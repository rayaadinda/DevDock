use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::config::{ServiceMode, WorkspaceConfig};
use crate::model::{
    PillMiddleClickAction, ServiceHealth, ServiceId, TaskbarDisplayStyle, TaskbarMetricKind,
};
use crate::runtime_seam::ServiceTelemetry;

/// Persistent configuration for the Windows 11 live taskbar strip.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TaskbarSettings {
    pub display_style: TaskbarDisplayStyle,
    /// Horizontal offset in 96-DPI logical pixels to the left of `TrayNotifyWnd`.
    pub x_offset_px: i32,
    /// Maximum pinned pills shown before folding overflow into a `+N` pill.
    pub max_pills: usize,
    /// Append aggregate RAM pill in Preset 1/2 when active services > 0.
    pub show_total_ram: bool,
    /// Whether the live taskbar strip window is enabled.
    pub strip_enabled: bool,
}

impl Default for TaskbarSettings {
    fn default() -> Self {
        Self {
            display_style: TaskbarDisplayStyle::LabelAndMetric,
            x_offset_px: 12,
            max_pills: 4,
            show_total_ram: false,
            strip_enabled: true,
        }
    }
}

impl TaskbarSettings {
    /// Returns a copy with `display_style` updated.
    pub fn with_display_style(mut self, display_style: TaskbarDisplayStyle) -> Self {
        self.display_style = display_style;
        self
    }

    /// Returns a copy with `x_offset_px` clamped to safe screen bounds.
    pub fn with_x_offset_px(mut self, x_offset_px: i32) -> Self {
        self.x_offset_px = x_offset_px.clamp(0, 1200);
        self
    }

    /// Returns a copy with `max_pills` clamped to `1..=8`.
    pub fn with_max_pills(mut self, max_pills: usize) -> Self {
        self.max_pills = max_pills.clamp(1, 8);
        self
    }

    /// Returns a copy with `show_total_ram` updated.
    pub fn with_show_total_ram(mut self, show_total_ram: bool) -> Self {
        self.show_total_ram = show_total_ram;
        self
    }

    /// Returns a copy with `strip_enabled` updated.
    pub fn with_strip_enabled(mut self, strip_enabled: bool) -> Self {
        self.strip_enabled = strip_enabled;
        self
    }
}

/// Source telemetry for one pinned group or service pill on the taskbar.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskbarPill {
    pub id: String,
    pub label: String,
    pub health: ServiceHealth,
    pub metric_kind: TaskbarMetricKind,
    pub running_count: Option<(usize, usize)>,
    pub port: Option<u16>,
    pub ram_mb: Option<f32>,
    pub cpu_pct: Option<f32>,
    pub latency_ms: Option<u32>,
    pub tooltip: String,
    pub middle_click: PillMiddleClickAction,
}

impl TaskbarPill {
    /// Creates a minimal pinned pill with sensible defaults.
    pub fn new(id: impl Into<String>, label: impl Into<String>, health: ServiceHealth) -> Self {
        let label = label.into();
        let tooltip = format!("{label} — {}", health.label());
        Self {
            id: id.into(),
            label,
            health,
            metric_kind: TaskbarMetricKind::Auto,
            running_count: None,
            port: None,
            ram_mb: None,
            cpu_pct: None,
            latency_ms: None,
            tooltip,
            middle_click: PillMiddleClickAction::CopyUrl,
        }
    }

    pub fn with_metric_kind(mut self, kind: TaskbarMetricKind) -> Self {
        self.metric_kind = kind;
        self
    }

    pub fn with_running_count(mut self, up: usize, total: usize) -> Self {
        self.running_count = Some((up, total));
        self
    }

    pub fn with_port(mut self, port: u16) -> Self {
        self.port = Some(port);
        self
    }

    pub fn with_ram_mb(mut self, ram_mb: f32) -> Self {
        self.ram_mb = Some(ram_mb);
        self
    }

    pub fn with_cpu_pct(mut self, cpu_pct: f32) -> Self {
        self.cpu_pct = Some(cpu_pct);
        self
    }

    pub fn with_latency_ms(mut self, latency_ms: u32) -> Self {
        self.latency_ms = Some(latency_ms);
        self
    }

    pub fn with_tooltip(mut self, tooltip: impl Into<String>) -> Self {
        self.tooltip = tooltip.into();
        self
    }

    pub fn with_middle_click(mut self, action: PillMiddleClickAction) -> Self {
        self.middle_click = action;
        self
    }
}

/// Final text and status presentation of a pill ready to paint on the taskbar.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderedPill {
    pub id: String,
    pub text: String,
    pub health: ServiceHealth,
    pub tooltip: String,
    pub is_overflow: bool,
}

impl RenderedPill {
    pub fn new(
        id: impl Into<String>,
        text: impl Into<String>,
        health: ServiceHealth,
        tooltip: impl Into<String>,
        is_overflow: bool,
    ) -> Self {
        Self {
            id: id.into(),
            text: text.into(),
            health,
            tooltip: tooltip.into(),
            is_overflow,
        }
    }
}

/// Screen-coordinate rectangle for anchoring the compact flyout above a clicked pill.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AnchorRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl AnchorRect {
    pub fn new(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }
}

/// Events emitted by the native Windows 11 taskbar strip and fallback system tray.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TaskbarEvent {
    PillClicked { id: String, anchor: AnchorRect },
    PillMiddleClicked { id: String },
    OffsetChanged { x_offset_px: i32 },
    ToggleDashboard,
    OpenDashboard,
    StartAll,
    StopAll,
    SetDisplayStyle(TaskbarDisplayStyle),
    Quit,
}

/// Formats RAM in megabytes into a compact, readable label (`329M`, `1.2G`).
pub fn format_ram_compact(ram_mb: f32) -> String {
    if !ram_mb.is_finite() || ram_mb <= 0.0 {
        return "0M".to_string();
    }
    if ram_mb >= 1024.0 {
        format!("{:.1}G", ram_mb / 1024.0)
    } else {
        format!("{:.0}M", ram_mb.round())
    }
}

/// Formats the metric suffix for a pinned pill according to its metric kind.
pub fn format_metric(pill: &TaskbarPill) -> Option<String> {
    match pill.metric_kind {
        TaskbarMetricKind::StatusOnly => None,
        TaskbarMetricKind::Count => pill
            .running_count
            .map(|(up, total)| format!("{up}/{total}")),
        TaskbarMetricKind::Port => pill.port.map(|p| format!(":{p}")),
        TaskbarMetricKind::Memory => pill.ram_mb.map(format_ram_compact),
        TaskbarMetricKind::Cpu => pill.cpu_pct.map(|c| format!("{:.0}%", c.max(0.0))),
        TaskbarMetricKind::Latency => pill.latency_ms.map(|ms| format!("{ms}ms")),
        TaskbarMetricKind::Auto => {
            let active = pill.health.is_active();
            pill.running_count
                .map(|(up, total)| format!("{up}/{total}"))
                .or_else(|| {
                    pill.latency_ms
                        .filter(|_| active)
                        .map(|ms| format!("{ms}ms"))
                })
                .or_else(|| pill.port.map(|port| format!(":{port}")))
                .or_else(|| pill.ram_mb.filter(|_| active).map(format_ram_compact))
                .or_else(|| {
                    pill.cpu_pct
                        .filter(|_| active)
                        .map(|cpu| format!("{:.0}%", cpu.max(0.0)))
                })
        }
    }
}

/// Computes the aggregate health across a slice of pills (crashes/unhealthy win over active).
pub fn aggregate_health<'a>(mut iter: impl Iterator<Item = &'a TaskbarPill>) -> ServiceHealth {
    let Some(first) = iter.next() else {
        return ServiceHealth::Stopped;
    };
    let mut worst = first.health;
    for pill in iter {
        if pill.health.severity_rank() > worst.severity_rank() {
            worst = pill.health;
        }
    }
    worst
}

/// Builds the list of taskbar pills to render for the active preset and overflow cap.
pub fn build_rendered_pills(
    pills: &[TaskbarPill],
    settings: &TaskbarSettings,
    total_up: usize,
    total_count: usize,
    total_ram_mb: f32,
) -> Vec<RenderedPill> {
    let overall_health = aggregate_health(pills.iter());

    if settings.display_style == TaskbarDisplayStyle::SingleSummary {
        let text = if total_count == 0 {
            "DevDock 0/0".to_string()
        } else if total_up > 0 && total_ram_mb > 0.0 {
            format!(
                "{total_up}/{total_count} · {}",
                format_ram_compact(total_ram_mb)
            )
        } else {
            format!("{total_up}/{total_count}")
        };
        let tooltip = format_tray_tooltip(total_up, total_count, total_ram_mb, 0);
        return vec![RenderedPill::new(
            "summary",
            text,
            overall_health,
            tooltip,
            false,
        )];
    }

    if pills.is_empty() {
        return vec![RenderedPill::new(
            "idle",
            "DevDock 0/0",
            ServiceHealth::Stopped,
            "DevDock — No services configured",
            false,
        )];
    }

    let max_visible = settings.max_pills.max(1);
    let has_overflow = pills.len() > max_visible;
    let visible_slice = if has_overflow {
        &pills[..max_visible]
    } else {
        pills
    };

    let mut out = Vec::with_capacity(visible_slice.len() + 2);
    for pill in visible_slice {
        let metric = format_metric(pill);
        let text = match settings.display_style {
            TaskbarDisplayStyle::LabelAndMetric => match metric {
                Some(m) => format!("{} {m}", pill.label),
                None => pill.label.clone(),
            },
            TaskbarDisplayStyle::IconAndValue => match metric {
                Some(m) => {
                    let prefix = pill
                        .label
                        .chars()
                        .next()
                        .map(|c| c.to_ascii_uppercase())
                        .unwrap_or('S');
                    format!("{prefix} {m}")
                }
                None => pill.label.clone(),
            },
            TaskbarDisplayStyle::SingleSummary => unreachable!(),
        };

        out.push(RenderedPill::new(
            pill.id.clone(),
            text,
            pill.health,
            pill.tooltip.clone(),
            false,
        ));
    }

    if settings.show_total_ram && total_up > 0 && total_ram_mb > 0.0 {
        out.push(RenderedPill::new(
            "total-ram",
            format_ram_compact(total_ram_mb),
            overall_health,
            format!("Total memory: {:.1} MB", total_ram_mb),
            false,
        ));
    }

    if has_overflow {
        let remaining = &pills[max_visible..];
        let overflow_health = aggregate_health(remaining.iter());
        let overflow_names: Vec<&str> = remaining.iter().map(|p| p.label.as_str()).collect();
        out.push(RenderedPill::new(
            "overflow",
            format!("+{}", remaining.len()),
            overflow_health,
            format!("More pinned items: {}", overflow_names.join(", ")),
            true,
        ));
    }

    out
}

/// Formats a Windows system tray tooltip strictly under Windows' 128 UTF-16 `szTip` limit.
pub fn format_tray_tooltip(
    total_up: usize,
    total_count: usize,
    total_ram_mb: f32,
    active_tunnels: usize,
) -> String {
    let mut parts = vec![format!("DevDock — {total_up}/{total_count} up")];
    if total_up > 0 && total_ram_mb > 0.0 {
        parts.push(format_ram_compact(total_ram_mb));
    }
    if active_tunnels > 0 {
        let word = if active_tunnels == 1 {
            "tunnel"
        } else {
            "tunnels"
        };
        parts.push(format!("{active_tunnels} {word}"));
    }
    let joined = parts.join(" · ");
    // Reserve plenty of headroom under Windows NOTIFYICONDATAW::szTip[128].
    joined.chars().take(120).collect()
}

/// Converts workspace configuration and live telemetry into pinned taskbar pills plus global totals.
pub fn build_taskbar_pills(
    config: &WorkspaceConfig,
    telemetry: &HashMap<ServiceId, ServiceTelemetry>,
) -> (Vec<TaskbarPill>, usize, usize, f32) {
    let mut pills = Vec::new();

    for group in &config.groups {
        if !group.pin_to_taskbar {
            continue;
        }
        let members: Vec<&crate::config::ServiceSpec> = config
            .services
            .iter()
            .filter(|svc| svc.group.as_ref() == Some(&group.id))
            .collect();
        let total = members.len();
        let up = members
            .iter()
            .filter(|svc| telemetry.get(&svc.id).is_some_and(|t| t.health.is_active()))
            .count();
        let group_ram_mb: f32 = members
            .iter()
            .filter_map(|svc| telemetry.get(&svc.id).map(|t| t.ram_mb))
            .sum();

        let mut worst = ServiceHealth::Stopped;
        for svc in &members {
            let health = telemetry
                .get(&svc.id)
                .map_or(ServiceHealth::Stopped, |t| t.health);
            if health.severity_rank() > worst.severity_rank() {
                worst = health;
            }
        }

        let tooltip = if group_ram_mb > 0.0 {
            format!(
                "{} — {up}/{total} up · {}",
                group.name,
                format_ram_compact(group_ram_mb)
            )
        } else {
            format!("{} — {up}/{total} up", group.name)
        };

        pills.push(
            TaskbarPill::new(format!("group:{}", group.id), group.name.clone(), worst)
                .with_metric_kind(TaskbarMetricKind::Count)
                .with_running_count(up, total)
                .with_ram_mb(group_ram_mb)
                .with_tooltip(tooltip),
        );
    }

    for svc in &config.services {
        if !svc.taskbar.pinned {
            continue;
        }
        let tel = telemetry.get(&svc.id);
        let health = tel.map_or(ServiceHealth::Stopped, |t| t.health);
        let primary_port = tel
            .and_then(|t| t.active_ports.first().copied())
            .or_else(|| svc.ports.first().copied());

        let mut pill = TaskbarPill::new(
            format!("service:{}", svc.id),
            svc.resolved_taskbar_label(),
            health,
        )
        .with_metric_kind(svc.taskbar.metric)
        .with_middle_click(svc.taskbar.middle_click);

        if let Some(port) = primary_port {
            pill = pill.with_port(port);
        }
        if svc.mode == ServiceMode::Bundle && !svc.watched_ports.is_empty() {
            let watched_total = svc.watched_ports.len();
            let watched_up = svc
                .watched_ports
                .iter()
                .filter(|wp| tel.is_some_and(|t| t.active_ports.contains(&wp.port)))
                .count();
            pill = pill.with_running_count(watched_up, watched_total);
        }

        let mut tooltip_parts = vec![format!("{} — {}", svc.name, health.label())];
        if let Some(t) = tel {
            if t.ram_mb > 0.0 {
                pill = pill.with_ram_mb(t.ram_mb);
                tooltip_parts.push(format_ram_compact(t.ram_mb));
            }
            pill = pill.with_cpu_pct(t.cpu_pct);
            if let Some(ms) = t.latency_ms {
                pill = pill.with_latency_ms(ms);
                tooltip_parts.push(format!("{ms}ms"));
            }
            if let Some(url) = &t.discovered_url {
                tooltip_parts.push(url.clone());
            }
        }
        pill = pill.with_tooltip(tooltip_parts.join(" · "));
        pills.push(pill);
    }

    let total_count = config.services.len();
    let total_up = config
        .services
        .iter()
        .filter(|svc| telemetry.get(&svc.id).is_some_and(|t| t.health.is_active()))
        .count();
    let total_ram_mb: f32 = telemetry.values().map(|t| t.ram_mb).sum();

    (pills, total_up, total_count, total_ram_mb)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{ServiceGroup, ServiceSpec, TaskbarPinConfig};

    fn sample_pills() -> Vec<TaskbarPill> {
        vec![
            TaskbarPill::new("api", "API", ServiceHealth::Up)
                .with_running_count(15, 15)
                .with_ram_mb(1220.0),
            TaskbarPill::new("metro", "Metro", ServiceHealth::Up).with_port(8081),
            TaskbarPill::new("tunnel", "Tunnel", ServiceHealth::Up)
                .with_latency_ms(23)
                .with_port(4040),
        ]
    }

    #[test]
    fn preset_1_formats_label_and_auto_metrics() {
        let pills = sample_pills();
        let settings = TaskbarSettings::default();
        let rendered = build_rendered_pills(&pills, &settings, 17, 17, 1450.0);
        assert_eq!(rendered.len(), 3);
        assert_eq!(rendered[0].text, "API 15/15");
        assert_eq!(rendered[1].text, "Metro :8081");
        assert_eq!(rendered[2].text, "Tunnel 23ms");
    }

    #[test]
    fn preset_2_formats_compact_prefix_and_value() {
        let pills = sample_pills();
        let settings = TaskbarSettings::default()
            .with_display_style(TaskbarDisplayStyle::IconAndValue)
            .with_show_total_ram(true);
        let rendered = build_rendered_pills(&pills, &settings, 17, 17, 1228.8);
        assert_eq!(rendered.len(), 4);
        assert_eq!(rendered[0].text, "A 15/15");
        assert_eq!(rendered[1].text, "M :8081");
        assert_eq!(rendered[2].text, "T 23ms");
        assert_eq!(rendered[3].text, "1.2G");
    }

    #[test]
    fn preset_3_formats_single_summary_pill() {
        let pills = sample_pills();
        let settings =
            TaskbarSettings::default().with_display_style(TaskbarDisplayStyle::SingleSummary);
        let rendered = build_rendered_pills(&pills, &settings, 17, 17, 1228.8);
        assert_eq!(rendered.len(), 1);
        assert_eq!(rendered[0].text, "17/17 · 1.2G");
        assert_eq!(rendered[0].health, ServiceHealth::Up);
    }

    #[test]
    fn overflow_folds_extra_pills_with_worst_health() {
        let mut pills = sample_pills();
        pills.push(TaskbarPill::new("db", "DB", ServiceHealth::External).with_port(5432));
        pills.push(TaskbarPill::new("worker", "Worker", ServiceHealth::Crashed).with_port(9000));

        let settings = TaskbarSettings::default().with_max_pills(3);
        let rendered = build_rendered_pills(&pills, &settings, 17, 19, 1500.0);
        assert_eq!(rendered.len(), 4);
        assert_eq!(rendered[3].text, "+2");
        assert!(rendered[3].is_overflow);
        assert_eq!(rendered[3].health, ServiceHealth::Crashed);
        assert!(rendered[3].tooltip.contains("DB, Worker"));
    }

    #[test]
    fn empty_pills_yield_idle_pill() {
        let settings = TaskbarSettings::default();
        let rendered = build_rendered_pills(&[], &settings, 0, 0, 0.0);
        assert_eq!(rendered.len(), 1);
        assert_eq!(rendered[0].text, "DevDock 0/0");
        assert_eq!(rendered[0].health, ServiceHealth::Stopped);
    }

    #[test]
    fn stopped_service_hides_stale_latency_and_falls_back_to_port() {
        let pill = TaskbarPill::new("tunnel", "Tunnel", ServiceHealth::Stopped)
            .with_latency_ms(23)
            .with_port(4040);
        assert_eq!(format_metric(&pill).as_deref(), Some(":4040"));
    }

    #[test]
    fn tooltip_respects_windows_limit() {
        let tip = format_tray_tooltip(17, 17, 1220.0, 1);
        assert!(tip.chars().count() <= 120);
        assert!(tip.contains("17/17 up"));
        assert!(tip.contains("1.2G"));
        assert!(tip.contains("1 tunnel"));
    }

    #[test]
    fn build_taskbar_pills_aggregates_groups_and_pinned_services() {
        let config = WorkspaceConfig::new("Demo")
            .with_group(ServiceGroup::new("backend", "API").with_pin_to_taskbar(true))
            .with_service(
                ServiceSpec::new("auth", "Auth", ServiceMode::Managed)
                    .with_group("backend")
                    .with_port(7001),
            )
            .with_service(
                ServiceSpec::new("metro", "Metro", ServiceMode::Managed)
                    .with_port(8081)
                    .with_taskbar(
                        TaskbarPinConfig::pinned("Metro").with_metric(TaskbarMetricKind::Port),
                    ),
            );

        let mut tel = HashMap::new();
        tel.insert(
            ServiceId::from("auth"),
            ServiceTelemetry::stopped("auth")
                .with_health(ServiceHealth::Up)
                .with_ram_mb(120.0),
        );
        tel.insert(
            ServiceId::from("metro"),
            ServiceTelemetry::stopped("metro")
                .with_health(ServiceHealth::Up)
                .with_ram_mb(200.0)
                .with_active_ports(vec![8081]),
        );

        let (pills, up, total, ram) = build_taskbar_pills(&config, &tel);
        assert_eq!(up, 2);
        assert_eq!(total, 2);
        assert!((ram - 320.0).abs() < 0.1);
        assert_eq!(pills.len(), 2);
        assert_eq!(pills[0].id, "group:backend");
        assert_eq!(pills[0].running_count, Some((1, 1)));
        assert_eq!(pills[1].id, "service:metro");
        assert_eq!(pills[1].port, Some(8081));
    }
}
