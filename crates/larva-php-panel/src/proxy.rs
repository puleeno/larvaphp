//! Reverse-proxy route validation and the route-file mirror.
//!
//! The panel database (`proxy_routes`) is the GUI source of truth; the
//! running `larva-php` server reads `<exe dir>/config/proxy-routes` at
//! startup and watches it for changes. Every mutation is mirrored to that
//! file here so edits reach the live router within a couple of seconds,
//! whether the panel runs embedded or as its own service.

use std::path::{Path, PathBuf};

/// Normalize a proxy host the way the server's `ProxyTable` does: trim,
/// drop a `:port` suffix, lowercase, strip the trailing dot, and reject
/// anything outside the DNS character set (so the panel's validation can
/// never disagree with the server's lookup).
pub fn normalize_host(raw: &str) -> Option<String> {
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

/// Validate and normalize an upstream origin: an absolute `http://` or
/// `https://` URL with a host, without a trailing slash (the server
/// appends the request path to it).
pub fn normalize_upstream(raw: &str) -> Result<String, String> {
    let raw = raw.trim();
    let url = reqwest::Url::parse(raw).map_err(|e| format!("invalid upstream '{raw}': {e}"))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(format!(
            "invalid upstream '{raw}': only http:// and https:// are supported"
        ));
    }
    if url.host_str().is_none() {
        return Err(format!("invalid upstream '{raw}': missing host"));
    }
    Ok(raw.trim_end_matches('/').to_string())
}

/// The route file shared with the `larva-php` binary: `<exe dir>/config/
/// proxy-routes`. Both binaries resolve the same path in any deployment
/// where they sit side by side (installer, `install --dir`, dev target dir).
pub fn routes_file() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("config").join("proxy-routes")))
        .unwrap_or_else(|| PathBuf::from("config/proxy-routes"))
}

/// Rewrite the shared route file from the enabled routes
/// (`DOMAIN=URL` per line).
pub fn write_routes_file(routes: &[(String, String)]) -> Result<(), String> {
    write_routes_file_at(&routes_file(), routes)
}

fn write_routes_file_at(path: &Path, routes: &[(String, String)]) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)
            .map_err(|e| format!("cannot create {}: {}", dir.display(), e))?;
    }
    let mut content = String::from(
        "# Reverse-proxy routes written by the LarvaPHP panel.\n\
         # One DOMAIN=URL route per line; the server watches this file.\n",
    );
    for (host, upstream) in routes {
        content.push_str(host);
        content.push('=');
        content.push_str(upstream);
        content.push('\n');
    }
    std::fs::write(path, content).map_err(|e| format!("cannot write {}: {}", path.display(), e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_is_normalized_like_the_server() {
        assert_eq!(normalize_host("Agents.Example.COM"), Some("agents.example.com".into()));
        assert_eq!(normalize_host("agents.example.com:8443"), Some("agents.example.com".into()));
        assert_eq!(normalize_host("example.com."), Some("example.com".into()));
        assert_eq!(normalize_host("  example.com  "), Some("example.com".into()));
    }

    #[test]
    fn host_rejects_invalid_input() {
        assert_eq!(normalize_host(""), None);
        assert_eq!(normalize_host("   "), None);
        assert_eq!(normalize_host("bad_host.com"), None);
        assert_eq!(normalize_host("http://example.com"), None);
        assert_eq!(normalize_host("exa mple.com"), None);
        // Mirrors the server: the DNS charset allows '-', so a leading dash
        // passes both sides identically (parity is what matters here).
        assert_eq!(normalize_host("-leading.example"), Some("-leading.example".into()));
    }

    #[test]
    fn upstream_requires_absolute_http_url() {
        assert_eq!(
            normalize_upstream("http://127.0.0.1:2095"),
            Ok("http://127.0.0.1:2095".into())
        );
        assert_eq!(
            normalize_upstream("https://app.internal/"),
            Ok("https://app.internal".into())
        );
        assert!(normalize_upstream("127.0.0.1:2095").is_err());
        assert!(normalize_upstream("ftp://example.com").is_err());
        assert!(normalize_upstream("http://").is_err());
    }

    #[test]
    fn route_file_round_trip() {
        let dir = std::env::temp_dir().join(format!("larva-proxy-test-{}", std::process::id()));
        let path = dir.join("proxy-routes");
        let routes = vec![
            ("agents.example.com".to_string(), "http://127.0.0.1:2095".to_string()),
            ("app.example.com".to_string(), "http://127.0.0.1:3000".to_string()),
        ];
        write_routes_file_at(&path, &routes).expect("write route file");
        let content = std::fs::read_to_string(&path).expect("read route file");
        assert!(content.contains("agents.example.com=http://127.0.0.1:2095"));
        assert!(content.contains("app.example.com=http://127.0.0.1:3000"));
        // Clearing writes an empty (comment-only) file: the server treats
        // it as "no routes" and drops the table.
        write_routes_file_at(&path, &[]).expect("clear route file");
        let cleared = std::fs::read_to_string(&path).expect("read cleared file");
        assert!(!cleared.lines().any(|l| !l.trim().is_empty() && !l.starts_with('#')));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
