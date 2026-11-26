//! Virtualized log viewer, stream/search filtering, and generic quick-action bar.

pub mod log_view;

pub use log_view::{LogLevelFilter, LogPanelAction, LogPanelView, filter_log_entries};
