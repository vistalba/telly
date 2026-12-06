//! HTTP server reproducing telly's gin router, middlewares (CORS 2017 defaults,
//! Recovery, optional request logging, Prometheus) and Go `net/http` response
//! framing (header order, Content-Length vs. chunked at 2048 bytes).

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use bytes::Bytes;
use tokio::io::{AsyncBufReadExt, AsyncReadExt};
use tokio::sync::mpsc;

use crate::gofmt::{go_atoi, html_escape, json_string};
use crate::lineup::Lineup;
use crate::logrus::{self, Level};
use crate::panic::GoPanic;
use crate::{log_debug, log_info};

const H_DEVICE_XML: &str = "main.deviceXML.func1";
const H_DISCOVERY: &str = "main.discovery.func1";
const H_STATUS: &str = "main.serve.func1";
const H_POST: &str = "main.serve.func2";
const H_DEBUG: &str = "main.serve.func3";
const H_LINEUP: &str = "main.serveLineup.func1";
const H_STREAM: &str = "main.stream.func1";
const H_EPG: &str = "main.xmlTV.func2";
const H_STATIC: &str = "github.com/gin-gonic/gin.(*RouterGroup).createStaticHandler.func1";
const H_METRICS: &str =
    "github.com/tellytv/telly/internal/go-gin-prometheus.prometheusHandler.func1";
const H_404: &str =
    "github.com/tellytv/telly/internal/go-gin-prometheus.(*Prometheus).handlerFunc.func1";

pub enum Body {
    Full(Bytes),
    Stream(mpsc::Receiver<Bytes>),
}

/// A response as the Go handler chain produced it.
pub struct Resp {
    pub status: u16,
    /// Headers set by handlers/middlewares (Go `w.Header()`), canonical case.
    pub headers: Vec<(String, String)>,
    pub body: Body,
    /// gin `c.Errors`.
    pub errors: Vec<String>,
}

impl Resp {
    pub fn empty(status: u16) -> Resp {
        Resp {
            status,
            headers: Vec::new(),
            body: Body::Full(Bytes::new()),
            errors: Vec::new(),
        }
    }

    pub fn with_body(status: u16, ctype: &str, body: impl Into<Bytes>) -> Resp {
        let mut r = Resp::empty(status);
        r.header("Content-Type", ctype.to_string());
        r.body = Body::Full(body.into());
        r
    }

    /// `http.Error`.
    pub fn http_error(status: u16, msg: &str) -> Resp {
        let mut r = Resp::with_body(status, "text/plain; charset=utf-8", format!("{msg}\n"));
        r.header("X-Content-Type-Options", "nosniff".into());
        r
    }

    pub fn header(&mut self, k: &str, v: String) {
        self.headers.push((k.to_string(), v));
    }

    pub fn set_header(&mut self, k: &str, v: String) {
        self.remove_header(k);
        self.header(k, v);
    }

    pub fn remove_header(&mut self, k: &str) {
        self.headers.retain(|(h, _)| !h.eq_ignore_ascii_case(k));
    }
}

/// Values computed once at start-up.
pub struct App {
    pub lineup: Arc<Lineup>,
    pub discovery_json: Bytes,
    pub device_xml: Bytes,
    /// `None`: marshalling panics in Go (programme without start) -> 500.
    pub epg: Option<Bytes>,
    pub log_requests: bool,
    pub gin_debug: bool,
    pub build_info: (String, String, String, String),
}

struct Req {
    method: String,
    target: String,
    path: String,
    query: Option<String>,
    headers: crate::gohttp::Header,
    url_string: String,
    proto: String,
    close: bool,
    host: String,
    remote: SocketAddr,
    local: SocketAddr,
    content_length: i64,
}

impl Req {
    fn header(&self, k: &str) -> Option<String> {
        self.headers.get(k).map(str::to_string)
    }

    /// `computeApproximateRequestSize`.
    fn approx_size(&self) -> usize {
        let mut s = self.url_string.len() + self.method.len() + self.proto.len();
        for (k, vs) in &self.headers.0 {
            s += k.len();
            for v in vs {
                s += v.len();
            }
        }
        s += self.host.len();
        if self.content_length > 0 {
            s += self.content_length as usize;
        }
        s
    }

