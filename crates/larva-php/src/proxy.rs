//! Host-based reverse proxy.
//!
//! Routes are selected by request `Host` (like Caddy's `reverse_proxy` or
//! nginx `server_name`). Authentication is intentionally **not** handled
//! here: proxied applications own their own login/session logic. LarvaPHP
//! forwards headers (including cookies and `Authorization`) so the upstream
//! can authenticate the client, while still scrubbing spoofable forwarding
//! headers and hop-by-hop fields.
//!
//! Responses are streamed so Server-Sent Events and large downloads work
//! without buffering. The HTTP/3 path uses a bounded buffered forwarder
//! because it returns raw `(status, headers, body)` parts.

use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use futures::TryStreamExt;
use http_body_util::{BodyExt, Full, Limited, StreamBody};
use hyper::body::{Frame, Incoming as IncomingBody};
use hyper::{Method, Request, Response, StatusCode};

use crate::server::{box_full_response, HttpResponseBody};

/// Options collected from the command line.
#[derive(Clone, Debug, Default)]
pub struct ProxyOptions {
    /// `DOMAIN=http://127.0.0.1:2095` entries (`--proxy`, repeatable).
    pub routes: Vec<String>,
}

/// All configured proxy routes, matched by `Host`.
pub struct ProxyTable {
    routes: Vec<Arc<ProxyRoute>>,
}

/// One host → upstream mapping.
pub struct ProxyRoute {
    /// Lowercase host without port.
    pub host: String,
    /// Upstream origin, without a trailing slash.
    pub upstream: String,
    client: reqwest::Client,
}

impl std::fmt::Debug for ProxyTable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProxyTable")
            .field("hosts", &self.routes.iter().map(|r| &r.host).collect::<Vec<_>>())
            .finish()
    }
}

impl std::fmt::Debug for ProxyRoute {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProxyRoute")
            .field("host", &self.host)
            .field("upstream", &self.upstream)
            .finish()
    }
}

impl ProxyTable {
    /// Build the table from CLI options. `Err` is a human-readable message
    /// suitable for printing at startup.
    pub fn from_options(opts: &ProxyOptions) -> std::result::Result<Self, String> {
        let mut routes = Vec::with_capacity(opts.routes.len());
        for spec in &opts.routes {
            let (host, upstream) = spec
                .split_once('=')
                .ok_or_else(|| format!("invalid --proxy value '{spec}' (expected DOMAIN=URL)"))?;
            let host = normalize_host(host)
                .ok_or_else(|| format!("invalid --proxy host '{host}'"))?;
            let upstream = normalize_upstream(upstream)?;
            let client = build_client()?;
            routes.push(Arc::new(ProxyRoute {
                host,
                upstream,
                client,
            }));
        }
        Ok(Self { routes })
    }

    /// Find the route for a request `Host` header (with or without port).
    pub fn lookup(&self, authority: &str) -> Option<Arc<ProxyRoute>> {
        let host = normalize_host(authority)?;
        self.routes
            .iter()
            .find(|r| r.host == host)
            .map(Arc::clone)
    }

    pub fn is_empty(&self) -> bool {
        self.routes.is_empty()
    }
}

fn normalize_host(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    let host = match raw.rsplit_once(':') {
        Some((h, p)) if !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) => h,
        _ => raw,
    };
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    if host.is_empty()
        || host.len() > 253
        || !host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
    {
        return None;
    }
    Some(host)
}

fn normalize_upstream(raw: &str) -> std::result::Result<String, String> {
    let raw = raw.trim();
    let url = reqwest::Url::parse(raw)
        .map_err(|e| format!("invalid --proxy upstream '{raw}': {e}"))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(format!(
            "invalid --proxy upstream '{raw}': only http:// and https:// are supported"
        ));
    }
    if url.host_str().is_none() {
        return Err(format!("invalid --proxy upstream '{raw}': missing host"));
    }
    Ok(raw.trim_end_matches('/').to_string())
}

