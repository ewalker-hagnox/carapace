//! What a transfer row shows: progress, state in words, tone.

use carapace_core::error::CommandError;
use carapace_core::transfer::{Direction, TransferState, TransferView};
use gpui_kit::SharedString;
use gpui_kit::assets::IconName;

use crate::files::listing::format_size;
use crate::i18n::{error_text, t, tf};
use crate::ui::TransferTone;

/// Percent done; `None` while the total is unknown (an indeterminate bar).
pub fn progress(job: &TransferView) -> Option<f32> {
    if job.state == TransferState::Done {
        return Some(100.);
    }
    match job.total_bytes {
        Some(0) => Some(if job.state == TransferState::Running {
            0.
        } else {
            100.
        }),
        Some(total) => Some(job.done_bytes.min(total) as f32 * 100. / total as f32),
        None if matches!(
            job.state,
            TransferState::Running | TransferState::WaitingConflict
        ) =>
        {
            None
        }
        None => Some(0.),
    }
}

fn amount(job: &TransferView) -> String {
    let done = format_size(job.done_bytes);
    let bytes = match job.total_bytes {
        None => done,
        Some(total) => tf(
            "transfers.view.bytesOf",
            "{done} of {total}",
            &[("done", &done), ("total", &format_size(total))],
        )
        .to_string(),
    };
    match job.total_files {
        Some(files) if files > 1 => format!(
            "{bytes} · {}",
            tf(
                "transfers.view.filesOf",
                "{done} of {total} files",
                &[
                    ("done", &job.done_files.to_string()),
                    ("total", &files.to_string())
                ],
            )
        ),
        _ => bytes,
    }
}

pub fn state_text(job: &TransferView) -> SharedString {
    let skipped = job.skipped.to_string();
    match job.state {
        TransferState::Queued => t("transfers.view.queued", "Queued"),
        TransferState::Running => amount(job).into(),
        TransferState::WaitingConflict => t("transfers.view.waiting", "Waiting for a decision"),
        TransferState::Done => tf(
            "transfers.view.done",
            "{skipped, plural, =0 {Done} other {Done · # skipped}}",
            &[("skipped", &skipped)],
        ),
        TransferState::Failed => {
            let message = match &job.error {
                Some(e) => error_text(&CommandError::new(e.code, e.text.clone())),
                None => t("transfers.view.unexpected", "Unexpected error"),
            };
            tf(
                "transfers.view.failed",
                "Failed: {message}",
                &[("message", &message)],
            )
        }
        TransferState::Cancelled => tf(
            "transfers.view.cancelled",
            "{skipped, plural, =0 {Cancelled} other {Cancelled · # skipped}}",
            &[("skipped", &skipped)],
        ),
    }
}

pub fn tone(job: &TransferView) -> TransferTone {
    match job.state {
        TransferState::Queued | TransferState::Running => TransferTone::Active,
        TransferState::WaitingConflict => TransferTone::Waiting,
        TransferState::Done => TransferTone::Done,
        TransferState::Failed => TransferTone::Failed,
        TransferState::Cancelled => TransferTone::Cancelled,
    }
}

pub fn icon(direction: Direction) -> IconName {
    match direction {
        Direction::Upload => IconName::Upload,
        Direction::Download => IconName::Download,
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::job;
    use super::*;

    #[test]
    fn progress_follows_bytes_and_state() {
        let mut j = job("j", TransferState::Running);
        j.done_bytes = 5;
        assert_eq!(progress(&j), Some(50.));
        j.total_bytes = None;
        assert_eq!(progress(&j), None);
        j.state = TransferState::Queued;
        assert_eq!(progress(&j), Some(0.));
        j.state = TransferState::Done;
        assert_eq!(progress(&j), Some(100.));
        j.state = TransferState::Running;
        j.total_bytes = Some(0);
        assert_eq!(progress(&j), Some(0.));
    }

    #[test]
    fn state_texts() {
        let mut j = job("j", TransferState::Done);
        assert_eq!(state_text(&j), "Done");
        j.skipped = 2;
        assert_eq!(state_text(&j), "Done · 2 skipped");
        j.state = TransferState::Running;
        j.done_bytes = 2048;
        j.total_bytes = Some(4096);
        j.total_files = Some(3);
        assert_eq!(state_text(&j), "2.0 KiB of 4.0 KiB · 0 of 3 files");
        j.state = TransferState::Failed;
        assert_eq!(state_text(&j), "Failed: Unexpected error");
    }
}
