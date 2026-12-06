//! HTTP/1.x server with the wire behaviour of Go 1.17 `net/http` (the
//! reference image is built with go1.17.6): request parsing and its error
//! replies, `response`/`chunkWriter` framing (handler headers sorted, then
//! Date, Content-Length, Content-Type, Connection, Transfer-Encoding),
//! the 2048 byte buffer before chunking, lower case hex chunk sizes,
//! keep-alive and request body discarding.

use std::net::SocketAddr;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use crate::gourl::Url;

/// `http.DefaultMaxHeaderBytes` + 4096 (`initialReadLimitSize`).
const READ_LIMIT: usize = (1 << 20) + 4096;
/// `bufferBeforeChunkingSize`.
const BUF_BEFORE_CHUNKING: usize = 2048;
/// `maxPostHandlerReadBytes`.
const MAX_POST_HANDLER_READ: u64 = 256 << 10;
const ERROR_HEADERS: &str =
    "\r\nContent-Type: text/plain; charset=utf-8\r\nConnection: close\r\n\r\n";

/// Go `http.Header` with canonical keys; keys keep first-seen order.
#[derive(Default, Clone)]
pub struct Header(pub Vec<(String, Vec<String>)>);

impl Header {
    pub fn get(&self, k: &str) -> Option<&str> {
        self.values(k).and_then(|v| v.first()).map(String::as_str)
    }
    pub fn values(&self, k: &str) -> Option<&Vec<String>> {
        let k = canonical_key(k);
        self.0.iter().find(|(h, _)| *h == k).map(|(_, v)| v)
    }
    fn add(&mut self, k: String, v: String) {
        match self.0.iter_mut().find(|(h, _)| *h == k) {
            Some((_, vs)) => vs.push(v),
            None => self.0.push((k, vec![v])),
        }
    }
    fn del(&mut self, k: &str) {
        self.0.retain(|(h, _)| h != k);
    }
}

#[derive(Clone)]
pub struct Request {
    pub method: String,
    pub request_uri: String,
    pub proto: String,
    pub major: u32,
    pub minor: u32,
    pub url: Url,
    pub host: String,
    pub header: Header,
    /// Go `ContentLength`: -1 for chunked.
    pub content_length: i64,
    chunked: bool,
    /// Go `Request.Close`.
    pub close: bool,
}

impl Request {
    pub fn proto_at_least(&self, major: u32, minor: u32) -> bool {
        self.major > major || self.major == major && self.minor >= minor
    }
}

enum ReadErr {
    /// Connection closed or reset before a request started: no reply.
    Silent,
    TooLarge,
    UnsupportedTe,
    /// `400 Bad Request`, optionally with a `badRequestError` text.
    Bad(Option<String>),
    /// `statusError` (code, text).
    Status(u16, &'static str),
}

pub struct Conn {
    stream: TcpStream,
    rbuf: Vec<u8>,
    rpos: usize,
    /// Bytes read for the current request head (`connReader` limit).
    head_read: usize,
    eof: bool,
    pub remote: SocketAddr,
    pub local: SocketAddr,
    out: Vec<u8>,
    werr: bool,
}

impl Conn {
    pub fn new(stream: TcpStream, remote: SocketAddr, local: SocketAddr) -> Conn {
        Conn {
            stream,
            rbuf: Vec::with_capacity(4096),
            rpos: 0,
            head_read: 0,
            eof: false,
            remote,
            local,
            out: Vec::with_capacity(4096),
            werr: false,
        }
    }

    async fn fill(&mut self) -> bool {
        if self.eof {
            return false;
        }
        if self.rpos > 0 {
            self.rbuf.drain(..self.rpos);
            self.rpos = 0;
        }
        let mut tmp = [0u8; 4096];
        match self.stream.read(&mut tmp).await {
            Ok(0) | Err(_) => {
                self.eof = true;
                false
            }
            Ok(n) => {
                self.rbuf.extend_from_slice(&tmp[..n]);
                true
            }
        }
    }