/// Build one HTTP client for an upstream.
///
/// reqwest is built with `rustls-no-provider` so it never pulls a second
/// crypto backend into the HTTP/3 (BoringSSL) binary; installing ring once
/// here also covers optional `https://` upstreams.
fn build_client() -> std::result::Result<reqwest::Client, String> {
    let _ = rustls::crypto::ring::default_provider().install_default();
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .connect_timeout(Duration::from_secs(5))
        // Streaming endpoints (SSE) run until the client disconnects.
        // reqwest's default is 30s and 0.13 has no "disable timeout"
        // switch, so use a bound far longer than any session.
        .timeout(Duration::from_secs(24 * 60 * 60))
        .build()
        .map_err(|e| format!("failed to build proxy HTTP client: {e}"))
}

fn proxy_error(status: StatusCode, message: &str) -> Response<HttpResponseBody> {
    let html = format!(
        "<!doctype html><html lang=\"vi\"><meta charset=\"utf-8\"><title>{status}</title><body style=\"font:16px system-ui;padding:40px;background:#0f172a;color:#e2e8f0\"><h1>{status}</h1><p>{}</p></body></html>",
        html_escape(message)
    );
    box_full_response(
        Response::builder()
            .status(status)
            .header("content-type", "text/html; charset=UTF-8")
            .header("content-length", html.len().to_string())
            .header("cache-control", "no-store")
            .header("x-content-type-options", "nosniff")
            .header("x-frame-options", "SAMEORIGIN")
            .header("referrer-policy", "no-referrer")
            .header("server", "LarvaPHP")
            .body(Full::new(Bytes::from(html)))
            .unwrap(),
    )
}

fn html_escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

// ============================================================================
// Forwarding
// ============================================================================

const HOP_BY_HOP: &[&str] = &[
    "connection",
    "keep-alive",
    "proxy-authenticate",
    "proxy-authorization",
    "te",
    "trailer",
    "transfer-encoding",
    "upgrade",
];

fn is_hop_by_hop(name: &str) -> bool {
    HOP_BY_HOP.iter().any(|h| name.eq_ignore_ascii_case(h))
}

/// Headers that must never be forwarded from the client to the upstream:
/// - hop-by-hop headers
/// - the incoming `Host` (reqwest sets it from the upstream URL)
/// - `content-length` (reqwest computes it from the forwarded body)
/// - inbound forwarding headers (clients must not be able to spoof the IP)
///
/// Cookies and `Authorization` are forwarded on purpose: the upstream
/// application owns its sessions and API credentials.
fn skip_request_header(name: &str) -> bool {
    is_hop_by_hop(name)
        || name.eq_ignore_ascii_case("host")
        || name.eq_ignore_ascii_case("content-length")
        || name.eq_ignore_ascii_case("x-forwarded-for")
        || name.eq_ignore_ascii_case("x-forwarded-host")
        || name.eq_ignore_ascii_case("x-forwarded-proto")
        || name.eq_ignore_ascii_case("x-real-ip")
}

fn request_url(route: &ProxyRoute, uri: &hyper::Uri) -> String {
    let path = uri.path_and_query().map(|pq| pq.as_str()).unwrap_or("/");
    format!("{}{}", route.upstream, path)
}

