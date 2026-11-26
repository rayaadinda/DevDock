use devdock::{NavSection, ShellView};
use devdock_core::{ServiceMode, ServiceSpec, TaskbarDisplayStyle, WorkspaceConfig};
use gpui_kit::test::TestWindowExt;
use gpui_kit::{AppContext as _, Bounds, TestAppContext, WindowBounds, WindowOptions, px, size};

#[gpui_kit::test]
fn shell_navigates_and_updates_taskbar_presets(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);

    let (handle, shell) = cx.update(|cx| {
        gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    Default::default(),
                    size(px(1080.), px(720.)),
                ))),
                ..Default::default()
            },
            cx,
            |window, cx| cx.new(|cx| ShellView::new(window, cx)),
        )
        .expect("open test window")
    });

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("shell-status-left").label(),
            Some("Taskbar strip active · Alt + drag pills to position")
        );

        // Empty state buttons should be visible initially on Services view.
        assert!(window.try_find("empty-add-service").is_some());
        assert!(window.try_find("empty-discover").is_some());
        assert!(window.try_find("empty-import").is_some());

        // Switch to Taskbar & settings via sidebar or view update and tweak settings.
        shell.update(cx, |view, cx| {
            view.handle_taskbar_event(
                devdock_core::TaskbarEvent::SetDisplayStyle(TaskbarDisplayStyle::IconAndValue),
                None,
                cx,
            );
            view.handle_taskbar_event(
                devdock_core::TaskbarEvent::OffsetChanged { x_offset_px: 24 },
                None,
                cx,
            );
        });
        window.render_frame(cx);
    })
    .unwrap();

    cx.update(|cx| {
        let view = shell.read(cx);
        assert_eq!(view.selected_nav(), NavSection::Services);
        assert_eq!(
            view.taskbar_settings().display_style,
            TaskbarDisplayStyle::IconAndValue
        );
        assert_eq!(view.taskbar_settings().x_offset_px, 24);
    });
}

#[gpui_kit::test]
fn shell_renders_service_table_when_workspace_has_services(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);

    let (handle, shell) = cx.update(|cx| {
        gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    Default::default(),
                    size(px(1080.), px(720.)),
                ))),
                ..Default::default()
            },
            cx,
            |window, cx| cx.new(|cx| ShellView::new(window, cx)),
        )
        .expect("open test window")
    });

    cx.update_window(handle, |_, window, cx| {
        let cfg = WorkspaceConfig::new("Demo").with_service(
            ServiceSpec::new("api", "Backend API", ServiceMode::Managed).with_port(8080),
        );
        shell.update(cx, |view, cx| {
            view.set_workspace_config(cfg, Some(window), cx);
        });
        window.render_frame(cx);
        assert!(window.try_find("service-row-api").is_some());
        assert_eq!(window.find("service-toggle-api").disabled(), None);
        assert_eq!(window.find("toolbar-stop-all").disabled(), Some(true));
    })
    .unwrap();
}
