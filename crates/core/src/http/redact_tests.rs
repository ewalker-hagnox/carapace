use super::*;

fn secret(s: &str) -> SecretString {
    SecretString::from(s.to_owned())
}

fn masks(r: &Redactor, echoed: &str, expected: &str) {
    let mut t = echoed.to_owned();
    assert_eq!(r.redact(&mut t), vec!["k".to_owned()], "{echoed}");
    assert_eq!(t, expected, "{echoed}");
}

#[test]
fn masks_raw_and_url_encoded_forms() {
    let mut r = Redactor::default();
    r.secret("api_key", &secret("a b/c+d"));
    for echoed in [
        "x a b/c+d y",
        "x a+b%2Fc%2Bd y",
        "x a%20b%2Fc%2Bd y",
        "x a+b%2fc%2bd y",
        "x a%20b%2fc%2bd y",
        "x a%20b/c%2Bd y",
        "x a%20b/c+d y",
    ] {
        let mut t = echoed.to_owned();
        assert_eq!(r.redact(&mut t), vec!["api_key".to_owned()], "{echoed}");
        assert!(t.starts_with(&format!("x {MASK}")), "{echoed} -> {t}");
    }
}

#[test]
fn escapes_match_in_any_case() {
    let mut r = Redactor::default();
    r.secret("k", &secret("é/é/é"));
    masks(&r, "%C3%A9%2F%c3%a9%2f%C3%a9", MASK);
    masks(&r, "q=%c3%A9/%C3%a9/%c3%a9;", &format!("q={MASK};"));
}

#[test]
fn masks_the_url_crate_forms() {
    let mut r = Redactor::default();
    let raw = "a\"b<c>d`e{f}g h'j";
    r.secret("k", &secret(raw));
    for encoded in [
        "a%22b%3Cc%3Ed`e{f}g%20h'j",
        "a%22b%3Cc%3Ed`e{f}g%20h%27j",
        "a%22b%3Cc%3Ed%60e%7Bf%7Dg%20h'j",
    ] {
        masks(&r, &format!("<{encoded}>"), &format!("<{MASK}>"));
    }
    let url = url::Url::parse(&format!("https://h.example/p?t={raw}")).unwrap();
    let serialized = url.to_string();
    assert!(!serialized.contains(raw));
    let (shown, found) = r.redacted(&serialized);
    assert_eq!(found, vec!["k".to_owned()]);
    assert_eq!(shown, format!("https://h.example/p?t={MASK}"));
    let mut path = url::Url::parse("https://h.example/").unwrap();
    path.set_path(&format!("/x/{raw}"));
    let (shown, _) = r.redacted(path.as_str());
    assert_eq!(shown, format!("https://h.example/x/{MASK}"));
}

#[test]
fn masks_json_escaped_forms() {
    let mut r = Redactor::default();
    r.secret("k", &secret("p\"w\\d/é😀\n"));
    for escaped in [
        r#"p\"w\\d/é😀\n"#,
        r#"p\"w\\d\/é😀\n"#,
        r#"p\"w\\d/é😀\n"#,
        r#"p\"w\\d\/é😀\n"#,
        r#"p\"w\\d/é😀\n"#,
    ] {
        masks(
            &r,
            &format!("{{\"v\":\"{escaped}\"}}"),
            &format!("{{\"v\":\"{MASK}\"}}"),
        );
    }
    let via_serde = serde_json::to_string(&serde_json::json!({ "v": "p\"w\\d/é😀\n" })).unwrap();
    masks(&r, &via_serde, &format!("{{\"v\":\"{MASK}\"}}"));
}

#[test]
fn a_url_encoded_value_inside_json_is_masked() {
    let mut r = Redactor::default();
    r.secret("k", &secret("a/b c"));
    masks(
        &r,
        r#"{"next":"https:\/\/x\/?t=a\/b%20c"}"#,
        r#"{"next":"https:\/\/x\/?t=••••••"}"#,
    );
}

#[test]
fn short_values_are_not_searched() {
    let mut r = Redactor::default();
    r.secret("pin", &secret("123"));
    let mut t = "123123".to_owned();
    assert!(r.redact(&mut t).is_empty());
    assert_eq!(t, "123123");
}

#[test]
fn masks_the_basic_pair_and_the_longest_value_first() {
    let mut r = Redactor::default();
    r.secret("short", &secret("hunter"));
    r.secret("long", &secret("hunter2hunter2"));
    let b64 = data_encoding::BASE64.encode(b"me:hunter2hunter2");
    r.basic("long", Zeroizing::new(b64.clone()));
    let mut t = format!("Authorization: Basic {b64}, pw hunter2hunter2, other hunter");
    let found = r.redact(&mut t);
    assert_eq!(
        t,
        format!("Authorization: Basic {MASK}, pw {MASK}, other {MASK}")
    );
    assert_eq!(found, vec!["long".to_owned(), "short".to_owned()]);
    assert_eq!(r.longest(), b64.len());
    assert!(!format!("{r:?}").contains("hunter"));
}

#[test]
fn a_value_only_met_inside_a_longer_one_is_not_reported() {
    let mut r = Redactor::default();
    r.secret("short", &secret("hunter"));
    r.secret("long", &secret("hunter2hunter2"));
    let mut t = "pw hunter2hunter2".to_owned();
    assert_eq!(r.redact(&mut t), vec!["long".to_owned()]);
    assert_eq!(t, format!("pw {MASK}"));
}

#[test]
fn a_cut_never_splits_a_value() {
    let mut r = Redactor::default();
    r.secret("k", &secret("abcdef"));
    assert_eq!(r.extend_cut("xxabcdefyy", 4), 8);
    assert_eq!(r.extend_cut("xxabcdefyy", 2), 2);
    assert_eq!(r.extend_cut("xxabcdefyy", 8), 8);
    assert_eq!(r.extend_cut("xxabcdefyy", 9), 9);
    r.secret("k", &secret("ab cdef"));
    assert_eq!(r.extend_cut("xxab%20cdefyy", 5), 11);
}

#[test]
fn a_large_text_with_many_hits_stays_fast() {
    let mut r = Redactor::default();
    r.secret("k", &secret("s3cr3t v4lue"));
    let mut t = "s3cr3t%20v4lue s3cr3t+v4lue %41%42 ".repeat(100_000);
    let started = std::time::Instant::now();
    assert_eq!(r.redact(&mut t), vec!["k".to_owned()]);
    assert!(!t.contains("s3cr3t"));
    assert!(started.elapsed() < std::time::Duration::from_secs(10));
}
