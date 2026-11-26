//! Application shell crate for DevDock.

pub mod actions;
pub mod shell_view;

pub use actions::{
    CycleTheme, DiscoverServices, FLYOUT_KEY_CONTEXT, FocusLogsSearch, HideFlyout, HideWindow,
    NewService, QuitApp, SHELL_KEY_CONTEXT, StartAllServices, StopAllServices, bind_keys_and_menus,
};
pub use shell_view::{NavSection, ShellView};
