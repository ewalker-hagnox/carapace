//! Files tabs: the local and remote panes of a host, with the transfer queue.

use gpui_kit::{App, Window};

/// Opens (or focuses) the files tab of `host_id` (connecting first when needed).
pub fn open(host_id: String, window: &mut Window, cx: &mut App) {
    let _ = (host_id, window, cx);
}
