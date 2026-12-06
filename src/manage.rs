//! `/manage` frontend: the embedded packr box served with Go `http.FileServer`
//! semantics (redirects, directory listing, conditional and range requests).

use std::time::{SystemTime, UNIX_EPOCH};

use crate::web::Resp;

struct File {
    name: &'static str,
    data: &'static [u8],
    ctype: &'static str,
}

const FILES: &[File] = &[
    File {
        name: "3rdpartylicenses.txt",
        data: include_bytes!("../frontend/3rdpartylicenses.txt"),
        ctype: "text/plain; charset=utf-8",
    },
    File {
        name: "assets/logo.svg",
        data: include_bytes!("../frontend/assets/logo.svg"),
        ctype: "image/svg+xml",
    },
    File {
        name: "favicon.ico",
        data: include_bytes!("../frontend/favicon.ico"),
        ctype: "image/x-icon",
    },
    File {
        name: "index.html",
        data: include_bytes!("../frontend/index.html"),
        ctype: "text/html; charset=utf-8",
    },
    File {
        name: "main.js",
        data: include_bytes!("../frontend/main.js"),
        ctype: "text/javascript; charset=utf-8",
    },
    File {
        name: "polyfills.js",
        data: include_bytes!("../frontend/polyfills.js"),
        ctype: "text/javascript; charset=utf-8",
    },
    File {
        name: "runtime.js",
        data: include_bytes!("../frontend/runtime.js"),
        ctype: "text/javascript; charset=utf-8",
    },
    File {
        name: "styles.css",
        data: include_bytes!("../frontend/styles.css"),
        ctype: "text/css; charset=utf-8",
    },
];

/// Go `path.Clean`.
pub fn path_clean(p: &str) -> String {
    if p.is_empty() {
        return ".".into();
    }
    let rooted = p.starts_with('/');
    let mut parts: Vec<&str> = Vec::new();
    for seg in p.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                if parts.last().is_some_and(|l| *l != "..") {
                    parts.pop();
                } else if !rooted {
                    parts.push("..");
                }
            }
            s => parts.push(s),
        }
    }
    let joined = parts.join("/");
    if rooted {
        format!("/{joined}")
    } else if joined.is_empty() {
        ".".into()
    } else {
        joined
    }
}

fn base(p: &str) -> String {
    let t = p.trim_end_matches('/');
    if t.is_empty() {
        return "/".into();
    }
    t.rsplit('/').next().unwrap_or(t).to_string()
}

enum Entry {
    File(&'static File),
    Dir(String),
}

fn open(name: &str) -> Option<Entry> {
    let n = name.trim_start_matches('/');
    if let Some(f) = FILES.iter().find(|f| f.name == n) {
        return Some(Entry::File(f));
    }
    if n.is_empty() || FILES.iter().any(|f| f.name.starts_with(&format!("{n}/"))) {
        return Some(Entry::Dir(n.to_string()));
    }
    None
}

fn local_redirect(target: &str, query: Option<&str>) -> Resp {
    let mut loc = target.to_string();
    if let Some(q) = query {
        loc.push('?');
        loc.push_str(q);
    }
    let mut r = Resp::empty(301);
    r.header("Location", loc);
    r
}

fn not_found() -> Resp {
    Resp::http_error(404, "404 page not found")
}

pub struct Req<'a> {
    pub method: &'a str,
    /// Request path after the `/manage` prefix (always starts with '/').
    pub path: &'a str,
    pub query: Option<&'a str>,
    pub header: &'a dyn Fn(&str) -> Option<String>,
}

fn http_date(t: SystemTime) -> String {
    httpdate::fmt_http_date(t)
}