    fn query_value(&self, key: &str) -> String {
        let Some(q) = &self.query else {
            return String::new();
        };
        for pair in q.split('&') {
            if pair.is_empty() || pair.contains(';') {
                continue;
            }
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            let (Ok(k), Ok(v)) = (
                crate::gourl::query_unescape(k),
                crate::gourl::query_unescape(v),
            ) else {
                continue;
            };
            if k == key {
                return v;
            }
        }
        String::new()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Route {
    DeviceXml,
    Discover,
    Status,
    LineupPost,
    Lineup,
    Auto,
    Epg,
    Debug,
    Metrics,
    Static,
}

impl Route {
    fn handler_name(self) -> &'static str {
        match self {
            Route::DeviceXml => H_DEVICE_XML,
            Route::Discover => H_DISCOVERY,
            Route::Status => H_STATUS,
            Route::LineupPost => H_POST,
            Route::Lineup => H_LINEUP,
            Route::Auto => H_STREAM,
            Route::Epg => H_EPG,
            Route::Debug => H_DEBUG,
            Route::Metrics => H_METRICS,
            Route::Static => H_STATIC,
        }
    }
}

/// gin's per-method radix trees, flattened.
fn lookup(method: &str, path: &str) -> Option<Route> {
    match method {
        "GET" => match path {
            "/" | "/device.xml" => Some(Route::DeviceXml),
            "/discover.json" => Some(Route::Discover),
            "/lineup_status.json" => Some(Route::Status),
            "/lineup.json" | "/lineup.xml" => Some(Route::Lineup),
            "/epg.xml" => Some(Route::Epg),
            "/debug.json" => Some(Route::Debug),
            "/metrics" => Some(Route::Metrics),
            p if p.starts_with("/manage/") => Some(Route::Static),
            p => p
                .strip_prefix("/auto/")
                .filter(|s| !s.is_empty() && !s.contains('/'))
                .map(|_| Route::Auto),
        },
        "POST" => (path == "/lineup.post").then_some(Route::LineupPost),
        "HEAD" => path.starts_with("/manage/").then_some(Route::Static),
        _ => None,
    }
}

fn has_tree(method: &str) -> bool {
    matches!(method, "GET" | "POST" | "HEAD")
}

/// Trailing slash redirect target, if gin would redirect.
fn tsr(method: &str, path: &str) -> Option<String> {
    if path == "/" || !has_tree(method) {
        return None;
    }
    if path.len() > 1 && path.ends_with('/') {
        let p = &path[..path.len() - 1];
        if lookup(method, p).is_some() {
            return Some(p.to_string());
        }
    }
    let p = format!("{path}/");
    lookup(method, &p).is_some().then_some(p)
}

/// Go `time.Duration.String()`.
pub fn go_duration(d: Duration) -> String {
    let ns = d.as_nanos();
    if ns == 0 {
        return "0s".into();
    }
    let frac = |v: u128, unit: u128, suffix: &str| {
        let whole = v / unit;
        let rem = v % unit;
        if rem == 0 {
            format!("{whole}{suffix}")
        } else {
            let digits = unit.to_string().len() - 1;
            let s = format!("{rem:0digits$}");
            format!("{whole}.{}{suffix}", s.trim_end_matches('0'))
        }
    };
    if ns < 1_000 {
        return format!("{ns}ns");
    }
    if ns < 1_000_000 {
        return frac(ns, 1_000, "µs");
    }
    if ns < 1_000_000_000 {
        return frac(ns, 1_000_000, "ms");
    }
    let secs = ns / 1_000_000_000;
    let sub = ns % 1_000_000_000;
    let (h, m, s) = (secs / 3600, (secs % 3600) / 60, secs % 60);
    let sec = frac(s * 1_000_000_000 + sub, 1_000_000_000, "s");
    if h > 0 {
        format!("{h}h{m}m{sec}")
    } else if m > 0 {
        format!("{m}m{sec}")
    } else {
        sec
    }
}

fn gin_debug(app: &App, msg: &str) {
    if app.gin_debug {
        use std::io::Write;
        let _ = std::io::stderr().write_all(format!("[GIN-debug] {msg}\n").as_bytes());
    }
}

/// Go's `net.Addr.String()` for the connection (IPv4-mapped shown as IPv4).
fn go_addr(a: &SocketAddr) -> String {
    match a {
        SocketAddr::V6(v6) => match v6.ip().to_ipv4_mapped() {
            Some(v4) => format!("{v4}:{}", v6.port()),
            None => a.to_string(),
        },
        SocketAddr::V4(_) => a.to_string(),
    }
}

impl App {
    fn redirect_tsr(&self, req: &Req, to: &str) -> Resp {
        let code = if req.method == "GET" { 301 } else { 307 };
        let mut loc = crate::gourl::escape_path(to);
        if let Some(q) = &req.query {
            loc.push('?');
            loc.push_str(q);
        }
        gin_debug(
            self,
            &format!("redirecting request {code}: {} --> {loc}", req.path),
        );
        http_redirect(&req.method, code, &loc)
    }

