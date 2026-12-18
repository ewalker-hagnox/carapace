use url::{Host, Position, Url};

use super::error::{HttpError, UrlProblem};

/// Where a request goes: what the transport connects to and what TLS checks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    pub https: bool,
    /// The host to resolve or connect to: a DNS name or an IP literal without brackets.
    pub host: String,
    pub port: u16,
}

impl Endpoint {
    /// `host:port` as shown in errors (IPv6 in brackets).
    pub fn display(&self) -> String {
        if self.host.contains(':') {
            format!("[{}]:{}", self.host, self.port)
        } else {
            format!("{}:{}", self.host, self.port)
        }
    }
}

/// Parses a resolved URL: `http` or `https`, a host, no user name or password (credentials go
/// through Auth, which knows they are secret). The fragment is never sent.
pub fn parse(raw: &str) -> Result<Url, HttpError> {
    let mut url = Url::parse(raw).map_err(|e| {
        HttpError::InvalidUrl(match e {
            url::ParseError::RelativeUrlWithoutBase => UrlProblem::Scheme,
            url::ParseError::EmptyHost => UrlProblem::Host,
            _ => UrlProblem::Syntax,
        })
    })?;
    check(&url)?;
    url.set_fragment(None);
    Ok(url)
}

/// The checks `parse` makes, also applied to every redirect target.
pub fn check(url: &Url) -> Result<(), HttpError> {
    if !matches!(url.scheme(), "http" | "https") {
        return Err(HttpError::InvalidUrl(UrlProblem::Scheme));
    }
    if url.host_str().is_none_or(str::is_empty) {
        return Err(HttpError::InvalidUrl(UrlProblem::Host));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(HttpError::InvalidUrl(UrlProblem::Userinfo));
    }
    Ok(())
}

pub fn endpoint(url: &Url) -> Result<Endpoint, HttpError> {
    let host = match url.host() {
        Some(Host::Domain(d)) => d.to_owned(),
        Some(Host::Ipv4(ip)) => ip.to_string(),
        Some(Host::Ipv6(ip)) => ip.to_string(),
        None => return Err(HttpError::InvalidUrl(UrlProblem::Host)),
    };
    let port = url
        .port_or_known_default()
        .ok_or(HttpError::InvalidUrl(UrlProblem::Syntax))?;
    Ok(Endpoint {
        https: url.scheme() == "https",
        host,
        port,
    })
}

/// Scheme, host and port: a redirect elsewhere drops the credentials.
pub fn origin(url: &Url) -> String {
    url.origin().ascii_serialization()
}

/// The `Host` header: the host as in the URL, with the port when it is not the default.
pub fn host_header(url: &Url) -> String {
    let host = url.host_str().unwrap_or_default();
    match url.port() {
        Some(p) => format!("{host}:{p}"),
        None => host.to_owned(),
    }
}

/// The request target in origin form: path and query.
pub fn request_target(url: &Url) -> &str {
    &url[Position::BeforePath..Position::AfterQuery]
}

/// The URL with `extra` (already encoded) appended to its query.
pub fn with_query(url: &Url, extra: &str) -> String {
    let base = &url[..Position::AfterPath];
    match (url.query().filter(|q| !q.is_empty()), extra.is_empty()) {
        (None, true) => base.to_owned(),
        (None, false) => format!("{base}?{extra}"),
        (Some(q), true) => format!("{base}?{q}"),
        (Some(q), false) => format!("{base}?{q}&{extra}"),
    }
}

/// `scheme://host[:port]` of a resolved URL, for the import preview; `None` when it is not a
/// URL the client would send to.
pub fn origin_of(raw: &str) -> Option<String> {
    parse(raw).ok().map(|u| origin(&u))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_http_and_https_only() {
        assert!(parse("https://example.com/a?b=1#frag").is_ok());
        assert_eq!(
            parse("ftp://example.com"),
            Err(HttpError::InvalidUrl(UrlProblem::Scheme))
        );
        assert_eq!(
            parse("example.com/x"),
            Err(HttpError::InvalidUrl(UrlProblem::Scheme))
        );
        assert_eq!(
            parse("https://user:pw@example.com/"),
            Err(HttpError::InvalidUrl(UrlProblem::Userinfo))
        );
        assert_eq!(
            parse("http://"),
            Err(HttpError::InvalidUrl(UrlProblem::Host))
        );
        assert_eq!(
            parse("http://exa mple.com"),
            Err(HttpError::InvalidUrl(UrlProblem::Syntax))
        );
    }

    #[test]
    fn drops_the_fragment_and_builds_targets() {
        let u = parse("http://example.com:8080/a b/c?x=1#top").unwrap();
        assert_eq!(request_target(&u), "/a%20b/c?x=1");
        assert_eq!(host_header(&u), "example.com:8080");
        assert_eq!(
            with_query(&u, "y=2"),
            "http://example.com:8080/a%20b/c?x=1&y=2"
        );
        let e = endpoint(&u).unwrap();
        assert_eq!(
            (e.https, e.host.as_str(), e.port),
            (false, "example.com", 8080)
        );
        let v6 = parse("https://[::1]/").unwrap();
        let e = endpoint(&v6).unwrap();
        assert_eq!((e.host.as_str(), e.port), ("::1", 443));
        assert_eq!(e.display(), "[::1]:443");
        assert_eq!(host_header(&v6), "[::1]");
        assert_eq!(origin(&v6), "https://[::1]");
        assert_eq!(
            origin_of("http://a.example:80/x").as_deref(),
            Some("http://a.example")
        );
    }
}
