//! Reverse proxy with optional WordPress-backed authentication.
//!
//! Routes are selected by request `Host` (like Caddy's `reverse_proxy` or
//! nginx `server_name`). A route may require a signed session cookie; the
//! login form is served by LarvaPHP itself and credentials are checked by a
//! small WordPress bootstrap script run through the PHP CLI. That reuses
//! WordPress' own users/usermeta tables and `wp_authenticate()` (including
//! password hashing and plugins), instead of duplicating WordPress' password
//! scheme in Rust.
//!
//! Sessions are stateless: the cookie carries `user`, `expiry`, and an
//! HMAC-SHA256 signature. There is no per-user server state to leak between
//! concurrent requests, and restarting the server does not log anyone out as
//! long as the same secret file is used.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use bytes::Bytes;
use dashmap::DashMap;
use futures::TryStreamExt;
use hmac::{Hmac, Mac};
use http_body_util::{BodyExt, Full, Limited, StreamBody};
use hyper::body::{Frame, Incoming as IncomingBody};
use hyper::header::{HeaderMap, COOKIE, SET_COOKIE};
use hyper::{Method, Request, Response, StatusCode};
use sha2::Sha256;

use crate::server::{box_full_response, HttpResponseBody};

type HmacSha256 = Hmac<Sha256>;

/// Path that serves the login form and processes credentials.
pub const LOGIN_PATH: &str = "/_larva/login";
/// Path that clears the session cookie.
pub const LOGOUT_PATH: &str = "/_larva/logout";

const SESSION_VERSION: &str = "v1";
const LOGIN_MAX_BODY: usize = 8 * 1024;
const LOGIN_MAX_ATTEMPTS: u32 = 10;
const LOGIN_WINDOW: Duration = Duration::from_secs(300);
const VALIDATOR_TIMEOUT: Duration = Duration::from_secs(15);

/// WordPress bootstrap script used to validate credentials.
///
/// It is written to a private temporary file at startup; it is never placed
/// under a document root and contains no secrets. Credentials arrive on stdin
/// so they never appear in the process list.
const WP_AUTH_PHP: &str = r#"<?php
// LarvaPHP reverse-proxy auth validator. One JSON object on stdout.
$root = getenv('LARVA_WP_ROOT');
if (!is_string($root) || $root === '' || !is_file($root . '/wp-load.php')) {
    echo json_encode(['ok' => false, 'error' => 'config']);
    exit(3);
}
$data = json_decode(stream_get_contents(STDIN), true);
if (!is_array($data)) {
    echo json_encode(['ok' => false, 'error' => 'input']);
    exit(0);
}
$login = isset($data['login']) && is_string($data['login']) ? $data['login'] : '';
$password = isset($data['password']) && is_string($data['password']) ? $data['password'] : '';
if ($login === '' || $password === '') {
    echo json_encode(['ok' => false, 'error' => 'invalid']);
    exit(0);
}
ob_start();
define('WP_USE_THEMES', false);
require $root . '/wp-load.php';
ob_end_clean();
$user = wp_authenticate($login, $password);
if (is_wp_error($user)) {
    echo json_encode(['ok' => false, 'error' => 'invalid']);
    exit(0);
}
if (!user_can($user, 'manage_options')) {
    echo json_encode(['ok' => false, 'error' => 'forbidden']);
    exit(0);
}
echo json_encode([
    'ok' => true,
    'user' => $user->user_login,
    'display' => $user->display_name,
]);
"#;

// ============================================================================
// Public configuration
// ============================================================================

/// Options collected from the command line.
#[derive(Clone, Debug, Default)]
pub struct ProxyOptions {
    /// `DOMAIN=http://127.0.0.1:2095` entries (`--proxy`, repeatable).
    pub routes: Vec<String>,
    /// Domains that require login (`--proxy-auth`, repeatable).
    pub auth_hosts: Vec<String>,
    /// WordPress document root containing `wp-load.php`.
    pub wp_root: std::path::PathBuf,
    /// File containing the session signing secret (created if missing).
    pub secret_file: Option<std::path::PathBuf>,
    /// Lifetime of a login session.
    pub session_ttl: Duration,
}

/// All configured proxy routes, matched by `Host`.
pub struct ProxyTable {
    routes: Vec<Arc<ProxyRoute>>,
    limiter: LoginLimiter,
}

/// One host → upstream mapping.
pub struct ProxyRoute {
    /// Lowercase host without port.
    pub host: String,
    /// Upstream origin, without a trailing slash.
    pub upstream: String,
    pub auth: Option<Arc<ProxyAuth>>,
    client: reqwest::Client,
}

/// Session/auth configuration for a route.
pub struct ProxyAuth {
    cookie_name: String,
    secret: Vec<u8>,
    wp_root: std::path::PathBuf,
    validator: std::path::PathBuf,
    session_ttl: Duration,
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
            .field("auth", &self.auth.is_some())
            .finish()
    }
}