fn unix(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn parse_http_time(s: &str) -> Option<u64> {
    httpdate::parse_http_date(s).ok().map(unix)
}

#[derive(PartialEq)]
enum Cond {
    None,
    True,
    False,
}

fn check_if_modified_since(req: &Req<'_>, modtime: u64) -> Cond {
    if req.method != "GET" && req.method != "HEAD" {
        return Cond::None;
    }
    let Some(ims) = (req.header)("If-Modified-Since") else {
        return Cond::None;
    };
    if ims.is_empty() {
        return Cond::None;
    }
    let Some(t) = parse_http_time(&ims) else {
        return Cond::None;
    };
    if modtime <= t {
        Cond::False
    } else {
        Cond::True
    }
}

/// Returns `Some(response)` when a precondition already decided the outcome,
/// otherwise the (possibly cleared) Range header.
fn check_preconditions(
    req: &Req<'_>,
    modtime: u64,
    mut r: Resp,
) -> Result<(Option<String>, Resp), Resp> {
    // No ETag is ever set, so If-Match / If-None-Match compare against "".
    let mut ch = match (req.header)("If-Match").filter(|s| !s.is_empty()) {
        None => Cond::None,
        Some(im) => {
            if im.split(',').any(|t| t.trim() == "*") {
                Cond::True
            } else {
                Cond::False
            }
        }
    };
    if ch == Cond::None {
        if let Some(ius) = (req.header)("If-Unmodified-Since").filter(|s| !s.is_empty()) {
            if let Some(t) = parse_http_time(&ius) {
                ch = if modtime <= t {
                    Cond::True
                } else {
                    Cond::False
                };
            }
        }
    }
    if ch == Cond::False {
        r.status = 412;
        return Err(r);
    }
    let inm = (req.header)("If-None-Match").filter(|s| !s.is_empty());
    let none_match = match &inm {
        None => Cond::None,
        Some(v) if v.split(',').any(|t| t.trim() == "*") => Cond::False,
        Some(_) => Cond::True,
    };
    match none_match {
        Cond::False => {
            if req.method == "GET" || req.method == "HEAD" {
                return Err(not_modified(r));
            }
            r.status = 412;
            return Err(r);
        }
        Cond::None => {
            if check_if_modified_since(req, modtime) == Cond::False {
                return Err(not_modified(r));
            }
        }
        Cond::True => {}
    }
    let mut range = (req.header)("Range").filter(|s| !s.is_empty());
    if range.is_some() && (req.method == "GET" || req.method == "HEAD") {
        if let Some(ir) = (req.header)("If-Range").filter(|s| !s.is_empty()) {
            let ok = if ir.starts_with('"') || ir.starts_with("W/") {
                false
            } else {
                parse_http_time(&ir) == Some(modtime)
            };
            if !ok {
                range = None;
            }
        }
    }
    Ok((range, r))
}

fn not_modified(mut r: Resp) -> Resp {
    r.remove_header("Content-Type");
    r.remove_header("Content-Length");
    r.status = 304;
    r
}

struct Range {
    start: u64,
    length: u64,
}

enum RangeErr {
    Invalid,
    NoOverlap,
}

fn trim_ows(s: &str) -> &str {
    s.trim_matches(|c| c == ' ' || c == '\t')
}

fn parse_u64(s: &str) -> Option<u64> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

fn parse_range(s: &str, size: u64) -> Result<Vec<Range>, RangeErr> {
    let Some(spec) = s.strip_prefix("bytes=") else {
        return Err(RangeErr::Invalid);
    };
    let mut out = Vec::new();
    let mut no_overlap = false;
    for ra in spec.split(',') {
        let ra = trim_ows(ra);
        if ra.is_empty() {
            continue;
        }
        let Some((start, end)) = ra.split_once('-') else {
            return Err(RangeErr::Invalid);
        };
        let (start, end) = (trim_ows(start), trim_ows(end));
        if start.is_empty() {
            let i = parse_u64(end).ok_or(RangeErr::Invalid)?;
            let i = i.min(size);
            out.push(Range {
                start: size - i,
                length: i,
            });
        } else {
            let i = parse_u64(start).ok_or(RangeErr::Invalid)?;
            if i >= size {
                no_overlap = true;
                continue;
            }
            let length = if end.is_empty() {
                size - i
            } else {
                let e = parse_u64(end).ok_or(RangeErr::Invalid)?;
                if i > e {
                    return Err(RangeErr::Invalid);
                }
                e.min(size - 1) - i + 1
            };
            out.push(Range { start: i, length });
        }
    }
    if no_overlap && out.is_empty() {
        return Err(RangeErr::NoOverlap);
    }
    Ok(out)
}

fn random_boundary() -> String {
    use std::hash::{BuildHasher, Hasher};
    let mut s = String::new();
    while s.len() < 60 {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u128(
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0),
        );
        s.push_str(&format!("{:016x}", h.finish()));
    }
    s.truncate(60);
    s
}