async fn forward_streaming(
    route: &ProxyRoute,
    parts: hyper::http::request::Parts,
    body: IncomingBody,
    client_ip: &str,
    secure: bool,
    max_body_size: u64,
) -> Response<HttpResponseBody> {
    let method = parts.method.clone();
    let url = request_url(route, &parts.uri);
    let original_host = parts
        .headers
        .get("host")
        .and_then(|v| v.to_str().ok())
        .unwrap_or(&route.host)
        .to_string();

    let mut builder = route.client.request(method.clone(), &url);
    for (name, value) in parts.headers.iter() {
        if skip_request_header(name.as_str()) {
            continue;
        }
        builder = builder.header(name.as_str(), value.as_bytes());
    }
    builder = builder
        .header("host", original_host)
        .header("x-forwarded-for", client_ip)
        .header("x-forwarded-proto", if secure { "https" } else { "http" })
        .header("x-forwarded-host", &route.host)
        .header("x-real-ip", client_ip);

    let has_body = !matches!(method, Method::GET | Method::HEAD)
        || parts
            .headers
            .get("content-length")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<u64>().ok())
            .is_some_and(|len| len > 0);
    if has_body {
        let limited = Limited::new(body, max_body_size as usize);
        builder = builder.body(reqwest::Body::wrap_stream(limited.into_data_stream()));
    }

    let upstream = match builder.send().await {
        Ok(response) => response,
        Err(e) => {
            tracing::warn!("proxy upstream {} failed: {}", route.upstream, e);
            return proxy_error(
                StatusCode::BAD_GATEWAY,
                "Không kết nối được tới dịch vụ phía sau.",
            );
        }
    };

    if upstream.status() == StatusCode::SWITCHING_PROTOCOLS {
        return proxy_error(
            StatusCode::NOT_IMPLEMENTED,
            "Giao thức nâng cấp kết nối chưa được hỗ trợ.",
        );
    }

    let status = upstream.status();
    let mut builder = Response::builder().status(status);
    for (name, value) in upstream.headers() {
        if !is_hop_by_hop(name.as_str()) {
            builder = builder.header(name, value);
        }
    }

    let stream = upstream
        .bytes_stream()
        .map_ok(Frame::data)
        .map_err(std::io::Error::other);
    let body = StreamBody::new(stream).boxed();
    builder.body(body).unwrap_or_else(|_| {
        proxy_error(
            StatusCode::BAD_GATEWAY,
            "Phản hồi từ dịch vụ phía sau không hợp lệ.",
        )
    })
}

/// Buffered forwarding used by the HTTP/3 request path.
///
/// HTTP/3 responses are assembled as `(status, headers, body)` by design, so
/// this cannot stream Server-Sent Events. HTTP/3 is disabled in production;
/// the bounded timeout keeps a stalled upstream from pinning a worker thread.
pub async fn forward_buffered(
    route: &ProxyRoute,
    method: &str,
    uri: &hyper::Uri,
    headers: &[(String, String)],
    body: &[u8],
    client_ip: &str,
    secure: bool,
) -> std::result::Result<(StatusCode, Vec<(String, String)>, Vec<u8>), String> {
    let url = request_url(route, uri);
    let original_host = headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("host"))
        .map(|(_, v)| v.clone())
        .unwrap_or_else(|| route.host.clone());

    let mut builder = route.client.request(
        method.parse::<Method>().map_err(|e| e.to_string())?,
        &url,
    );
    for (name, value) in headers {
        if skip_request_header(name) {
            continue;
        }
        builder = builder.header(name.as_str(), value.as_str());
    }
    builder = builder
        .header("host", original_host)
        .header("x-forwarded-for", client_ip)
        .header("x-forwarded-proto", if secure { "https" } else { "http" })
        .header("x-forwarded-host", &route.host)
        .header("x-real-ip", client_ip);
    if !body.is_empty() {
        builder = builder.body(body.to_vec());
    }

    let upstream = match tokio::time::timeout(Duration::from_secs(60), builder.send()).await {
        Ok(Ok(response)) => response,
        Ok(Err(e)) => return Err(format!("upstream request failed: {e}")),
        Err(_) => return Err("upstream request timed out".to_string()),
    };

    let status = upstream.status();
    let mut out_headers = Vec::with_capacity(upstream.headers().len());
    for (name, value) in upstream.headers() {
        if is_hop_by_hop(name.as_str()) {
            continue;
        }
        out_headers.push((
            name.as_str().to_string(),
            value.to_str().unwrap_or_default().to_string(),
        ));
    }
    let body = match tokio::time::timeout(Duration::from_secs(60), upstream.bytes()).await {
        Ok(Ok(bytes)) => bytes.to_vec(),
        Ok(Err(e)) => return Err(format!("read upstream body: {e}")),
        Err(_) => return Err("upstream body timed out".to_string()),
    };
    Ok((status, out_headers, body))
}