    /// textproto `ReadLine`: up to '\n', strips "\r\n" or "\n". `None` at EOF
    /// without data. A final line without newline is returned as is.
    async fn read_line(&mut self, head: bool) -> Result<Option<Vec<u8>>, ReadErr> {
        loop {
            if let Some(i) = self.rbuf[self.rpos..].iter().position(|b| *b == b'\n') {
                let start = self.rpos;
                let end = start + i;
                self.rpos = end + 1;
                if head {
                    self.head_read += i + 1;
                    if self.head_read > READ_LIMIT {
                        return Err(ReadErr::TooLarge);
                    }
                }
                let mut line = self.rbuf[start..end].to_vec();
                if line.last() == Some(&b'\r') {
                    line.pop();
                }
                return Ok(Some(line));
            }
            if head && self.head_read + (self.rbuf.len() - self.rpos) > READ_LIMIT {
                return Err(ReadErr::TooLarge);
            }
            if !self.fill().await {
                if self.rpos < self.rbuf.len() {
                    let line = self.rbuf[self.rpos..].to_vec();
                    self.rpos = self.rbuf.len();
                    return Ok(Some(line));
                }
                return Ok(None);
            }
        }
    }

    async fn peek_byte(&mut self) -> Option<u8> {
        if self.rpos >= self.rbuf.len() && !self.fill().await {
            return None;
        }
        self.rbuf.get(self.rpos).copied()
    }

    async fn read_exact_discard(&mut self, mut n: u64) -> bool {
        while n > 0 {
            if self.rpos >= self.rbuf.len() && !self.fill().await {
                return false;
            }
            let avail = (self.rbuf.len() - self.rpos) as u64;
            let take = avail.min(n);
            self.rpos += take as usize;
            n -= take;
        }
        true
    }

    async fn flush(&mut self) {
        if self.out.is_empty() || self.werr {
            self.out.clear();
            return;
        }
        if self.stream.write_all(&self.out).await.is_err() {
            self.werr = true;
        }
        self.out.clear();
    }

    pub fn write_failed(&self) -> bool {
        self.werr
    }

    async fn close_write_and_wait(&mut self) {
        self.flush().await;
        let _ = self.stream.shutdown().await;
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

fn is_token_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b)
}

/// textproto `CanonicalMIMEHeaderKey` (non-token keys stay unchanged).
pub fn canonical_key(k: &str) -> String {
    if !k.bytes().all(is_token_byte) {
        return k.to_string();
    }
    let mut upper = true;
    k.bytes()
        .map(|c| {
            let c = if upper {
                c.to_ascii_uppercase()
            } else {
                c.to_ascii_lowercase()
            };
            upper = c == b'-';
            c as char
        })
        .collect()
}

fn trim_ows(b: &[u8]) -> &[u8] {
    let s = b
        .iter()
        .position(|c| !b" \t\r\n".contains(c))
        .unwrap_or(b.len());
    let e = b
        .iter()
        .rposition(|c| !b" \t\r\n".contains(c))
        .map_or(s, |i| i + 1);
    &b[s..e.max(s)]
}

fn bytes_str(b: &[u8]) -> String {
    // Go strings hold arbitrary bytes; keep invalid UTF-8 lossless enough for routing.
    String::from_utf8_lossy(b).into_owned()
}

/// Go `hasToken`.
pub fn has_token(v: &str, token: &str) -> bool {
    let (v, t) = (v.as_bytes(), token.as_bytes());
    if t.len() > v.len() || t.is_empty() {
        return false;
    }
    if v == t {
        return true;
    }
    let boundary = |b: u8| b == b' ' || b == b',' || b == b'\t';
    for sp in 0..=v.len() - t.len() {
        let b = v[sp];
        if b != t[0] && b | 0x20 != t[0] {
            continue;
        }
        if sp > 0 && !boundary(v[sp - 1]) {
            continue;
        }
        let end = sp + t.len();
        if end != v.len() && !boundary(v[end]) {
            continue;
        }
        if v[sp..end].eq_ignore_ascii_case(t) {
            return true;
        }
    }
    false
}

/// httpguts `HeaderValuesContainsToken`.
fn values_contain_token(vals: Option<&Vec<String>>, token: &str) -> bool {
    vals.is_some_and(|vs| {
        vs.iter().any(|v| {
            v.split(',')
                .any(|p| p.trim_matches([' ', '\t']).eq_ignore_ascii_case(token))
        })
    })
}

/// Go `ParseHTTPVersion`.
fn parse_http_version(v: &str) -> Option<(u32, u32)> {
    match v {
        "HTTP/1.1" => return Some((1, 1)),
        "HTTP/1.0" => return Some((1, 0)),
        _ => {}
    }
    let rest = v.strip_prefix("HTTP/")?;
    let dot = v.find('.')?;
    let major = go_atoi(v.get(5..dot)?)?;
    let minor = go_atoi(v.get(dot + 1..)?)?;
    let _ = rest;
    (major <= 1_000_000 && minor <= 1_000_000).then_some((major as u32, minor as u32))
}

/// `strconv.Atoi` for non-negative results.
fn go_atoi(s: &str) -> Option<u64> {
    let (neg, digits) = match s.as_bytes().first() {
        Some(b'+') => (false, &s[1..]),
        Some(b'-') => (true, &s[1..]),
        _ => (false, s),
    };
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let n: u64 = digits.parse().ok()?;
    if neg && n != 0 {
        return None;
    }
    Some(n)
}

fn valid_host_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b"!$%&()*+,-.:;=[']_~".contains(&b)
}