    async fn handle(self: Arc<Self>, req: Req) -> Resp {
        let route = lookup(&req.method, &req.path);
        if route.is_none()
            && let Some(to) = tsr(&req.method, &req.path)
        {
            return self.redirect_tsr(&req, &to);
        }
        // cors.New(corsCompatConfig())
        let origin = req.header("origin").unwrap_or_default();
        let mut cors_headers: Vec<(String, String)> = Vec::new();
        if !origin.is_empty() {
            if req.method == "OPTIONS" {
                let mut r = Resp::empty(200);
                r.header(
                    "Access-Control-Allow-Headers",
                    "Origin,Content-Length,Content-Type".into(),
                );
                r.header("Access-Control-Allow-Methods", "GET,POST,PUT,HEAD".into());
                r.header("Access-Control-Allow-Origin", "*".into());
                r.header("Access-Control-Max-Age", "43200".into());
                return r;
            }
            cors_headers.push(("Access-Control-Allow-Origin".into(), "*".into()));
        }
        let start = Instant::now();
        let handler = route.map_or(H_404, Route::handler_name);
        let app = self.clone();
        let req = Arc::new(req);
        let req2 = req.clone();
        // gin.Recovery(): run the handler in its own task so a panic cannot take
        // the connection down; GoPanic values are handled like recovered panics.
        let res = tokio::spawn(async move { app.dispatch(route, &req2).await }).await;
        let mut resp = match res {
            Ok(Ok(r)) => r,
            Ok(Err(p)) => self.recovered(&req, &p.what),
            Err(e) => self.recovered(&req, &e.to_string()),
        };
        let mut headers = cors_headers;
        headers.append(&mut resp.headers);
        resp.headers = headers;
        let finish = Finish {
            app: self.clone(),
            req: req.clone(),
            handler,
            start,
            status: resp.status,
            errors: std::mem::take(&mut resp.errors),
            metrics: req.target != "/metrics",
        };
        match &resp.body {
            Body::Full(b) => finish.done(b.len() as i64),
            // Accounted for by the streaming task when the stream ends.
            Body::Stream(_) => pending_finish(&mut resp, finish),
        }
        resp
    }

    fn recovered(&self, req: &Req, what: &str) -> Resp {
        let now = jiff::ZonedDateTime::now();
        let mut dump = format!("{} {} {}\r\n", req.method, req.target, req.proto);
        if !(req.target.starts_with("http://") || req.target.starts_with("https://"))
            && !req.host.is_empty()
        {
            dump.push_str(&format!("Host: {}\r\n", req.host));
        }
        if req.content_length == -1 {
            dump.push_str("Transfer-Encoding: chunked\r\n");
        }
        if req.close {
            dump.push_str("Connection: close\r\n");
        }
        let mut hs: Vec<(&String, &Vec<String>)> =
            req.headers.0.iter().map(|(k, v)| (k, v)).collect();
        hs.sort_by(|a, b| a.0.cmp(b.0));
        for (k, vs) in hs {
            if k == "Transfer-Encoding" || k == "Trailer" {
                continue;
            }
            for v in vs {
                dump.push_str(&format!("{k}: {}\r\n", v.trim()));
            }
        }
        let line = format!(
            "\n\n\x1b[31m{} [Recovery] {} panic recovered:\n{dump}\r\n\n{what}\n[telly rust port: no Go stack trace]\n\x1b[0m\n",
            now.strftime("%Y/%m/%d %H:%M:%S"),
            now.strftime("%Y/%m/%d - %H:%M:%S")
        );
        use std::io::Write;
        let _ = std::io::stderr().write_all(line.as_bytes());
        Resp::empty(500)
    }

