use gpui_kit::{App, KeyBinding, Menu, MenuItem, actions};

actions!(
    devdock,
    [
        QuitApp,
        HideWindow,
        HideFlyout,
        CycleTheme,
        NewService,
        DiscoverServices,
        StartAllServices,
        StopAllServices,
        FocusLogsSearch
    ]
);

/// Global key context for DevDock's main shell window.
pub const SHELL_KEY_CONTEXT: &str = "DevDockShell";

/// Key context for the compact anchored taskbar flyout window.
pub const FLYOUT_KEY_CONTEXT: &str = "DevDockFlyout";

/// Registers keyboard shortcuts before building native application menus.
pub fn bind_keys_and_menus(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("ctrl-q", QuitApp, None),
        KeyBinding::new("ctrl-w", HideWindow, Some(SHELL_KEY_CONTEXT)),
        KeyBinding::new("ctrl-n", NewService, Some(SHELL_KEY_CONTEXT)),
        KeyBinding::new("ctrl-shift-d", DiscoverServices, Some(SHELL_KEY_CONTEXT)),
        KeyBinding::new("ctrl-shift-s", StartAllServices, Some(SHELL_KEY_CONTEXT)),
        KeyBinding::new("ctrl-shift-x", StopAllServices, Some(SHELL_KEY_CONTEXT)),
        KeyBinding::new("ctrl-shift-t", CycleTheme, Some(SHELL_KEY_CONTEXT)),
        KeyBinding::new("ctrl-l", FocusLogsSearch, Some(SHELL_KEY_CONTEXT)),
        KeyBinding::new("escape", HideFlyout, Some(FLYOUT_KEY_CONTEXT)),
    ]);

    cx.set_menus(vec![
        Menu::new("DevDock").items([
            MenuItem::action("Hide to taskbar", HideWindow),
            MenuItem::separator(),
            MenuItem::action("Quit DevDock", QuitApp),
        ]),
        Menu::new("Services").items([
            MenuItem::action("Add service…", NewService),
            MenuItem::action("Discover running…", DiscoverServices),
            MenuItem::separator(),
            MenuItem::action("Start all", StartAllServices),
            MenuItem::action("Stop all", StopAllServices),
        ]),
    ]);
}