// ============================================================================
// Entry points
// ============================================================================

/// Handle a request routed to a proxy host and stream the response.
pub async fn handle_tcp(
    route: Arc<ProxyRoute>,
    req: Request<IncomingBody>,
    client_ip: &str,
    secure: bool,
    max_body_size: u64,
) -> Response<HttpResponseBody> {
    let (parts, body) = req.into_parts();
    forward_streaming(&route, parts, body, client_ip, secure, max_body_size).await
}

/// Handle a proxy request from the HTTP/3 path, where the request is already
/// fully buffered and the response must be returned as raw parts.
pub fn handle_parts(
    route: Arc<ProxyRoute>,
    method: &str,
    uri: &str,
    headers: &[(String, String)],
    body: &[u8],
    client_ip: &str,
) -> (StatusCode, Vec<(String, String)>, Vec<u8>) {
    let Ok(rt) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            vec![("content-type".to_string(), "text/plain".to_string())],
            b"proxy runtime unavailable".to_vec(),
        );
    };
    rt.block_on(handle_parts_async(
        route, method, uri, headers, body, client_ip,
    ))
}

async fn handle_parts_async(
    route: Arc<ProxyRoute>,
    method: &str,
    uri: &str,
    headers: &[(String, String)],
    body: &[u8],
    client_ip: &str,
) -> (StatusCode, Vec<(String, String)>, Vec<u8>) {
    let secure = true; // QUIC always carries TLS
    let parsed = match uri.parse::<hyper::Uri>() {
        Ok(uri) => uri,
        Err(e) => {
            return (
                StatusCode::BAD_REQUEST,
                vec![("content-type".to_string(), "text/plain".to_string())],
                format!("invalid URI: {e}").into_bytes(),
            )
        }
    };
    match forward_buffered(&route, method, &parsed, headers, body, client_ip, secure).await {
        Ok(result) => result,
        Err(e) => (
            StatusCode::BAD_GATEWAY,
            vec![("content-type".to_string(), "text/plain".to_string())],
            e.into_bytes(),
        ),
    }
}