fn valid_header_value(v: &str) -> bool {
    v.bytes()
        .all(|b| !((b < b' ' || b == 0x7f) && b != b' ' && b != b'\t'))
}

/// `readRequest` plus the checks of `(*conn).readRequest`.
async fn read_request(c: &mut Conn) -> Result<Request, ReadErr> {
    c.head_read = 0;
    let Some(line) = c.read_line(true).await? else {
        return Err(ReadErr::Silent);
    };
    let unexpected_eof = || ReadErr::Bad(None);
    let line = bytes_str(&line);
    let (method, uri, proto) = {
        let Some(s1) = line.find(' ') else {
            return Err(ReadErr::Bad(None));
        };
        let Some(s2) = line[s1 + 1..].find(' ') else {
            return Err(ReadErr::Bad(None));
        };
        let s2 = s2 + s1 + 1;
        (
            line[..s1].to_string(),
            line[s1 + 1..s2].to_string(),
            line[s2 + 1..].to_string(),
        )
    };
    if method.is_empty() || !method.bytes().all(is_token_byte) {
        return Err(ReadErr::Bad(None));
    }
    let Some((major, minor)) = parse_http_version(&proto) else {
        return Err(ReadErr::Bad(None));
    };
    let just_authority = method == "CONNECT" && !uri.starts_with('/');
    let raw = if just_authority {
        format!("http://{uri}")
    } else {
        uri.clone()
    };
    let mut url = Url::parse_request_uri(&raw).map_err(|_| ReadErr::Bad(None))?;
    if just_authority {
        url.scheme.clear();
    }
    // ReadMIMEHeader
    let mut header = Header::default();
    if matches!(c.peek_byte().await, Some(b' ' | b'\t')) {
        return Err(ReadErr::Bad(None));
    }
    let mut pending: Option<Vec<u8>> = None;
    loop {
        let first = match pending.take() {
            Some(l) => l,
            None => match c.read_line(true).await? {
                Some(l) => l,
                None => return Err(unexpected_eof()),
            },
        };
        if first.is_empty() {
            break;
        }
        if !first.contains(&b':') {
            return Err(ReadErr::Bad(None));
        }
        let mut kv = trim_ows(&first).to_vec();
        // continuation lines
        while let Some(b' ' | b'\t') = c.peek_byte().await {
            let Some(l) = c.read_line(true).await? else {
                break;
            };
            kv.push(b' ');
            kv.extend_from_slice(trim_ows(&l));
        }
        let i = kv.iter().position(|b| *b == b':').unwrap_or(kv.len());
        let key = canonical_key(&bytes_str(&kv[..i]));
        if key.is_empty() {
            continue;
        }
        let mut j = i + 1;
        while j < kv.len() && (kv[j] == b' ' || kv[j] == b'\t') {
            j += 1;
        }
        let value = bytes_str(kv.get(j..).unwrap_or(&[]));
        header.add(key, value);
    }
    let host = if !url.host.is_empty() {
        url.host.clone()
    } else {
        header.get("Host").unwrap_or("").to_string()
    };
    // fixPragmaCacheControl
    if header.get("Pragma") == Some("no-cache") && header.values("Cache-Control").is_none() {
        header.add("Cache-Control".into(), "no-cache".into());
    }
    let mut req = Request {
        method,
        request_uri: uri,
        proto,
        major,
        minor,
        url,
        host,
        header,
        content_length: 0,
        chunked: false,
        close: false,
    };
    // shouldClose
    req.close = if major < 1 {
        true
    } else {
        let conv = req.header.values("Connection");
        let has_close = values_contain_token(conv, "close");
        if major == 1 && minor == 0 {
            has_close || !values_contain_token(conv, "keep-alive")
        } else {
            has_close
        }
    };
    // readTransfer: parseTransferEncoding, then fixLength
    if let Some(te) = req.header.values("Transfer-Encoding").cloned() {
        req.header.del("Transfer-Encoding");
        if req.proto_at_least(1, 1) {
            if te.len() != 1
                || !te[0]
                    .trim_matches([' ', '\t'])
                    .eq_ignore_ascii_case("chunked")
            {
                return Err(ReadErr::UnsupportedTe);
            }
            req.header.del("Content-Length");
            req.chunked = true;
        }
    }
    if let Some(cls) = req.header.values("Content-Length").cloned() {
        if cls.len() > 1 {
            let first = cls[0].trim_matches([' ', '\t']).to_string();
            if cls[1..]
                .iter()
                .any(|c| c.trim_matches([' ', '\t']) != first)
            {
                return Err(ReadErr::Bad(None));
            }
            req.header.del("Content-Length");
            req.header.add("Content-Length".into(), first);
        }
    }
    if req.chunked {
        req.content_length = -1;
    } else {
        let cl = req
            .header
            .get("Content-Length")
            .map(|c| c.trim_matches([' ', '\t']).to_string())
            .unwrap_or_default();
        if cl.is_empty() {
            req.header.del("Content-Length");
        } else {
            match cl.parse::<u64>() {
                Ok(n) if cl.bytes().all(|b| b.is_ascii_digit()) && n < (1 << 63) => {
                    req.content_length = n as i64;
                }
                _ => return Err(ReadErr::Bad(None)),
            }
        }
    }
    // (*conn).readRequest
    if !(req.major == 1
        || req.major == 2 && req.minor == 0 && req.method == "PRI" && req.request_uri == "*")
    {
        return Err(ReadErr::Status(505, "unsupported protocol version"));
    }
    let hosts = req.header.values("Host").cloned().unwrap_or_default();
    if req.proto_at_least(1, 1) && hosts.is_empty() && req.method != "CONNECT" {
        return Err(ReadErr::Bad(Some("missing required Host header".into())));
    }
    if hosts.len() > 1 {
        // go1.17.6 answers a plain 400 here (measured against the reference image)
        return Err(ReadErr::Bad(None));
    }
    if hosts.len() == 1 && !hosts[0].bytes().all(valid_host_byte) {
        return Err(ReadErr::Bad(Some("malformed Host header".into())));
    }
    for (k, vs) in &req.header.0 {
        if k.is_empty() || !k.bytes().all(is_token_byte) {
            return Err(ReadErr::Bad(Some("invalid header name".into())));
        }
        if !vs.iter().all(|v| valid_header_value(v)) {
            return Err(ReadErr::Bad(Some("invalid header value".into())));
        }
    }
    req.header.del("Host");
    Ok(req)
}