impl ProxyTable {
    /// Build the table from CLI options. `Err` is a human-readable message
    /// suitable for printing at startup.
    pub fn from_options(opts: &ProxyOptions) -> std::result::Result<Self, String> {
        if opts.routes.is_empty() {
            return Ok(Self {
                routes: Vec::new(),
                limiter: LoginLimiter::new(),
            });
        }



        let auth_hosts: Vec<String> = opts
            .auth_hosts
            .iter()
            .map(|h| normalize_host(h).ok_or_else(|| format!("invalid --proxy-auth host: {h}")))
            .collect::<std::result::Result<_, _>>()?;

        let secret = if auth_hosts.is_empty() {
            None
        } else {
            Some(load_or_create_secret(opts.secret_file.as_deref())?)
        };
        let validator = if auth_hosts.is_empty() {
            None
        } else {
            Some(write_validator()?)
        };

        let mut routes = Vec::with_capacity(opts.routes.len());
        for spec in &opts.routes {
            let (host, upstream) = spec
                .split_once('=')
                .ok_or_else(|| format!("invalid --proxy value '{spec}' (expected DOMAIN=URL)"))?;
            let host = normalize_host(host)
                .ok_or_else(|| format!("invalid --proxy host '{host}'"))?;
            let upstream = normalize_upstream(upstream)?;

            let auth = if auth_hosts.contains(&host) {
                Some(Arc::new(ProxyAuth {
                    cookie_name: "larva_proxy_session".to_string(),
                    secret: secret.clone().unwrap_or_default(),
                    wp_root: opts.wp_root.clone(),
                    validator: validator.clone().unwrap_or_default(),
                    session_ttl: opts.session_ttl,
                }))
            } else {
                None
            };

            let client = build_client()?;

            routes.push(Arc::new(ProxyRoute {
                host,
                upstream,
                auth,
                client,
            }));
        }

        for host in &auth_hosts {
            if !routes.iter().any(|r| &r.host == host) {
                return Err(format!(
                    "--proxy-auth host '{host}' has no matching --proxy route"
                ));
            }
        }

        Ok(Self {
            routes,
            limiter: LoginLimiter::new(),
        })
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

// ============================================================================
// Login rate limiting
// ============================================================================

struct LoginLimiter {
    attempts: DashMap<String, (Instant, u32)>,
}

impl LoginLimiter {
    fn new() -> Self {
        Self {
            attempts: DashMap::new(),
        }
    }

    /// Record an attempt and return `true` when it is still within budget.
    fn allow(&self, ip: &str, now: Instant) -> bool {
        let mut entry = self
            .attempts
            .entry(ip.to_string())
            .or_insert((now, 0));
        if now.duration_since(entry.0) >= LOGIN_WINDOW {
            *entry = (now, 0);
        }
        if entry.1 >= LOGIN_MAX_ATTEMPTS {
            return false;
        }
        entry.1 += 1;
        true
    }

    fn clear(&self, ip: &str) {
        self.attempts.remove(ip);
    }
}

// ============================================================================
// Sessions (stateless HMAC cookies)
// ============================================================================

impl ProxyAuth {
    fn sign(&self, user: &str, expires: u64) -> String {
        let mut mac = HmacSha256::new_from_slice(&self.secret)
            .expect("HMAC accepts keys of any length");
        mac.update(SESSION_VERSION.as_bytes());
        mac.update(b"\n");
        mac.update(user.as_bytes());
        mac.update(b"\n");
        mac.update(expires.to_string().as_bytes());
        let sig = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .encode(mac.finalize().into_bytes());
        format!(
            "{SESSION_VERSION}.{}.{expires}.{sig}",
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(user.as_bytes())
        )
    }

    fn issue(&self, user: &str, now: u64) -> String {
        self.sign(user, now.saturating_add(self.session_ttl.as_secs()))
    }

    fn verify_token(&self, token: &str, now: u64) -> Option<String> {
        let mut parts = token.split('.');
        let version = parts.next()?;
        let user_b64 = parts.next()?;
        let expires = parts.next()?;
        let sig_b64 = parts.next()?;
        if parts.next().is_some() || version != SESSION_VERSION {
            return None;
        }
        let expires: u64 = expires.parse().ok()?;
        if expires <= now {
            return None;
        }
        let user = String::from_utf8(
            base64::engine::general_purpose::URL_SAFE_NO_PAD
                .decode(user_b64)
                .ok()?,
        )
        .ok()?;
        if user.is_empty() {
            return None;
        }
        let expected = self.sign(&user, expires);
        let expected_sig = expected.rsplit_once('.')?.1;
        let got_sig = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(sig_b64)
            .ok()?;
        let expected_sig = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(expected_sig)
            .ok()?;
        if constant_time_eq(&got_sig, &expected_sig) {
            Some(user)
        } else {
            None
        }
    }

    fn verify_headers(&self, headers: &HeaderMap, now: u64) -> Option<String> {
        let token = cookie_value(headers, &self.cookie_name)?;
        self.verify_token(&token, now)
    }

    fn verify_parts(
        &self,
        headers: &[(String, String)],
        now: u64,
    ) -> Option<String> {
        let token = cookie_value_parts(headers, &self.cookie_name)?;
        self.verify_token(&token, now)
    }

    fn cookie_header(&self, token: &str, secure: bool) -> String {
        let mut value = format!(
            "{}={token}; Path=/; Max-Age={}; HttpOnly; SameSite=Lax",
            self.cookie_name,
            self.session_ttl.as_secs()
        );
        if secure {
            value.push_str("; Secure");
        }
        value
    }

    fn clear_cookie_header(&self, secure: bool) -> String {
        let mut value = format!(
            "{}=; Path=/; Max-Age=0; HttpOnly; SameSite=Lax",
            self.cookie_name
        );
        if secure {
            value.push_str("; Secure");
        }
        value
    }
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b) {
        diff |= x ^ y;
    }
    diff == 0
}

fn cookie_value(headers: &HeaderMap, name: &str) -> Option<String> {
    for header in headers.get_all(COOKIE) {
        let value = header.to_str().ok()?;
        if let Some(found) = cookie_in(value, name) {
            return Some(found);
        }
    }
    None
}

fn cookie_value_parts(headers: &[(String, String)], name: &str) -> Option<String> {
    for (key, value) in headers {
        if key.eq_ignore_ascii_case("cookie") {
            if let Some(found) = cookie_in(value, name) {
                return Some(found);
            }
        }
    }
    None
}

fn cookie_in(header: &str, name: &str) -> Option<String> {
    for pair in header.split(';') {
        let pair = pair.trim();
        let (key, value) = match pair.split_once('=') {
            Some(kv) => kv,
            None => continue,
        };
        if key.trim() == name {
            return Some(value.trim().to_string());
        }
    }
    None
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

// ============================================================================
// Secret + validator files
// ============================================================================

fn load_or_create_secret(
    path: Option<&std::path::Path>,
) -> std::result::Result<Vec<u8>, String> {
    let Some(path) = path else {
        tracing::warn!(
            "proxy auth has no --proxy-auth-secret-file; sessions will be invalidated on restart"
        );
        return random_bytes(32);
    };

    if path.exists() {
        let text = std::fs::read_to_string(path)
            .map_err(|e| format!("read proxy auth secret {}: {e}", path.display()))?;
        let text = text.trim();
        let bytes = decode_hex(text).unwrap_or_else(|| text.as_bytes().to_vec());
        if bytes.len() < 32 {
            return Err(format!(
                "proxy auth secret {} must be at least 32 bytes",
                path.display()
            ));
        }
        return Ok(bytes);
    }

    let bytes = random_bytes(32)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("create {}: {e}", parent.display()))?;
    }
    use std::io::Write as _;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|e| format!("create proxy auth secret {}: {e}", path.display()))?;
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    file.write_all(hex.as_bytes())
        .and_then(|_| file.write_all(b"\n"))
        .map_err(|e| format!("write proxy auth secret {}: {e}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    tracing::info!("generated proxy auth secret at {}", path.display());
    Ok(bytes)
}

fn decode_hex(text: &str) -> Option<Vec<u8>> {
    if text.len() % 2 != 0 || text.is_empty() {
        return None;
    }
    let mut out = Vec::with_capacity(text.len() / 2);
    let bytes = text.as_bytes();
    for pair in bytes.chunks_exact(2) {
        let hi = (pair[0] as char).to_digit(16)?;
        let lo = (pair[1] as char).to_digit(16)?;
        out.push(((hi << 4) | lo) as u8);
    }
    Some(out)
}

fn random_bytes(n: usize) -> std::result::Result<Vec<u8>, String> {
    use std::io::Read as _;
    let mut buf = vec![0u8; n];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut buf))
        .map_err(|e| format!("read /dev/urandom: {e}"))?;
    Ok(buf)
}

