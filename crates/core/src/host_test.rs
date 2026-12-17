//! "Test connection" of a host form as typed, not the saved host: handshake, host key check,
//! authentication, then disconnect. Nothing is saved; a typed credential is never stored.

use crate::config::{ConfigStore, HostInput};
use crate::error::CommandError;
use crate::keychain::check_secret;
use crate::resolve::{self, required};
use crate::ssh::{Credential, Emit, HostTestResult, SshManager, Target};

type Res<T> = Result<T, CommandError>;

const MAX_TEST_ID_CHARS: usize = 128;

fn check_test_id(test_id: &str) -> Res<()> {
    required("testId", test_id)?;
    if test_id.chars().count() > MAX_TEST_ID_CHARS {
        return Err(CommandError::new(
            "invalid_input",
            crate::text!(
                "errors.ssh.testIdTooLong",
                "testId is longer than {max} characters",
                max = MAX_TEST_ID_CHARS
            ),
        ));
    }
    Ok(())
}

fn optional<'a>(name: &str, value: &'a Option<String>) -> Res<Option<&'a str>> {
    match value.as_deref() {
        Some(v) => required(name, v).map(|()| Some(v)),
        None => Ok(None),
    }
}

/// The host form a test runs on and where it is resolved: in the scope `project_id` (None:
/// Home), under `environment_id` of that project or none. `host_id` (the host being edited)
/// makes its saved connection secret for that environment a candidate.
#[derive(Debug, Clone, PartialEq)]
pub struct Draft {
    pub host: HostInput,
    pub project_id: Option<String>,
    pub host_id: Option<String>,
    pub environment_id: Option<String>,
}

/// The draft resolved with the variables of its scope: what the test will connect to.
pub fn target(store: &ConfigStore, draft: &Draft) -> Res<Target> {
    let project_id = optional("projectId", &draft.project_id)?;
    let host_id = optional("hostId", &draft.host_id)?;
    let environment_id = optional("environmentId", &draft.environment_id)?;
    resolve::draft_target(store, &draft.host, project_id, host_id, environment_id)
}

/// Runs one test under `test_id`. Dropping the future cancels it: the socket closes and a
/// pending host key prompt resolves as rejected.
pub async fn run(
    store: &ConfigStore,
    ssh: &SshManager,
    draft: &Draft,
    test_id: &str,
    emit: Emit,
    credential: Option<Credential>,
) -> Res<HostTestResult> {
    check_test_id(test_id)?;
    // Registered first, so a cancel sent while the draft is resolved is not lost.
    let ticket = ssh.start_test(test_id)?;
    if let Some(c) = &credential {
        check_secret(&c.secret)?;
    }
    let target = target(store, draft)?;
    Ok(ssh.probe(ticket, &target, credential, emit).await?)
}

pub fn cancel(ssh: &SshManager, test_id: &str) -> Res<()> {
    check_test_id(test_id)?;
    Ok(ssh.cancel_test(test_id)?)
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod e2e_tests;
