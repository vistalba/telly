//! Subset of Go's `net/url` needed by telly: `Parse` (for absolute URLs with a
//! host) and `URL.String()`, with Go's escaping rules.

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Url {
    pub scheme: String,
    pub opaque: String,
    /// `Some((user, password))`, password `None` when no ':' was given.
    pub user: Option<(String, Option<String>)>,
    pub host: String,
    pub path: String,
    pub raw_path: String,
    pub force_query: bool,
    pub raw_query: String,
    pub fragment: String,
    pub raw_fragment: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Path,
    Host,
    Zone,
    UserPassword,
    QueryComponent,
    Fragment,
}

fn should_escape(c: u8, mode: Mode) -> bool {
    if c.is_ascii_alphanumeric() {
        return false;
    }
    if mode == Mode::Host || mode == Mode::Zone {
        match c {
            b'!' | b'$' | b'&' | b'\'' | b'(' | b')' | b'*' | b'+' | b',' | b';' | b'=' | b':'
            | b'[' | b']' | b'<' | b'>' | b'"' => return false,
            _ => {}
        }
    }
    match c {
        b'-' | b'_' | b'.' | b'~' => return false,
        b'$' | b'&' | b'+' | b',' | b'/' | b':' | b';' | b'=' | b'?' | b'@' => {
            return match mode {
                Mode::Path => c == b'?',
                Mode::UserPassword => c == b'@' || c == b'/' || c == b'?' || c == b':',
                Mode::QueryComponent => true,
                Mode::Fragment => false,
                _ => true,
            };
        }
        _ => {}
    }
    if mode == Mode::Fragment && matches!(c, b'!' | b'(' | b')' | b'*') {
        return false;
    }
    true
}

fn unhex(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    }
}

fn unescape(s: &str, mode: Mode) -> Result<String, String> {
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' => {
                if i + 2 >= b.len() || unhex(b[i + 1]).is_none() || unhex(b[i + 2]).is_none() {
                    let end = (i + 3).min(b.len());
                    return Err(format!(
                        "invalid URL escape {}",
                        crate::gofmt::go_quote(&s[i..end])
                    ));
                }
                if mode == Mode::Host && unhex(b[i + 1]).unwrap_or(0) < 8 && &s[i..i + 3] != "%25" {
                    return Err(format!(
                        "invalid URL escape {}",
                        crate::gofmt::go_quote(&s[i..i + 3])
                    ));
                }
                i += 3;
            }
            c => {
                if (mode == Mode::Host || mode == Mode::Zone) && c < 0x80 && should_escape(c, mode)
                {
                    return Err(format!(
                        "invalid character {} in host name",
                        crate::gofmt::go_quote(&(c as char).to_string())
                    ));
                }
                i += 1;
            }
        }
    }
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            out.push((unhex(b[i + 1]).unwrap_or(0) << 4) | unhex(b[i + 2]).unwrap_or(0));
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    Ok(String::from_utf8_lossy(&out).into_owned())
}

fn escape(s: &str, mode: Mode) -> String {
    let mut out = String::with_capacity(s.len());
    for &c in s.as_bytes() {
        if should_escape(c, mode) {
            out.push_str(&format!("%{c:02X}"));
        } else {
            out.push(c as char);
        }
    }
    out
}

fn valid_encoded(s: &str, mode: Mode) -> bool {
    for &c in s.as_bytes() {
        match c {
            b'!' | b'$' | b'&' | b'\'' | b'(' | b')' | b'*' | b'+' | b',' | b';' | b'=' | b':'
            | b'@' | b'[' | b']' => {}
            b'%' => {}
            _ => {
                if should_escape(c, mode) {
                    return false;
                }
            }
        }
    }
    true
}

fn get_scheme(raw: &str) -> Result<(String, String), String> {
    for (i, c) in raw.bytes().enumerate() {
        if c.is_ascii_alphabetic() {
            continue;
        }
        if c.is_ascii_digit() || c == b'+' || c == b'-' || c == b'.' {
            if i == 0 {
                return Ok((String::new(), raw.to_string()));
            }
            continue;
        }
        if c == b':' {
            if i == 0 {
                return Err("missing protocol scheme".into());
            }
            return Ok((raw[..i].to_string(), raw[i + 1..].to_string()));
        }
        return Ok((String::new(), raw.to_string()));
    }
    Ok((String::new(), raw.to_string()))
}

fn valid_optional_port(port: &str) -> bool {
    if port.is_empty() {
        return true;
    }
    let Some(p) = port.strip_prefix(':') else {
        return false;
    };
    p.bytes().all(|b| b.is_ascii_digit())
}