fn write_validator() -> std::result::Result<std::path::PathBuf, String> {
    let dir = std::env::temp_dir().join("larva-php");
    std::fs::create_dir_all(&dir)
        .map_err(|e| format!("create {}: {e}", dir.display()))?;
    let path = dir.join(format!("wp-auth-{}.php", std::process::id()));
    std::fs::write(&path, WP_AUTH_PHP)
        .map_err(|e| format!("write auth validator {}: {e}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(path)
}

// ============================================================================
// WordPress credential validation
// ============================================================================

enum AuthOutcome {
    Ok { user: String, display: String },
    Invalid,
    Forbidden,
    Error(String),
}

async fn authenticate(auth: &ProxyAuth, login: &str, password: &str) -> AuthOutcome {
    use tokio::io::AsyncWriteExt;

    let php = std::env::var("LARVA_PHP_CLI").unwrap_or_else(|_| "php".to_string());
    let mut cmd = tokio::process::Command::new(php);
    cmd.arg("-d")
        .arg("display_errors=0")
        .arg("-d")
        .arg("log_errors=0")
        .arg("-d")
        .arg("error_reporting=0")
        .arg(&auth.validator)
        .env("LARVA_WP_ROOT", &auth.wp_root)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);

    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(e) => return AuthOutcome::Error(format!("cannot start PHP validator: {e}")),
    };

    if let Some(mut stdin) = child.stdin.take() {
        let payload = serde_json::json!({ "login": login, "password": password });
        if let Err(e) = stdin.write_all(payload.to_string().as_bytes()).await {
            return AuthOutcome::Error(format!("write to PHP validator: {e}"));
        }
    }

    let output = match tokio::time::timeout(VALIDATOR_TIMEOUT, child.wait_with_output()).await {
        Ok(Ok(output)) => output,
        Ok(Err(e)) => return AuthOutcome::Error(format!("PHP validator failed: {e}")),
        Err(_) => return AuthOutcome::Error("PHP validator timed out".to_string()),
    };

    let stdout = String::from_utf8_lossy(&output.stdout);
    let value: serde_json::Value = match serde_json::from_str(stdout.trim()) {
        Ok(v) => v,
        Err(_) => {
            return AuthOutcome::Error(format!(
                "PHP validator returned invalid JSON (status {})",
                output.status
            ))
        }
    };
    if value.get("ok").and_then(|v| v.as_bool()) == Some(true) {
        let user = value
            .get("user")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if user.is_empty() {
            return AuthOutcome::Error("PHP validator returned an empty user".to_string());
        }
        let display = value
            .get("display")
            .and_then(|v| v.as_str())
            .unwrap_or(&user)
            .to_string();
        return AuthOutcome::Ok { user, display };
    }
    match value.get("error").and_then(|v| v.as_str()).unwrap_or("") {
        "forbidden" => AuthOutcome::Forbidden,
        "invalid" => AuthOutcome::Invalid,
        other => AuthOutcome::Error(format!("PHP validator error: {other}")),
    }
}