    async fn dispatch(self: Arc<Self>, route: Option<Route>, req: &Req) -> Result<Resp, GoPanic> {
        let Some(route) = route else {
            return Ok(Resp::with_body(404, "text/plain", "404 page not found"));
        };
        Ok(match route {
            Route::DeviceXml => Resp::with_body(
                200,
                "application/xml; charset=utf-8",
                self.device_xml.clone(),
            ),
            Route::Discover => Resp::with_body(
                200,
                "application/json; charset=utf-8",
                self.discovery_json.clone(),
            ),
            Route::Status => {
                let body = if self
                    .lineup
                    .scanning
                    .load(std::sync::atomic::Ordering::SeqCst)
                {
                    "{\"ScanInProgress\":true,\"Progress\":50,\"Found\":50}"
                } else {
                    "{\"ScanInProgress\":false,\"ScanPossible\":true,\"Source\":\"Cable\",\"SourceList\":[\"Cable\"]}"
                };
                Resp::with_body(200, "application/json; charset=utf-8", body)
            }
            Route::LineupPost => {
                let scan = req.query_value("scan");
                match scan.as_str() {
                    "start" => {
                        let l = self.lineup.clone();
                        match tokio::task::spawn_blocking(move || l.scan()).await {
                            Ok(Ok(())) => Resp::empty(200),
                            Ok(Err(p)) => return Err(p),
                            Err(e) => return Err(GoPanic::value(e.to_string())),
                        }
                    }
                    "abort" => Resp::empty(200),
                    other => Resp::with_body(
                        400,
                        "text/plain; charset=utf-8",
                        format!("{other} is not a valid scan command"),
                    ),
                }
            }
            Route::Lineup => self.serve_lineup(req),
            Route::Epg => match &self.epg {
                Some(b) => Resp::with_body(200, "application/xml", b.clone()),
                None => return Err(GoPanic::nil_deref()),
            },
            Route::Debug => Resp::with_body(
                200,
                "application/json; charset=utf-8",
                self.lineup.debug_json(),
            ),
            Route::Metrics => {
                let (a, b, c, d) = &self.build_info;
                let body = crate::metrics::render((a, b, c, d));
                let gz = req
                    .header("accept-encoding")
                    .is_some_and(|v| v.split(',').any(|p| p.trim().starts_with("gzip")));
                if gz {
                    use std::io::Write;
                    let mut enc =
                        flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
                    let _ = enc.write_all(body.as_bytes());
                    let mut r = Resp::with_body(
                        200,
                        "text/plain; version=0.0.4; charset=utf-8",
                        enc.finish().unwrap_or_default(),
                    );
                    r.header("Content-Encoding", "gzip".into());
                    r
                } else {
                    Resp::with_body(200, "text/plain; version=0.0.4; charset=utf-8", body)
                }
            }
            Route::Static => {
                let sub = req.path.strip_prefix("/manage").unwrap_or("/");
                let hdr = |k: &str| req.header(&k.to_ascii_lowercase());
                crate::manage::serve(&crate::manage::Req {
                    method: &req.method,
                    path: sub,
                    query: req.query.as_deref(),
                    header: &hdr,
                })
            }
            Route::Auto => self.stream(req).await,
        })
    }

    fn serve_lineup(&self, req: &Req) -> Resp {
        let items = self.lineup.sorted_items();
        if req.target.ends_with(".xml") {
            let mut p = crate::goxml::Printer::new("\t");
            p.start("Lineup", &[]);
            for i in &items {
                i.to_xml(&mut p);
            }
            p.end("Lineup");
            let body = format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n{}",
                p.out
            );
            return Resp::with_body(200, "application/xml", body);
        }
        let mut out = String::from("[");
        for (n, i) in items.iter().enumerate() {
            if n > 0 {
                out.push(',');
            }
            i.to_json(&mut out);
        }
        out.push(']');
        Resp::with_body(200, "application/json; charset=utf-8", out)
    }