/// Go `StatusText` (1.17).
pub fn status_text(code: u16) -> Option<&'static str> {
    Some(match code {
        100 => "Continue",
        101 => "Switching Protocols",
        102 => "Processing",
        103 => "Early Hints",
        200 => "OK",
        201 => "Created",
        202 => "Accepted",
        203 => "Non-Authoritative Information",
        204 => "No Content",
        205 => "Reset Content",
        206 => "Partial Content",
        207 => "Multi-Status",
        208 => "Already Reported",
        226 => "IM Used",
        300 => "Multiple Choices",
        301 => "Moved Permanently",
        302 => "Found",
        303 => "See Other",
        304 => "Not Modified",
        305 => "Use Proxy",
        307 => "Temporary Redirect",
        308 => "Permanent Redirect",
        400 => "Bad Request",
        401 => "Unauthorized",
        402 => "Payment Required",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        406 => "Not Acceptable",
        407 => "Proxy Authentication Required",
        408 => "Request Timeout",
        409 => "Conflict",
        410 => "Gone",
        411 => "Length Required",
        412 => "Precondition Failed",
        413 => "Request Entity Too Large",
        414 => "Request URI Too Long",
        415 => "Unsupported Media Type",
        416 => "Requested Range Not Satisfiable",
        417 => "Expectation Failed",
        418 => "I'm a teapot",
        421 => "Misdirected Request",
        422 => "Unprocessable Entity",
        423 => "Locked",
        424 => "Failed Dependency",
        425 => "Too Early",
        426 => "Upgrade Required",
        428 => "Precondition Required",
        429 => "Too Many Requests",
        431 => "Request Header Fields Too Large",
        451 => "Unavailable For Legal Reasons",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        505 => "HTTP Version Not Supported",
        506 => "Variant Also Negotiates",
        507 => "Insufficient Storage",
        508 => "Loop Detected",
        510 => "Not Extended",
        511 => "Network Authentication Required",
        _ => return None,
    })
}

