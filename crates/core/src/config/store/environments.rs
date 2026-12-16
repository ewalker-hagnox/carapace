use super::super::model::{ConfigFile, Environment, EnvironmentKind, Node, Project};
use super::super::validate::{self, MAX_ENVIRONMENTS, same_name};
use super::{ConfigError, ConfigStore, new_id, project_mut};

pub(super) fn env_mut<'a>(
    project: &'a mut Project,
    id: &str,
) -> Result<&'a mut Environment, ConfigError> {
    project
        .environments
        .iter_mut()
        .find(|e| e.id == id)
        .ok_or(ConfigError::NotFound("environment"))
}

fn name_taken(project: &Project, name: &str, except: Option<&str>) -> bool {
    project
        .environments
        .iter()
        .any(|e| Some(e.id.as_str()) != except && same_name(&e.name, name))
}

/// A new environment in `project`: the count limit, then the name.
fn add(project: &mut Project, env: Environment) -> Result<Environment, ConfigError> {
    if project.environments.len() >= MAX_ENVIRONMENTS {
        return Err(ConfigError::InvalidInput(crate::text!(
            "errors.config.tooManyEnvironments",
            "a project holds at most {max} environments",
            max = MAX_ENVIRONMENTS
        )));
    }
    if name_taken(project, &env.name, None) {
        return Err(ConfigError::Conflict("environment"));
    }
    project.environments.push(env.clone());
    Ok(env)
}

/// Every host of the project, at any depth.
fn host_ids(cfg: &ConfigFile, project_id: &str) -> Vec<String> {
    cfg.nodes
        .iter()
        .filter_map(Node::as_host)
        .filter(|h| h.project_id.as_deref() == Some(project_id))
        .map(|h| h.id.clone())
        .collect()
}

impl ConfigStore {
    pub fn create_environment(
        &self,
        project_id: &str,
        name: &str,
        kind: EnvironmentKind,
    ) -> Result<Environment, ConfigError> {
        let name = validate::name(name)?;
        self.mutate(|cfg| {
            add(
                project_mut(cfg, project_id)?,
                Environment {
                    id: new_id(),
                    name,
                    kind,
                    variables: Vec::new(),
                },
            )
        })
    }

    /// Renames and changes the kind; rewrites the file only when something changes.
    pub fn update_environment(
        &self,
        project_id: &str,
        environment_id: &str,
        name: &str,
        kind: EnvironmentKind,
    ) -> Result<Environment, ConfigError> {
        let name = validate::name(name)?;
        self.transact(|cfg| {
            let project = project_mut(cfg, project_id)?;
            env_mut(project, environment_id)?;
            if name_taken(project, &name, Some(environment_id)) {
                return Err(ConfigError::Conflict("environment"));
            }
            let env = env_mut(project, environment_id)?;
            let changed = env.name != name || env.kind != kind;
            env.name = name;
            env.kind = kind;
            Ok((env.clone(), changed))
        })
    }

    /// A new environment with the variables of `environment_id`. Secrets keep their name only:
    /// their values live in the keychain under the source environment and are not copied.
    pub fn duplicate_environment(
        &self,
        project_id: &str,
        environment_id: &str,
        name: &str,
        kind: EnvironmentKind,
    ) -> Result<Environment, ConfigError> {
        let name = validate::name(name)?;
        self.mutate(|cfg| {
            let project = project_mut(cfg, project_id)?;
            let variables = env_mut(project, environment_id)?.variables.clone();
            add(
                project,
                Environment {
                    id: new_id(),
                    name,
                    kind,
                    variables,
                },
            )
        })
    }

    /// Removes the environment (the project falls back to no environment if it was active).
    /// Returns it and the ids of every host of the project, for the keychain cleanup.
    pub fn delete_environment(
        &self,
        project_id: &str,
        environment_id: &str,
    ) -> Result<(Environment, Vec<String>), ConfigError> {
        self.mutate(|cfg| {
            let project = project_mut(cfg, project_id)?;
            let i = project
                .environments
                .iter()
                .position(|e| e.id == environment_id)
                .ok_or(ConfigError::NotFound("environment"))?;
            if project.active_environment_id.as_deref() == Some(environment_id) {
                project.active_environment_id = None;
            }
            let env = project.environments.remove(i);
            Ok((env, host_ids(cfg, project_id)))
        })
    }

    /// `None` is "no environment". Rewrites the file only when the choice changes.
    pub fn set_active_environment(
        &self,
        project_id: &str,
        environment_id: Option<&str>,
    ) -> Result<(), ConfigError> {
        self.transact(|cfg| {
            let project = project_mut(cfg, project_id)?;
            if let Some(id) = environment_id {
                env_mut(project, id)?;
            }
            let changed = project.active_environment_id.as_deref() != environment_id;
            project.active_environment_id = environment_id.map(str::to_owned);
            Ok(((), changed))
        })
    }
}

#[cfg(test)]
mod tests;
