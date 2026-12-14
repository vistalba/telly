//! HTTP/1 server on hyper. Connection handling, request parsing and response framing come from
//! hyper (maintained upstream); routing and the gin behaviour stay in `web.rs`. Since 2.1.0 the
//! wire format is no longer byte-identical to Go `net/http` (header order and case, framing of
//! large bodies, texts of protocol errors); status, header set and body are unchanged (ADR-11).

use std::convert::Infallible;
use std::net::SocketAddr;
use std::pin::Pin;
use std::task::{Context, Poll};

use bytes::Bytes;
use http_body::{Body as HttpBody, Frame, SizeHint};
use hyper::header::{HeaderName, HeaderValue};
use hyper_util::rt::{TokioIo, TokioTimer};
use tokio::sync::mpsc;

use crate::gourl::Url;

/// Request headers with canonical keys (Go `http.Header`); keys keep first-seen order.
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
}

/// `textproto.CanonicalMIMEHeaderKey`.
pub fn canonical_key(k: &str) -> String {
    if !k
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
    {
        return k.to_string();
    }
    let mut upper = true;
    k.chars()
        .map(|c| {
            let c = if upper {
                c.to_ascii_uppercase()
            } else {
                c.to_ascii_lowercase()
            };
            upper = c == '-';
            c
        })
        .collect()
}

/// Whether a comma-separated header value contains `token` (case-insensitive).
pub fn has_token(v: &str, token: &str) -> bool {
    v.split(',').any(|t| t.trim().eq_ignore_ascii_case(token))
}

/// The parts of a request the application uses.
pub struct Request {
    pub method: String,
    /// Request target as sent (`RequestURI`).
    pub request_uri: String,
    pub proto: String,
    pub url: Url,
    pub host: String,
    pub header: Header,
    /// -1 for chunked, 0 without body.
    pub content_length: i64,
    /// Go `Request.Close`.
    pub close: bool,
}

/// Body produced by the handler: `Full` is one buffer, `Stream` is written chunk by chunk.
pub enum HandlerBody {
    Full(Bytes),
    Stream(mpsc::Receiver<Bytes>),
}

pub struct HandlerResponse {
    pub status: u16,
    pub header: Vec<(String, String)>,
    pub body: HandlerBody,
}

/// Response body for hyper. Dropping it (client gone) drops the receiver, which stops the producer.
enum RespBody {
    Full(Option<Bytes>),
    Stream(mpsc::Receiver<Bytes>),
}

impl HttpBody for RespBody {
    type Data = Bytes;
    type Error = Infallible;

