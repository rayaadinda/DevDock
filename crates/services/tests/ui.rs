use std::cell::RefCell;
use std::rc::Rc;

use devdock_core::{ServiceHealth, ServiceId, ServiceMode, ServiceSpec, ServiceTelemetry};
use devdock_services::{
    ServiceRowViewModel, ServiceTableAction, ServiceTableProps, SortColumn, SortDirection,
    render_service_table,
};
use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    AppContext as _, Bounds, Context, IntoElement, Render, TestAppContext, Window, WindowBounds,
    WindowOptions, px, size,
};

struct TableHarness {
    rows: Vec<ServiceRowViewModel>,
    actions: Rc<RefCell<Vec<ServiceTableAction>>>,
}

impl Render for TableHarness {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let recorded = Rc::clone(&self.actions);
        let on_action: Rc<dyn Fn(ServiceTableAction, &mut Window, &mut gpui_kit::App) + 'static> =
            Rc::new(move |action, _, _| {
                recorded.borrow_mut().push(action);
            });
        let selected = ServiceId::from("api");
        render_service_table(
            ServiceTableProps::new(
                &self.rows,
                Some(&selected),
                SortColumn::Status,
                SortDirection::Ascending,
                on_action,
            ),
            cx,
        )
    }
}

#[gpui_kit::test]
fn starting_service_disables_primary_toggle_button(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);

    let rows = vec![
        ServiceRowViewModel::new(
            ServiceSpec::new("api", "Backend API", ServiceMode::Managed).with_port(8080),
            ServiceTelemetry::stopped("api").with_health(ServiceHealth::Starting),
            None,
        ),
        ServiceRowViewModel::new(
            ServiceSpec::new("web", "Web App", ServiceMode::Managed).with_port(5173),
            ServiceTelemetry::stopped("web").with_health(ServiceHealth::Stopped),
            None,
        ),
    ];
    let actions = Rc::new(RefCell::new(Vec::new()));
    let actions_for_view = Rc::clone(&actions);

    let (handle, _) = cx.update(|cx| {
        gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    Default::default(),
                    size(px(900.), px(500.)),
                ))),
                ..Default::default()
            },
            cx,
            |_, cx| {
                cx.new(|_| TableHarness {
                    rows: rows.clone(),
                    actions: actions_for_view,
                })
            },
        )
        .expect("open services test window")
    });

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("service-toggle-api").disabled(),
            Some(true),
            "Starting service action button must be disabled"
        );
        assert_eq!(
            window.find("service-toggle-web").disabled(),
            None,
            "Stopped managed service button should not carry disabled flag"
        );
        window.click("service-toggle-web", cx);
    })
    .unwrap();

    assert!(
        actions
            .borrow()
            .contains(&ServiceTableAction::ToggleStartStop(ServiceId::from("web"))),
        "Enabled toggle button must dispatch ToggleStartStop action"
    );
}
