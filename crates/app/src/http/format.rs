//! Text helpers of the request tab: durations, sizes, JSON.

/// "124 ms", "1.2 s" from a second.
pub fn duration(ms: u64) -> String {
    if ms < 1000 {
        format!("{ms} ms")
    } else {
        format!("{:.1} s", ms as f64 / 1000.0)
    }
}

/// "512 B", "1.5 KB", "3.2 MB" (1024 based).
pub fn size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// Bodies over this size are shown as received, never reformatted.
pub const PRETTY_CAP: usize = 1024 * 1024;

/// `text` indented with two spaces when it is JSON and not too large.
pub fn pretty_json(text: &str) -> Option<String> {
    if text.len() > PRETTY_CAP || text.trim().is_empty() {
        return None;
    }
    serde_json::from_str::<serde_json::Value>(text).ok()?;
    Some(reindent(text))
}

/// Re-indents valid JSON with two spaces, keys and numbers kept as written.
fn reindent(text: &str) -> String {
    let mut out = String::with_capacity(text.len() * 2);
    let mut depth = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    let newline = |out: &mut String, depth: usize| {
        out.push('\n');
        out.extend(std::iter::repeat_n("  ", depth));
    };
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if in_string {
            out.push(c);
            match c {
                '\\' if !escaped => escaped = true,
                '"' if !escaped => in_string = false,
                _ => escaped = false,
            }
            continue;
        }
        match c {
            '"' => {
                in_string = true;
                out.push(c);
            }
            '{' | '[' => {
                out.push(c);
                while chars.peek().is_some_and(|n| n.is_whitespace()) {
                    chars.next();
                }
                if chars.peek().is_some_and(|n| matches!(n, '}' | ']')) {
                    out.push(chars.next().unwrap_or(' '));
                } else {
                    depth += 1;
                    newline(&mut out, depth);
                }
            }
            '}' | ']' => {
                depth = depth.saturating_sub(1);
                newline(&mut out, depth);
                out.push(c);
            }
            ',' => {
                out.push(c);
                newline(&mut out, depth);
            }
            ':' => out.push_str(": "),
            c if c.is_whitespace() => {}
            c => out.push(c),
        }
    }
    out
}

/// Whether a content type is JSON (`application/json`, `application/problem+json`...).
pub fn is_json(content_type: Option<&str>) -> bool {
    content_type.is_some_and(|c| {
        let essence = c
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        essence == "application/json" || essence.ends_with("+json")
    })
}

fn is_name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-')
}

/// Replaces each `${name}` outside a JSON string with what `with` returns for its index and
/// name, and gives the names in order. `$$` stays as written.
fn swap_references(text: &str, with: impl Fn(usize, &str) -> String) -> (String, Vec<String>) {
    let mut out = String::with_capacity(text.len());
    let mut names = Vec::new();
    let mut in_string = false;
    let mut escaped = false;
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        if in_string {
            out.push(c);
            match c {
                '\\' if !escaped => escaped = true,
                '"' if !escaped => in_string = false,
                _ => escaped = false,
            }
            rest = &rest[c.len_utf8()..];
            continue;
        }
        if c == '"' {
            in_string = true;
        } else if let Some(after) = rest.strip_prefix("${")
            && let Some(end) = after.find('}')
            && end > 0
            && after[..end].chars().all(is_name_char)
        {
            let name = &after[..end];
            out.push_str(&with(names.len(), name));
            names.push(name.to_owned());
            rest = &after[end + 1..];
            continue;
        }
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    (out, names)
}

/// The 1-based line of the first JSON syntax error, references taken as values; `None` when
/// it parses or is blank.
pub fn json_error_line(text: &str) -> Option<usize> {
    if text.trim().is_empty() {
        return None;
    }
    let (replaced, _) = swap_references(text, |_, _| "0".into());
    match serde_json::from_str::<serde_json::Value>(&replaced) {
        Ok(_) => None,
        Err(e) => Some(e.line().max(1)),
    }
}

/// A request body formatted with two spaces, its references kept unquoted where they were.
/// `None` when it does not parse.
pub fn format_json_template(text: &str) -> Option<String> {
    let marker = |i: usize| format!("\"__carapace_ref_{i}__\"");
    let (replaced, names) = swap_references(text, |i, _| marker(i));
    let mut pretty = pretty_json(&replaced)?;
    for (i, name) in names.iter().enumerate() {
        pretty = pretty.replacen(&marker(i), &format!("${{{name}}}"), 1);
    }
    Some(pretty)
}

/// A header the send adds unless the request sets its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutoHeader {
    pub name: &'static str,
    /// `None` when only known at send time; `hint` says where it comes from.
    pub value: Option<String>,
    pub hint: Option<AutoHint>,
    /// An enabled header of the request has the same name and replaces this one.
    pub overridden: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutoHint {
    Host,
    Length,
}