    async fn stream(&self, req: &Req) -> Resp {
        let param = req.path.strip_prefix("/auto/").unwrap_or("");
        let id_bytes = &param.as_bytes()[1.min(param.len())..];
        let id_str = String::from_utf8_lossy(id_bytes).into_owned();
        let Some(id) = std::str::from_utf8(id_bytes).ok().and_then(go_atoi) else {
            let mut r = Resp::empty(400);
            r.errors.push(format!(
                "that ({id_str}) doesn't appear to be a valid channel number"
            ));
            return r;
        };
        let Some(item) = self.lineup.get(id) else {
            let mut r = Resp::empty(404);
            r.errors.push(format!("unknown channel number {id}"));
            return r;
        };
        if item.channel.track.uri.is_none() {
            return Resp::empty(500);
        }
        // The stream URL: the track URI, rewritten for udpxy when configured. Fixed in 2.0.0
        // (telly 1.1.0.8 rewrote it but streamed the original multicast URI, ADR-9).
        let uri = item.channel.stream_url.clone();
        log_info!("Serving channel number {id}");
        if !self.lineup.ffmpeg_enabled {
            log_debug!("Redirecting caller to {uri}");
            return http_redirect(&req.method, 301, &uri);
        }
        log_info!("Remuxing stream with ffmpeg");
        let args = [
            "-i",
            uri.as_str(),
            "-codec",
            "copy",
            "-f",
            "mpegts",
            "pipe:1",
        ];
        log_debug!("Executing ffmpeg as \"ffmpeg {}\"", args.join(" "));
        let mut cmd = tokio::process::Command::new("ffmpeg");
        cmd.args(args)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);
        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                let msg = if e.kind() == std::io::ErrorKind::NotFound {
                    "exec: \"ffmpeg\": executable file not found in $PATH".to_string()
                } else {
                    format!(
                        "fork/exec /usr/bin/ffmpeg: {}",
                        crate::gofmt::go_errno_text(&e)
                    )
                };
                logrus::with_error(Level::Error, "Error starting ffmpeg", &msg);
                return Resp::empty(200);
            }
        };
        if let Some(stderr) = child.stderr.take() {
            tokio::spawn(async move {
                let mut r = tokio::io::BufReader::new(stderr);
                let mut buf = Vec::new();
                // Go splits on the first '\n', else on '\r'.
                while let Ok(chunk) = r.fill_buf().await {
                    let avail = chunk.to_vec();
                    if avail.is_empty() {
                        if !buf.is_empty() {
                            logrus::log(Level::Info, &String::from_utf8_lossy(&buf), &[]);
                        }
                        break;
                    }
                    r.consume(avail.len());
                    buf.extend_from_slice(&avail);
                    while let Some(i) = buf
                        .iter()
                        .position(|b| *b == b'\n')
                        .or_else(|| buf.iter().position(|b| *b == b'\r'))
                    {
                        let line: Vec<u8> = buf.drain(..=i).collect();
                        logrus::log(
                            Level::Info,
                            &String::from_utf8_lossy(&line[..line.len() - 1]),
                            &[],
                        );
                    }
                }
            });
        }
        let (tx, rx) = mpsc::channel::<Bytes>(16);
        let mut stdout = child.stdout.take();
        let local = go_addr(&req.local);
        let remote = go_addr(&req.remote);
        tokio::spawn(async move {
            let mut buf = vec![0u8; 32 * 1024];
            if let Some(out) = stdout.as_mut() {
                loop {
                    tokio::select! {
                        n = out.read(&mut buf) => {
                            match n {
                                Ok(0) | Err(_) => break,
                                Ok(n) => {
                                    if tx.send(Bytes::copy_from_slice(&buf[..n])).await.is_err() {
                                        logrus::with_error(Level::Error, "Error when copying data", &format!("write tcp {local}->{remote}: write: broken pipe"));
                                        break;
                                    }
                                }
                            }
                        }
                        _ = tx.closed() => {
                            logrus::with_error(Level::Error, "Error when copying data", &format!("write tcp {local}->{remote}: write: broken pipe"));
                            break;
                        }
                    }
                }
            }
            log_info!("Stopped streaming {id}");
            let _ = child.start_kill();
            let _ = child.wait().await;
            drop(tx);
        });
        let mut r = Resp::empty(200);
        r.header("Content-Type", "video/mpeg; codecs=\"avc1.4D401E\"".into());
        r.body = Body::Stream(rx);
        r
    }
}

/// Request accounting after the handler chain finished (Prometheus, ginrus).
struct Finish {
    app: Arc<App>,
    req: Arc<Req>,
    handler: &'static str,
    start: Instant,
    status: u16,
    errors: Vec<String>,
    metrics: bool,
}

