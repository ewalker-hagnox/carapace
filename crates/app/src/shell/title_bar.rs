//! Title bar: app icon and name, and the Settings button.

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{
    ActiveTheme as _, Selectable as _, Sizable as _, StyledExt as _, TitleBar,
};
use std::sync::{Arc, LazyLock};

use gpui_kit::{
    Context, Entity, Image, ImageFormat, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, Styled as _, Window, div, img, px,
};

use super::workspace::Workspace;
use crate::i18n::t;

static APP_ICON: LazyLock<Arc<Image>> = LazyLock::new(|| {
    Arc::new(Image::from_bytes(
        ImageFormat::Png,
        include_bytes!("../../icons/64x64.png").to_vec(),
    ))
});

pub struct AppTitleBar {
    workspace: Entity<Workspace>,
}

impl AppTitleBar {
    pub fn new(_: &mut Window, cx: &mut Context<Self>) -> Self {
        let workspace = Workspace::global(cx);
        cx.observe(&workspace, |_, _, cx| cx.notify()).detach();
        Self { workspace }
    }
}

impl Render for AppTitleBar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let settings_open = self.workspace.read(cx).settings_open();
        TitleBar::new().child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .w_full()
                .pr_2()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(img(APP_ICON.clone()).size(px(18.)))
                        .child(
                            div()
                                .font_semibold()
                                .text_color(cx.theme().foreground)
                                .child("Carapace"),
                        ),
                )
                // Windows treats the bar as the caption: a plain button needs its area kept out of
                // the drag region, or the press starts a window move and the click is lost.
                .child(
                    div().occlude().child(
                        Button::new("settings-button")
                            .ghost()
                            .small()
                            .icon(IconName::Settings)
                            .selected(settings_open)
                            .tooltip(t("shell.pages.settings", "Settings"))
                            .on_click(|_, _, cx| {
                                Workspace::global(cx).update(cx, |w, cx| w.toggle_settings(cx));
                            }),
                    ),
                ),
        )
    }
}