fn parse_host(host: &str) -> Result<String, String> {
    if host.starts_with('[') {
        let Some(i) = host.rfind(']') else {
            return Err("missing ']' in host".into());
        };
        let colon_port = &host[i + 1..];
        if !valid_optional_port(colon_port) {
            return Err(format!(
                "invalid port {} after host",
                crate::gofmt::go_quote(colon_port)
            ));
        }
        let h = unescape(&host[..=i], Mode::Host)?;
        return Ok(h + colon_port);
    } else if let Some(i) = host.rfind(':') {
        let colon_port = &host[i..];
        if !valid_optional_port(colon_port) {
            return Err(format!(
                "invalid port {} after host",
                crate::gofmt::go_quote(colon_port)
            ));
        }
    }
    unescape(host, Mode::Host)
}

impl Url {
    /// `url.Parse`.
    pub fn parse(raw: &str) -> Result<Url, String> {
        let (u, frag) = match raw.split_once('#') {
            Some((a, b)) => (a, Some(b)),
            None => (raw, None),
        };
        let mut url = Self::parse_inner(u, false)
            .map_err(|e| format!("parse {}: {e}", crate::gofmt::go_quote(raw)))?;
        if let Some(f) = frag {
            url.fragment = unescape(f, Mode::Fragment)
                .map_err(|e| format!("parse {}: {e}", crate::gofmt::go_quote(raw)))?;
            url.raw_fragment = if escape(&url.fragment, Mode::Fragment) == f {
                String::new()
            } else {
                f.to_string()
            };
        }
        Ok(url)
    }

    /// `url.ParseRequestURI` (no fragment split, origin- or absolute-form only).
    pub fn parse_request_uri(raw: &str) -> Result<Url, String> {
        Self::parse_inner(raw, true)
            .map_err(|e| format!("parse {}: {e}", crate::gofmt::go_quote(raw)))
    }

    fn parse_inner(raw: &str, via_request: bool) -> Result<Url, String> {
        if raw.bytes().any(|b| b < 0x20 || b == 0x7f) {
            return Err("net/url: invalid control character in URL".into());
        }
        if raw.is_empty() {
            return Err("empty url".into());
        }
        let mut url = Url::default();
        if raw == "*" {
            url.path = "*".into();
            return Ok(url);
        }
        let (scheme, mut rest) = get_scheme(raw)?;
        url.scheme = scheme.to_lowercase();
        if rest.ends_with('?') && rest.matches('?').count() == 1 {
            url.force_query = true;
            rest.pop();
        } else if let Some((r, q)) = rest.clone().split_once('?') {
            url.raw_query = q.to_string();
            rest = r.to_string();
        }
        if !rest.starts_with('/') {
            if !url.scheme.is_empty() {
                url.opaque = rest;
                return Ok(url);
            }
            if via_request {
                return Err("invalid URI for request".into());
            }
            if let Some(colon) = rest.find(':') {
                if rest.find('/').is_none_or(|slash| colon < slash) {
                    return Err("first path segment in URL cannot contain colon".into());
                }
            }
        }
        if (!url.scheme.is_empty() || !via_request && !rest.starts_with("///"))
            && rest.starts_with("//")
        {
            let after = &rest[2..];
            let (authority, path) = match after.find('/') {
                Some(i) => (&after[..i], after[i..].to_string()),
                None => (after, String::new()),
            };
            let (userinfo, host) = match authority.rfind('@') {
                Some(i) => (Some(&authority[..i]), &authority[i + 1..]),
                None => (None, authority),
            };
            if let Some(ui) = userinfo {
                if ui
                    .bytes()
                    .any(|c| !(c.is_ascii_alphanumeric() || b"-._:~!$&'()*+,;=%@".contains(&c)))
                {
                    return Err("net/url: invalid userinfo".into());
                }
                url.user = Some(match ui.split_once(':') {
                    Some((u, p)) => (
                        unescape(u, Mode::UserPassword)?,
                        Some(unescape(p, Mode::UserPassword)?),
                    ),
                    None => (unescape(ui, Mode::UserPassword)?, None),
                });
            }
            url.host = parse_host(host)?;
            rest = path;
        }
        url.path = unescape(&rest, Mode::Path)?;
        url.raw_path = if escape(&url.path, Mode::Path) == rest {
            String::new()
        } else {
            rest
        };
        Ok(url)
    }

