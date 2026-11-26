//! Services workspace views, telemetry table, starter template editor, and process discovery sheet.

pub mod confirm;
pub mod discover_sheet;
pub mod empty_state;
pub mod service_editor;
pub mod service_table;
pub mod state;

pub use confirm::{confirm_kill_external_process, confirm_remove_service};
pub use discover_sheet::DiscoverSheetView;
pub use empty_state::render_empty_state;
pub use service_editor::ServiceEditorView;
pub use service_table::{ServiceTableActionHandler, ServiceTableProps, render_service_table};
pub use state::{
    GroupFilter, ServiceRowViewModel, ServiceTableAction, SortColumn, SortDirection,
    build_row_view_models, filter_and_sort_rows, format_cpu_pct, format_ports, format_ram_mb,
    format_uptime, is_start_stop_disabled,
};