fn body_allowed_for_status(code: u16) -> bool {
    !((100..=199).contains(&code) || code == 204 || code == 304)
}

/// State of the unread request body.
enum ReqBody {
    None,
    Known(u64),
    Chunked,
}

/// `response` + `chunkWriter` for one request.
pub struct ResponseWriter<'a> {
    c: &'a mut Conn,
    req: &'a Request,
    status: u16,
    header: Vec<(String, String)>,
    content_length: i64,
    written: i64,
    handler_done: bool,
    wrote_header: bool,
    chunking: bool,
    close_after_reply: bool,
    wants10_keep_alive: bool,
    wants_close: bool,
    expect_continue: bool,
    body: ReqBody,
    buf: Vec<u8>,
}

impl<'a> ResponseWriter<'a> {
    fn new(c: &'a mut Conn, req: &'a Request, status: u16, header: Vec<(String, String)>) -> Self {
        let mut content_length = -1;
        let mut header = header;
        if let Some((_, cl)) = header.iter().find(|(k, _)| k == "Content-Length") {
            match cl.trim().parse::<i64>() {
                Ok(v) if v >= 0 => content_length = v,
                _ => header.retain(|(k, _)| k != "Content-Length"),
            }
        }
        let wants10_keep_alive = req.major == 1
            && req.minor == 0
            && req
                .header
                .get("Connection")
                .is_some_and(|v| has_token(v, "keep-alive"));
        let wants_close = req.close
            || req
                .header
                .get("Connection")
                .is_some_and(|v| has_token(v, "close"));
        let expect_continue = req.proto_at_least(1, 1)
            && req.content_length != 0
            && req
                .header
                .get("Expect")
                .is_some_and(|v| has_token(v, "100-continue"));
        let body = if req.chunked {
            ReqBody::Chunked
        } else if req.content_length > 0 {
            ReqBody::Known(req.content_length as u64)
        } else {
            ReqBody::None
        };
        ResponseWriter {
            c,
            req,
            status,
            header,
            content_length,
            written: 0,
            handler_done: false,
            wrote_header: false,
            chunking: false,
            close_after_reply: false,
            wants10_keep_alive,
            wants_close,
            expect_continue,
            body,
            buf: Vec::with_capacity(BUF_BEFORE_CHUNKING),
        }
    }

    fn has(&self, k: &str) -> bool {
        self.header.iter().any(|(h, _)| h == k)
    }
    fn get(&self, k: &str) -> &str {
        self.header
            .iter()
            .find(|(h, _)| h == k)
            .map_or("", |(_, v)| v.as_str())
    }
    fn del(&mut self, k: &str) {
        self.header.retain(|(h, _)| h != k);
    }

    /// `response.write`.
    pub async fn write(&mut self, p: &[u8]) {
        if p.is_empty() || !body_allowed_for_status(self.status) {
            return;
        }
        self.written += p.len() as i64;
        if self.content_length != -1 && self.written > self.content_length {
            return; // ErrContentLength
        }
        // bufio.Writer(2048).Write
        let mut p = p;
        while p.len() > BUF_BEFORE_CHUNKING - self.buf.len() {
            if self.buf.is_empty() {
                self.cw_write(p).await;
                p = &[];
            } else {
                let n = BUF_BEFORE_CHUNKING - self.buf.len();
                self.buf.extend_from_slice(&p[..n]);
                p = &p[n..];
                self.flush_buf().await;
            }
        }
        self.buf.extend_from_slice(p);
    }