    fn escaped_path(&self) -> String {
        if !self.raw_path.is_empty()
            && valid_encoded(&self.raw_path, Mode::Path)
            && unescape(&self.raw_path, Mode::Path).as_deref() == Ok(self.path.as_str())
        {
            return self.raw_path.clone();
        }
        if self.path == "*" {
            return "*".into();
        }
        escape(&self.path, Mode::Path)
    }

    fn escaped_fragment(&self) -> String {
        if !self.raw_fragment.is_empty()
            && valid_encoded(&self.raw_fragment, Mode::Fragment)
            && unescape(&self.raw_fragment, Mode::Fragment).as_deref() == Ok(self.fragment.as_str())
        {
            return self.raw_fragment.clone();
        }
        escape(&self.fragment, Mode::Fragment)
    }

    /// `url.URL.String()`.
    pub fn to_go_string(&self) -> String {
        let mut b = String::new();
        if !self.scheme.is_empty() {
            b.push_str(&self.scheme);
            b.push(':');
        }
        if !self.opaque.is_empty() {
            b.push_str(&self.opaque);
        } else {
            if !self.scheme.is_empty() || !self.host.is_empty() || self.user.is_some() {
                if !self.host.is_empty() || !self.path.is_empty() || self.user.is_some() {
                    b.push_str("//");
                }
                if let Some((u, p)) = &self.user {
                    b.push_str(&escape(u, Mode::UserPassword));
                    if let Some(p) = p {
                        b.push(':');
                        b.push_str(&escape(p, Mode::UserPassword));
                    }
                    b.push('@');
                }
                if !self.host.is_empty() {
                    b.push_str(&escape(&self.host, Mode::Host));
                }
            }
            let path = self.escaped_path();
            if !path.is_empty() && !path.starts_with('/') && !self.host.is_empty() {
                b.push('/');
            }
            if b.is_empty() {
                if let Some(i) = path.find(':') {
                    if path[..i].find('/').is_none() {
                        b.push_str("./");
                    }
                }
            }
            b.push_str(&path);
        }
        if self.force_query || !self.raw_query.is_empty() {
            b.push('?');
            b.push_str(&self.raw_query);
        }
        if !self.fragment.is_empty() {
            b.push('#');
            b.push_str(&self.escaped_fragment());
        }
        b
    }

    /// `URL.Hostname()`.
    pub fn hostname(&self) -> String {
        let h = &self.host;
        if let Some(rest) = h.strip_prefix('[') {
            return rest.split(']').next().unwrap_or("").to_string();
        }
        match h.rfind(':') {
            Some(i) => h[..i].to_string(),
            None => h.clone(),
        }
    }
}

/// Path escaping of `url.URL.EscapedPath` for a path without RawPath.
pub fn escape_path(p: &str) -> String {
    escape(p, Mode::Path)
}

/// `url.QueryUnescape`.
pub fn query_unescape(s: &str) -> Result<String, String> {
    unescape(&s.replace('+', " "), Mode::QueryComponent)
}

/// m3uplus.IsUrl: parses and has scheme and host.
pub fn is_url(s: &str) -> bool {
    matches!(Url::parse(s), Ok(u) if !u.scheme.is_empty() && !u.host.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rt(s: &str) -> String {
        Url::parse(s).unwrap().to_go_string()
    }

    #[test]
    fn roundtrips_like_go() {
        assert_eq!(
            rt("http://user:pass@streamsrv:8000/stream3.ts?token=abc123&x=1"),
            "http://user:pass@streamsrv:8000/stream3.ts?token=abc123&x=1"
        );
        assert_eq!(rt("udp://239.1.2.3:1234"), "udp://239.1.2.3:1234");
        assert_eq!(rt("udp://@239.1.2.3:1234"), "udp://@239.1.2.3:1234");
        assert_eq!(rt("HTTP://Host/a b"), "http://Host/a%20b");
        assert_eq!(rt("http://h/%7Efoo"), "http://h/%7Efoo");
        assert_eq!(rt("http://h/ü"), "http://h/%C3%BC");
        assert_eq!(
            rt("rtmp://streamsrv/live/stream6"),
            "rtmp://streamsrv/live/stream6"
        );
        assert_eq!(rt("http://h/p#frag ment"), "http://h/p#frag%20ment");
    }

    #[test]
    fn is_url_rules() {
        assert!(is_url("http://a/b"));
        assert!(!is_url("#EXTVLCOPT:x=y"));
        assert!(!is_url("/local/file.ts"));
        assert!(!is_url("http://host:abc/"));
        assert!(!is_url("http://a b/"));
        assert!(!is_url("http://h/%zz"));
        assert!(!is_url("mailto:x@y"));
    }
}