// ============================================================================
// Login page
// ============================================================================

fn login_page(redirect_to: &str, error: Option<&str>) -> String {
    let error = error
        .map(|e| {
            format!(
                r#"<p class="error" role="alert">{}</p>"#,
                html_escape(e)
            )
        })
        .unwrap_or_default();
    format!(
        r#"<!doctype html>
<html lang="vi">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="robots" content="noindex, nofollow">
<title>Đăng nhập · Agents</title>
<style>
:root {{ color-scheme: light dark; }}
* {{ box-sizing: border-box; }}
body {{ margin: 0; min-height: 100vh; display: grid; place-items: center;
  font: 16px/1.45 system-ui, -apple-system, "Segoe UI", Roboto, sans-serif;
  background: #0f172a; color: #e2e8f0; padding: 24px; }}
main {{ width: 100%; max-width: 380px; background: #1e293b; border: 1px solid #334155;
  border-radius: 14px; padding: 28px; box-shadow: 0 18px 50px rgba(0,0,0,.35); }}
h1 {{ margin: 0 0 4px; font-size: 20px; }}
p.sub {{ margin: 0 0 20px; color: #94a3b8; font-size: 14px; }}
label {{ display: block; margin: 14px 0 6px; font-size: 13px; color: #cbd5e1; }}
input {{ width: 100%; padding: 11px 12px; border-radius: 8px; border: 1px solid #475569;
  background: #0f172a; color: #f1f5f9; font: inherit; }}
input:focus {{ outline: 2px solid #38bdf8; outline-offset: 1px; border-color: #38bdf8; }}
button {{ margin-top: 20px; width: 100%; padding: 11px 12px; border: 0; border-radius: 8px;
  background: #38bdf8; color: #082f49; font: inherit; font-weight: 700; cursor: pointer; }}
button:hover {{ background: #7dd3fc; }}
.error {{ margin: 14px 0 0; padding: 10px 12px; border-radius: 8px;
  background: #7f1d1d; color: #fee2e2; font-size: 14px; }}
footer {{ margin-top: 18px; color: #64748b; font-size: 12px; text-align: center; }}
</style>
</head>
<body>
<main>
<h1>Agents</h1>
<p class="sub">Đăng nhập bằng tài khoản quản trị WordPress.</p>
{error}
<form method="post" action="{login_path}" autocomplete="on">
<input type="hidden" name="redirect_to" value="{redirect_to}">
<label for="login">Tên đăng nhập</label>
<input id="login" name="login" type="text" autocomplete="username" required autofocus>
<label for="password">Mật khẩu</label>
<input id="password" name="password" type="password" autocomplete="current-password" required>
<button type="submit">Đăng nhập</button>
</form>
<footer>Chỉ tài khoản có quyền quản trị mới truy cập được.</footer>
</main>
</body>
</html>"#,
        error = error,
        login_path = LOGIN_PATH,
        redirect_to = html_escape(redirect_to),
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

fn sanitize_redirect(raw: Option<&str>) -> String {
    let Some(raw) = raw else {
        return "/".to_string();
    };
    let raw = raw.trim();
    if raw.is_empty()
        || !raw.starts_with('/')
        || raw.starts_with("//")
        || raw.starts_with("/\\")
        || raw.bytes().any(|b| b < 0x20 || b == 0x7f)
    {
        return "/".to_string();
    }
    raw.to_string()
}

fn query_param<'a>(query: &'a str, name: &str) -> Option<String> {
    for pair in query.split('&') {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        if percent_decode(key) == name {
            return Some(percent_decode(value));
        }
    }
    None
}

fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => match decode_hex_byte(bytes[i + 1], bytes[i + 2]) {
                Some(byte) => {
                    out.push(byte);
                    i += 3;
                }
                None => {
                    out.push(bytes[i]);
                    i += 1;
                }
            },
            byte => {
                out.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn decode_hex_byte(hi: u8, lo: u8) -> Option<u8> {
    let hi = (hi as char).to_digit(16)?;
    let lo = (lo as char).to_digit(16)?;
    Some(((hi << 4) | lo) as u8)
}

fn percent_encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

fn login_form_fields(body: &[u8]) -> Option<HashMap<String, String>> {
    let text = std::str::from_utf8(body).ok()?;
    let mut fields = HashMap::new();
    for pair in text.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        fields.insert(percent_decode(key), percent_decode(value));
    }
    Some(fields)
}

fn html_response(status: StatusCode, html: String) -> Response<HttpResponseBody> {
    box_full_response(
        Response::builder()
            .status(status)
            .header("content-type", "text/html; charset=UTF-8")
            .header("content-length", html.len().to_string())
            .header("cache-control", "no-store")
            .header("x-content-type-options", "nosniff")
            .header("x-frame-options", "DENY")
            .header("referrer-policy", "no-referrer")
            .header(
                "content-security-policy",
                "default-src 'none'; style-src 'unsafe-inline'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'",
            )
            .header("server", "LarvaPHP")
            .body(Full::new(Bytes::from(html)))
            .unwrap(),
    )
}

fn redirect_response(location: &str, cookie: Option<String>) -> Response<HttpResponseBody> {
    let mut builder = Response::builder()
        .status(StatusCode::SEE_OTHER)
        .header("location", location)
        .header("cache-control", "no-store")
        .header("server", "LarvaPHP");
    if let Some(cookie) = cookie {
        builder = builder.header(SET_COOKIE, cookie);
    }
    box_full_response(builder.body(Full::new(Bytes::new())).unwrap())
}

fn api_unauthorized() -> Response<HttpResponseBody> {
    let body = r#"{"error":"unauthorized","login":"/_larva/login"}"#;
    box_full_response(
        Response::builder()
            .status(StatusCode::UNAUTHORIZED)
            .header("content-type", "application/json; charset=UTF-8")
            .header("content-length", body.len().to_string())
            .header("cache-control", "no-store")
            .header("www-authenticate", "Cookie")
            .header("server", "LarvaPHP")
            .body(Full::new(Bytes::from(body)))
            .unwrap(),
    )
}

fn proxy_error(status: StatusCode, message: &str) -> Response<HttpResponseBody> {
    let html = format!(
        "<!doctype html><html lang=\"vi\"><meta charset=\"utf-8\"><title>{status}</title><body style=\"font:16px system-ui;padding:40px;background:#0f172a;color:#e2e8f0\"><h1>{status}</h1><p>{}</p></body></html>",
        html_escape(message)
    );
    html_response(status, html)
}

// ============================================================================
// TCP entry point
// ============================================================================

/// Handle a request routed to a proxy host.
pub async fn handle_tcp(
    route: Arc<ProxyRoute>,
    table: &ProxyTable,
    req: Request<IncomingBody>,
    client_ip: &str,
    secure: bool,
    max_body_size: u64,
) -> Response<HttpResponseBody> {
    let (parts, body) = req.into_parts();
    let path = parts.uri.path().to_string();
    let query = parts.uri.query().unwrap_or("").to_string();

    if let Some(auth) = route.auth.clone() {
        if path == LOGIN_PATH {
            let body = match read_body_limited(body, LOGIN_MAX_BODY).await {
                Ok(body) => body,
                Err(()) => {
                    return html_response(
                        StatusCode::PAYLOAD_TOO_LARGE,
                        "Dữ liệu đăng nhập quá lớn.".to_string(),
                    )
                }
            };
            return handle_login(
                auth,
                table,
                &parts.method,
                &parts.headers,
                &body,
                &query,
                client_ip,
                secure,
            )
            .await;
        }
        if path == LOGOUT_PATH {
            return redirect_response(
                LOGIN_PATH,
                Some(auth.clear_cookie_header(secure)),
            );
        }

        let now = now_unix();
        match auth.verify_headers(&parts.headers, now) {
            Some(user) => {
                return forward_streaming(
                    &route,
                    parts,
                    body,
                    client_ip,
                    secure,
                    Some(&user),
                    max_body_size,
                )
                .await
            }
            None => {
                return unauthorized_response(&parts.method, &path, &query)
            }
        }
    }

    forward_streaming(&route, parts, body, client_ip, secure, None, max_body_size).await
}

/// Build the response for an unauthenticated request.
fn unauthorized_response(method: &Method, path: &str, query: &str) -> Response<HttpResponseBody> {
    if path.starts_with("/api/") || method == Method::POST || method == Method::PUT {
        return api_unauthorized();
    }
    let redirect_to = if query.is_empty() {
        path.to_string()
    } else {
        format!("{path}?{query}")
    };
    let location = format!(
        "{LOGIN_PATH}?redirect_to={}",
        percent_encode(&sanitize_redirect(Some(&redirect_to)))
    );
    redirect_response(&location, None)
}

async fn handle_login(
    auth: Arc<ProxyAuth>,
    table: &ProxyTable,
    method: &Method,
    headers: &HeaderMap,
    body: &[u8],
    query: &str,
    client_ip: &str,
    secure: bool,
) -> Response<HttpResponseBody> {
    let query_redirect = sanitize_redirect(
        query_param(query, "redirect_to").as_deref(),
    );

    if method != Method::POST {
        if let Some(_user) = auth.verify_headers(headers, now_unix()) {
            return redirect_response(&query_redirect, None);
        }
        return html_response(StatusCode::OK, login_page(&query_redirect, None));
    }

    if !table.limiter.allow(client_ip, Instant::now()) {
        return html_response(
            StatusCode::TOO_MANY_REQUESTS,
            login_page(
                &query_redirect,
                Some("Quá nhiều lần thử. Vui lòng chờ vài phút rồi thử lại."),
            ),
        );
    }

    let fields = match login_form_fields(body) {
        Some(fields) => fields,
        None => {
            return html_response(
                StatusCode::BAD_REQUEST,
                login_page(&query_redirect, Some("Dữ liệu biểu mẫu không hợp lệ.")),
            )
        }
    };
    let login = fields.get("login").map(String::as_str).unwrap_or("").trim();
    let password = fields.get("password").map(String::as_str).unwrap_or("");
    let redirect_raw = fields
        .get("redirect_to")
        .cloned()
        .or_else(|| query_param(query, "redirect_to"));
    let redirect_to = sanitize_redirect(redirect_raw.as_deref());

    if login.is_empty() || password.is_empty() {
        return html_response(
            StatusCode::UNAUTHORIZED,
            login_page(&redirect_to, Some("Vui lòng nhập đầy đủ tên đăng nhập và mật khẩu.")),
        );
    }

    match authenticate(&auth, login, password).await {
        AuthOutcome::Ok { user, .. } => {
            table.limiter.clear(client_ip);
            let token = auth.issue(&user, now_unix());
            redirect_response(&redirect_to, Some(auth.cookie_header(&token, secure)))
        }
        AuthOutcome::Invalid => html_response(
            StatusCode::UNAUTHORIZED,
            login_page(&redirect_to, Some("Sai tên đăng nhập hoặc mật khẩu.")),
        ),
        AuthOutcome::Forbidden => html_response(
            StatusCode::FORBIDDEN,
            login_page(
                &redirect_to,
                Some("Tài khoản này không có quyền quản trị."),
            ),
        ),
        AuthOutcome::Error(message) => {
            tracing::error!("proxy auth validator error: {}", message);
            html_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                login_page(
                    &redirect_to,
                    Some("Không kiểm tra được đăng nhập. Vui lòng thử lại sau."),
                ),
            )
        }
    }
}

async fn read_body_limited(
    body: IncomingBody,
    limit: usize,
) -> std::result::Result<Bytes, ()> {
    let mut body = body;
    let mut out = Vec::new();
    while let Some(frame) = body.frame().await {
        let frame = frame.map_err(|_| ())?;
        if let Some(chunk) = frame.data_ref() {
            if out.len() + chunk.len() > limit {
                return Err(());
            }
            out.extend_from_slice(chunk);
        }
    }
    Ok(Bytes::from(out))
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

/// Headers that must never be forwarded from the browser to the upstream:
/// - hop-by-hop headers
/// - the incoming `Host` (reqwest sets it from the upstream URL)
/// - the LarvaPHP session cookie and any WordPress cookies (isolation)
/// - inbound forwarding headers (clients must not be able to spoof the IP)
fn skip_request_header(name: &str) -> bool {
    is_hop_by_hop(name)
        || name.eq_ignore_ascii_case("host")
        || name.eq_ignore_ascii_case("cookie")
        || name.eq_ignore_ascii_case("authorization")
        || name.eq_ignore_ascii_case("content-length")
        || name.eq_ignore_ascii_case("x-forwarded-for")
        || name.eq_ignore_ascii_case("x-forwarded-host")
        || name.eq_ignore_ascii_case("x-forwarded-proto")
        || name.eq_ignore_ascii_case("x-real-ip")
        || name.eq_ignore_ascii_case("x-larva-user")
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
    user: Option<&str>,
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
    if let Some(user) = user {
        builder = builder.header("x-larva-user", user);
    }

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
    user: Option<&str>,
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
    if let Some(user) = user {
        builder = builder.header("x-larva-user", user);
    }
    if !body.is_empty() {
        builder = builder.body(body.to_vec());
    }

    let upstream = match tokio::time::timeout(
        Duration::from_secs(60),
        builder.send(),
    )
    .await
    {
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
// HTTP/3 entry point (buffered)
// ============================================================================

/// Handle a proxy request from the HTTP/3 path, where the request is already
/// fully buffered and the response must be returned as raw parts.
pub fn handle_parts(
    route: Arc<ProxyRoute>,
    table: &ProxyTable,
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
        route, table, method, uri, headers, body, client_ip,
    ))
}

async fn handle_parts_async(
    route: Arc<ProxyRoute>,
    table: &ProxyTable,
    method: &str,
    uri: &str,
    headers: &[(String, String)],
    body: &[u8],
    client_ip: &str,
) -> (StatusCode, Vec<(String, String)>, Vec<u8>) {
    let path = uri.split('?').next().unwrap_or("/");
    let query = uri.split_once('?').map(|(_, q)| q).unwrap_or("");
    let secure = true; // QUIC always carries TLS

    if let Some(auth) = route.auth.clone() {
        if path == LOGIN_PATH {
            let response = if method.eq_ignore_ascii_case("POST") {
                let fields = login_form_fields(body).unwrap_or_default();
                let login = fields.get("login").map(String::as_str).unwrap_or("");
                let password = fields.get("password").map(String::as_str).unwrap_or("");
                let redirect_raw = fields
                    .get("redirect_to")
                    .cloned()
                    .or_else(|| query_param(query, "redirect_to"));
                let redirect_to = sanitize_redirect(redirect_raw.as_deref());
                if login.is_empty() || password.is_empty() {
                    html_response(
                        StatusCode::UNAUTHORIZED,
                        login_page(&redirect_to, Some("Vui lòng nhập đầy đủ tên đăng nhập và mật khẩu.")),
                    )
                } else if !table.limiter.allow(client_ip, Instant::now()) {
                    html_response(
                        StatusCode::TOO_MANY_REQUESTS,
                        login_page(&redirect_to, Some("Quá nhiều lần thử. Vui lòng chờ vài phút rồi thử lại.")),
                    )
                } else {
                    match authenticate(&auth, login, password).await {
                        AuthOutcome::Ok { user, .. } => {
                            table.limiter.clear(client_ip);
                            let token = auth.issue(&user, now_unix());
                            redirect_response(
                                &redirect_to,
                                Some(auth.cookie_header(&token, true)),
                            )
                        }
                        AuthOutcome::Invalid => html_response(
                            StatusCode::UNAUTHORIZED,
                            login_page(&redirect_to, Some("Sai tên đăng nhập hoặc mật khẩu.")),
                        ),
                        AuthOutcome::Forbidden => html_response(
                            StatusCode::FORBIDDEN,
                            login_page(&redirect_to, Some("Tài khoản này không có quyền quản trị.")),
                        ),
                        AuthOutcome::Error(message) => {
                            tracing::error!("proxy auth validator error: {}", message);
                            html_response(
                                StatusCode::INTERNAL_SERVER_ERROR,
                                login_page(&redirect_to, Some("Không kiểm tra được đăng nhập. Vui lòng thử lại sau.")),
                            )
                        }
                    }
                }
            } else if auth.verify_parts(headers, now_unix()).is_some() {
                redirect_response(&sanitize_redirect(query_param(query, "redirect_to").as_deref()), None)
            } else {
                html_response(
                    StatusCode::OK,
                    login_page(&sanitize_redirect(query_param(query, "redirect_to").as_deref()), None),
                )
            };
            let (parts, body) = response.into_parts();
            let body = body.collect().await.map(|c| c.to_bytes()).unwrap_or_default();
            return (
                parts.status,
                parts
                    .headers
                    .iter()
                    .map(|(k, v)| (k.as_str().to_string(), v.to_str().unwrap_or("").to_string()))
                    .collect(),
                body.to_vec(),
            );
        }
        if path == LOGOUT_PATH {
            let (parts, body) = redirect_response(
                LOGIN_PATH,
                Some(auth.clear_cookie_header(true)),
            )
            .into_parts();
            let body = body.collect().await.map(|c| c.to_bytes()).unwrap_or_default();
            return (
                parts.status,
                parts
                    .headers
                    .iter()
                    .map(|(k, v)| (k.as_str().to_string(), v.to_str().unwrap_or("").to_string()))
                    .collect(),
                body.to_vec(),
            );
        }
        let user = match auth.verify_parts(headers, now_unix()) {
            Some(user) => user,
            None => {
                let response = if path.starts_with("/api/") {
                    api_unauthorized()
                } else {
                    let redirect_to = if query.is_empty() {
                        path.to_string()
                    } else {
                        format!("{path}?{query}")
                    };
                    redirect_response(
                        &format!(
                            "{LOGIN_PATH}?redirect_to={}",
                            percent_encode(&sanitize_redirect(Some(&redirect_to)))
                        ),
                        None,
                    )
                };
                let (parts, body) = response.into_parts();
                let body = body.collect().await.map(|c| c.to_bytes()).unwrap_or_default();
                return (
                    parts.status,
                    parts
                        .headers
                        .iter()
                        .map(|(k, v)| (k.as_str().to_string(), v.to_str().unwrap_or("").to_string()))
                        .collect(),
                    body.to_vec(),
                );
            }
        };
        return forward_parts(&route, method, uri, headers, body, client_ip, true, Some(&user)).await;
    }

    forward_parts(&route, method, uri, headers, body, client_ip, secure, None).await
}

async fn forward_parts(
    route: &ProxyRoute,
    method: &str,
    uri: &str,
    headers: &[(String, String)],
    body: &[u8],
    client_ip: &str,
    secure: bool,
    user: Option<&str>,
) -> (StatusCode, Vec<(String, String)>, Vec<u8>) {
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
    match forward_buffered(route, method, &parsed, headers, body, client_ip, secure, user).await {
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
    use hyper::header::HeaderValue;

    fn auth() -> ProxyAuth {
        ProxyAuth {
            cookie_name: "larva_proxy_session".to_string(),
            secret: b"test-secret-that-is-long-enough!!".to_vec(),
            wp_root: std::path::PathBuf::from("/nonexistent"),
            validator: std::path::PathBuf::from("/nonexistent"),
            session_ttl: Duration::from_secs(3600),
        }
    }

    #[test]
    fn token_roundtrip() {
        let auth = auth();
        let token = auth.issue("puleeno", 1_000);
        assert_eq!(auth.verify_token(&token, 1_500).as_deref(), Some("puleeno"));
        // Expired.
        assert!(auth.verify_token(&token, 4_601).is_none());
        // Tampered user.
        let tampered = token.replacen(
            &base64::engine::general_purpose::URL_SAFE_NO_PAD.encode("puleeno"),
            &base64::engine::general_purpose::URL_SAFE_NO_PAD.encode("attacker"),
            1,
        );
        assert!(auth.verify_token(&tampered, 1_500).is_none());
    }

    #[test]
    fn token_rejects_wrong_secret_and_garbage() {
        let base = auth();
        let token = base.issue("puleeno", 1_000);
        let other = ProxyAuth {
            secret: b"different-secret-that-is-long!!!".to_vec(),
            ..auth()
        };
        assert!(other.verify_token(&token, 1_500).is_none());
        for bad in ["", "v1", "v1.a.b", "v2.x.9999999999.y", "v1.@@.9999999999.@@"] {
            assert!(base.verify_token(bad, 0).is_none(), "{bad}");
        }
    }

    #[test]
    fn cookies_are_found_across_header_fields() {
        let mut headers = HeaderMap::new();
        headers.append(COOKIE, HeaderValue::from_static("a=1; b=2"));
        headers.append(COOKIE, HeaderValue::from_static("larva_proxy_session=tok; c=3"));
        assert_eq!(
            cookie_value(&headers, "larva_proxy_session").as_deref(),
            Some("tok")
        );
        let parts = vec![(
            "cookie".to_string(),
            "x=1; larva_proxy_session=tok2".to_string(),
        )];
        assert_eq!(
            cookie_value_parts(&parts, "larva_proxy_session").as_deref(),
            Some("tok2")
        );
    }

    #[test]
    fn redirect_targets_cannot_leave_the_host() {
        assert_eq!(sanitize_redirect(Some("/wp-admin/")), "/wp-admin/");
        assert_eq!(sanitize_redirect(Some("https://evil.test/")), "/");
        assert_eq!(sanitize_redirect(Some("//evil.test/")), "/");
        assert_eq!(sanitize_redirect(Some("/\\evil.test")), "/");
        assert_eq!(sanitize_redirect(None), "/");
    }

    #[test]
    fn login_form_is_percent_decoded() {
        let fields =
            login_form_fields(b"login=puleeno&password=p%40ss+word&redirect_to=%2Fagents%2F")
                .unwrap();
        assert_eq!(fields["login"], "puleeno");
        assert_eq!(fields["password"], "p@ss word");
        assert_eq!(fields["redirect_to"], "/agents/");
    }

    #[test]
    fn limiter_blocks_after_budget_and_resets() {
        let limiter = LoginLimiter::new();
        let now = Instant::now();
        for _ in 0..LOGIN_MAX_ATTEMPTS {
            assert!(limiter.allow("1.2.3.4", now));
        }
        assert!(!limiter.allow("1.2.3.4", now));
        // Another client is unaffected.
        assert!(limiter.allow("5.6.7.8", now));
        // The window rolls over.
        assert!(limiter.allow("1.2.3.4", now + LOGIN_WINDOW + Duration::from_secs(1)));
    }

    #[test]
    fn request_headers_are_scrubbed() {
        for name in [
            "cookie",
            "authorization",
            "host",
            "connection",
            "x-forwarded-for",
            "x-real-ip",
            "x-larva-user",
            "content-length",
        ] {
            assert!(skip_request_header(name), "{name}");
        }
        for name in ["accept", "content-type", "user-agent", "accept-encoding"] {
            assert!(!skip_request_header(name), "{name}");
        }
        assert!(is_hop_by_hop("Transfer-Encoding"));
        assert!(!is_hop_by_hop("content-encoding"));
    }

    #[test]
    fn host_matching_strips_port_and_case() {
        assert_eq!(normalize_host("Agents.NGHeSachXua.vn:443").as_deref(), Some("agents.nghesachxua.vn"));
        assert_eq!(normalize_host("agents.nghesachxua.vn.").as_deref(), Some("agents.nghesachxua.vn"));
        assert_eq!(normalize_host("bad host"), None);
    }

    #[test]
    fn proxy_specs_are_validated() {
        assert_eq!(
            normalize_upstream("http://127.0.0.1:2095/").unwrap(),
            "http://127.0.0.1:2095"
        );
        assert!(normalize_upstream("ftp://127.0.0.1:2095").is_err());
        assert!(normalize_upstream("not a url").is_err());
    }

    #[test]
    fn every_route_has_upstream_and_auth_must_match() {
        let opts = ProxyOptions {
            routes: vec!["agents.example.test=http://127.0.0.1:2095".to_string()],
            auth_hosts: vec!["other.example.test".to_string()],
            wp_root: std::path::PathBuf::from("/tmp"),
            secret_file: None,
            session_ttl: Duration::from_secs(60),
        };
        assert!(ProxyTable::from_options(&opts).is_err());
    }

    #[test]
    fn validator_script_is_valid_php_syntax_shape() {
        assert!(WP_AUTH_PHP.starts_with("<?php"));
        assert!(WP_AUTH_PHP.contains("wp_authenticate"));
        assert!(WP_AUTH_PHP.contains("manage_options"));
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
                                let user = req
                                    .headers()
                                    .get("x-larva-user")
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
                                    "path={path};forwarded={forwarded};user={user};body={}",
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
            auth: None,
            client: build_client().unwrap(),
        })
    }

    #[tokio::test]
    async fn forwards_path_body_and_gateway_headers() {
        let addr = start_echo_server().await;
        let route = route_to(addr);
        let uri: hyper::Uri = "/api/tasks?limit=5".parse().unwrap();
        let headers = vec![
            ("host".to_string(), "agents.example.test".to_string()),
            ("content-type".to_string(), "application/json".to_string()),
        ];
        let (status, _headers, body) = forward_buffered(
            &route,
            "POST",
            &uri,
            &headers,
            br#"{"hello":"world"}"#,
            "203.0.113.9",
            true,
            Some("puleeno"),
        )
        .await
        .unwrap();
        assert_eq!(status, StatusCode::OK);
        let body = String::from_utf8(body).unwrap();
        assert!(body.contains("path=/api/tasks"));
        assert!(body.contains("forwarded=203.0.113.9"));
        assert!(body.contains("user=puleeno"));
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
                let headers =
                    vec![("host".to_string(), "agents.example.test".to_string())];
                let body = format!("request-{i}");
                let (_, _, out) = forward_buffered(
                    &route,
                    "POST",
                    &uri,
                    &headers,
                    body.as_bytes(),
                    "203.0.113.1",
                    true,
                    None,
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