/// The headers the core adds at send time, in its order (`http::build`). `url` is the
/// resolved URL when the preview has one. Authorization only ever shows the mask.
pub fn automatic_headers(
    draft: &carapace_core::config::model::RequestDefinition,
    url: Option<&str>,
) -> Vec<AutoHeader> {
    use carapace_core::config::model::{RequestAuth, RequestBody};
    let host = url.and_then(|u| url_host(u)).filter(|h| !h.is_empty());
    let mut list = vec![
        (
            "Host",
            host.clone(),
            host.is_none().then_some(AutoHint::Host),
        ),
        (
            "User-Agent",
            Some(carapace_core::http::USER_AGENT.to_owned()),
            None,
        ),
        ("Accept", Some("*/*".to_owned()), None),
        ("Accept-Encoding", Some("gzip, deflate".to_owned()), None),
    ];
    if !matches!(draft.auth, RequestAuth::None) {
        list.push((
            "Authorization",
            Some(carapace_core::http::MASK.to_owned()),
            None,
        ));
    }
    let content_type = match &draft.body {
        RequestBody::None => None,
        RequestBody::Raw { content_type, .. } => Some(if content_type.trim().is_empty() {
            "text/plain".to_owned()
        } else {
            content_type.trim().to_owned()
        }),
        RequestBody::Json { .. } => Some("application/json".to_owned()),
        RequestBody::Form { .. } => Some("application/x-www-form-urlencoded".to_owned()),
        RequestBody::Multipart { .. } => Some("multipart/form-data".to_owned()),
    };
    if let Some(t) = content_type {
        list.push(("Content-Type", Some(t), None));
        list.push(("Content-Length", None, Some(AutoHint::Length)));
    }
    let own: Vec<String> = draft
        .headers
        .iter()
        .filter(|r| r.enabled)
        .map(|r| r.name.trim().to_ascii_lowercase())
        .collect();
    list.into_iter()
        .map(|(name, value, hint)| AutoHeader {
            name,
            value,
            hint,
            overridden: name != "Content-Length" && own.contains(&name.to_ascii_lowercase()),
        })
        .collect()
}

/// `host[:port]` of a URL, the port only when it is not the scheme's default.
fn url_host(url: &str) -> Option<String> {
    let rest = url.split_once("://")?.1;
    let authority = rest.split(['/', '?', '#']).next()?;
    let authority = authority.rsplit('@').next()?;
    let default = if url.to_ascii_lowercase().starts_with("https") {
        ":443"
    } else {
        ":80"
    };
    Some(
        authority
            .strip_suffix(default)
            .unwrap_or(authority)
            .to_owned(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_and_sizes_read_naturally() {
        assert_eq!(duration(124), "124 ms");
        assert_eq!(duration(1250), "1.2 s");
        assert_eq!(size(512), "512 B");
        assert_eq!(size(1536), "1.5 KB");
        assert_eq!(size(3 * 1024 * 1024), "3.0 MB");
    }

    #[test]
    fn json_is_recognized_and_indented() {
        assert!(is_json(Some("application/json; charset=utf-8")));
        assert!(is_json(Some("application/problem+json")));
        assert!(!is_json(Some("text/plain")));
        assert!(!is_json(None));
        assert_eq!(pretty_json("{\"a\":1}").unwrap(), "{\n  \"a\": 1\n}");
        assert_eq!(pretty_json("not json"), None);
    }

    #[test]
    fn template_bodies_keep_their_references() {
        let text = "{\"id\":${id},\"name\":\"${name}\",\"n\":[${a.b}]}";
        assert_eq!(json_error_line(text), None);
        assert_eq!(
            format_json_template(text).unwrap(),
            "{\n  \"id\": ${id},\n  \"name\": \"${name}\",\n  \"n\": [\n    ${a.b}\n  ]\n}"
        );
        assert_eq!(json_error_line("{\n\"a\": 1,\n}"), Some(3));
        assert_eq!(format_json_template("{\"a\": }"), None);
        assert_eq!(json_error_line("   "), None);
    }

    #[test]
    fn automatic_headers_follow_the_body_and_auth() {
        use carapace_core::config::model::{RequestAuth, RequestBody, RequestDefinition, Row};
        let mut d = RequestDefinition::default();
        let names = |d: &RequestDefinition, url| {
            automatic_headers(d, url)
                .into_iter()
                .map(|h| h.name)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            names(&d, None),
            ["Host", "User-Agent", "Accept", "Accept-Encoding"]
        );
        assert_eq!(
            automatic_headers(&d, Some("https://u@api.example:443/x"))[0]
                .value
                .as_deref(),
            Some("api.example")
        );
        assert_eq!(automatic_headers(&d, None)[0].hint, Some(AutoHint::Host));
        d.body = RequestBody::Json { text: "{}".into() };
        d.auth = RequestAuth::Bearer { token: None };
        d.headers = vec![Row {
            name: "accept".into(),
            value: "x".into(),
            enabled: true,
        }];
        let all = automatic_headers(&d, Some("http://h:8080/"));
        assert_eq!(all[0].value.as_deref(), Some("h:8080"));
        assert!(all[2].overridden);
        assert_eq!(all[4].value.as_deref(), Some(carapace_core::http::MASK));
        assert_eq!(all[5].value.as_deref(), Some("application/json"));
        assert_eq!(all[6].hint, Some(AutoHint::Length));
    }
}
