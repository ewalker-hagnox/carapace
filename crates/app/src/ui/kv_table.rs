use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _, StyledExt as _, h_flex, v_flex,
};
use gpui_kit::{
    App, ElementId, Entity, IntoElement, ParentElement as _, RenderOnce, SharedString,
    StyleRefinement, Styled, Window, div, prelude::FluentBuilder as _, px,
};

type RowHandler = Rc<dyn Fn(usize, &mut Window, &mut App)>;
type ToggleHandler = Rc<dyn Fn(usize, bool, &mut Window, &mut App)>;
type AddHandler = Rc<dyn Fn(&mut Window, &mut App)>;

/// One editable row: the caller owns the inputs.
pub struct KvRow {
    pub key: Entity<InputState>,
    pub value: Entity<InputState>,
    pub enabled: bool,
    /// Shown under the row, e.g. what the value's variables resolve to.
    pub note: Option<SharedString>,
    pub error: Option<SharedString>,
}

/// Rows of key/value inputs with an "enabled" box and a remove button each, and an add button
/// under them: query parameters, headers, form fields.
#[derive(IntoElement)]
pub struct KvTable {
    id: ElementId,
    rows: Vec<KvRow>,
    key_header: SharedString,
    value_header: SharedString,
    add_label: SharedString,
    empty: SharedString,
    full: Option<SharedString>,
    on_toggle: Option<ToggleHandler>,
    on_remove: Option<RowHandler>,
    on_add: Option<AddHandler>,
    style: StyleRefinement,
}

impl KvTable {
    pub fn new(
        id: impl Into<ElementId>,
        key_header: impl Into<SharedString>,
        value_header: impl Into<SharedString>,
    ) -> Self {
        Self {
            id: id.into(),
            rows: Vec::new(),
            key_header: key_header.into(),
            value_header: value_header.into(),
            add_label: SharedString::default(),
            empty: SharedString::default(),
            full: None,
            on_toggle: None,
            on_remove: None,
            on_add: None,
            style: StyleRefinement::default(),
        }
    }

    pub fn rows(mut self, rows: impl IntoIterator<Item = KvRow>) -> Self {
        self.rows.extend(rows);
        self
    }

    /// The text shown when there is no row.
    pub fn empty(mut self, text: impl Into<SharedString>) -> Self {
        self.empty = text.into();
        self
    }

    pub fn on_add(
        mut self,
        label: impl Into<SharedString>,
        f: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.add_label = label.into();
        self.on_add = Some(Rc::new(f));
        self
    }

    /// No more rows can be added: the add button is off and `reason` is shown.
    pub fn full(mut self, reason: Option<SharedString>) -> Self {
        self.full = reason;
        self
    }

    pub fn on_toggle(mut self, f: impl Fn(usize, bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_toggle = Some(Rc::new(f));
        self
    }

    pub fn on_remove(mut self, f: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_remove = Some(Rc::new(f));
        self
    }
}

impl Styled for KvTable {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

const CHECK_W: f32 = 24.;
const REMOVE_W: f32 = 28.;

impl RenderOnce for KvTable {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let (muted, danger) = (theme.muted_foreground, theme.danger);
        let id = self.id.clone();
        let header = h_flex()
            .gap_2()
            .text_xs()
            .text_color(muted)
            .child(div().w(px(CHECK_W)))
            .child(div().flex_1().child(self.key_header.clone()))
            .child(div().flex_1().child(self.value_header.clone()))
            .child(div().w(px(REMOVE_W)));
        let empty = self.rows.is_empty();
        let rows = self.rows.into_iter().enumerate().map(|(i, row)| {
            let toggle = self.on_toggle.clone();
            let remove = self.on_remove.clone();
            let enabled = row.enabled;
            v_flex()
                .gap_1()
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(
                            div().w(px(CHECK_W)).child(
                                Checkbox::new(ElementId::NamedInteger(
                                    format!("{id}-on").into(),
                                    i as u64,
                                ))
                                .checked(enabled)
                                .on_click(
                                    move |checked, window, cx| {
                                        if let Some(f) = &toggle {
                                            f(i, *checked, window, cx);
                                        }
                                    },
                                ),
                            ),
                        )
                        .child(div().flex_1().min_w_0().child(Input::new(&row.key).small()))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(Input::new(&row.value).small()),
                        )
                        .child(
                            Button::new(ElementId::NamedInteger(
                                format!("{id}-remove").into(),
                                i as u64,
                            ))
                            .ghost()
                            .xsmall()
                            .icon(IconName::Close)
                            .on_click(move |_, window, cx| {
                                if let Some(f) = &remove {
                                    f(i, window, cx);
                                }
                            }),
                        ),
                )
                .when_some(row.error, |d, e| {
                    d.child(
                        div()
                            .pl(px(CHECK_W + 8.))
                            .text_xs()
                            .text_color(danger)
                            .child(e),
                    )
                })
                .when_some(row.note, |d, note| {
                    d.child(
                        div()
                            .pl(px(CHECK_W + 8.))
                            .text_xs()
                            .text_color(muted)
                            .font_family(crate::terminal::mono_font(cx))
                            .child(note),
                    )
                })
        });
        let add = self.on_add.clone();
        let full = self.full.is_some();
        v_flex()
            .gap_2()
            .refine_style(&self.style)
            .when(!empty, |d| d.child(header))
            .when(empty && !self.empty.is_empty(), |d| {
                d.child(div().text_sm().text_color(muted).child(self.empty.clone()))
            })
            .children(rows)
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .when(add.is_some(), |d| {
                        d.child(
                            Button::new(ElementId::Name(format!("{id}-add").into()))
                                .ghost()
                                .small()
                                .icon(IconName::Plus)
                                .label(self.add_label.clone())
                                .disabled(full)
                                .on_click(move |_, window, cx| {
                                    if let Some(f) = &add {
                                        f(window, cx);
                                    }
                                }),
                        )
                    })
                    .when_some(self.full, |d, reason| {
                        d.child(div().text_xs().text_color(muted).child(reason))
                    }),
            )
    }
}
