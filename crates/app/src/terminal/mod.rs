//! Terminal tabs: a shell on a host's connection, emulated and drawn natively.

use gpui_kit::{App, Window};

/// Opens a new terminal tab on `host_id` (connecting first when needed).
pub fn open(host_id: String, window: &mut Window, cx: &mut App) {
    let _ = (host_id, window, cx);
}
