//! The app-wide state views read: the configuration snapshot and the current scope (Home or a
//! project). Views observe the [`AppModel`] entity and re-render when it notifies.

use carapace_core::config::{ConfigFile, Host, Node, Project};
use carapace_core::error::CommandError;
use gpui_kit::{App, AppContext, Context, Entity, EventEmitter, Global, Task};

use crate::backend::BackendExt;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Scope {
    #[default]
    Home,
    Project(String),
}

impl Scope {
    pub fn project_id(&self) -> Option<&str> {
        match self {
            Scope::Home => None,
            Scope::Project(id) => Some(id),
        }
    }
}

pub enum ModelEvent {
    ConfigChanged,
    ScopeChanged,
}

pub struct AppModel {
    pub config: Option<ConfigFile>,
    pub load_error: Option<CommandError>,
    pub scope: Scope,
    load: Task<()>,
}

impl EventEmitter<ModelEvent> for AppModel {}

struct GlobalModel(Entity<AppModel>);

impl Global for GlobalModel {}

pub fn init(cx: &mut App) {
    let model = cx.new(|cx| {
        let mut model = AppModel {
            config: None,
            load_error: None,
            scope: Scope::Home,
            load: Task::ready(()),
        };
        model.reload(cx);
        model
    });
    cx.set_global(GlobalModel(model));
}

impl AppModel {
    pub fn global(cx: &App) -> Entity<AppModel> {
        cx.global::<GlobalModel>().0.clone()
    }

    /// Reads the configuration file again, off the UI thread.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        let store = cx.backend().store.clone();
        let read = cx.backend().blocking(move || store.snapshot());
        self.load = cx.spawn(async move |this, cx| {
            let Some(result) = read.await else {
                return;
            };
            let _ = this.update(cx, |model, cx| {
                match result {
                    Ok(config) => {
                        model.config = Some(config);
                        model.load_error = None;
                    }
                    Err(e) => model.load_error = Some(CommandError::from(e)),
                }
                if let Scope::Project(id) = &model.scope
                    && model.project(id).is_none()
                {
                    model.scope = Scope::Home;
                    cx.emit(ModelEvent::ScopeChanged);
                }
                cx.emit(ModelEvent::ConfigChanged);
                cx.notify();
            });
        });
    }

    pub fn set_scope(&mut self, scope: Scope, cx: &mut Context<Self>) {
        if self.scope != scope {
            self.scope = scope;
            cx.emit(ModelEvent::ScopeChanged);
            cx.notify();
        }
    }

    pub fn project(&self, id: &str) -> Option<&Project> {
        self.config.as_ref()?.projects.iter().find(|p| p.id == id)
    }

    pub fn projects(&self) -> &[Project] {
        self.config.as_ref().map_or(&[], |c| &c.projects)
    }

    /// The nodes directly under `parent_id` (`None`: the scope's top level), in file order.
    pub fn children<'a>(
        &'a self,
        project_id: Option<&'a str>,
        parent_id: Option<&'a str>,
    ) -> impl Iterator<Item = &'a Node> + 'a {
        self.config
            .iter()
            .flat_map(|c| c.nodes.iter())
            .filter(move |n| n.project_id() == project_id && n.parent_id() == parent_id)
    }

    pub fn node(&self, id: &str) -> Option<&Node> {
        self.config.as_ref()?.nodes.iter().find(|n| n.id() == id)
    }

    pub fn host(&self, id: &str) -> Option<&Host> {
        self.config.as_ref()?.host(id)
    }

    /// The environment a host connects under unless a screen picks one: its project's active
    /// environment; none for a Home host or an unknown one.
    pub fn active_environment(&self, host_id: &str) -> Option<String> {
        let project_id = self.host(host_id)?.project_id.as_deref()?;
        self.project(project_id)?.active_environment_id.clone()
    }
}
