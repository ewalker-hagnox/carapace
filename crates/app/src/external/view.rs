//! What the Edited files page and the alerts say about an edited file: state words, reasons,
//! row actions. Plain functions of the file and its host's name.

use carapace_core::external::{EditedFile, State};
use gpui_kit::SharedString;
use gpui_kit::assets::IconName;

use crate::editor::MAX_EDIT_BYTES;
use crate::i18n::{error_text, t, tf};

/// Largest file opened in an external editor; the backend refuses larger ones too.
pub const MAX_EXTERNAL_BYTES: u64 = 1024 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    /// In progress: a spinner goes with the word.
    Busy,
    Positive,
    Neutral,
    Warning,
    Negative,
}

/// Shape, colour and word of a state: never colour alone.
pub struct Look {
    pub tone: Tone,
    pub icon: Option<IconName>,
    pub word: SharedString,
}

/// Local time, "14:02".
pub fn clock_time(ms: u64) -> String {
    local(ms).map_or_else(String::new, |d| d.format("%H:%M").to_string())
}

/// Local day and time, "3 Nov, 23:10".
pub fn day_time(ms: u64) -> String {
    local(ms).map_or_else(String::new, |d| d.format("%-d %b, %H:%M").to_string())
}

fn local(ms: u64) -> Option<chrono::DateTime<chrono::Local>> {
    let ms = i64::try_from(ms).ok()?;
    chrono::DateTime::from_timestamp_millis(ms).map(|d| d.with_timezone(&chrono::Local))
}