impl Finish {
    fn done(self, size: i64) {
        let elapsed = self.start.elapsed();
        if self.app.log_requests {
            let client_ip = {
                let xff = self.req.header("x-forwarded-for").unwrap_or_default();
                let first = xff.split(',').next().unwrap_or("").trim().to_string();
                if !first.is_empty() {
                    first
                } else {
                    let xr = self
                        .req
                        .header("x-real-ip")
                        .unwrap_or_default()
                        .trim()
                        .to_string();
                    if xr.is_empty() {
                        go_addr(&self.req.remote)
                            .rsplit_once(':')
                            .map(|(h, _)| h.trim_matches(['[', ']']).to_string())
                            .unwrap_or_default()
                    } else {
                        xr
                    }
                }
            };
            let fields = [
                ("status", self.status.to_string()),
                ("method", self.req.method.clone()),
                ("path", self.req.path.clone()),
                ("ipAddress", client_ip),
                ("latency", go_duration(elapsed)),
                (
                    "userAgent",
                    self.req.header("user-agent").unwrap_or_default(),
                ),
                (
                    "time",
                    jiff::Timestamp::now()
                        .strftime("%Y-%m-%dT%H:%M:%SZ")
                        .to_string(),
                ),
            ];
            if self.errors.is_empty() {
                logrus::log(Level::Info, "", &fields);
            } else {
                let mut s = String::new();
                for (i, e) in self.errors.iter().enumerate() {
                    s.push_str(&format!("Error #{:02}: {e}\n", i + 1));
                }
                logrus::log(Level::Error, &s, &fields);
            }
        }
        if self.metrics {
            crate::metrics::observe(crate::metrics::Observation {
                status: self.status,
                method: &self.req.method,
                handler: self.handler,
                host: &self.req.host,
                url: &self.req.target,
                elapsed,
                req_size: self.req.approx_size(),
                res_size: size,
            });
        }
    }
}

/// Wraps the stream so that accounting happens once the stream ended.
fn pending_finish(resp: &mut Resp, finish: Finish) {
    let Body::Stream(rx) = std::mem::replace(&mut resp.body, Body::Full(Bytes::new())) else {
        return;
    };
    let (tx2, rx2) = mpsc::channel::<Bytes>(16);
    tokio::spawn(async move {
        let mut rx = rx;
        let mut size: i64 = 0;
        while let Some(b) = rx.recv().await {
            size += b.len() as i64;
            if tx2.send(b).await.is_err() {
                break;
            }
        }
        // Drain so the producer notices the closed receiver.
        drop(rx);
        finish.done(size);
    });
    resp.body = Body::Stream(rx2);
}

/// `http.Redirect`.
fn http_redirect(method: &str, code: u16, url: &str) -> Resp {
    let mut r = Resp::empty(code);
    let loc: String = url
        .bytes()
        .map(|b| {
            if b >= 0x80 {
                format!("%{b:02x}")
            } else {
                (b as char).to_string()
            }
        })
        .collect();
    r.header("Location", loc);
    if method == "GET" || method == "HEAD" {
        r.header("Content-Type", "text/html; charset=utf-8".into());
    }
    if method == "GET" {
        let text = match code {
            301 => "Moved Permanently",
            307 => "Temporary Redirect",
            _ => "Found",
        };
        r.body = Body::Full(format!("<a href=\"{}\">{text}</a>.\n\n", html_escape(url)).into());
    }
    r
}

