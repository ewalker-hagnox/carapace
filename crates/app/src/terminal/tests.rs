use std::sync::Arc;

use alacritty_terminal::index::{Column, Line};
use carapace_core::terminal::{CloseReason, TerminalEvent, TerminalManager};
use futures::channel::mpsc;
use gpui_kit::base::Root;
use gpui_kit::test::{TestInput, TestWindowExt as _};
use gpui_kit::{
    AppContext as _, Bounds, ElementInputHandler, Entity, KeyBinding, TestAppContext, WindowHandle,
    point, px, size,
};

use super::view::{Phase, TerminalView};
use crate::shell::workspace::TabItem as _;
use crate::ui::DotStatus;

struct Fixture {
    window: WindowHandle<Root>,
    view: Entity<TerminalView>,
    output: mpsc::UnboundedSender<TerminalEvent>,
}

fn open(cx: &mut TestAppContext) -> Fixture {
    cx.update(|cx| {
        gpui_kit::init(cx);
        super::init(cx);
        // The shell's own binding, which a terminal must leave to the shell.
        cx.bind_keys([KeyBinding::new("ctrl-w", crate::shell::CloseTab, None)]);
    });
    let mut content = None;
    let window = cx.open_window(size(px(800.), px(600.)), |window, cx| {
        let terminals = Arc::new(TerminalManager::default());
        let view = cx.new(|cx| TerminalView::new("h1".into(), 1, terminals, cx));
        content = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = content.unwrap();
    let (output, rx) = mpsc::unbounded();
    cx.update_window(window.into(), |_, window, cx| {
        view.update(cx, |v, cx| {
            v.open_for_test("t1", rx, cx);
            window.focus(&v.focus, cx);
        });
        window.render_frame(cx);
    })
    .unwrap();
    Fixture {
        window,
        view,
        output,
    }
}

fn row_text(view: &Entity<TerminalView>, row: i32, cx: &mut TestAppContext) -> String {
    view.read_with(cx, |v, _| {
        let term = v.emulator.term();
        let line = &term.grid()[Line(row)];
        let cols = v.emulator.size().cols as usize;
        (0..cols)
            .map(|c| line[Column(c)].c)
            .collect::<String>()
            .trim_end()
            .to_owned()
    })
}

#[gpui_kit::test]
fn renders_the_shell_output_and_fits_the_grid_to_the_window(cx: &mut TestAppContext) {
    let f = open(cx);
    let data = data_encoding::BASE64.encode(b"hello\r\nworld");
    f.output
        .unbounded_send(TerminalEvent::Data { data })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(row_text(&f.view, 0, cx), "hello");
    assert_eq!(row_text(&f.view, 1, cx), "world");
    let (grid, info) = f
        .view
        .read_with(cx, |v, cx| (v.emulator.size(), v.tab_info(cx)));
    assert!(grid.cols > 80 && grid.rows > 24, "{grid:?}");
    assert_eq!(info.title.as_ref(), "Terminal 1");
    assert_eq!(info.status, DotStatus::Connected);
    assert_eq!(info.host_id.as_deref(), Some("h1"));
}

#[gpui_kit::test]
fn forwards_keys_and_text_to_the_shell(cx: &mut TestAppContext) {
    let f = open(cx);
    cx.update_window(f.window.into(), |_, window, cx| {
        window.press("enter", cx);
        window.press("ctrl-c", cx);
        window.press("ctrl-w", cx);
        window.press("up", cx);
        let bounds = Bounds::new(point(px(0.), px(0.)), size(px(800.), px(600.)));
        TestInput::new(ElementInputHandler::new(bounds, f.view.clone()), window)
            .commit_text("ls -la", cx);
    })
    .unwrap();
    let sent = f.view.read_with(cx, |v, _| v.sent.clone());
    assert_eq!(sent, ["\r", "\x03", "\x17", "\x1b[A", "ls -la"]);
}

#[gpui_kit::test]
fn pastes_safe_text_bracketed_when_the_program_asks(cx: &mut TestAppContext) {
    let f = open(cx);
    let data = data_encoding::BASE64.encode(b"\x1b[?2004h");
    f.output
        .unbounded_send(TerminalEvent::Data { data })
        .unwrap();
    cx.run_until_parked();
    f.view
        .update(cx, |v, cx| v.paste_text("echo a\x1b\necho b", cx));
    let sent = f.view.read_with(cx, |v, _| v.sent.clone());
    assert_eq!(sent, ["\x1b[200~echo a\recho b\x1b[201~"]);
}

#[gpui_kit::test]
fn a_closed_shell_ends_the_tab_and_offers_reopen(cx: &mut TestAppContext) {
    let f = open(cx);
    f.output
        .unbounded_send(TerminalEvent::Closed {
            reason: CloseReason::ConnectionLost,
        })
        .unwrap();
    cx.run_until_parked();
    let (phase, status) = f
        .view
        .read_with(cx, |v, cx| (v.phase().clone(), v.tab_info(cx).status));
    assert_eq!(phase, Phase::Ended(CloseReason::ConnectionLost));
    assert_eq!(status, DotStatus::Lost);
    cx.update_window(f.window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("terminal-reopen").is_some());
        window.press("a", cx);
        window.press("enter", cx);
    })
    .unwrap();
    assert!(f.view.read_with(cx, |v, _| v.sent.is_empty()));
}