    async fn flush_buf(&mut self) {
        if !self.buf.is_empty() {
            let b = std::mem::take(&mut self.buf);
            self.cw_write(&b).await;
            self.buf = b;
            self.buf.clear();
        }
    }

    async fn cw_write(&mut self, p: &[u8]) {
        if !self.wrote_header {
            self.write_header(p).await;
        }
        if self.req.method == "HEAD" {
            return;
        }
        if self.chunking {
            self.c
                .out
                .extend_from_slice(format!("{:x}\r\n", p.len()).as_bytes());
        }
        self.c.out.extend_from_slice(p);
        if self.chunking {
            self.c.out.extend_from_slice(b"\r\n");
        }
        if self.c.out.len() >= 4096 {
            self.c.flush().await;
        }
    }

    /// `response.Flush` (gin `c.Stream` after every step).
    pub async fn flush(&mut self) {
        self.flush_buf().await;
        if !self.wrote_header {
            self.write_header(&[]).await;
        }
        self.c.flush().await;
    }

    /// `finishRequest`.
    async fn finish(&mut self) {
        self.handler_done = true;
        self.flush_buf().await;
        if !self.wrote_header {
            self.write_header(&[]).await;
        }
        if self.chunking {
            self.c.out.extend_from_slice(b"0\r\n\r\n");
        }
        self.c.flush().await;
    }

    async fn discard_body(&mut self) -> Result<(), ()> {
        match self.body {
            ReqBody::None => Ok(()),
            ReqBody::Known(n) => {
                self.body = ReqBody::None;
                if self.c.read_exact_discard(n).await {
                    Ok(())
                } else {
                    Err(())
                }
            }
            ReqBody::Chunked => {
                self.body = ReqBody::None;
                let mut total: u64 = 0;
                loop {
                    let Ok(Some(line)) = self.c.read_line(false).await else {
                        return Err(());
                    };
                    if line.len() > 4096 {
                        return Err(());
                    }
                    let t = trim_ows(&line);
                    let t = match t.iter().position(|b| *b == b';') {
                        Some(i) => &t[..i],
                        None => t,
                    };
                    if t.is_empty() || t.len() > 16 || !t.iter().all(u8::is_ascii_hexdigit) {
                        return Err(());
                    }
                    let n = u64::from_str_radix(&bytes_str(t), 16).map_err(|_| ())?;
                    if n == 0 {
                        // trailer
                        loop {
                            match self.c.read_line(false).await {
                                Ok(Some(l)) if l.is_empty() => return Ok(()),
                                Ok(Some(_)) => {}
                                _ => return Err(()),
                            }
                        }
                    }
                    if total + n > MAX_POST_HANDLER_READ {
                        return Err(()); // treated as too big by the caller
                    }
                    total += n;
                    if !self.c.read_exact_discard(n).await {
                        return Err(());
                    }
                    let Ok(Some(crlf)) = self.c.read_line(false).await else {
                        return Err(());
                    };
                    if !crlf.is_empty() {
                        return Err(());
                    }
                }
            }
        }
    }