/// Binds like Go's `net.Listen("tcp", addr)`.
pub fn listen(addr: &str) -> Result<std::net::TcpListener, String> {
    let (host, port) = split_host_port(addr).map_err(|e| format!("listen tcp: {e}"))?;
    let port: u16 = if port.is_empty() {
        0
    } else {
        port.parse()
            .map_err(|_| format!("listen tcp: lookup tcp/{port}: unknown port"))?
    };
    let ips: Vec<std::net::IpAddr> = if host.is_empty() {
        vec![]
    } else if let Ok(ip) = host.parse::<std::net::IpAddr>() {
        vec![ip]
    } else {
        let mut v: Vec<std::net::IpAddr> =
            std::net::ToSocketAddrs::to_socket_addrs(&(host.as_str(), port))
                .map_err(|_| format!("listen tcp: lookup {host}: no such host"))?
                .map(|a| a.ip())
                .collect();
        v.sort_by_key(|ip| !ip.is_ipv4());
        v.truncate(1);
        v
    };
    let wildcard = ips.first().is_none_or(|ip| ip.is_unspecified());
    let sock = if wildcard {
        let s = socket2::Socket::new(socket2::Domain::IPV6, socket2::Type::STREAM, None);
        match s {
            Ok(s) if s.set_only_v6(false).is_ok() => {
                let a = SocketAddr::from((std::net::Ipv6Addr::UNSPECIFIED, port));
                (s, a)
            }
            _ => {
                let s = socket2::Socket::new(socket2::Domain::IPV4, socket2::Type::STREAM, None)
                    .map_err(|e| {
                        format!(
                            "listen tcp {addr}: socket: {}",
                            crate::gofmt::go_errno_text(&e)
                        )
                    })?;
                (s, SocketAddr::from((std::net::Ipv4Addr::UNSPECIFIED, port)))
            }
        }
    } else {
        let a = SocketAddr::new(ips[0], port);
        let s = socket2::Socket::new(socket2::Domain::for_address(a), socket2::Type::STREAM, None)
            .map_err(|e| {
                format!(
                    "listen tcp {addr}: socket: {}",
                    crate::gofmt::go_errno_text(&e)
                )
            })?;
        (s, a)
    };
    let (s, a) = sock;
    let _ = s.set_reuse_address(true);
    let shown = if wildcard {
        format!(":{port}")
    } else {
        go_addr(&a)
    };
    s.bind(&a.into()).map_err(|e| {
        format!(
            "listen tcp {shown}: bind: {}",
            crate::gofmt::go_errno_text(&e)
        )
    })?;
    s.listen(1024).map_err(|e| {
        format!(
            "listen tcp {shown}: listen: {}",
            crate::gofmt::go_errno_text(&e)
        )
    })?;
    s.set_nonblocking(true).map_err(|e| e.to_string())?;
    Ok(s.into())
}

/// Go `net.SplitHostPort`.
pub fn split_host_port(hostport: &str) -> Result<(String, String), String> {
    let missing = || format!("address {hostport}: missing port in address");
    let Some(i) = hostport.rfind(':') else {
        return Err(missing());
    };
    let (host, port) = (&hostport[..i], &hostport[i + 1..]);
    if let Some(h) = host.strip_prefix('[') {
        let Some(h) = h.strip_suffix(']') else {
            return Err(format!("address {hostport}: missing ']' in address"));
        };
        return Ok((h.to_string(), port.to_string()));
    }
    if host.contains(':') {
        return Err(format!("address {hostport}: too many colons in address"));
    }
    Ok((host.to_string(), port.to_string()))
}

pub async fn run(app: Arc<App>, listener: std::net::TcpListener) -> std::io::Result<()> {
    let listener = tokio::net::TcpListener::from_std(listener)?;
    loop {
        let (stream, remote) = match listener.accept().await {
            Ok(x) => x,
            Err(_) => {
                tokio::time::sleep(Duration::from_millis(5)).await;
                continue;
            }
        };
        let _ = stream.set_nodelay(true);
        let local = stream.local_addr().unwrap_or(remote);
        let app = app.clone();
        tokio::spawn(async move {
            let conn = crate::gohttp::Conn::new(stream, remote, local);
            crate::gohttp::serve_conn(conn, move |r, remote, local| {
                let app = app.clone();
                async move { app.serve_request(r, remote, local).await }
            })
            .await;
        });
    }
}

impl App {
    async fn serve_request(
        self: Arc<Self>,
        r: crate::gohttp::Request,
        remote: SocketAddr,
        local: SocketAddr,
    ) -> crate::gohttp::HandlerResponse {
        let query = if r.url.force_query || !r.url.raw_query.is_empty() {
            Some(r.url.raw_query.clone())
        } else {
            None
        };
        let req = Req {
            method: r.method,
            target: r.request_uri,
            path: r.url.path.clone(),
            query,
            url_string: r.url.to_go_string(),
            proto: r.proto,
            close: r.close,
            headers: r.header,
            host: r.host,
            remote,
            local,
            content_length: r.content_length,
        };
        let resp = self.handle(req).await;
        crate::gohttp::HandlerResponse {
            status: resp.status,
            header: resp.headers,
            body: match resp.body {
                Body::Full(b) => crate::gohttp::HandlerBody::Full(b),
                Body::Stream(rx) => crate::gohttp::HandlerBody::Stream(rx),
            },
        }
    }
}

