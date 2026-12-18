//! Where a new or edited host or request goes: the top level of its scope or one of the
//! scope's collections, picked in a select.

use carapace_core::config::Node;
use gpui_kit::component::IndexPath;
use gpui_kit::component::select::{SelectItem, SelectState};
use gpui_kit::{App, AppContext as _, Entity, SharedString, Window};

use crate::i18n::{t, tf};
use crate::model::AppModel;

pub type Picker = Entity<SelectState<Vec<Location>>>;

#[derive(Clone)]
pub struct Location {
    /// Empty for the top level of the scope.
    id: String,
    title: SharedString,
}

impl SelectItem for Location {
    type Value = String;

    fn title(&self) -> SharedString {
        self.title.clone()
    }

    fn value(&self) -> &String {
        &self.id
    }
}

/// The top level, then every collection of the scope as "Parent / Child".
pub fn locations(model: &AppModel, project_id: Option<&str>) -> Vec<Location> {
    fn walk(
        model: &AppModel,
        project_id: Option<&str>,
        parent: Option<&str>,
        prefix: &str,
        out: &mut Vec<Location>,
    ) {
        for node in model.children(project_id, parent) {
            if let Node::Collection(c) = node {
                let title = if prefix.is_empty() {
                    c.name.clone()
                } else {
                    format!("{prefix} / {}", c.name)
                };
                out.push(Location {
                    id: c.id.clone(),
                    title: title.clone().into(),
                });
                walk(model, project_id, Some(&c.id), &title, out);
            }
        }
    }
    let scope = match project_id.and_then(|id| model.project(id)) {
        Some(p) => p.name.clone(),
        None => t("common.home", "Home").to_string(),
    };
    let mut out = vec![Location {
        id: String::new(),
        title: tf(
            "projectTree.topLevel",
            "{scope} (top level)",
            &[("scope", &scope)],
        ),
    }];
    walk(model, project_id, None, "", &mut out);
    out
}

/// A select of the scope's locations, on `parent_id` (`None`: the top level).
pub fn picker(
    project_id: Option<&str>,
    parent_id: Option<&str>,
    window: &mut Window,
    cx: &mut App,
) -> Picker {
    let items = locations(AppModel::global(cx).read(cx), project_id);
    let selected = items
        .iter()
        .position(|l| Some(l.id.as_str()) == parent_id)
        .unwrap_or(0);
    cx.new(|cx| SelectState::new(items, Some(IndexPath::new(selected)), window, cx))
}

/// The picked collection, `None` for the top level.
pub fn picked(picker: &Picker, cx: &App) -> Option<String> {
    picker
        .read(cx)
        .selected_value()
        .filter(|id| !id.is_empty())
        .cloned()
}

/// "Shop / Storefront / Edge": the scope's name, then the collections down to `parent_id`.
pub fn path(model: &AppModel, project_id: Option<&str>, parent_id: Option<&str>) -> String {
    let mut parts = Vec::new();
    let mut next = parent_id.map(str::to_owned);
    while let Some(id) = next {
        match model.node(&id) {
            Some(Node::Collection(c)) => {
                parts.push(c.name.clone());
                next = c.parent_id.clone();
            }
            _ => break,
        }
    }
    parts.push(match project_id.and_then(|id| model.project(id)) {
        Some(p) => p.name.clone(),
        None => t("common.home", "Home").to_string(),
    });
    parts.reverse();
    parts.join(" / ")
}
