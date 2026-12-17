//! The native file and folder pickers of the key dialogs and the host editor. One at a time.

use carapace_core::error::CommandError;
use carapace_core::key_edit;
use carapace_core::keys::{self, PickerGuard};
use carapace_core::native_text::{self, NativeText};
use gpui_kit::{App, PathPromptOptions, Task};

/// `Ok(None)` when the user closed the picker.
pub fn pick(folder: bool, cx: &mut App) -> Task<Result<Option<String>, CommandError>> {
    let Some((guard, _)) = PickerGuard::acquire() else {
        return Task::ready(Err(key_edit::picker_busy()));
    };
    let title = native_text::get(if folder {
        NativeText::PickKeyFolder
    } else {
        NativeText::PickKeyFile
    });
    let answer = cx.prompt_for_paths(PathPromptOptions {
        files: !folder,
        directories: folder,
        multiple: false,
        prompt: Some(title.into()),
    });
    cx.spawn(async move |_| {
        let picked = answer.await;
        drop(guard);
        let paths = match picked {
            Ok(Ok(paths)) => paths,
            _ => return Err(key_edit::picker_failed()),
        };
        match paths.and_then(|p| p.into_iter().next()) {
            Some(path) => Ok(Some(keys::picked_path(path)?)),
            None => Ok(None),
        }
    })
}