    /// `chunkWriter.writeHeader`.
    async fn write_header(&mut self, p: &[u8]) {
        self.wrote_header = true;
        let is_head = self.req.method == "HEAD";
        let mut set_cl: Option<String> = None;
        let mut set_ct = String::new();
        let mut set_conn = String::new();
        let mut set_te = String::new();
        let te = self.get("Transfer-Encoding").to_string();
        let has_te = !te.is_empty();
        if self.handler_done
            && !has_te
            && body_allowed_for_status(self.status)
            && self.get("Content-Length").is_empty()
            && (!is_head || !p.is_empty())
        {
            self.content_length = p.len() as i64;
            set_cl = Some(p.len().to_string());
        }
        if self.wants10_keep_alive
            && !self.get("Content-Length").is_empty()
            && self.get("Connection") == "keep-alive"
        {
            self.close_after_reply = false;
        }
        let mut has_cl = self.content_length != -1;
        if self.wants10_keep_alive && (is_head || has_cl || !body_allowed_for_status(self.status)) {
            if !self.has("Connection") {
                set_conn = "keep-alive".into();
            }
        } else if !self.req.proto_at_least(1, 1) || self.wants_close {
            self.close_after_reply = true;
        }
        if self.get("Connection") == "close" {
            self.close_after_reply = true;
        }
        if self.expect_continue {
            // expectContinueReader never read: unknown state, do not reuse.
            self.close_after_reply = true;
        }
        if self.req.content_length != 0 && !self.close_after_reply {
            let too_big = match self.body {
                ReqBody::Known(n) if n >= MAX_POST_HANDLER_READ => true,
                ReqBody::Known(_) | ReqBody::None => {
                    if self.discard_body().await.is_err() {
                        self.close_after_reply = true;
                    }
                    false
                }
                ReqBody::Chunked => match self.discard_body().await {
                    Ok(()) => false,
                    Err(()) => {
                        self.close_after_reply = true;
                        false
                    }
                },
            };
            if too_big {
                self.close_after_reply = true;
                self.del("Connection");
                set_conn = "close".into();
            }
        }
        let code = self.status;
        if body_allowed_for_status(code) {
            let have_type = self.has("Content-Type");
            let has_ce = !self.get("Content-Encoding").is_empty();
            if !has_ce && !have_type && !has_te && !p.is_empty() {
                set_ct = detect_content_type(p).into();
            }
        } else {
            for k in ["Content-Type", "Content-Length", "Transfer-Encoding"] {
                self.del(k);
            }
        }
        let set_date = !self.has("Date");
        if has_cl && has_te && te != "identity" {
            self.del("Content-Length");
            has_cl = false;
        }
        if is_head || !body_allowed_for_status(code) || code == 204 || has_cl {
            // no body, or Content-Length given: no chunking
            self.del("Transfer-Encoding");
        } else if self.req.proto_at_least(1, 1) {
            if has_te && te == "identity" {
                self.chunking = false;
                self.close_after_reply = true;
                self.del("Transfer-Encoding");
            } else {
                self.chunking = true;
                set_te = "chunked".into();
                if has_te && te == "chunked" {
                    self.del("Transfer-Encoding");
                }
            }
        } else {
            self.close_after_reply = true;
            self.del("Transfer-Encoding");
        }
        if self.chunking {
            self.del("Content-Length");
        }
        if self.close_after_reply && !has_token(self.get("Connection"), "close") {
            self.del("Connection");
            if self.req.proto_at_least(1, 1) {
                set_conn = "close".into();
            }
        }
        let out = &mut self.c.out;
        out.extend_from_slice(if self.req.proto_at_least(1, 1) {
            b"HTTP/1.1 "
        } else {
            b"HTTP/1.0 "
        });
        match status_text(code) {
            Some(t) => out.extend_from_slice(format!("{code} {t}\r\n").as_bytes()),
            None => out.extend_from_slice(format!("{code:03} status code {code}\r\n").as_bytes()),
        }
        // Header.WriteSubset: keys sorted, values in order, newlines -> space, trimmed.
        let mut hs = self.header.clone();
        hs.sort_by(|a, b| a.0.cmp(&b.0));
        for (k, v) in hs {
            let v: String = v
                .chars()
                .map(|c| if c == '\n' || c == '\r' { ' ' } else { c })
                .collect();
            out.extend_from_slice(k.as_bytes());
            out.extend_from_slice(b": ");
            out.extend_from_slice(v.trim_matches([' ', '\t']).as_bytes());
            out.extend_from_slice(b"\r\n");
        }
        if set_date {
            out.extend_from_slice(b"Date: ");
            out.extend_from_slice(httpdate::fmt_http_date(std::time::SystemTime::now()).as_bytes());
            out.extend_from_slice(b"\r\n");
        }
        if let Some(cl) = set_cl {
            out.extend_from_slice(b"Content-Length: ");
            out.extend_from_slice(cl.as_bytes());
            out.extend_from_slice(b"\r\n");
        }
        for (k, v) in [
            ("Content-Type", set_ct),
            ("Connection", set_conn),
            ("Transfer-Encoding", set_te),
        ] {
            if !v.is_empty() {
                out.extend_from_slice(k.as_bytes());
                out.extend_from_slice(b": ");
                out.extend_from_slice(v.as_bytes());
                out.extend_from_slice(b"\r\n");
            }
        }
        out.extend_from_slice(b"\r\n");
    }

    /// `shouldReuseConnection`.
    fn should_reuse(&self) -> bool {
        if self.close_after_reply {
            return false;
        }
        if self.req.method != "HEAD"
            && self.content_length != -1
            && body_allowed_for_status(self.status)
            && self.content_length != self.written
        {
            return false;
        }
        !self.c.werr
    }
}

