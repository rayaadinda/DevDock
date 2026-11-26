use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::empty::{
    Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyMedia, EmptyMediaVariant, EmptyTitle,
};
use gpui_kit::component::{Icon, IconName, h_flex, v_flex};
use gpui_kit::{App, IntoElement, ParentElement as _, Styled as _, Window};

/// Renders the first-run onboarding state when a workspace has no services configured.
pub fn render_empty_state(
    on_add: impl Fn(&mut Window, &mut App) + 'static,
    on_discover: impl Fn(&mut Window, &mut App) + 'static,
    on_import: impl Fn(&mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let on_add = Rc::new(on_add);
    let on_discover = Rc::new(on_discover);
    let on_import = Rc::new(on_import);

    v_flex().size_full().min_w_0().min_h_0().p_6().child(
        Empty::new()
            .header(
                EmptyHeader::new()
                    .media(
                        EmptyMedia::new()
                            .with_variant(EmptyMediaVariant::Icon)
                            .child(Icon::new(IconName::SquareTerminal)),
                    )
                    .title(EmptyTitle::new().child("No services configured"))
                    .description(EmptyDescription::new().child(
                        "Add commands to run headless, adopt already-running ports on this machine, or import a workspace configuration.",
                    )),
            )
            .content(
                EmptyContent::new().child(
                    h_flex()
                        .gap_2()
                        .flex_wrap()
                        .justify_center()
                        .child(
                            Button::new("empty-add-service")
                                .icon(IconName::Plus)
                                .label("Add service…")
                                .on_click(move |_, window, cx| on_add(window, cx)),
                        )
                        .child(
                            Button::new("empty-discover")
                                .outline()
                                .icon(IconName::Search)
                                .label("Discover running…")
                                .on_click(move |_, window, cx| on_discover(window, cx)),
                        )
                        .child(
                            Button::new("empty-import")
                                .ghost()
                                .icon(IconName::FolderOpen)
                                .label("Import devdock.toml…")
                                .on_click(move |_, window, cx| on_import(window, cx)),
                        ),
                ),
            ),
    )
}
