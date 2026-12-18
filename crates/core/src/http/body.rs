use std::io::{self, Write};

use flate2::write::{DeflateDecoder, GzDecoder, ZlibDecoder};
use serde::Serialize;
use zeroize::Zeroizing;

use super::error::HttpError;
use super::redact::Redactor;

/// Decoded bytes, up to a cap. Past it, writes are swallowed and `full` is set, so a decoder
/// never fails because of the cap.
struct Capped {
    buf: Zeroizing<Vec<u8>>,
    cap: usize,
    full: bool,
}

impl Capped {
    fn take(&mut self) -> Self {
        Self {
            buf: std::mem::take(&mut self.buf),
            cap: self.cap,
            full: self.full,
        }
    }
}

impl Write for Capped {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let room = self.cap - self.buf.len();
        if data.len() > room {
            self.full = true;
        }
        self.buf.extend_from_slice(&data[..data.len().min(room)]);
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

enum Decoder {
    Identity(Capped),
    Gzip(GzDecoder<Capped>),
    Zlib(ZlibDecoder<Capped>),
    Deflate(DeflateDecoder<Capped>),
    /// `deflate` is zlib by the RFC, raw deflate on some servers: the first two bytes tell.
    DeflateUnknown(Capped, Vec<u8>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Coding {
    Identity,
    Gzip,
    Deflate,
    /// An encoding Carapace does not decode: kept as received, shown as binary.
    Other,
}

impl Coding {
    pub fn from_header(value: Option<&str>) -> Self {
        let Some(v) = value else {
            return Self::Identity;
        };
        let codings: Vec<String> = v
            .split(',')
            .map(|c| c.trim().to_ascii_lowercase())
            .filter(|c| !c.is_empty() && c != "identity")
            .collect();
        match codings.as_slice() {
            [] => Self::Identity,
            [one] if one == "gzip" || one == "x-gzip" => Self::Gzip,
            [one] if one == "deflate" => Self::Deflate,
            _ => Self::Other,
        }
    }
}

fn looks_zlib(head: &[u8]) -> bool {
    head[0] & 0x0F == 8 && (u16::from(head[0]) << 8 | u16::from(head[1])) % 31 == 0
}

/// Reads a response body: counts the bytes received, decodes, and stops at `cap` decoded bytes.
pub struct Sink {
    decoder: Option<Decoder>,
    coding: Coding,
    received: u64,
}

pub struct Received {
    pub bytes: Zeroizing<Vec<u8>>,
    pub received: u64,
    pub stopped_at_cap: bool,
    /// Kept as received because the encoding is unknown.
    pub undecoded: bool,
}

impl Received {
    pub fn empty() -> Self {
        Self {
            bytes: Zeroizing::new(Vec::new()),
            received: 0,
            stopped_at_cap: false,
            undecoded: false,
        }
    }
}

fn decoding(_: io::Error) -> HttpError {
    HttpError::Decoding
}

impl Sink {
    pub fn new(coding: Coding, cap: usize) -> Self {
        let out = Capped {
            buf: Zeroizing::new(Vec::new()),
            cap,
            full: false,
        };
        let decoder = match coding {
            Coding::Identity | Coding::Other => Decoder::Identity(out),
            Coding::Gzip => Decoder::Gzip(GzDecoder::new(out)),
            Coding::Deflate => Decoder::DeflateUnknown(out, Vec::new()),
        };
        Self {
            decoder: Some(decoder),
            coding,
            received: 0,
        }
    }

    fn out(&self) -> &Capped {
        match self.decoder.as_ref().expect("sink in use") {
            Decoder::Identity(c) | Decoder::DeflateUnknown(c, _) => c,
            Decoder::Gzip(d) => d.get_ref(),
            Decoder::Zlib(d) => d.get_ref(),
            Decoder::Deflate(d) => d.get_ref(),
        }
    }

    pub fn full(&self) -> bool {
        self.out().full
    }

    pub fn push(&mut self, data: &[u8]) -> Result<(), HttpError> {
        self.received += data.len() as u64;
        let decoder = self.decoder.as_mut().expect("sink in use");
        match decoder {
            Decoder::Identity(c) => {
                c.write_all(data).map_err(decoding)?;
            }
            Decoder::Gzip(d) => d.write_all(data).map_err(decoding)?,
            Decoder::Zlib(d) => d.write_all(data).map_err(decoding)?,
            Decoder::Deflate(d) => d.write_all(data).map_err(decoding)?,
            Decoder::DeflateUnknown(_, head) => {
                head.extend_from_slice(data);
                if head.len() >= 2 {
                    let Some(Decoder::DeflateUnknown(out, head)) = self.decoder.take() else {
                        unreachable!()
                    };
                    let mut next = if looks_zlib(&head) {
                        Decoder::Zlib(ZlibDecoder::new(out))
                    } else {
                        Decoder::Deflate(DeflateDecoder::new(out))
                    };
                    let head = Zeroizing::new(head);
                    let r = match &mut next {
                        Decoder::Zlib(d) => d.write_all(&head),
                        Decoder::Deflate(d) => d.write_all(&head),
                        _ => Ok(()),
                    };
                    self.decoder = Some(next);
                    r.map_err(decoding)?;
                }
            }
        }
        Ok(())
    }

    pub fn finish(mut self) -> Result<Received, HttpError> {
        let full = self.full();
        let decoder = self.decoder.take().expect("sink in use");
        // A body cut at the cap is an incomplete stream on purpose: no end check then.
        let out = match decoder {
            Decoder::Identity(c) => c,
            Decoder::DeflateUnknown(c, head) => {
                if !head.is_empty() && !full {
                    return Err(HttpError::Decoding);
                }
                c
            }
            Decoder::Gzip(mut d) if full => d.get_mut().take(),
            Decoder::Zlib(mut d) if full => d.get_mut().take(),
            Decoder::Deflate(mut d) if full => d.get_mut().take(),
            Decoder::Gzip(d) => d.finish().map_err(decoding)?,
            Decoder::Zlib(d) => d.finish().map_err(decoding)?,
            Decoder::Deflate(d) => d.finish().map_err(decoding)?,
        };
        Ok(Received {
            stopped_at_cap: out.full,
            bytes: out.buf,
            received: self.received,
            undecoded: self.coding == Coding::Other,
        })
    }
}

/// The media type without parameters, lowercased.
pub fn essence(content_type: &str) -> String {
    content_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
}

fn text_type(content_type: &str) -> bool {
    let e = essence(content_type);
    let Some((top, sub)) = e.split_once('/') else {
        return false;
    };
    top == "text"
        || sub == "json"
        || sub.ends_with("+json")
        || sub == "xml"
        || sub.ends_with("+xml")
        || e == "application/javascript"
        || e == "application/x-www-form-urlencoded"
}

const SNIFF_BYTES: usize = 8 * 1024;

fn sniffs_as_text(bytes: &[u8]) -> bool {
    let head = &bytes[..bytes.len().min(SNIFF_BYTES)];
    if head.contains(&0) {
        return false;
    }
    match std::str::from_utf8(head) {
        Ok(_) => true,
        // A character cut by the 8 KiB window is fine.
        Err(e) => e.error_len().is_none() && head.len() == SNIFF_BYTES,
    }
}

pub fn is_text(content_type: Option<&str>, bytes: &[u8]) -> bool {
    match content_type {
        Some(ct) if !ct.trim().is_empty() => text_type(ct),
        _ => sniffs_as_text(bytes),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum BodyView {
    Text {
        text: String,
        content_type: Option<String>,
        shown_bytes: u64,
        total_bytes: u64,
        truncated: bool,
        stopped_at_cap: bool,
    },
    Binary {
        content_type: Option<String>,
        total_bytes: u64,
        stopped_at_cap: bool,
    },
    Empty,
}

fn floor_boundary(s: &str, mut i: usize) -> usize {
    i = i.min(s.len());
    while !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

/// The view of a body, masked; `found` gets the names of the secrets met.
pub fn view(
    r: &Received,
    content_type: Option<&str>,
    display_cap: usize,
    redactor: &Redactor,
    found: &mut Vec<String>,
) -> BodyView {
    let total = r.bytes.len();
    let content_type_owned = content_type.map(|ct| {
        let (shown, names) = redactor.redacted(ct);
        for name in names {
            if !found.contains(&name) {
                found.push(name);
            }
        }
        shown
    });
    if total == 0 && !r.stopped_at_cap {
        return BodyView::Empty;
    }
    if r.undecoded || !is_text(content_type, &r.bytes) {
        return BodyView::Binary {
            content_type: content_type_owned,
            total_bytes: total as u64,
            stopped_at_cap: r.stopped_at_cap,
        };
    }
    // Room past the cap, so a secret that crosses the cut is still found whole.
    let margin = 4 * redactor.longest() + 4;
    let window = &r.bytes[..total.min(display_cap.saturating_add(margin))];
    let mut text = String::from_utf8_lossy(window).into_owned();
    let truncated = total > display_cap;
    if truncated {
        let cut = redactor.extend_cut(&text, floor_boundary(&text, display_cap));
        text.truncate(cut);
    }
    let shown = if truncated { text.len() } else { total };
    for name in redactor.redact(&mut text) {
        if !found.contains(&name) {
            found.push(name);
        }
    }
    BodyView::Text {
        text,
        content_type: content_type_owned,
        shown_bytes: shown as u64,
        total_bytes: total as u64,
        truncated,
        stopped_at_cap: r.stopped_at_cap,
    }
}

fn extension(content_type: Option<&str>) -> Option<&'static str> {
    let e = essence(content_type?);
    Some(match e.as_str() {
        "application/json" => "json",
        "text/html" => "html",
        "text/plain" => "txt",
        "text/css" => "css",
        "text/csv" => "csv",
        "text/javascript" | "application/javascript" => "js",
        "application/pdf" => "pdf",
        "application/zip" => "zip",
        "application/gzip" => "gz",
        "application/octet-stream" => "bin",
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "image/svg+xml" => "svg",
        _ if e.ends_with("+json") => "json",
        _ if e.ends_with("/xml") || e.ends_with("+xml") => "xml",
        _ => return None,
    })
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |c: u8| (c as char).to_digit(16);
        if b[i] == b'%'
            && i + 2 < b.len()
            && let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2]))
            && let Ok(byte) = u8::try_from(h * 16 + l)
        {
            out.push(byte);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The default name in the save dialog: the URL's last path segment, else `response`, with an
/// extension from the content type when the segment has none.
pub fn file_name(url: &url::Url, content_type: Option<&str>) -> String {
    let last = url
        .path_segments()
        .and_then(|mut s| s.next_back())
        .map(percent_decode)
        .unwrap_or_default();
    let cleaned: String = last
        .chars()
        .filter(|c| {
            !c.is_control() && !matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
        })
        .collect();
    let cleaned = cleaned.trim().trim_matches('.').trim();
    if cleaned.is_empty() {
        return default_file_name(content_type);
    }
    let name: String = cleaned.chars().take(100).collect();
    match extension(content_type) {
        Some(ext) if !name.contains('.') => format!("{name}.{ext}"),
        _ => name,
    }
}

/// `response`, with an extension from the content type.
pub fn default_file_name(content_type: Option<&str>) -> String {
    match extension(content_type) {
        Some(ext) => format!("response.{ext}"),
        None => "response".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use secrecy::SecretString;

    use super::*;

    fn read(coding: Coding, cap: usize, chunks: &[&[u8]]) -> Result<Received, HttpError> {
        let mut s = Sink::new(coding, cap);
        for c in chunks {
            s.push(c)?;
            if s.full() {
                break;
            }
        }
        s.finish()
    }

    fn gzip(data: &[u8]) -> Vec<u8> {
        let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        e.write_all(data).unwrap();
        e.finish().unwrap()
    }

    #[test]
    fn decodes_gzip_zlib_and_raw_deflate() {
        let data = b"hello hello hello hello".repeat(100);
        let gz = gzip(&data);
        let r = read(Coding::Gzip, 1 << 20, &[&gz[..10], &gz[10..]]).unwrap();
        assert_eq!(&*r.bytes, &data[..]);
        assert_eq!(r.received, gz.len() as u64);
        assert!(!r.stopped_at_cap);

        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        z.write_all(&data).unwrap();
        let z = z.finish().unwrap();
        let r = read(Coding::Deflate, 1 << 20, &[&z[..1], &z[1..]]).unwrap();
        assert_eq!(&*r.bytes, &data[..]);

        let mut d = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
        d.write_all(&data).unwrap();
        let d = d.finish().unwrap();
        let r = read(Coding::Deflate, 1 << 20, &[&d]).unwrap();
        assert_eq!(&*r.bytes, &data[..]);
    }

    #[test]
    fn the_decoded_size_counts_against_the_cap() {
        let data = vec![b'a'; 100_000];
        let gz = gzip(&data);
        assert!(gz.len() < 1000);
        let r = read(Coding::Gzip, 1000, &[&gz]).unwrap();
        assert_eq!(r.bytes.len(), 1000);
        assert!(r.stopped_at_cap);
    }

    #[test]
    fn broken_gzip_is_a_decoding_error_and_unknown_codings_stay_raw() {
        assert_eq!(
            read(Coding::Gzip, 1 << 20, &[b"not gzip at all"]).err(),
            Some(HttpError::Decoding)
        );
        let r = read(Coding::from_header(Some("br")), 100, &[b"\x01\x02"]).unwrap();
        assert!(r.undecoded);
        assert_eq!(Coding::from_header(Some("GZIP")), Coding::Gzip);
        assert_eq!(Coding::from_header(Some("identity")), Coding::Identity);
        assert_eq!(Coding::from_header(Some("gzip, br")), Coding::Other);
    }

    #[test]
    fn tells_text_from_binary() {
        for ct in [
            "text/html; charset=utf-8",
            "application/json",
            "application/problem+json",
            "application/xml",
            "image/svg+xml",
            "application/javascript",
            "application/x-www-form-urlencoded",
        ] {
            assert!(is_text(Some(ct), b"\0"), "{ct}");
        }
        assert!(!is_text(Some("image/png"), b"plain"));
        assert!(!is_text(Some("application/octet-stream"), b"plain"));
        assert!(is_text(None, "héllo".as_bytes()));
        assert!(!is_text(None, b"a\0b"));
        assert!(!is_text(None, &[0xff, 0xfe, 0x41]));
        let mut cut = vec![b'a'; SNIFF_BYTES - 1];
        cut.extend_from_slice("é".as_bytes());
        assert!(is_text(None, &cut));
    }

    fn received(bytes: &[u8]) -> Received {
        Received {
            bytes: Zeroizing::new(bytes.to_vec()),
            received: bytes.len() as u64,
            stopped_at_cap: false,
            undecoded: false,
        }
    }

    #[test]
    fn the_text_view_is_cut_at_the_display_cap_and_masked() {
        let mut r = Redactor::default();
        r.secret("key", &SecretString::from("s3cr3t-value".to_owned()));
        let mut found = Vec::new();
        let body = format!("{}s3cr3t-value tail", "x".repeat(10));
        let v = view(
            &received(body.as_bytes()),
            Some("text/plain"),
            14,
            &r,
            &mut found,
        );
        let BodyView::Text {
            text,
            truncated,
            shown_bytes,
            total_bytes,
            ..
        } = v
        else {
            panic!("text expected");
        };
        assert_eq!(
            text,
            format!("{}{}", "x".repeat(10), super::super::redact::MASK)
        );
        assert!(truncated);
        assert_eq!(shown_bytes, 22);
        assert_eq!(total_bytes, body.len() as u64);
        assert_eq!(found, vec!["key".to_owned()]);

        let lossy = view(
            &received(b"ok \xff"),
            Some("text/plain"),
            100,
            &r,
            &mut found,
        );
        assert!(matches!(lossy, BodyView::Text { ref text, .. } if text == "ok \u{fffd}"));
        assert_eq!(
            view(&received(b""), None, 100, &r, &mut found),
            BodyView::Empty
        );
        assert!(matches!(
            view(
                &received(b"\x89PNG"),
                Some("image/png"),
                100,
                &r,
                &mut found
            ),
            BodyView::Binary { total_bytes: 4, .. }
        ));
    }

    #[test]
    fn builds_the_default_file_name() {
        let u = |s: &str| url::Url::parse(s).unwrap();
        assert_eq!(
            file_name(&u("https://a.example/v1/users"), Some("application/json")),
            "users.json"
        );
        assert_eq!(
            file_name(&u("https://a.example/"), Some("text/html")),
            "response.html"
        );
        assert_eq!(
            file_name(
                &u("https://a.example/f/report.pdf"),
                Some("application/pdf")
            ),
            "report.pdf"
        );
        assert_eq!(file_name(&u("https://a.example/a%3Ab"), None), "ab");
        assert_eq!(
            file_name(&u("https://a.example/x"), Some("application/vnd.api+json")),
            "x.json"
        );
    }
}
