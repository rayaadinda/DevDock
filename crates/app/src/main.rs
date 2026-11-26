#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use devdock::{FLYOUT_KEY_CONTEXT, HideFlyout, QuitApp, ShellView, bind_keys_and_menus};
use devdock_core::{
    RuntimeCommand, ServiceMode, TaskbarEvent, WorkspaceConfig, build_taskbar_pills,
};
use devdock_flyout::{FlyoutAction, FlyoutView, compute_flyout_bounds};
use devdock_runtime::RuntimeHandle;
use devdock_taskbar::{
    NativeWindowHandle, TaskbarController, extract_hwnd, hide_window, is_window_visible,
    query_work_area, set_window_bounds_px, show_and_focus_window,
};
use gpui_kit::component::TitleBar;
use gpui_kit::{
    AppContext as _, AsyncApp, Bounds, InteractiveElement as _, ParentElement as _, Styled as _,
    WindowBounds, WindowKind, WindowOptions, px, size,
};
use tracing_subscriber::EnvFilter;

const FLYOUT_WIDTH_PX: i32 = 380;
const FLYOUT_HEIGHT_PX: i32 = 440;

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let tokio_rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("failed to build Tokio runtime");

    let config_path = WorkspaceConfig::default_path();
    let initial_config = config_path
        .as_ref()
        .filter(|path| path.is_file())
        .and_then(|path| match WorkspaceConfig::load_from_path(path) {
            Ok(cfg) => Some(cfg),
            Err(err) => {
                tracing::warn!(error = %err, "failed to load saved workspace.toml; using default");
                None
            }
        })
        .unwrap_or_default();

    let runtime = RuntimeHandle::spawn_with_handle(tokio_rt.handle());
    let _ = runtime.send(RuntimeCommand::ApplyConfig(initial_config.clone()));
    for svc in &initial_config.services {
        if svc.auto_start && svc.mode != ServiceMode::MonitorOnly {
            let _ = runtime.send(RuntimeCommand::StartService(svc.id.clone()));
        }
    }

    let (initial_pills, _, _, _) = build_taskbar_pills(&initial_config, &Default::default());
    let (taskbar, taskbar_rx) =
        TaskbarController::start(initial_config.taskbar.clone(), initial_pills)
            .expect("failed to start Windows 11 taskbar strip");
    taskbar.set_hotkey_enabled(initial_config.global_hotkey_enabled);

    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            bind_keys_and_menus(cx);

            let quitting = Arc::new(AtomicBool::new(false));
            let window_options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(1080.), px(720.)),
                    cx,
                ))),
                window_min_size: Some(size(px(740.), px(520.))),
                ..TitleBar::window_options()
            };

            let (window_handle, shell_view) =
                gpui_kit::open_window(window_options, cx, |window, cx| {
                    let hwnd = extract_hwnd(window);
                    let quitting_close = Arc::clone(&quitting);
                    window.on_window_should_close(cx, move |_window, _cx| {
                        if quitting_close.load(Ordering::SeqCst) {
                            return true;
                        }
                        if let Some(hwnd) = hwnd {
                            hide_window(hwnd);
                        }
                        false
                    });

                    cx.new(|cx| ShellView::new(window, cx))
                })
                .expect("failed to open DevDock dashboard window");

            let native_hwnd = window_handle
                .update(cx, |_, window, _| extract_hwnd(window))
                .ok()
                .flatten();

            let quitting_for_view = Arc::clone(&quitting);
            let runtime_for_view = runtime.clone();
            let path_for_view = config_path.clone();
            let config_for_view = initial_config.clone();
            let _ = window_handle.update(cx, |_, window, cx| {
                shell_view.update(cx, |view, cx| {
                    view.attach_platform(taskbar, native_hwnd, quitting_for_view);
                    view.attach_runtime(
                        runtime_for_view,
                        config_for_view,
                        path_for_view,
                        Some(window),
                        cx,
                    );
                });
            });

            // Open the compact anchored taskbar flyout window hidden until pill click.
            let flyout_options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    gpui_kit::point(px(0.), px(0.)),
                    size(px(FLYOUT_WIDTH_PX as f32), px(FLYOUT_HEIGHT_PX as f32)),
                ))),
                titlebar: None,
                focus: false,
                show: false,
                kind: WindowKind::PopUp,
                is_movable: false,
                is_resizable: false,
                is_minimizable: false,
                ..Default::default()
            };

            let flyout_hwnd_slot: Arc<std::sync::Mutex<Option<NativeWindowHandle>>> =
                Arc::new(std::sync::Mutex::new(None));
            let weak_shell_for_flyout = shell_view.downgrade();
            let dash_hwnd_for_flyout = native_hwnd;
            let dash_window_for_flyout = window_handle;
            let flyout_hwnd_for_actions = Arc::clone(&flyout_hwnd_slot);
            let flyout_hwnd_for_deact = Arc::clone(&flyout_hwnd_slot);

            let (flyout_handle, flyout_view) =
                gpui_kit::open_window(flyout_options, cx, |window, cx| {
                    let fh = extract_hwnd(window);
                    *flyout_hwnd_for_deact.lock().expect("flyout hwnd lock") = fh;
                    let quitting_flyout = Arc::clone(&quitting);
                    window.on_window_should_close(cx, move |_, _| {
                        if quitting_flyout.load(Ordering::SeqCst) {
                            return true;
                        }
                        if let Some(hwnd) = fh {
                            hide_window(hwnd);
                        }
                        false
                    });

                    let view = cx.new(|_cx| {
                        FlyoutView::new(move |action, _flyout_window, cx| match action {
                            FlyoutAction::StartAll => {
                                let _ = weak_shell_for_flyout.update(cx, |s, _| s.start_all());
                            }
                            FlyoutAction::StopAll => {
                                let _ = weak_shell_for_flyout.update(cx, |s, _| s.stop_all());
                            }
                            FlyoutAction::StartService(id) => {
                                let _ = weak_shell_for_flyout.update(cx, |s, _| {
                                    s.send_runtime_command(RuntimeCommand::StartService(
                                        id.clone(),
                                    ));
                                });
                            }
                            FlyoutAction::StopService(id) => {
                                let _ = weak_shell_for_flyout.update(cx, |s, _| {
                                    s.send_runtime_command(RuntimeCommand::StopService(id.clone()));
                                });
                            }
                            FlyoutAction::RestartService(id) => {
                                let _ = weak_shell_for_flyout.update(cx, |s, _| {
                                    s.send_runtime_command(RuntimeCommand::RestartService(
                                        id.clone(),
                                    ));
                                });
                            }
                            FlyoutAction::RunQuickAction {
                                service_id,
                                action_index,
                            } => {
                                let _ = weak_shell_for_flyout.update(cx, |s, _| {
                                    s.send_runtime_command(RuntimeCommand::RunQuickAction {
                                        service_id: service_id.clone(),
                                        action_index,
                                    });
                                });
                            }
                            FlyoutAction::CopyUrl(url) => {
                                let _ = weak_shell_for_flyout.update(cx, |s, cx| {
                                    s.copy_to_clipboard(&url, None, cx);
                                });
                            }
                            FlyoutAction::OpenDiscover => {
                                if let Some(hwnd) =
                                    *flyout_hwnd_for_actions.lock().expect("flyout hwnd lock")
                                {
                                    hide_window(hwnd);
                                }
                                if let Some(hwnd) = dash_hwnd_for_flyout {
                                    show_and_focus_window(hwnd);
                                }
                                let _ = dash_window_for_flyout.update(cx, |_, window, cx| {
                                    let _ = weak_shell_for_flyout.update(cx, |s, cx| {
                                        s.open_discover_sheet(window, cx);
                                    });
                                });
                            }
                            FlyoutAction::OpenDashboard => {
                                if let Some(hwnd) =
                                    *flyout_hwnd_for_actions.lock().expect("flyout hwnd lock")
                                {
                                    hide_window(hwnd);
                                }
                                if let Some(hwnd) = dash_hwnd_for_flyout {
                                    show_and_focus_window(hwnd);
                                }
                            }
                            FlyoutAction::CloseFlyout => {
                                if let Some(hwnd) =
                                    *flyout_hwnd_for_actions.lock().expect("flyout hwnd lock")
                                {
                                    hide_window(hwnd);
                                }
                            }
                        })
                    });

                    // Wrap flyout view inside its own key-context div and keep activation subscription alive.
                    cx.new(|cx| {
                        let activation_sub =
                            cx.observe_window_activation(window, move |_, window, _| {
                                if !window.is_window_active()
                                    && let Some(hwnd) = fh
                                {
                                    hide_window(hwnd);
                                }
                            });
                        FlyoutHost {
                            focus_handle: cx.focus_handle(),
                            inner: view,
                            hwnd: fh,
                            _subscriptions: vec![activation_sub],
                        }
                    })
                })
                .expect("failed to open DevDock flyout window");

            let flyout_hwnd_val = flyout_handle
                .update(cx, |_, window, _| extract_hwnd(window))
                .ok()
                .flatten();
            if let Some(fh) = flyout_hwnd_val {
                hide_window(fh);
            }

            let weak_quit_view = shell_view.downgrade();
            let quitting_action = Arc::clone(&quitting);
            let runtime_for_quit = runtime.clone();
            cx.on_action(move |_: &QuitApp, cx| {
                quitting_action.store(true, Ordering::SeqCst);
                let _ = runtime_for_quit.send(RuntimeCommand::Shutdown);
                let _ = weak_quit_view.update(cx, |view, _| {
                    view.shutdown_taskbar();
                });
                cx.quit();
            });

            // Forward runtime telemetry/log/discovery events into ShellView and FlyoutView.
            let runtime_events = runtime.events().clone();
            let weak_shell_rt = shell_view.downgrade();
            let weak_flyout_rt = flyout_view.downgrade();
            let dash_win_rt = window_handle;
            cx.spawn(async move |cx: &mut AsyncApp| {
                while let Ok(evt) = runtime_events.recv().await {
                    cx.update(|cx| {
                        let _ = dash_win_rt.update(cx, |_, window, cx| {
                            let _ = weak_shell_rt.update(cx, |shell, cx| {
                                shell.handle_runtime_event(evt.clone(), Some(window), cx);
                            });
                        });
                        if let Ok((cfg, tel)) = weak_shell_rt
                            .read_with(cx, |s, _| (s.config().clone(), s.telemetry_snapshot()))
                        {
                            let _ = weak_flyout_rt.update(cx, |host, cx| {
                                host.inner.update(cx, |f, cx| {
                                    f.sync_state(cfg, tel, None, cx);
                                });
                            });
                        }
                    });
                }
            })
            .detach();

            // Forward Windows 11 taskbar strip / tray / hotkey events.
            let weak_view = shell_view.downgrade();
            let weak_flyout_tb = flyout_view.downgrade();
            let flyout_win_tb = flyout_handle;
            let quitting_loop = Arc::clone(&quitting);
            let runtime_for_tb = runtime.clone();
            let dash_win_tb = window_handle;
            let flyout_hwnd_tb = Arc::clone(&flyout_hwnd_slot);
            cx.spawn(async move |cx: &mut AsyncApp| {
                while let Ok(event) = taskbar_rx.recv().await {
                    match event {
                        TaskbarEvent::Quit => {
                            let _ = runtime_for_tb.send(RuntimeCommand::Shutdown);
                            cx.update(|cx| {
                                quitting_loop.store(true, Ordering::SeqCst);
                                let _ = weak_view.update(cx, |view, _| {
                                    view.shutdown_taskbar();
                                });
                                cx.quit();
                            });
                            break;
                        }
                        TaskbarEvent::ToggleDashboard => {
                            if let Some(hwnd) = native_hwnd {
                                if is_window_visible(hwnd) {
                                    hide_window(hwnd);
                                } else {
                                    show_and_focus_window(hwnd);
                                }
                            }
                        }
                        TaskbarEvent::OpenDashboard => {
                            if let Some(hwnd) = native_hwnd {
                                show_and_focus_window(hwnd);
                            }
                        }
                        TaskbarEvent::PillClicked { id, anchor } => {
                            let flyout_hwnd = *flyout_hwnd_tb.lock().expect("flyout hwnd lock");
                            if let Some(fh) = flyout_hwnd {
                                if is_window_visible(fh) {
                                    hide_window(fh);
                                } else {
                                    cx.update(|cx| {
                                        if let Ok((cfg, tel)) = weak_view.read_with(cx, |s, _| {
                                            (s.config().clone(), s.telemetry_snapshot())
                                        }) {
                                            let _ = weak_flyout_tb.update(cx, |host, cx| {
                                                host.inner.update(cx, |f, cx| {
                                                    f.sync_state(cfg, tel, Some(id), cx);
                                                });
                                            });
                                        }
                                        let _ = flyout_win_tb.update(cx, |_, window, cx| {
                                            if let Ok(focus_handle) = weak_flyout_tb
                                                .read_with(cx, |host, _| host.focus_handle.clone())
                                            {
                                                focus_handle.focus(window, cx);
                                            }
                                        });
                                    });
                                    let (fx, fy) = compute_flyout_bounds(
                                        anchor,
                                        query_work_area(),
                                        FLYOUT_WIDTH_PX,
                                        FLYOUT_HEIGHT_PX,
                                    );
                                    set_window_bounds_px(
                                        fh,
                                        fx,
                                        fy,
                                        FLYOUT_WIDTH_PX,
                                        FLYOUT_HEIGHT_PX,
                                    );
                                    show_and_focus_window(fh);
                                }
                            } else if let Some(hwnd) = native_hwnd {
                                show_and_focus_window(hwnd);
                            }
                        }
                        other => {
                            cx.update(|cx| {
                                let _ = dash_win_tb.update(cx, |_, window, cx| {
                                    let _ = weak_view.update(cx, |view, cx| {
                                        view.handle_taskbar_event(other.clone(), Some(window), cx);
                                    });
                                });
                            });
                        }
                    }
                }
            })
            .detach();

            cx.activate(true);
        });

    drop(tokio_rt);
}

struct FlyoutHost {
    focus_handle: gpui_kit::FocusHandle,
    inner: gpui_kit::Entity<FlyoutView>,
    hwnd: Option<NativeWindowHandle>,
    _subscriptions: Vec<gpui_kit::Subscription>,
}

impl gpui_kit::Render for FlyoutHost {
    fn render(
        &mut self,
        _: &mut gpui_kit::Window,
        _: &mut gpui_kit::Context<Self>,
    ) -> impl gpui_kit::IntoElement {
        let hwnd = self.hwnd;
        gpui_kit::div()
            .size_full()
            .key_context(FLYOUT_KEY_CONTEXT)
            .track_focus(&self.focus_handle)
            .on_action(move |_: &HideFlyout, _, _| {
                if let Some(h) = hwnd {
                    hide_window(h);
                }
            })
            .child(self.inner.clone())
    }
}
