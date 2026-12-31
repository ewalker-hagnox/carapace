//! Text rules of OpenSSH's `readconf.c`: keyword splitting, argument quoting, patterns.

use super::work::Work;

/// The longest pattern compared, and the longest text: a name is far shorter. Together they
/// bound one comparison.
pub(super) const MAX_PATTERN_BYTES: usize = 512;

const SPACE: [char; 4] = [' ', '\t', '\r', '\n'];

/// `strdelim`: the next word and what follows. One `=` counts as a separator, and quotes may
/// surround a part of the word. `None`: a quote is not closed.
fn delimited(s: &str) -> Option<(String, &str)> {
    let Some(at) = s.find(|c| SPACE.contains(&c) || c == '"' || c == '=') else {
        return Some((s.to_owned(), ""));
    };
    let (word, rest) = s.split_at(at);
    if let Some(quoted) = rest.strip_prefix('"') {
        let end = quoted.find('"')?;
        let after = quoted[end + 1..].trim_start_matches(SPACE);
        return Some((format!("{word}{}", &quoted[..end]), after));
    }
    let equals = rest.starts_with('=');
    let mut after = rest[1..].trim_start_matches(SPACE);
    if !equals && let Some(r) = after.strip_prefix('=') {
        after = r.trim_start_matches(SPACE);
    }
    Some((word.to_owned(), after))
}

/// A line cut into its keyword and the rest, as `ssh` does; `Ok(None)` for a blank line or a
/// comment, `Err` when the keyword has an unclosed quote.
pub(super) fn keyword(line: &str) -> Result<Option<(String, &str)>, ()> {
    let line = line.trim_end_matches(|c| SPACE.contains(&c) || c == '\x0c');
    let (mut word, mut rest) = delimited(line).ok_or(())?;
    if word.is_empty() {
        (word, rest) = delimited(rest).ok_or(())?;
    }
    if word.is_empty() || word.starts_with('#') {
        return Ok(None);
    }
    Ok(Some((word, rest.trim_start_matches(SPACE))))
}

/// `argv_split`: arguments with quotes and backslash escapes; `#` at the start of an argument
/// ends the line. `None`: a quote is not closed.
pub(super) fn arguments(s: &str) -> Option<Vec<String>> {
    let mut out = Vec::new();
    let mut chars = s.chars().peekable();
    loop {
        while chars.next_if(|c| matches!(c, ' ' | '\t')).is_some() {}
        match chars.peek() {
            None | Some('#') => return Some(out),
            Some(_) => {}
        }
        let mut arg = String::new();
        let mut quote = None;
        while let Some(c) = chars.next() {
            match (c, quote) {
                ('\\', _) => {
                    let escaped = chars.next_if(|n| {
                        matches!(n, '\'' | '"' | '\\') || (quote.is_none() && *n == ' ')
                    });
                    arg.push(escaped.unwrap_or('\\'));
                }
                (' ' | '\t', None) => break,
                ('"' | '\'', None) => quote = Some(c),
                (c, Some(q)) if c == q => quote = None,
                (c, _) => arg.push(c),
            }
        }
        if quote.is_some() {
            return None;
        }
        out.push(arg);
    }
}

/// `match_pattern`: `*` and `?`, case-sensitive. Never exponential; `work` pays for each step.
pub(super) fn matches(work: &Work, text: &str, pattern: &str) -> bool {
    paid(work, text, pattern, false)
}

fn paid(work: &Work, text: &str, pattern: &str, any_case: bool) -> bool {
    let mut steps = 1;
    let found = compare(text, pattern, any_case, &mut steps);
    work.spend(steps);
    found
}

fn compare(text: &str, pattern: &str, any_case: bool, steps: &mut usize) -> bool {
    let same = |a: u8, b: u8| a == b || (any_case && a.eq_ignore_ascii_case(&b));
    let (text, pattern) = (text.as_bytes(), pattern.as_bytes());
    let (mut t, mut p) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while t < text.len() {
        *steps += 1;
        match pattern.get(p) {
            Some(b'*') => {
                star = Some((p, t));
                p += 1;
            }
            Some(&c) if c == b'?' || same(c, text[t]) => {
                t += 1;
                p += 1;
            }
            _ => match star {
                Some((at, from)) => {
                    star = Some((at, from + 1));
                    t = from + 1;
                    p = at + 1;
                }
                None => return false,
            },
        }
    }
    pattern[p..].iter().all(|&c| c == b'*')
}

/// `match_hostname`: a comma-separated list, ignoring case; a matching `!pattern` wins.
pub(super) fn matches_list(work: &Work, text: &str, list: &str) -> bool {
    work.spend(list.len());
    let mut found = false;
    for pattern in list.split(',') {
        match pattern.strip_prefix('!') {
            Some(p) if paid(work, text, p, true) => return false,
            Some(_) => {}
            None => found |= paid(work, text, pattern, true),
        }
    }
    found
}

/// Whether every pattern of a list can be compared.
pub(super) fn list_fits(list: &str) -> bool {
    list.split(',').all(|p| p.len() <= MAX_PATTERN_BYTES)
}

#[cfg(test)]
mod tests {
    use super::super::work::Cancel;
    use super::*;

    fn matches(text: &str, pattern: &str) -> bool {
        super::matches(&Work::new(&Cancel::default()), text, pattern)
    }

    fn matches_list(text: &str, list: &str) -> bool {
        super::matches_list(&Work::new(&Cancel::default()), text, list)
    }

    fn key(line: &str) -> Option<(String, &str)> {
        keyword(line).unwrap()
    }

    #[test]
    fn keywords_are_cut_as_ssh_does() {
        for line in [
            "Port 22",
            "Port=22",
            "Port = 22",
            "\tPort\t=\t22 \r",
            "\"Port\" 22",
            "Po\"rt\" 22",
        ] {
            assert_eq!(key(line), Some(("Port".into(), "22")), "{line:?}");
        }
        assert_eq!(key("User==x"), Some(("User".into(), "=x")));
        assert_eq!(key("Port"), Some(("Port".into(), "")));
        for blank in ["", "   ", "# Port 22", "  #x"] {
            assert_eq!(key(blank), None, "{blank:?}");
        }
        assert!(keyword("Po\"rt 22").is_err());
    }

    #[test]
    fn arguments_follow_quotes_escapes_and_comments() {
        let args = |s: &str| arguments(s).unwrap();
        assert_eq!(args(r#""a b" c # d"#), ["a b", "c"]);
        assert_eq!(args(r"a#b 'c d'\ e"), ["a#b", "c d e"]);
        assert_eq!(args(r#""C:\\Users\\x y\\id""#), [r"C:\Users\x y\id"]);
        assert_eq!(args(r"C:\Users\me"), [r"C:\Users\me"]);
        assert_eq!(args(r#""""#), [""]);
        assert!(args("  # x").is_empty());
        assert_eq!(arguments("\"a"), None);
    }

    #[test]
    fn patterns_match_case_sensitively_and_lists_do_not() {
        assert!(matches("db-1.example", "db-?.*"));
        assert!(matches("", "*"));
        assert!(matches("abcabd", "*abd"));
        assert!(!matches("Foo", "foo"));
        assert!(!matches("foo", "fo"));
        let long = "a".repeat(5000);
        assert!(!matches(&long, &format!("{}b", "a*".repeat(200))));
        assert!(matches_list("Foo", "bar,FOO"));
        assert!(!matches_list("foo", "*,!f*"));
        assert!(!matches_list("foo", "!bar"));
    }
}