/// discover.json body.
pub fn discovery_json(d: &crate::Discovery) -> String {
    let mut o = String::from("{");
    let fields: [(&str, &str); 3] = [
        ("FriendlyName", &d.friendly_name),
        ("Manufacturer", &d.manufacturer),
        ("ModelNumber", &d.model_number),
    ];
    for (i, (k, v)) in fields.iter().enumerate() {
        if i > 0 {
            o.push(',');
        }
        json_string(k, &mut o);
        o.push(':');
        json_string(v, &mut o);
    }
    o.push_str(",\"FirmwareName\":");
    json_string(&d.firmware_name, &mut o);
    o.push_str(&format!(",\"TunerCount\":{}", d.tuner_count));
    for (k, v) in [
        ("FirmwareVersion", &d.firmware_version),
        ("DeviceID", &d.device_id),
        ("DeviceAuth", &d.device_auth),
        ("BaseURL", &d.base_url),
        ("LineupURL", &d.lineup_url),
    ] {
        o.push(',');
        json_string(k, &mut o);
        o.push(':');
        json_string(v, &mut o);
    }
    o.push('}');
    o
}

/// device.xml body (`xml.NewEncoder(w).Encode(UPNP)`).
pub fn device_xml(d: &crate::Discovery) -> String {
    let mut p = crate::goxml::Printer::new("");
    p.start("root", &[("xmlns", "urn:schemas-upnp-org:device-1-0")]);
    p.start("specVersion", &[]);
    p.leaf("major", "1");
    p.leaf("minor", "0");
    p.end("specVersion");
    p.leaf("URLBase", &d.base_url);
    p.start("device", &[]);
    p.leaf("deviceType", "urn:schemas-upnp-org:device:MediaServer:1");
    p.leaf("friendlyName", &d.friendly_name);
    p.leaf("manufacturer", &d.manufacturer);
    p.leaf("modelName", &d.model_number);
    p.leaf("modelNumber", &d.model_number);
    p.leaf("serialNumber", "");
    p.leaf("UDN", &format!("uuid:{}", d.device_id));
    p.end("device");
    p.end("root");
    p.out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn routing_and_tsr_like_gin() {
        assert!(lookup("GET", "/auto/v1").is_some());
        assert!(lookup("GET", "/auto/").is_none());
        assert_eq!(tsr("GET", "/lineup.json/").as_deref(), Some("/lineup.json"));
        assert_eq!(tsr("GET", "/manage").as_deref(), Some("/manage/"));
        assert_eq!(tsr("GET", "//").as_deref(), Some("/"));
        assert_eq!(tsr("GET", "/auto/v1/").as_deref(), Some("/auto/v1"));
        assert_eq!(tsr("GET", "/auto"), None);
        assert_eq!(tsr("GET", "/discover.json//"), None);
        assert_eq!(
            tsr("POST", "/lineup.post/").as_deref(),
            Some("/lineup.post")
        );
        assert_eq!(tsr("PUT", "/lineup.json/"), None);
        assert_eq!(tsr("HEAD", "/discover.json/"), None);
    }

    #[test]
    fn durations_like_go() {
        assert_eq!(go_duration(Duration::from_nanos(0)), "0s");
        assert_eq!(go_duration(Duration::from_nanos(999)), "999ns");
        assert_eq!(go_duration(Duration::from_nanos(12_500)), "12.5µs");
        assert_eq!(go_duration(Duration::from_nanos(1_234_567)), "1.234567ms");
        assert_eq!(go_duration(Duration::from_millis(1500)), "1.5s");
        assert_eq!(go_duration(Duration::from_secs(61)), "1m1s");
        assert_eq!(go_duration(Duration::from_secs(3600)), "1h0m0s");
    }

    #[test]
    fn host_port() {
        assert_eq!(
            split_host_port("0.0.0.0:6077").unwrap(),
            ("0.0.0.0".into(), "6077".into())
        );
        assert_eq!(
            split_host_port(":6077").unwrap(),
            ("".into(), "6077".into())
        );
        assert_eq!(
            split_host_port("[::]:1").unwrap(),
            ("::".into(), "1".into())
        );
        assert!(split_host_port("localhost").is_err());
    }
}