/// Minimal `http.DetectContentType` (handlers always set a type; fallback only).
fn detect_content_type(p: &[u8]) -> &'static str {
    let head = &p[..p.len().min(512)];
    if head
        .iter()
        .all(|b| !matches!(b, 0x00..=0x08 | 0x0B | 0x0E..=0x1A | 0x1C..=0x1F))
    {
        "text/plain; charset=utf-8"
    } else {
        "application/octet-stream"
    }
}

/// Body produced by the handler: `Full` is one `Write`, `Stream` is gin
/// `c.Stream` (writes of an `io.Copy`, then `Flush`).
pub enum HandlerBody {
    Full(bytes::Bytes),
    Stream(tokio::sync::mpsc::Receiver<bytes::Bytes>),
}

/// What the application returns for a request.
pub struct HandlerResponse {
    pub status: u16,
    pub header: Vec<(String, String)>,
    pub body: HandlerBody,
}

/// Serves one connection like `(*conn).serve`.
pub async fn serve_conn<F, Fut>(mut c: Conn, handler: F)
where
    F: Fn(Request, SocketAddr, SocketAddr) -> Fut,
    Fut: std::future::Future<Output = HandlerResponse>,
{
    loop {
        let req = match read_request(&mut c).await {
            Ok(r) => r,
            Err(ReadErr::Silent) => return,
            Err(ReadErr::TooLarge) => {
                let e = "431 Request Header Fields Too Large";
                c.out
                    .extend_from_slice(format!("HTTP/1.1 {e}{ERROR_HEADERS}{e}").as_bytes());
                c.close_write_and_wait().await;
                return;
            }
            Err(ReadErr::UnsupportedTe) => {
                c.out.extend_from_slice(
                    format!(
                        "HTTP/1.1 501 Not Implemented{ERROR_HEADERS}Unsupported transfer encoding"
                    )
                    .as_bytes(),
                );
                c.flush().await;
                return;
            }
            Err(ReadErr::Status(code, text)) => {
                let st = status_text(code).unwrap_or("");
                c.out.extend_from_slice(
                    format!("HTTP/1.1 {code} {st}: {text}{ERROR_HEADERS}{code} {st}: {text}")
                        .as_bytes(),
                );
                c.flush().await;
                return;
            }
            Err(ReadErr::Bad(msg)) => {
                let e = match msg {
                    Some(m) => format!("400 Bad Request: {m}"),
                    None => "400 Bad Request".to_string(),
                };
                c.out
                    .extend_from_slice(format!("HTTP/1.1 {e}{ERROR_HEADERS}{e}").as_bytes());
                c.flush().await;
                return;
            }
        };
        let expects_continue = req
            .header
            .get("Expect")
            .is_some_and(|v| has_token(v, "100-continue"));
        if !(expects_continue && req.proto_at_least(1, 1) && req.content_length != 0)
            && req.header.get("Expect").is_some_and(|v| !v.is_empty())
        {
            // sendExpectationFailed
            let mut w = ResponseWriter::new(
                &mut c,
                &req,
                417,
                vec![("Connection".into(), "close".into())],
            );
            w.finish().await;
            return;
        }
        let (remote, local) = (c.remote, c.local);
        let resp = handler(req.clone(), remote, local).await;
        let reuse = {
            let mut w = ResponseWriter::new(&mut c, &req, resp.status, resp.header);
            match resp.body {
                HandlerBody::Full(b) => w.write(&b).await,
                HandlerBody::Stream(mut rx) => {
                    while let Some(b) = rx.recv().await {
                        w.write(&b).await;
                        if w.c.write_failed() {
                            break;
                        }
                    }
                    w.flush().await;
                }
            }
            w.finish().await;
            w.should_reuse()
        };
        if !reuse {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_and_keys() {
        assert!(has_token("keep-alive, Close", "close"));
        assert!(!has_token("closed", "close"));
        assert_eq!(canonical_key("user-agent"), "User-Agent");
        assert_eq!(canonical_key("x y"), "x y");
        assert_eq!(parse_http_version("HTTP/1.1"), Some((1, 1)));
        assert_eq!(parse_http_version("HTTP/2.0"), Some((2, 0)));
        assert_eq!(parse_http_version("HTTP/1"), None);
    }
}
