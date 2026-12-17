//! The conflict dialog: the destination exists; overwrite, skip or keep both, for this item or
//! every remaining conflict of the job.

use carapace_core::transfer::Decision;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::dialog::DialogId;
use gpui_kit::component::{ActiveTheme as _, WindowExt as _};
use gpui_kit::{
    App, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, SharedString,
    Styled as _, Window, div, px,
};

use super::{Conflict, TransferQueue};
use crate::files::listing::{format_modified, format_size};
use crate::i18n::{t, tf};

struct ConflictForm {
    conflict: Conflict,
    name: String,
    apply_to_all: bool,
}

fn describe(size: Option<u64>, modified: Option<i64>) -> SharedString {
    let parts: Vec<String> = [size.map(format_size), modified.map(format_modified)]
        .into_iter()
        .flatten()
        .filter(|s| !s.is_empty())
        .collect();
    if parts.is_empty() {
        t("transfers.conflict.unknown", "Unknown")
    } else {
        parts.join(" · ").into()
    }
}

impl Render for ConflictForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let row = |label: SharedString, value: SharedString| {
            div()
                .flex()
                .gap_3()
                .child(
                    div()
                        .w_24()
                        .flex_none()
                        .text_color(theme.muted_foreground)
                        .child(label),
                )
                .child(div().flex_1().min_w_0().child(value))
        };
        let c = &self.conflict;
        let entity = cx.entity();
        div()
            .flex()
            .flex_col()
            .gap_3()
            .text_sm()
            .child(tf(
                "transfers.conflict.exists",
                "{name} already exists in the destination folder.",
                &[("name", &self.name)],
            ))
            .child(row(
                t("transfers.conflict.destination", "Destination"),
                c.path.clone().into(),
            ))
            .child(row(
                t("transfers.conflict.existing", "Existing"),
                describe(c.existing_size, c.existing_modified),
            ))
            .child(row(
                t("transfers.conflict.incoming", "Incoming"),
                describe(c.incoming_size, c.incoming_modified),
            ))
            .child(
                Checkbox::new("conflict-all")
                    .self_start()
                    .label(t(
                        "transfers.conflict.applyToAll",
                        "Apply to all remaining conflicts in this transfer",
                    ))
                    .checked(self.apply_to_all)
                    .on_click(move |checked, _, cx| {
                        entity.update(cx, |form, cx| {
                            form.apply_to_all = *checked;
                            cx.notify();
                        })
                    }),
            )
    }
}

pub(super) fn open(
    queue: Entity<TransferQueue>,
    conflict: Conflict,
    name: String,
    window: &mut Window,
    cx: &mut App,
) -> DialogId {
    let name = if name.is_empty() {
        crate::files::path::file_name(&conflict.path).to_owned()
    } else {
        name
    };
    let form = cx.new(|_| ConflictForm {
        conflict,
        name,
        apply_to_all: false,
    });
    window.open_dialog(cx, move |dialog, _, _| {
        let button = |id: &'static str, label: SharedString, decision: Decision| {
            let queue = queue.clone();
            let form = form.clone();
            Button::new(id).label(label).on_click(move |_, window, cx| {
                let all = form.read(cx).apply_to_all;
                queue.update(cx, |q, cx| q.answer(decision, all, window, cx));
            })
        };
        dialog
            .title(t("transfers.conflict.title", "File already exists"))
            .w(px(520.))
            .close_button(false)
            .overlay_closable(false)
            .keyboard(false)
            .child(form.clone())
            .footer(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        button(
                            "conflict-overwrite",
                            t("transfers.conflict.overwrite", "Overwrite"),
                            Decision::Overwrite,
                        )
                        .danger(),
                    )
                    .child(button(
                        "conflict-skip",
                        t("transfers.conflict.skip", "Skip"),
                        Decision::Skip,
                    ))
                    .child(
                        button(
                            "conflict-rename",
                            t("transfers.conflict.keepBoth", "Keep both"),
                            Decision::Rename,
                        )
                        .primary(),
                    ),
            )
    })
}