fn serve_content(req: &Req<'_>, f: &'static File, now: SystemTime) -> Resp {
    let modtime = unix(now);
    let mut r = Resp::empty(200);
    r.header("Last-Modified", http_date(now));
    let (range, mut r) = match check_preconditions(req, modtime, r) {
        Ok(x) => x,
        Err(done) => return done,
    };
    r.header("Content-Type", f.ctype.to_string());
    let size = f.data.len() as u64;
    let mut ranges = match range
        .as_deref()
        .map(|s| parse_range(s, size))
        .unwrap_or(Ok(Vec::new()))
    {
        Ok(v) => v,
        Err(e) => {
            if matches!(e, RangeErr::NoOverlap) {
                r.header("Content-Range", format!("bytes */{size}"));
            }
            let msg = if matches!(e, RangeErr::NoOverlap) {
                "invalid range: failed to overlap"
            } else {
                "invalid range"
            };
            r.remove_header("Content-Type");
            let mut e = Resp::http_error(416, msg);
            for (k, v) in r.headers.drain(..) {
                if !e.headers.iter().any(|(ek, _)| ek.eq_ignore_ascii_case(&k)) {
                    e.headers.push((k, v));
                }
            }
            return e;
        }
    };
    if ranges.iter().map(|x| x.length).sum::<u64>() > size {
        ranges.clear();
    }
    let body: Vec<u8> = match ranges.len() {
        0 => f.data.to_vec(),
        1 => {
            let ra = &ranges[0];
            r.status = 206;
            r.header(
                "Content-Range",
                format!("bytes {}-{}/{size}", ra.start, ra.start + ra.length - 1),
            );
            f.data[ra.start as usize..(ra.start + ra.length) as usize].to_vec()
        }
        _ => {
            r.status = 206;
            let boundary = random_boundary();
            let mut b = Vec::new();
            for (i, ra) in ranges.iter().enumerate() {
                if i > 0 {
                    b.extend_from_slice(b"\r\n");
                }
                b.extend_from_slice(
                    format!(
                        "--{boundary}\r\nContent-Range: bytes {}-{}/{size}\r\nContent-Type: {}\r\n\r\n",
                        ra.start,
                        ra.start + ra.length - 1,
                        f.ctype
                    )
                    .as_bytes(),
                );
                b.extend_from_slice(&f.data[ra.start as usize..(ra.start + ra.length) as usize]);
            }
            b.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
            r.set_header(
                "Content-Type",
                format!("multipart/byteranges; boundary={boundary}"),
            );
            b
        }
    };
    r.header("Accept-Ranges", "bytes".into());
    r.header("Content-Length", body.len().to_string());
    r.body = crate::web::Body::Full(body.into());
    r
}

/// `http.StripPrefix("/manage", http.FileServer(box))`.
pub fn serve(req: &Req<'_>) -> Resp {
    let upath = req.path;
    let name = path_clean(upath);
    let now = SystemTime::now();
    if upath.ends_with("/index.html") {
        return local_redirect("./", req.query);
    }
    let Some(entry) = open(&name) else {
        return not_found();
    };
    match entry {
        Entry::File(f) => {
            if upath.ends_with('/') {
                return local_redirect(&format!("../{}", base(upath)), req.query);
            }
            serve_content(req, f, now)
        }
        Entry::Dir(d) => {
            if !upath.ends_with('/') {
                return local_redirect(&format!("{}/", base(upath)), req.query);
            }
            let index = format!("{}/index.html", name.trim_end_matches('/'));
            if let Some(Entry::File(f)) = open(&index) {
                return serve_content(req, f, now);
            }
            let r = Resp::empty(200);
            if check_if_modified_since(req, unix(now)) == Cond::False {
                return not_modified(r);
            }
            let mut r = r;
            r.header("Last-Modified", http_date(now));
            r.header("Content-Type", "text/html; charset=utf-8".into());
            // packr's virtual directories list only themselves.
            let entry = format!("{}/", base(&d));
            let href = crate::gourl::escape_path(&entry);
            r.body = crate::web::Body::Full(
                format!(
                    "<pre>\n<a href=\"{href}\">{}</a>\n</pre>\n",
                    crate::gofmt::html_escape(&entry)
                )
                .into_bytes()
                .into(),
            );
            r
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_like_go() {
        assert_eq!(path_clean("/../main.go"), "/main.go");
        assert_eq!(path_clean("//index.html"), "/index.html");
        assert_eq!(path_clean("/assets/"), "/assets");
        assert_eq!(path_clean("/"), "/");
        assert_eq!(path_clean("/a/./b/../c"), "/a/c");
    }
}
