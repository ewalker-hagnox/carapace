//! Keystrokes to the bytes a shell expects (xterm sequences). Plain printable characters are not
//! mapped: they reach the terminal as text through the input handler, which also carries IME
//! composition and dead keys.

use gpui_kit::Keystroke;

/// What a keystroke does in the shell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyInput {
    /// Send these bytes.
    Send(String),
    /// Send nothing, and keep the key from becoming text.
    Swallow,
}

/// The bytes for `keystroke`, or `None` when it is text (or a key for the platform). With
/// `app_cursor` (DECCKM) arrows and Home/End use SS3; `alt_is_meta` sends Alt+key as ESC + key.
pub fn key_input(keystroke: &Keystroke, app_cursor: bool, alt_is_meta: bool) -> Option<KeyInput> {
    let m = &keystroke.modifiers;
    if m.platform {
        return None;
    }
    let code = 1 + u8::from(m.shift) + 2 * u8::from(m.alt) + 4 * u8::from(m.control);
    let modified = code > 1;
    let send = |s: String| Some(KeyInput::Send(s));
    let key = keystroke.key.as_str();
    let cursor = match key {
        "up" => Some('A'),
        "down" => Some('B'),
        "right" => Some('C'),
        "left" => Some('D'),
        "home" => Some('H'),
        "end" => Some('F'),
        _ => None,
    };
    if let Some(c) = cursor {
        return send(if modified {
            format!("\x1b[1;{code}{c}")
        } else if app_cursor {
            format!("\x1bO{c}")
        } else {
            format!("\x1b[{c}")
        });
    }
    let ss3 = match key {
        "f1" => Some('P'),
        "f2" => Some('Q'),
        "f3" => Some('R'),
        "f4" => Some('S'),
        _ => None,
    };
    if let Some(c) = ss3 {
        return send(if modified {
            format!("\x1b[1;{code}{c}")
        } else {
            format!("\x1bO{c}")
        });
    }
    let tilde = match key {
        "insert" => Some(2),
        "delete" => Some(3),
        "pageup" => Some(5),
        "pagedown" => Some(6),
        "f5" => Some(15),
        "f6" => Some(17),
        "f7" => Some(18),
        "f8" => Some(19),
        "f9" => Some(20),
        "f10" => Some(21),
        "f11" => Some(23),
        "f12" => Some(24),
        _ => None,
    };
    if let Some(n) = tilde {
        return send(if modified {
            format!("\x1b[{n};{code}~")
        } else {
            format!("\x1b[{n}~")
        });
    }
    let meta = |s: &str| {
        if m.alt && alt_is_meta {
            format!("\x1b{s}")
        } else {
            s.to_owned()
        }
    };
    match key {
        "enter" => return send(meta("\r")),
        "tab" if m.shift => return send("\x1b[Z".into()),
        "tab" => return send(meta("\t")),
        "escape" => return send(meta("\x1b")),
        "backspace" if m.control => return send(meta("\x08")),
        "backspace" => return send(meta("\x7f")),
        "space" if m.control => return send(meta("\0")),
        "space" if m.alt && alt_is_meta => return send("\x1b ".into()),
        _ => {}
    }
    let mut chars = key.chars();
    let (Some(c), None) = (chars.next(), chars.next()) else {
        return None;
    };
    if m.control {
        if m.shift && c.is_ascii_alphabetic() {
            // Ctrl+Shift letters are the terminal's own commands (copy, paste, find...): an
            // unbound one does nothing rather than typing the letter.
            return Some(KeyInput::Swallow);
        }
        let ctrl = control_char(c)?;
        return send(meta(&ctrl.to_string()));
    }
    if m.alt && alt_is_meta {
        let text = keystroke.key_char.clone().unwrap_or_else(|| c.to_string());
        return send(format!("\x1b{text}"));
    }
    None
}

