use std::sync::{Arc, Mutex};

use devdock_core::{LogEntry, LogStream, QuickAction, QuickActionKind, ServiceMode, ServiceSpec};
use devdock_logs::{LogLevelFilter, LogPanelAction, LogPanelView};
use gpui_kit::test::TestWindowExt;
use gpui_kit::{AppContext as _, Bounds, TestAppContext, WindowBounds, WindowOptions, px, size};

#[gpui_kit::test]
fn log_panel_filters_clears_and_dispatches_quick_actions(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let dispatched: Arc<Mutex<Vec<LogPanelAction>>> = Arc::new(Mutex::new(Vec::new()));
    let dispatched_cb = Arc::clone(&dispatched);

    let (handle, view) = cx.update(|cx| {
        gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    Default::default(),
                    size(px(900.), px(460.)),
                ))),
                ..Default::default()
            },
            cx,
            |window, cx| {
                cx.new(|cx| {
                    let mut panel = LogPanelView::new(window, cx, move |action, _, _| {
                        dispatched_cb.lock().expect("lock").push(action);
                    });
                    let spec = ServiceSpec::new("metro", "Metro", ServiceMode::Managed)
                        .with_quick_action(QuickAction::new(
                            "Reload (r)",
                            QuickActionKind::Stdin {
                                input: "r\n".into(),
                            },
                        ));
                    panel.set_service(
                        Some(spec),
                        true,
                        vec![
                            LogEntry::new("metro", LogStream::Stdout, "Bundler ready"),
                            LogEntry::new("metro", LogStream::Stderr, "Transform warning"),
                        ],
                        cx,
                    );
                    panel
                })
            },
        )
        .expect("open log test window")
    });

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("log-line-count").label(), Some("2 lines"));

        window.click(("quick-action", 0usize), cx);
        window.render_frame(cx);

        view.update(cx, |panel, cx| {
            panel.set_level_filter(LogLevelFilter::Stderr, cx);
            assert_eq!(panel.filtered_entries().len(), 1);
        });
        window.render_frame(cx);
        assert_eq!(window.find("log-line-count").label(), Some("1 lines"));

        window.click("log-clear", cx);
        window.render_frame(cx);
        assert_eq!(window.find("log-line-count").label(), Some("0 lines"));
    })
    .unwrap();

    let recorded = dispatched.lock().expect("lock");
    assert_eq!(recorded.len(), 2);
    assert_eq!(
        recorded[0],
        LogPanelAction::RunQuickAction {
            service_id: "metro".into(),
            action_index: 0,
        }
    );
    assert_eq!(recorded[1], LogPanelAction::Clear("metro".into()));
}
