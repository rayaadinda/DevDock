//! Core domain types, workspace configuration, planning, and pure formatting logic for DevDock.

pub mod config;
pub mod model;
pub mod planner;
pub mod runtime_seam;
pub mod taskbar;
pub mod templates;

pub use config::{
    ConfigError, HealthProbe, QuickAction, QuickActionKind, ServiceGroup, ServiceMode, ServiceSpec,
    TaskbarPinConfig, UrlSource, WatchedPort, WorkspaceConfig,
};
pub use model::{
    GroupId, PillMiddleClickAction, ServiceHealth, ServiceId, TaskbarDisplayStyle,
    TaskbarMetricKind, ThemePreference,
};
pub use planner::{PlanError, plan_startup_order, plan_startup_waves, plan_subset_waves};
pub use runtime_seam::{
    DiscoveredProcess, LogEntry, LogStream, RuntimeCommand, RuntimeEvent, RuntimeSnapshot,
    ServiceTelemetry,
};
pub use taskbar::{
    AnchorRect, RenderedPill, TaskbarEvent, TaskbarPill, TaskbarSettings, build_rendered_pills,
    build_taskbar_pills, format_metric, format_ram_compact, format_tray_tooltip,
};
pub use templates::ServiceTemplateKind;