pub fn state_look(file: &EditedFile) -> Look {
    let look = |tone, icon, word| Look { tone, icon, word };
    match file.state {
        State::Opening => look(
            Tone::Busy,
            None,
            t("externalEditor.view.opening", "Opening…"),
        ),
        State::Uploading => look(
            Tone::Busy,
            None,
            t("externalEditor.view.uploading", "Uploading…"),
        ),
        State::Synced => look(
            Tone::Positive,
            Some(IconName::CircleCheck),
            match file.last_uploaded_at {
                None => t("externalEditor.view.noChanges", "No changes"),
                Some(at) => tf(
                    "externalEditor.view.uploaded",
                    "Uploaded {time}",
                    &[("time", &clock_time(at))],
                ),
            },
        ),
        State::Disconnected => look(
            Tone::Neutral,
            Some(IconName::Unplug),
            t("externalEditor.view.disconnected", "Disconnected"),
        ),
        State::Conflict => look(
            Tone::Warning,
            Some(IconName::TriangleAlert),
            t("externalEditor.view.changedOnServer", "Changed on server"),
        ),
        State::Failed => look(
            Tone::Negative,
            Some(IconName::CircleX),
            t("externalEditor.view.uploadFailed", "Upload failed"),
        ),
        State::Waiting => look(
            Tone::Neutral,
            Some(IconName::Unplug),
            t("externalEditor.view.waiting", "Waiting for connection"),
        ),
        State::Recovered => look(
            Tone::Warning,
            Some(IconName::RotateCcw),
            match file.recovered_at {
                None => t("externalEditor.view.notUploaded", "Not uploaded"),
                Some(at) => tf(
                    "externalEditor.view.notUploadedFrom",
                    "Not uploaded (from {date})",
                    &[("date", &day_time(at))],
                ),
            },
        ),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowAction {
    Resolve,
    Retry,
    Reconnect,
    Upload,
}

pub fn row_action(file: &EditedFile) -> Option<(RowAction, SharedString)> {
    Some(match file.state {
        State::Conflict => (
            RowAction::Resolve,
            t("externalEditor.rowAction.resolve", "Resolve"),
        ),
        State::Failed => (
            RowAction::Retry,
            t("externalEditor.rowAction.retry", "Retry"),
        ),
        State::Waiting => (
            RowAction::Reconnect,
            t("externalEditor.rowAction.reconnect", "Reconnect"),
        ),
        State::Recovered => (
            RowAction::Upload,
            t("externalEditor.rowAction.upload", "Upload"),
        ),
        _ => return None,
    })
}

fn error_code(file: &EditedFile) -> Option<&'static str> {
    file.error.as_ref().map(|e| e.code)
}

/// Failures nothing overrides, so no Retry nor Overwrite: the host reaches another server, or
/// the server's new content is something the system opener would run.
pub fn locked_failure(file: &EditedFile) -> bool {
    file.state == State::Failed && matches!(error_code(file), Some("host_changed" | "blocked_type"))
}

pub fn extension_of(name: &str) -> &str {
    match name.rfind('.') {
        Some(dot) if dot > 0 => &name[dot + 1..],
        _ => "",
    }
}

/// "deploy.bat would be run, not opened, by your system. Choose an editor app …".
pub fn blocked_type_text(name: &str) -> SharedString {
    let ext = extension_of(name);
    if ext.is_empty() {
        tf(
            "externalEditor.view.blockedTypeFile",
            "{name} would be run, not opened, by your system. Choose an editor app in Settings to edit this file.",
            &[("name", name)],
        )
    } else {
        tf(
            "externalEditor.view.blockedTypeExt",
            "{name} would be run, not opened, by your system. Choose an editor app in Settings to edit .{ext} files.",
            &[("name", name), ("ext", ext)],
        )
    }
}

/// Why the file can no longer be uploaded or opened. `host` is `None` when the host is gone.
pub fn upload_blocker(file: &EditedFile, host: Option<&str>) -> Option<SharedString> {
    if locked_failure(file) {
        return Some(match (error_code(file), host) {
            (Some("blocked_type"), _) => t(
                "externalEditor.view.wouldRun",
                "Your system would run this file",
            ),
            (_, None) => t(
                "externalEditor.view.unknownOtherServer",
                "The host now points to another server",
            ),
            (_, Some(host)) => tf(
                "externalEditor.view.otherServer",
                "{host} now points to another server",
                &[("host", host)],
            ),
        });
    }
    if !file.can_upload || host.is_none() {
        return Some(match host {
            None => t(
                "externalEditor.view.unknownGone",
                "The host no longer exists",
            ),
            Some(host) => tf(
                "externalEditor.view.hostGone",
                "{host} no longer exists",
                &[("host", host)],
            ),
        });
    }
    None
}

/// Why an upload failed, in the user's words. `host` is `None` when the host is gone.
pub fn failure_reason(file: &EditedFile, host: Option<&str>) -> Option<SharedString> {
    let error = file.error.as_ref()?;
    let the_server = t("externalEditor.view.theServer", "the server");
    let name = host.unwrap_or(&the_server);
    Some(match error.code {
        "permission_denied" => tf(
            "externalEditor.view.permissionDenied",
            "Permission denied on {host}.",
            &[("host", name)],
        ),
        "not_found" => tf(
            "externalEditor.view.folderGone",
            "The folder no longer exists on {host}.",
            &[("host", name)],
        ),
        "network" | "not_connected" => t(
            "externalEditor.view.connectionLost",
            "Connection lost during the upload.",
        ),
        "host_changed" => match host {
            None => t(
                "externalEditor.view.unknownHostChanged",
                "The host now points to another server. Nothing was sent. Copy your changes out with Show in folder, then stop editing.",
            ),
            Some(host) => tf(
                "externalEditor.view.hostChanged",
                "{host} now points to another server. Nothing was sent. Copy your changes out with Show in folder, then stop editing.",
                &[("host", host)],
            ),
        },
        "blocked_type" => t(
            "externalEditor.view.blockedType",
            "Your system would run this file. Choose an editor app in Settings.",
        ),
        _ => {
            let text = &error.text;
            error_text(&carapace_core::error::CommandError {
                code: error.code,
                message: text.message.clone(),
                key: text.key,
                params: text.params.clone(),
            })
        }
    })
}

/// "a, b, c, d, e and 2 more".
pub fn name_list(names: &[String], max: usize) -> String {
    if names.len() <= max {
        return names.join(", ");
    }
    tf(
        "externalEditor.view.nameListMore",
        "{names} and {count} more",
        &[
            ("names", &names[..max].join(", ")),
            ("count", &(names.len() - max).to_string()),
        ],
    )
    .to_string()
}

/// Extra sentences of a host, collection, project or environment delete confirmation.
pub fn delete_lines(affected: &[EditedFile]) -> String {
    if affected.is_empty() {
        return String::new();
    }
    let lost: Vec<&str> = affected
        .iter()
        .filter(|f| f.not_uploaded)
        .map(|f| f.name.as_str())
        .collect();
    let mut out = format!(
        " {}",
        tf(
            "externalEditor.view.deleteStops",
            "{count, plural, one {1 file open in an external editor will stop syncing.} other {# files open in an external editor will stop syncing.}}",
            &[("count", &affected.len().to_string())],
        )
    );
    if !lost.is_empty() {
        out.push(' ');
        out.push_str(&tf(
            "externalEditor.view.deleteLost",
            "Changes not uploaded in {names} will be lost.",
            &[("names", &lost.join(", "))],
        ));
    }
    out
}

/// Why "Open in built-in editor" is unavailable for a file.
pub fn builtin_blocker(file: &EditedFile) -> Option<SharedString> {
    if file.not_uploaded {
        return Some(t(
            "externalEditor.actions.uploadOrDiscard",
            "Upload or discard your changes first",
        ));
    }
    (file.size > MAX_EDIT_BYTES).then(|| {
        t(
            "externalEditor.actions.tooLargeBuiltIn",
            "Too large to edit (max 5 MiB)",
        )
    })
}

#[cfg(test)]
mod tests {
    use carapace_core::external::ErrorView;
    use carapace_core::text::Text;

    use super::*;

    pub(crate) fn file(state: State) -> EditedFile {
        EditedFile {
            id: "e1".into(),
            host_id: "h1".into(),
            environment_id: None,
            remote_path: "/srv/app.env".into(),
            name: "app.env".into(),
            state,
            conflict: None,
            error: None,
            opened_at: 0,
            last_synced_at: None,
            last_uploaded_at: None,
            recovered_at: None,
            size: 10,
            not_uploaded: state.not_uploaded(),
            needs_attention: state.needs_attention(),
            watched: true,
            can_upload: true,
        }
    }

    fn failed(code: &'static str) -> EditedFile {
        EditedFile {
            error: Some(ErrorView {
                code,
                text: Box::new(Text::plain("x")),
            }),
            ..file(State::Failed)
        }
    }

    #[test]
    fn every_state_has_a_word_and_needing_ones_an_action() {
        assert_eq!(state_look(&file(State::Synced)).word, "No changes");
        assert_eq!(state_look(&file(State::Conflict)).tone, Tone::Warning);
        assert_eq!(
            row_action(&file(State::Conflict)).map(|a| a.0),
            Some(RowAction::Resolve)
        );
        assert_eq!(
            row_action(&file(State::Recovered)).map(|a| a.0),
            Some(RowAction::Upload)
        );
        assert!(row_action(&file(State::Synced)).is_none());
    }

    #[test]
    fn locked_failures_block_uploads() {
        assert!(locked_failure(&failed("host_changed")));
        assert!(!locked_failure(&failed("permission_denied")));
        assert_eq!(
            upload_blocker(&failed("host_changed"), Some("web")).unwrap(),
            "web now points to another server"
        );
        assert_eq!(
            upload_blocker(&file(State::Synced), None).unwrap(),
            "The host no longer exists"
        );
        assert!(upload_blocker(&file(State::Synced), Some("web")).is_none());
        assert_eq!(
            failure_reason(&failed("permission_denied"), None).unwrap(),
            "Permission denied on the server."
        );
    }

    #[test]
    fn delete_lines_name_the_unsent_changes() {
        assert_eq!(delete_lines(&[]), "");
        let lines = delete_lines(&[file(State::Synced), file(State::Waiting)]);
        assert_eq!(
            lines,
            " 2 files open in an external editor will stop syncing. Changes not uploaded in app.env will be lost."
        );
        let names: Vec<String> = (0..7).map(|i| format!("f{i}")).collect();
        assert_eq!(name_list(&names, 5), "f0, f1, f2, f3, f4 and 2 more");
    }

    #[test]
    fn the_built_in_editor_needs_an_uploaded_small_file() {
        assert!(builtin_blocker(&file(State::Synced)).is_none());
        assert!(builtin_blocker(&file(State::Waiting)).is_some());
        let big = EditedFile {
            size: MAX_EDIT_BYTES + 1,
            ..file(State::Synced)
        };
        assert!(builtin_blocker(&big).is_some());
        assert_eq!(
            blocked_type_text("run.bat"),
            "run.bat would be run, not opened, by your system. Choose an editor app in Settings to edit .bat files."
        );
    }
}
