use std::rc::Rc;

use gpui_kit::component::WindowExt as _;
use gpui_kit::component::button::ButtonVariant;
use gpui_kit::{App, Window};

/// Opens a keyboard-trapped modal confirmation before removing a service definition.
pub fn confirm_remove_service(
    window: &mut Window,
    cx: &mut App,
    service_name: impl Into<String>,
    on_confirm: impl Fn(&mut Window, &mut App) + 'static,
) {
    let name = service_name.into();
    let on_confirm = Rc::new(on_confirm);
    window.open_alert_dialog(cx, move |alert, _, _| {
        let on_confirm = Rc::clone(&on_confirm);
        alert
            .confirm()
            .title(format!("Remove \"{name}\"?"))
            .description("This removes the service from this workspace. Any managed process currently running will be stopped first.")
            .ok_text("Remove")
            .ok_variant(ButtonVariant::Danger)
            .cancel_text("Cancel")
            .on_ok(move |_, window, cx| {
                on_confirm(window, cx);
                true
            })
    });
}

/// Opens a modal confirmation before forcefully terminating an external Windows PID.
pub fn confirm_kill_external_process(
    window: &mut Window,
    cx: &mut App,
    pid: u32,
    port: Option<u16>,
    name: impl Into<String>,
    on_confirm: impl Fn(&mut Window, &mut App) + 'static,
) {
    let name = name.into();
    let on_confirm = Rc::new(on_confirm);
    let title = match port {
        Some(port) => format!("Kill external process PID {pid} on port {port}?"),
        None => format!("Kill external process PID {pid}?"),
    };
    let description = format!(
        "This forcefully terminates \"{name}\" (PID {pid}), which was started outside DevDock. Unsaved state inside that process may be lost."
    );

    window.open_alert_dialog(cx, move |alert, _, _| {
        let on_confirm = Rc::clone(&on_confirm);
        alert
            .confirm()
            .title(title.clone())
            .description(description.clone())
            .ok_text("Kill process")
            .ok_variant(ButtonVariant::Danger)
            .cancel_text("Cancel")
            .on_ok(move |_, window, cx| {
                on_confirm(window, cx);
                true
            })
    });
}