    fn poll_frame(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, Infallible>>> {
        match self.get_mut() {
            RespBody::Full(b) => Poll::Ready(b.take().map(|b| Ok(Frame::data(b)))),
            RespBody::Stream(rx) => rx.poll_recv(cx).map(|o| o.map(|b| Ok(Frame::data(b)))),
        }
    }

    fn is_end_stream(&self) -> bool {
        matches!(self, RespBody::Full(None))
    }

    fn size_hint(&self) -> SizeHint {
        match self {
            RespBody::Full(Some(b)) => SizeHint::with_exact(b.len() as u64),
            RespBody::Full(None) => SizeHint::with_exact(0),
            RespBody::Stream(_) => SizeHint::default(),
        }
    }
}

/// `http.DetectContentType` for the handlers that set no type (fallback only).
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

/// Go `net/http` request checks that hyper does not make (hyper rejects other malformed requests itself).
enum Reject {
    /// `400 Bad Request`, optionally with Go's `badRequestError` text in status line and body.
    Bad(Option<&'static str>),
    /// `417 Expectation Failed` for an `Expect` other than `100-continue`.
    Expect,
}

fn reject(why: Reject) -> hyper::Response<RespBody> {
    let close = HeaderValue::from_static("close");
    match why {
        Reject::Bad(msg) => {
            let text = match msg {
                Some(m) => format!("400 Bad Request: {m}"),
                None => "400 Bad Request".to_string(),
            };
            let mut r = hyper::Response::new(RespBody::Full(Some(Bytes::from(text))));
            *r.status_mut() = hyper::StatusCode::BAD_REQUEST;
            if let Some(m) = msg
                && let Ok(p) =
                    hyper::ext::ReasonPhrase::try_from(format!("Bad Request: {m}").into_bytes())
            {
                r.extensions_mut().insert(p);
            }
            r.headers_mut().insert(
                hyper::header::CONTENT_TYPE,
                HeaderValue::from_static("text/plain; charset=utf-8"),
            );
            r.headers_mut().insert(hyper::header::CONNECTION, close);
            r
        }
        Reject::Expect => {
            let mut r = hyper::Response::new(RespBody::Full(None));
            *r.status_mut() = hyper::StatusCode::EXPECTATION_FAILED;
            r.headers_mut().insert(hyper::header::CONNECTION, close);
            r
        }
    }
}

/// Go `validHostHeader` byte set.
fn valid_host_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b"!$%&()*+,-.:;=[']_~".contains(&b)
}

fn to_request(r: &hyper::Request<hyper::body::Incoming>) -> Result<Request, Reject> {
    let request_uri = r.uri().to_string();
    let url = Url::parse_request_uri(&request_uri).map_err(|_| Reject::Bad(None))?;
    let hosts: Vec<_> = r.headers().get_all(hyper::header::HOST).iter().collect();
    if r.version() != hyper::Version::HTTP_10
        && hosts.is_empty()
        && r.method() != hyper::Method::CONNECT
    {
        return Err(Reject::Bad(Some("missing required Host header")));
    }
    if hosts.len() > 1 {
        return Err(Reject::Bad(None));
    }
    if hosts
        .first()
        .is_some_and(|h| !h.as_bytes().iter().all(|&b| valid_host_byte(b)))
    {
        return Err(Reject::Bad(Some("malformed Host header")));
    }
    let mut header = Header::default();
    for (k, v) in r.headers() {
        if k == hyper::header::HOST {
            continue; // Go moves it to Request.Host
        }
        header.add(
            canonical_key(k.as_str()),
            String::from_utf8_lossy(v.as_bytes()).into_owned(),
        );
    }
    let host = match r.uri().authority() {
        Some(a) => a.to_string(),
        None => hosts
            .first()
            .map(|h| String::from_utf8_lossy(h.as_bytes()).into_owned())
            .unwrap_or_default(),
    };
    let (proto, http10) = match r.version() {
        hyper::Version::HTTP_10 => ("HTTP/1.0", true),
        _ => ("HTTP/1.1", false),
    };
    let conn = header.get("Connection").unwrap_or_default().to_string();
    let close = has_token(&conn, "close") || (http10 && !has_token(&conn, "keep-alive"));
    let chunked = header
        .get("Transfer-Encoding")
        .is_some_and(|v| has_token(v, "chunked"));
    let content_length = if chunked {
        -1
    } else {
        header
            .get("Content-Length")
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(0)
    };
    let http11 = r.version() != hyper::Version::HTTP_10;
    if let Some(e) = header.get("Expect").filter(|e| !e.is_empty())
        && !(has_token(e, "100-continue") && http11 && content_length != 0)
    {
        return Err(Reject::Expect);
    }
    Ok(Request {
        method: r.method().as_str().to_string(),
        request_uri,
        proto: proto.to_string(),
        url,
        host,
        header,
        content_length,
        close,
    })
}

fn to_response(resp: HandlerResponse) -> hyper::Response<RespBody> {
    let mut header = resp.header;
    let body = match resp.body {
        HandlerBody::Full(b) => {
            if !b.is_empty()
                && !header
                    .iter()
                    .any(|(k, _)| k.eq_ignore_ascii_case("Content-Type"))
            {
                header.push(("Content-Type".into(), detect_content_type(&b).into()));
            }
            RespBody::Full(Some(b))
        }
        HandlerBody::Stream(rx) => RespBody::Stream(rx),
    };
    // Sorted like Go's Header.Write, so the order stays stable.
    header.sort_by(|a, b| a.0.cmp(&b.0));
    let mut r = hyper::Response::new(body);
    *r.status_mut() = hyper::StatusCode::from_u16(resp.status)
        .unwrap_or(hyper::StatusCode::INTERNAL_SERVER_ERROR);
    let h = r.headers_mut();
    for (k, v) in header {
        if let (Ok(k), Ok(v)) = (
            HeaderName::from_bytes(k.as_bytes()),
            HeaderValue::from_str(&v),
        ) {
            h.append(k, v);
        }
    }
    r
}

/// Accepts connections and serves them with `handler`.
pub async fn serve<F, Fut>(listener: tokio::net::TcpListener, handler: F)
where
    F: Fn(Request, SocketAddr, SocketAddr) -> Fut + Clone + Send + Sync + 'static,
    Fut: std::future::Future<Output = HandlerResponse> + Send + 'static,
{
    loop {
        let (stream, remote) = match listener.accept().await {
            Ok(x) => x,
            Err(_) => {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
                continue;
            }
        };
        let _ = stream.set_nodelay(true);
        let local = stream.local_addr().unwrap_or(remote);
        let handler = handler.clone();
        tokio::spawn(async move {
            let svc =
                hyper::service::service_fn(move |r: hyper::Request<hyper::body::Incoming>| {
                    let handler = handler.clone();
                    async move {
                        let resp = match to_request(&r) {
                            Ok(req) => {
                                // The request body is not used by any route; dropping it lets hyper
                                // discard it before the next request on the connection.
                                drop(r);
                                to_response(handler(req, remote, local).await)
                            }
                            Err(why) => reject(why),
                        };
                        Ok::<_, Infallible>(resp)
                    }
                });
            let _ = hyper::server::conn::http1::Builder::new()
                .timer(TokioTimer::new())
                .title_case_headers(true)
                // Go: 1 MiB of request head (+4096); hyper's default is about 400 KiB.
                .max_buf_size((1 << 20) + 4096)
                .serve_connection(TokioIo::new(stream), svc)
                .await;
        });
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
    }
}