// ============================================================================
// Tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_matching_strips_port_and_case() {
        assert_eq!(
            normalize_host("Agents.NGHeSachXua.vn:443").as_deref(),
            Some("agents.nghesachxua.vn")
        );
        assert_eq!(
            normalize_host("agents.nghesachxua.vn.").as_deref(),
            Some("agents.nghesachxua.vn")
        );
        assert_eq!(normalize_host("bad host"), None);
    }

    #[test]
    fn proxy_specs_are_validated() {
        let opts = ProxyOptions {
            routes: vec!["agents.example.test=http://127.0.0.1:2095".to_string()],
        };
        let table = ProxyTable::from_options(&opts).unwrap();
        let route = table.lookup("agents.example.test:443").unwrap();
        assert_eq!(route.upstream, "http://127.0.0.1:2095");
        assert!(ProxyTable::from_options(&ProxyOptions {
            routes: vec!["agents.example.test=ftp://127.0.0.1:2095".to_string()],
        })
        .is_err());
        assert!(ProxyTable::from_options(&ProxyOptions {
            routes: vec!["not a domain=http://127.0.0.1:2095".to_string()],
        })
        .is_err());
    }

    #[test]
    fn request_headers_are_scrubbed() {
        for name in [
            "host",
            "connection",
            "x-forwarded-for",
            "x-real-ip",
            "content-length",
        ] {
            assert!(skip_request_header(name), "{name}");
        }
        for name in [
            "accept",
            "content-type",
            "user-agent",
            "accept-encoding",
            "cookie",
            "authorization",
        ] {
            assert!(!skip_request_header(name), "{name}");
        }
        assert!(is_hop_by_hop("Transfer-Encoding"));
        assert!(!is_hop_by_hop("content-encoding"));
    }

    // ---- Live forwarding test -------------------------------------------------

    use hyper::service::service_fn;
    use hyper_util::rt::TokioIo;
    use tokio::net::TcpListener;

    async fn start_echo_server() -> std::net::SocketAddr {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            loop {
                let (stream, _) = match listener.accept().await {
                    Ok(v) => v,
                    Err(_) => break,
                };
                tokio::spawn(async move {
                    let io = TokioIo::new(stream);
                    let _ = hyper::server::conn::http1::Builder::new()
                        .serve_connection(
                            io,
                            service_fn(|req: Request<IncomingBody>| async move {
                                let path = req.uri().path().to_string();
                                let forwarded = req
                                    .headers()
                                    .get("x-forwarded-for")
                                    .and_then(|v| v.to_str().ok())
                                    .unwrap_or("")
                                    .to_string();
                                let cookie = req
                                    .headers()
                                    .get("cookie")
                                    .and_then(|v| v.to_str().ok())
                                    .unwrap_or("")
                                    .to_string();
                                let body = req
                                    .into_body()
                                    .collect()
                                    .await
                                    .map(|c| c.to_bytes())
                                    .unwrap_or_default();
                                let response = format!(
                                    "path={path};forwarded={forwarded};cookie={cookie};body={}",
                                    String::from_utf8_lossy(&body)
                                );
                                Ok::<_, hyper::Error>(
                                    Response::builder()
                                        .status(StatusCode::OK)
                                        .header("content-type", "text/plain")
                                        .header("x-echo", "1")
                                        .body(Full::new(Bytes::from(response)))
                                        .unwrap(),
                                )
                            }),
                        )
                        .await;
                });
            }
        });
        addr
    }

    fn route_to(addr: std::net::SocketAddr) -> Arc<ProxyRoute> {
        Arc::new(ProxyRoute {
            host: "agents.example.test".to_string(),
            upstream: format!("http://{addr}"),
            client: build_client().unwrap(),
        })
    }

    #[tokio::test]
    async fn forwards_path_body_cookies_and_gateway_headers() {
        let addr = start_echo_server().await;
        let route = route_to(addr);
        let uri: hyper::Uri = "/api/tasks?limit=5".parse().unwrap();
        let headers = vec![
            ("host".to_string(), "agents.example.test".to_string()),
            ("content-type".to_string(), "application/json".to_string()),
            (
                "cookie".to_string(),
                "nsxu_agents_session=abc; wordpress_logged_in=def".to_string(),
            ),
        ];
        let (status, _headers, body) = forward_buffered(
            &route,
            "POST",
            &uri,
            &headers,
            br#"{"hello":"world"}"#,
            "203.0.113.9",
            true,
        )
        .await
        .unwrap();
        assert_eq!(status, StatusCode::OK);
        let body = String::from_utf8(body).unwrap();
        assert!(body.contains("path=/api/tasks"));
        assert!(body.contains("forwarded=203.0.113.9"));
        assert!(body.contains("nsxu_agents_session=abc"));
        assert!(body.contains(r#"body={"hello":"world"}"#));
    }

    #[tokio::test]
    async fn concurrent_requests_do_not_mix_bodies() {
        let addr = start_echo_server().await;
        let route = route_to(addr);
        let mut handles = Vec::new();
        for i in 0..16 {
            let route = Arc::clone(&route);
            handles.push(tokio::spawn(async move {
                let uri: hyper::Uri = "/api/echo".parse().unwrap();
                let headers = vec![("host".to_string(), "agents.example.test".to_string())];
                let body = format!("request-{i}");
                let (_, _, out) = forward_buffered(
                    &route,
                    "POST",
                    &uri,
                    &headers,
                    body.as_bytes(),
                    "203.0.113.1",
                    true,
                )
                .await
                .unwrap();
                let out = String::from_utf8(out).unwrap();
                assert!(out.contains(&format!("body={body}")), "{out}");
            }));
        }
        for handle in handles {
            handle.await.unwrap();
        }
    }
}