fn control_char(c: char) -> Option<char> {
    let byte = match c.to_ascii_lowercase() {
        c @ 'a'..='z' => c as u8 - b'a' + 1,
        '@' | '2' | ' ' => 0,
        '[' | '3' => 0x1b,
        '\\' | '4' => 0x1c,
        ']' | '5' => 0x1d,
        '^' | '6' => 0x1e,
        '_' | '-' | '7' | '/' => 0x1f,
        '8' | '?' => 0x7f,
        _ => return None,
    };
    Some(byte as char)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn send(key: &'static str, app_cursor: bool) -> Option<String> {
        match key_input(&Keystroke::parse(key).unwrap(), app_cursor, true) {
            Some(KeyInput::Send(s)) => Some(s),
            Some(KeyInput::Swallow) => Some("<swallow>".into()),
            None => None,
        }
    }

    #[test]
    fn arrows_follow_the_cursor_mode() {
        assert_eq!(send("up", false).as_deref(), Some("\x1b[A"));
        assert_eq!(send("up", true).as_deref(), Some("\x1bOA"));
        assert_eq!(send("left", true).as_deref(), Some("\x1bOD"));
        assert_eq!(send("home", false).as_deref(), Some("\x1b[H"));
        assert_eq!(send("end", true).as_deref(), Some("\x1bOF"));
    }

    #[test]
    fn modified_keys_carry_the_xterm_modifier_code() {
        assert_eq!(send("ctrl-right", true).as_deref(), Some("\x1b[1;5C"));
        assert_eq!(send("shift-up", false).as_deref(), Some("\x1b[1;2A"));
        assert_eq!(send("alt-left", false).as_deref(), Some("\x1b[1;3D"));
        assert_eq!(send("ctrl-delete", false).as_deref(), Some("\x1b[3;5~"));
        assert_eq!(send("shift-f5", false).as_deref(), Some("\x1b[15;2~"));
        assert_eq!(send("ctrl-f1", false).as_deref(), Some("\x1b[1;5P"));
    }

    #[test]
    fn editing_and_function_keys() {
        assert_eq!(send("enter", false).as_deref(), Some("\r"));
        assert_eq!(send("alt-enter", false).as_deref(), Some("\x1b\r"));
        assert_eq!(send("tab", false).as_deref(), Some("\t"));
        assert_eq!(send("shift-tab", false).as_deref(), Some("\x1b[Z"));
        assert_eq!(send("escape", false).as_deref(), Some("\x1b"));
        assert_eq!(send("backspace", false).as_deref(), Some("\x7f"));
        assert_eq!(send("ctrl-backspace", false).as_deref(), Some("\x08"));
        assert_eq!(send("insert", false).as_deref(), Some("\x1b[2~"));
        assert_eq!(send("pageup", false).as_deref(), Some("\x1b[5~"));
        assert_eq!(send("f1", false).as_deref(), Some("\x1bOP"));
        assert_eq!(send("f4", false).as_deref(), Some("\x1bOS"));
        assert_eq!(send("f12", false).as_deref(), Some("\x1b[24~"));
    }

    #[test]
    fn control_and_alt_combinations() {
        assert_eq!(send("ctrl-c", false).as_deref(), Some("\x03"));
        assert_eq!(send("ctrl-w", false).as_deref(), Some("\x17"));
        assert_eq!(send("ctrl-k", false).as_deref(), Some("\x0b"));
        assert_eq!(send("ctrl-space", false).as_deref(), Some("\0"));
        assert_eq!(send("ctrl-[", false).as_deref(), Some("\x1b"));
        assert_eq!(send("ctrl-]", false).as_deref(), Some("\x1d"));
        assert_eq!(send("ctrl-alt-c", false).as_deref(), Some("\x1b\x03"));
        assert_eq!(send("alt-b", false).as_deref(), Some("\x1bb"));
        assert_eq!(send("ctrl-shift-x", false).as_deref(), Some("<swallow>"));
        assert_eq!(send("ctrl-shift-r", false).as_deref(), Some("<swallow>"));
    }

    #[test]
    fn text_is_left_to_the_input_handler() {
        assert_eq!(send("a", false), None);
        assert_eq!(send("shift-a", false), None);
        assert_eq!(send("space", false), None);
        assert_eq!(send("cmd-v", false), None);
        let alt_b = Keystroke::parse("alt-b").unwrap();
        assert_eq!(key_input(&alt_b, false, false), None);
    }

    #[test]
    fn every_control_letter_and_symbol() {
        for (i, c) in ('a'..='z').enumerate() {
            let key: &'static str = format!("ctrl-{c}").leak();
            let expected = ((i as u8 + 1) as char).to_string();
            let got = key_input(&Keystroke::parse(key).unwrap(), false, true);
            assert_eq!(got, Some(KeyInput::Send(expected)), "{key}");
        }
        assert_eq!(send("ctrl-2", false).as_deref(), Some("\0"));
        assert_eq!(send("ctrl-6", false).as_deref(), Some("\x1e"));
        assert_eq!(send("ctrl-/", false).as_deref(), Some("\x1f"));
        assert_eq!(send("ctrl-\\", false).as_deref(), Some("\x1c"));
        assert_eq!(send("ctrl-8", false).as_deref(), Some("\x7f"));
    }

    #[test]
    fn modifiers_on_navigation_and_function_keys() {
        assert_eq!(send("shift-home", true).as_deref(), Some("\x1b[1;2H"));
        assert_eq!(send("ctrl-end", false).as_deref(), Some("\x1b[1;5F"));
        assert_eq!(send("ctrl-pageup", false).as_deref(), Some("\x1b[5;5~"));
        assert_eq!(send("alt-pagedown", false).as_deref(), Some("\x1b[6;3~"));
        assert_eq!(send("shift-delete", false).as_deref(), Some("\x1b[3;2~"));
        assert_eq!(send("alt-f2", false).as_deref(), Some("\x1b[1;3Q"));
        assert_eq!(send("ctrl-shift-f5", false).as_deref(), Some("\x1b[15;6~"));
        assert_eq!(send("ctrl-alt-f12", false).as_deref(), Some("\x1b[24;7~"));
        assert_eq!(send("alt-up", true).as_deref(), Some("\x1b[1;3A"));
        assert_eq!(send("alt-escape", false).as_deref(), Some("\x1b\x1b"));
        assert_eq!(send("alt-tab", false).as_deref(), Some("\x1b\t"));
        assert_eq!(send("alt-backspace", false).as_deref(), Some("\x1b\x7f"));
        assert_eq!(send("alt-space", false).as_deref(), Some("\x1b "));
    }
}
