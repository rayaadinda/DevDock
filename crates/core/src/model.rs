use std::fmt;

use serde::{Deserialize, Serialize};

/// Stable domain identifier for a configured or discovered service.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ServiceId(String);

impl ServiceId {
    /// Creates a new `ServiceId` from any string-like value.
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    /// Returns the underlying string slice.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ServiceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<&str> for ServiceId {
    fn from(value: &str) -> Self {
        Self::new(value)
    }
}

impl From<String> for ServiceId {
    fn from(value: String) -> Self {
        Self::new(value)
    }
}

/// Stable domain identifier for a logical group of services.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct GroupId(String);

impl GroupId {
    /// Creates a new `GroupId` from any string-like value.
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    /// Returns the underlying string slice.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for GroupId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<&str> for GroupId {
    fn from(value: &str) -> Self {
        Self::new(value)
    }
}

impl From<String> for GroupId {
    fn from(value: String) -> Self {
        Self::new(value)
    }
}

/// Application theme preference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ThemePreference {
    /// Follow the Windows desktop appearance automatically.
    #[default]
    System,
    Light,
    Dark,
}

impl ThemePreference {
    /// Human-readable sentence-case label.
    pub fn label(self) -> &'static str {
        match self {
            Self::System => "System",
            Self::Light => "Light",
            Self::Dark => "Dark",
        }
    }

    /// Cycles System -> Light -> Dark -> System.
    pub fn next(self) -> Self {
        match self {
            Self::System => Self::Light,
            Self::Light => Self::Dark,
            Self::Dark => Self::System,
        }
    }
}

/// Runtime health status of a managed, bundled, or external service.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ServiceHealth {
    #[default]
    Stopped,
    Starting,
    Up,
    External,
    Unhealthy,
    Crashed,
}

impl ServiceHealth {
    /// Explicit human-readable status word so color never acts alone.
    pub fn label(self) -> &'static str {
        match self {
            Self::Stopped => "Stopped",
            Self::Starting => "Starting",
            Self::Up => "Up",
            Self::External => "External",
            Self::Unhealthy => "Unhealthy",
            Self::Crashed => "Crashed",
        }
    }

    /// Whether the service is considered operational.
    pub fn is_active(self) -> bool {
        matches!(self, Self::Up | Self::External)
    }

    /// Severity rank for aggregating group or global status (higher = worse).
    pub fn severity_rank(self) -> u8 {
        match self {
            Self::Stopped => 0,
            Self::Up | Self::External => 1,
            Self::Starting => 2,
            Self::Unhealthy => 3,
            Self::Crashed => 4,
        }
    }
}

/// Visual formatting preset for the Windows 11 live taskbar strip.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum TaskbarDisplayStyle {
    /// Preset 1 (default): Status dot + short label + key metric (`API 15/15`).
    #[default]
    LabelAndMetric,
    /// Preset 2: Compact glyph/tag + single metric (`[S] 15/15`).
    IconAndValue,
    /// Preset 3: Single aggregate summary pill (`17/17 · 1.2G`).
    SingleSummary,
}

impl TaskbarDisplayStyle {
    /// Human-readable label for Settings and context menus.
    pub fn label(self) -> &'static str {
        match self {
            Self::LabelAndMetric => "Preset 1: Label and metric",
            Self::IconAndValue => "Preset 2: Compact value",
            Self::SingleSummary => "Preset 3: Single summary",
        }
    }
}

/// Which metric a pinned taskbar pill emphasizes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum TaskbarMetricKind {
    /// Smart automatic selection: count -> latency -> port -> memory -> cpu.
    #[default]
    Auto,
    Count,
    Port,
    Memory,
    Cpu,
    Latency,
    StatusOnly,
}

/// Action triggered on middle-clicking a pinned taskbar pill.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum PillMiddleClickAction {
    #[default]
    CopyUrl,
    OpenUrl,
    Restart,
    ToggleStartStop,
    None,
}
