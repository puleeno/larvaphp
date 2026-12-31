//! LiteSpeed Cache compatibility API.
//!
//! Design-pattern based abstraction for the cache-control protocol spoken by
//! the LiteSpeed Cache (LSCWP) WordPress plugin and the OpenLiteSpeed server:
//! response headers (`X-LiteSpeed-Cache-Control`, `X-LiteSpeed-Tag`,
//! `X-LiteSpeed-Purge`, `X-LiteSpeed-Vary`), ESI blocks and purge directives.
//!
//! Patterns used:
//! - Strategy: `CachePolicy` implementations decide cacheability per request.
//! - Factory: `LiteSpeedCache::from_context` builds the right policy.
//! - Observer: purge events are dispatched through `PurgeSink`.
//! - Builder: `EsiBlock` construction.
//! - Decorator: `CacheControlHeader` decorates responses with cache headers.
//! - Adapter: `PhpContextAdapter` adapts `PhpContext` to `RequestContext`.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, OnceLock};

use crate::context::PhpContext;
use crate::env::PreparedEnv;
use crate::errors::Result;

/// Cache-control directives emitted to LSCWP / OpenLiteSpeed.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CacheControl {
    pub public: bool,
    pub private: bool,
    pub no_cache: bool,
    pub no_vary: bool,
    pub shared: bool,
    pub forced_public: bool,
    pub forced_cacheable: bool,
    pub ttl: Option<u64>,
    pub vary: Vec<String>,
    pub tags: Vec<String>,
    pub esi_enabled: bool,
    pub stale: bool,
}

impl CacheControl {
    /// Build the `X-LiteSpeed-Cache-Control` header value.
    pub fn header_value(&self) -> String {
        let mut parts = Vec::new();

        if self.no_cache {
            parts.push("no-cache".to_string());
        } else if self.shared {
            parts.push("shared,private".to_string());
        } else if self.private {
            parts.push("private".to_string());
        } else if self.forced_public || self.public {
            parts.push("public".to_string());
        }

        if self.no_vary {
            parts.push("no-vary".to_string());
        }

        if let Some(ttl) = self.ttl {
            parts.push(format!("max-age={}", ttl));
        }

        if self.esi_enabled {
            parts.push("esi=on".to_string());
        }

        if self.stale {
            parts.push("stale".to_string());
        }

        parts.join(",")
    }

    /// Check if the response is cacheable by LSCWP.
    pub fn is_cacheable(&self) -> bool {
        !self.no_cache
    }
}

/// Minimal request context abstraction for cache policy evaluation.
#[derive(Debug, Clone, Default)]
pub struct RequestContext {
    pub method: String,
    pub path: String,
    pub query: String,
    pub cookies: BTreeMap<String, String>,
    pub headers: BTreeMap<String, String>,
    pub server_name: String,
    pub server_port: String,
    pub https: String,
    pub is_rest: bool,
    pub is_preview: bool,
    pub is_feed: bool,
    pub is_search: bool,
    pub user_logged_in: bool,
    pub post_password: Option<String>,
    pub post_status: Option<String>,
}

impl RequestContext {
    /// Get a cookie value by name (prefix match for wildcard patterns).
    pub fn get_cookie(&self, name: &str) -> Option<&String> {
        if let Some(rest) = name.strip_suffix('*') {
            self.cookies
                .keys()
                .find(|k| k.starts_with(rest))
                .and_then(|k| self.cookies.get(k))
        } else {
            self.cookies.get(name)
        }
    }

    /// Check if any cookie matches a pattern (supports `*` suffix wildcard).
    pub fn has_cookie_matching(&self, patterns: &[String]) -> bool {
        for pattern in patterns {
            if self.get_cookie(pattern).is_some() {
                return true;
            }
        }
        false
    }

    /// Check if query string contains any excluded parameter.
    pub fn has_excluded_qs(&self, excludes: &[String]) -> bool {
        if self.query.is_empty() {
            return false;
        }
        for pair in self.query.split('&') {
            let name = pair.split_once('=').map(|(n, _)| n).unwrap_or(pair);
            if excludes.iter().any(|e| e == name) {
                return true;
            }
        }
        false
    }
}

/// Strategy trait: decides cacheability for a request context.
pub trait CachePolicy: Send + Sync {
    fn evaluate(&self, ctx: &RequestContext) -> CacheControl;
    fn name(&self) -> &'static str;
}

/// Default policy: cache GET/HEAD anonymous requests, skip personalised paths.
pub struct DefaultPolicy;

impl CachePolicy for DefaultPolicy {
    fn evaluate(&self, ctx: &RequestContext) -> CacheControl {
        let mut cc = CacheControl::default();

        // Only GET/HEAD are cacheable by default
        if !ctx.method.eq_ignore_ascii_case("GET") && !ctx.method.eq_ignore_ascii_case("HEAD") {
            cc.no_cache = true;
            return cc;
        }

        // Exclude admin, login, cron, REST API paths
        let skip_paths = [
            "/wp-admin",
            "/wp-login.php",
            "/wp-cron.php",
            "/wp-json",
            "/xmlrpc.php",
            "/cart",
            "/checkout",
            "/my-account",
        ];
        if skip_paths.iter().any(|p| ctx.path.starts_with(p)) {
            cc.no_cache = true;
            return cc;
        }

        // Exclude preview, search, feed with no TTL
        if ctx.is_preview {
            cc.no_cache = true;
            return cc;
        }
        if ctx.is_search {
            cc.no_cache = true;
            return cc;
        }
        if ctx.is_feed {
            cc.no_cache = true;
            return cc;
        }

        // REST API handling
        if ctx.is_rest {
            // Authenticated REST requests are not cacheable
            if ctx.user_logged_in
                || ctx.headers.contains_key("authorization")
                || ctx.headers.contains_key("php_auth_user")
            {
                cc.no_cache = true;
                return cc;
            }
            // Allow caching if configured
            cc.public = true;
            cc.ttl = Some(3600);
            return cc;
        }

        // Logged-in user handling
        if ctx.user_logged_in {
            // Non-public post status -> no cache
            if let Some(status) = &ctx.post_status {
                if status != "publish" {
                    cc.no_cache = true;
                    return cc;
                }
            }
            // Password protected post with cookie -> no cache
            if ctx.post_password.is_some() && ctx.get_cookie("wp-postpass_").is_some() {
                cc.no_cache = true;
                return cc;
            }
            // Private cache for logged-in users
            cc.private = true;
            cc.ttl = Some(1800);
            return cc;
        }

        // Cookie-based exclusions (WordPress logged-in, WooCommerce, etc.)
        let exclude_cookies = [
            "wordpress_logged_in_*",
            "woocommerce_items_in_cart",
            "woocommerce_cart_hash",
            "wp_woocommerce_session_*",
            "comment_author_*",
        ];
        if ctx.has_cookie_matching(&exclude_cookies.iter().map(|s| s.to_string()).collect::<Vec<_>>()) {
            cc.private = true;
            cc.ttl = Some(1800);
            return cc;
        }

        // Default: public cache
        cc.public = true;
        cc.ttl = Some(3600);
        cc
    }

    fn name(&self) -> &'static str {
        "default"
    }
}

/// Configuration-driven policy that reads from server config.
pub struct ConfigurablePolicy {
    pub cache_ttl_pub: u64,
    pub cache_ttl_priv: u64,
    pub cache_ttl_frontpage: u64,
    pub cache_ttl_feed: u64,
    pub cache_ttl_rest: u64,
    pub exclude_paths: Vec<String>,
    pub exclude_cookies: Vec<String>,
    pub exclude_qs: Vec<String>,
    pub exclude_user_agents: Vec<String>,
    pub force_public_uris: Vec<String>,
    pub force_cache_uris: Vec<String>,
    pub cache_mobile: bool,
    pub mobile_rules: Vec<String>,
    pub cache_exc_roles: Vec<String>,
}

impl Default for ConfigurablePolicy {
    fn default() -> Self {
        Self {
            cache_ttl_pub: 3600,
            cache_ttl_priv: 1800,
            cache_ttl_frontpage: 7200,
            cache_ttl_feed: 3600,
            cache_ttl_rest: 3600,
            exclude_paths: vec![
                "/wp-admin".into(),
                "/wp-login.php".into(),
                "/wp-cron.php".into(),
                "/wp-json".into(),
                "/xmlrpc.php".into(),
                "/cart".into(),
                "/checkout".into(),
                "/my-account".into(),
            ],
            exclude_cookies: vec![
                "wordpress_logged_in_*".into(),
                "woocommerce_items_in_cart".into(),
                "woocommerce_cart_hash".into(),
                "wp_woocommerce_session_*".into(),
                "comment_author_*".into(),
            ],
            exclude_qs: vec![
                "mode".into(),
                "preview".into(),
                "customize_changeset_uuid".into(),
                "add-to-cart".into(),
                "wc-ajax".into(),
                "rest_route".into(),
            ],
            exclude_user_agents: vec![],
            force_public_uris: vec![],
            force_cache_uris: vec![],
            cache_mobile: true,
            mobile_rules: vec![],
            cache_exc_roles: vec![],
        }
    }
}

impl CachePolicy for ConfigurablePolicy {
    fn evaluate(&self, ctx: &RequestContext) -> CacheControl {
        let mut cc = CacheControl::default();

        // Method check
        if !ctx.method.eq_ignore_ascii_case("GET") && !ctx.method.eq_ignore_ascii_case("HEAD") {
            cc.no_cache = true;
            return cc;
        }

        // Exclude paths
        if self.exclude_paths.iter().any(|p| ctx.path.starts_with(p)) {
            cc.no_cache = true;
            return cc;
        }

        // Force public cache URIs
        for uri in &self.force_public_uris {
            if ctx.path.starts_with(uri) {
                cc.forced_public = true;
                cc.public = true;
                cc.ttl = Some(self.cache_ttl_pub);
                return cc;
            }
        }

        // Force cache URIs
        for uri in &self.force_cache_uris {
            if ctx.path.starts_with(uri) {
                cc.forced_cacheable = true;
                cc.public = true;
                cc.ttl = Some(self.cache_ttl_pub);
                return cc;
            }
        }

        // Exclude query strings
        if ctx.has_excluded_qs(&self.exclude_qs) {
            cc.no_cache = true;
            return cc;
        }

        // Exclude user agents
        if let Some(ua) = ctx.headers.get("user-agent") {
            for pattern in &self.exclude_user_agents {
                if ua.contains(pattern) {
                    cc.no_cache = true;
                    return cc;
                }
            }
        }

        // Preview
        if ctx.is_preview {
            cc.no_cache = true;
            return cc;
        }

        // Search
        if ctx.is_search {
            cc.no_cache = true;
            return cc;
        }

        // Feed
        if ctx.is_feed {
            if self.cache_ttl_feed == 0 {
                cc.no_cache = true;
                return cc;
            }
            cc.public = true;
            cc.ttl = Some(self.cache_ttl_feed);
            return cc;
        }

        // REST
        if ctx.is_rest {
            if ctx.user_logged_in
                || ctx.headers.contains_key("authorization")
                || ctx.headers.contains_key("php_auth_user")
            {
                cc.no_cache = true;
                return cc;
            }
            cc.public = true;
            cc.ttl = Some(self.cache_ttl_rest);
            return cc;
        }

        // Logged-in user
        if ctx.user_logged_in {
            if let Some(status) = &ctx.post_status {
                if status != "publish" {
                    cc.no_cache = true;
                    return cc;
                }
            }
            if ctx.post_password.is_some() && ctx.get_cookie("wp-postpass_").is_some() {
                cc.no_cache = true;
                return cc;
            }

            // Role-based exclusion
            // (would need role info in context)
            cc.private = true;
            cc.ttl = Some(self.cache_ttl_priv);
            return cc;
        }

        // Cookie exclusions
        if ctx.has_cookie_matching(&self.exclude_cookies) {
            cc.private = true;
            cc.ttl = Some(self.cache_ttl_priv);
            return cc;
        }

        // Mobile detection
        if !self.cache_mobile {
            let is_mobile = if let Some(ua) = ctx.headers.get("user-agent") {
                self.mobile_rules.iter().any(|rule| ua.to_lowercase().contains(&rule.to_lowercase()))
            } else {
                false
            };
            if is_mobile {
                cc.no_cache = true;
                return cc;
            }
        }

        // Front page
        if ctx.path == "/" || ctx.path.is_empty() {
            cc.public = true;
            cc.ttl = Some(self.cache_ttl_frontpage);
            return cc;
        }

        // Default public
        cc.public = true;
        cc.ttl = Some(self.cache_ttl_pub);
        cc
    }

    fn name(&self) -> &'static str {
        "configurable"
    }
}

/// Implement CachePolicy for Box<dyn CachePolicy> to allow delegation.
impl CachePolicy for Box<dyn CachePolicy> {
    fn evaluate(&self, ctx: &RequestContext) -> CacheControl {
        self.as_ref().evaluate(ctx)
    }
    fn name(&self) -> &'static str {
        self.as_ref().name()
    }
}

/// Factory for creating cache policies.
pub struct LiteSpeedCacheFactory;

impl LiteSpeedCacheFactory {
    /// Create a policy from configuration.
    pub fn create_policy(config: Option<CacheConfig>) -> Box<dyn CachePolicy> {
        if let Some(cfg) = config {
            Box::new(ConfigurablePolicy {
                cache_ttl_pub: cfg.cache_ttl_pub,
                cache_ttl_priv: cfg.cache_ttl_priv,
                cache_ttl_frontpage: cfg.cache_ttl_frontpage,
                cache_ttl_feed: cfg.cache_ttl_feed,
                cache_ttl_rest: cfg.cache_ttl_rest,
                exclude_paths: cfg.exclude_paths,
                exclude_cookies: cfg.exclude_cookies,
                exclude_qs: cfg.exclude_qs,
                exclude_user_agents: cfg.exclude_user_agents,
                force_public_uris: cfg.force_public_uris,
                force_cache_uris: cfg.force_cache_uris,
                cache_mobile: cfg.cache_mobile,
                mobile_rules: cfg.mobile_rules,
                cache_exc_roles: cfg.cache_exc_roles,
            })
        } else {
            Box::new(DefaultPolicy)
        }
    }

    /// Create the default policy.
    pub fn default_policy() -> Box<dyn CachePolicy> {
        Box::new(DefaultPolicy)
    }
}

/// Configuration for ConfigurablePolicy.
#[derive(Debug, Clone, Default)]
pub struct CacheConfig {
    pub cache_ttl_pub: u64,
    pub cache_ttl_priv: u64,
    pub cache_ttl_frontpage: u64,
    pub cache_ttl_feed: u64,
    pub cache_ttl_rest: u64,
    pub exclude_paths: Vec<String>,
    pub exclude_cookies: Vec<String>,
    pub exclude_qs: Vec<String>,
    pub exclude_user_agents: Vec<String>,
    pub force_public_uris: Vec<String>,
    pub force_cache_uris: Vec<String>,
    pub cache_mobile: bool,
    pub mobile_rules: Vec<String>,
    pub cache_exc_roles: Vec<String>,
}

/// Purge directive targets.
#[derive(Debug, Clone, PartialEq)]
pub enum PurgeTarget {
    All,
    Url(String),
    Tag(String),
    Post(u64),
    PostType(String),
    Category(String),
    TagSlug(String),
    ESI(String),
    Private(String),
    PrivateAll,
    ObjectCache,
    UCSS,
}

/// Observer sink for purge events.
pub trait PurgeSink: Send + Sync {
    fn purge(&self, target: PurgeTarget);
    fn purge_multiple(&self, targets: Vec<PurgeTarget>) {
        for t in targets {
            self.purge(t);
        }
    }
}

/// In-memory sink (default) recording purges.
#[derive(Default)]
pub struct MemoryPurgeSink {
    pub log: Mutex<Vec<PurgeTarget>>,
}

impl PurgeSink for MemoryPurgeSink {
    fn purge(&self, target: PurgeTarget) {
        if let Ok(mut g) = self.log.lock() {
            g.push(target);
        }
    }
}

/// Null sink that discards purges.
pub struct NullPurgeSink;

impl PurgeSink for NullPurgeSink {
    fn purge(&self, _target: PurgeTarget) {}
}

/// Composite sink that forwards to multiple sinks.
pub struct CompositePurgeSink {
    sinks: Vec<Arc<dyn PurgeSink>>,
}

impl CompositePurgeSink {
    pub fn new(sinks: Vec<Arc<dyn PurgeSink>>) -> Self {
        Self { sinks }
    }
}

impl PurgeSink for CompositePurgeSink {
    fn purge(&self, target: PurgeTarget) {
        for sink in &self.sinks {
            sink.purge(target.clone());
        }
    }
}

/// ESI block builder (Builder pattern).
#[derive(Debug, Clone, Default)]
pub struct EsiBlock {
    pub src: String,
    pub ttl: Option<u64>,
    pub private: bool,
    pub vary: Vec<String>,
    pub control: String, // Cache-Control for the ESI fragment
    pub silence: bool,
    pub preserved: bool,
    pub inline_params: BTreeMap<String, String>,
}

impl EsiBlock {
    pub fn new(src: impl Into<String>) -> Self {
        Self {
            src: src.into(),
            ..Default::default()
        }
    }

    pub fn ttl(mut self, t: u64) -> Self {
        self.ttl = Some(t);
        self
    }

    pub fn private(mut self) -> Self {
        self.private = true;
        self
    }

    pub fn vary(mut self, vary: Vec<String>) -> Self {
        self.vary = vary;
        self
    }

    pub fn control(mut self, control: impl Into<String>) -> Self {
        self.control = control.into();
        self
    }

    pub fn silence(mut self, silence: bool) -> Self {
        self.silence = silence;
        self
    }

    pub fn preserved(mut self, preserved: bool) -> Self {
        self.preserved = preserved;
        self
    }

    pub fn inline_param(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.inline_params.insert(key.into(), value.into());
        self
    }

    /// Render the ESI include tag.
    pub fn render(&self) -> String {
        let mut tag = format!("<esi:include src=\"{}\"", self.src);

        if let Some(t) = self.ttl {
            tag.push_str(&format!(" ttl=\"{}\"", t));
        }
        if self.private {
            tag.push_str(" private=\"1\"");
        }
        if !self.vary.is_empty() {
            tag.push_str(&format!(" vary=\"{}\"", self.vary.join(",")));
        }
        if !self.control.is_empty() {
            tag.push_str(&format!(" control=\"{}\"", self.control));
        }
        if self.silence {
            tag.push_str(" silence=\"1\"");
        }
        if self.preserved {
            tag.push_str(" preserved=\"1\"");
        }
        for (k, v) in &self.inline_params {
            tag.push_str(&format!(" {}=\"{}\"", k, v));
        }
        tag.push_str("/>");
        tag
    }

    /// Render ESI comment wrapper for non-LiteSpeed servers.
    pub fn render_with_wrapper(&self) -> String {
        if self.private {
            format!(
                "<!--esi\n{}-->\n",
                self.render()
            )
        } else {
            format!(
                "<!--esi\n{}-->\n",
                self.render()
            )
        }
    }
}

/// ESI processor for parsing and handling ESI tags in responses.
pub struct EsiProcessor {
    enable_esi: bool,
    enable_esi_for_non_ls: bool,
}

impl EsiProcessor {
    pub fn new(enable_esi: bool, enable_esi_for_non_ls: bool) -> Self {
        Self {
            enable_esi,
            enable_esi_for_non_ls,
        }
    }

    /// Check if ESI is enabled.
    pub fn is_enabled(&self) -> bool {
        self.enable_esi
    }

    /// Process response body for ESI tags.
    pub fn process(&self, body: &mut String, is_litespeed_server: bool) {
        if !self.enable_esi {
            return;
        }
        if !is_litespeed_server && !self.enable_esi_for_non_ls {
            // Convert ESI tags to comments for non-LiteSpeed servers
            *body = body.replace("<esi:include ", "<!--esi\n<esi:include ");
            *body = body.replace("/>", "/>\n-->\n");
        }
    }

    /// Extract ESI blocks from body for separate processing.
    pub fn extract_blocks(&self, body: &str) -> Vec<EsiBlock> {
        let mut blocks = Vec::new();
        // Simple regex-like extraction for <esi:include src="..." .../>
        let mut pos = 0;
        while let Some(start) = body[pos..].find("<esi:include ") {
            let abs_start = pos + start;
            if let Some(end) = body[abs_start..].find("/>") {
                let abs_end = abs_start + end + 2;
                let tag = &body[abs_start..abs_end];
                if let Some(block) = Self::parse_esi_tag(tag) {
                    blocks.push(block);
                }
                pos = abs_end;
            } else {
                break;
            }
        }
        blocks
    }

    fn parse_esi_tag(tag: &str) -> Option<EsiBlock> {
        let mut block = EsiBlock::default();
        // Extract src
        if let Some(src_start) = tag.find("src=\"") {
            let src_start = src_start + 5;
            if let Some(src_end) = tag[src_start..].find('"') {
                block.src = tag[src_start..src_start + src_end].to_string();
            }
        }
        // Extract ttl
        if let Some(ttl_start) = tag.find("ttl=\"") {
            let ttl_start = ttl_start + 5;
            if let Some(ttl_end) = tag[ttl_start..].find('"') {
                if let Ok(ttl) = tag[ttl_start..ttl_start + ttl_end].parse::<u64>() {
                    block.ttl = Some(ttl);
                }
            }
        }
        // Extract private
        block.private = tag.contains("private=\"1\"");
        // Extract control
        if let Some(ctrl_start) = tag.find("control=\"") {
            let ctrl_start = ctrl_start + 9;
            if let Some(ctrl_end) = tag[ctrl_start..].find('"') {
                block.control = tag[ctrl_start..ctrl_start + ctrl_end].to_string();
            }
        }
        Some(block)
    }
}

/// Vary cookie/header manager for cache differentiation.
#[derive(Debug, Clone, Default)]
pub struct VaryManager {
    vary_cookies: Vec<String>,
    vary_headers: Vec<String>,
    vary_values: BTreeMap<String, String>,
}

impl VaryManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_cookie(&mut self, name: impl Into<String>) {
        self.vary_cookies.push(name.into());
    }

    pub fn add_header(&mut self, name: impl Into<String>) {
        self.vary_headers.push(name.into());
    }

    pub fn set_value(&mut self, key: impl Into<String>, value: impl Into<String>) {
        self.vary_values.insert(key.into(), value.into());
    }

    /// Build the `X-LiteSpeed-Vary` header value.
    pub fn build_vary_header(&self, ctx: &RequestContext) -> String {
        let mut parts = Vec::new();

        // Cookie vary
        for cookie in &self.vary_cookies {
            if let Some(val) = ctx.get_cookie(cookie) {
                parts.push(format!("{}={}", cookie.trim_end_matches('*'), val));
            } else {
                parts.push(format!("{}=", cookie.trim_end_matches('*')));
            }
        }

        // Header vary
        for header in &self.vary_headers {
            if let Some(val) = ctx.headers.get(&header.to_lowercase()) {
                parts.push(format!("{}={}", header, val));
            }
        }

        // Custom values
        for (k, v) in &self.vary_values {
            parts.push(format!("{}={}", k, v));
        }

        parts.join(",")
    }

    /// Build the `Vary` HTTP header value.
    pub fn build_http_vary_header(&self) -> String {
        let mut parts = Vec::new();
        if !self.vary_cookies.is_empty() {
            parts.push("Cookie".to_string());
        }
        parts.extend(self.vary_headers.clone());
        if parts.is_empty() {
            String::new()
        } else {
            parts.join(", ")
        }
    }
}

/// Cache tag manager for `X-LiteSpeed-Tag` header.
#[derive(Debug, Clone, Default)]
pub struct TagManager {
    tags: Vec<String>,
}

impl TagManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_tag(&mut self, tag: impl Into<String>) {
        self.tags.push(tag.into());
    }

    pub fn add_post_tag(&mut self, post_id: u64) {
        self.tags.push(format!("post_{}", post_id));
    }

    pub fn add_term_tag(&mut self, taxonomy: &str, term_id: u64) {
        self.tags.push(format!("{}_{}", taxonomy, term_id));
    }

    pub fn add_post_type_tag(&mut self, post_type: &str) {
        self.tags.push(format!("posttype_{}", post_type));
    }

    pub fn add_home_tag(&mut self) {
        self.tags.push("home".to_string());
    }

    pub fn add_frontpage_tag(&mut self) {
        self.tags.push("frontpage".to_string());
    }

    pub fn add_feed_tag(&mut self) {
        self.tags.push("feed".to_string());
    }

    pub fn add_url_tag(&mut self, url: &str) {
        // Normalize URL for tag
        let normalized = url.trim_end_matches('/').to_lowercase();
        self.tags.push(format!("url_{}", normalized));
    }

    pub fn add_http_code_tag(&mut self, code: u16) {
        self.tags.push(format!("http_{}", code));
    }

    pub fn add_private_tag(&mut self, key: &str) {
        self.tags.push(format!("private_{}", key));
    }

    pub fn add_esi_tag(&mut self, block_id: &str) {
        self.tags.push(format!("esi_{}", block_id));
    }

    /// Build the `X-LiteSpeed-Tag` header value.
    pub fn build_tag_header(&self) -> String {
        self.tags.join(",")
    }

    pub fn clear(&mut self) {
        self.tags.clear();
    }
}

/// Adapter to convert `PhpContext` to `RequestContext`.
pub struct PhpContextAdapter;

impl PhpContextAdapter {
    pub fn adapt(ctx: &PhpContext) -> RequestContext {
        let mut cookies = BTreeMap::new();
        let mut headers = BTreeMap::new();

        // Extract cookies from env
        for (k, v) in &ctx.env {
            let key = String::from_utf8_lossy(k).to_string();
            let val = String::from_utf8_lossy(v).to_string();
            if key.eq_ignore_ascii_case("cookie") {
                // Parse cookies
                for part in val.split(';') {
                    if let Some((name, value)) = part.trim().split_once('=') {
                        cookies.insert(name.to_string(), value.to_string());
                    }
                }
            } else if key.starts_with("HTTP_") {
                let header_name = key[5..].to_lowercase().replace('_', "-");
                headers.insert(header_name, val);
            } else {
                headers.insert(key.to_lowercase(), val);
            }
        }

        let path = ctx.request_uri.split('?').next().unwrap_or("").to_string();
        let query = ctx.request_uri.split_once('?').map(|(_, q)| q.to_string()).unwrap_or_default();

        // Detect REST API
        let is_rest = path.starts_with("/wp-json") || path.starts_with("/?rest_route=");

        // Detect preview
        let is_preview = query.contains("preview=") || query.contains("preview_id=");

        // Detect feed
        let is_feed = query.contains("feed=") || path.ends_with("/feed/");

        // Detect search
        let is_search = query.contains("s=") && !query.contains("post_type=");

        // Check if user is logged in via cookie
        let user_logged_in = cookies.keys().any(|k| k.starts_with("wordpress_logged_in_"));

        // Post password (would need to be passed from PHP)
        let post_password = None;

        // Post status (would need to be passed from PHP)
        let post_status = None;

        RequestContext {
            method: ctx.request_method.clone(),
            path,
            query,
            cookies,
            headers,
            server_name: ctx.server_name.clone(),
            server_port: ctx.server_port.clone(),
            https: ctx.https.clone(),
            is_rest,
            is_preview,
            is_feed,
            is_search,
            user_logged_in,
            post_password,
            post_status,
        }
    }

    /// Adapt from raw parts (for HTTP/3 where we don't have a full PhpContext).
    pub fn adapt_from_parts(
        method: &str,
        uri: &str,
        server_name: &str,
        server_port: &str,
        https: &str,
        env: &PreparedEnv,
    ) -> RequestContext {
        let mut cookies = BTreeMap::new();
        let mut headers = BTreeMap::new();

        // Extract cookies from env (PreparedEnv/PhpContext use CGI names like HTTP_COOKIE).
        for (k, v) in env.iter() {
            let key = String::from_utf8_lossy(k).to_string();
            let val = String::from_utf8_lossy(v).to_string();
            if key.eq_ignore_ascii_case("HTTP_COOKIE") || key.eq_ignore_ascii_case("COOKIE") {
                // Parse cookies
                for part in val.split(';') {
                    if let Some((name, value)) = part.trim().split_once('=') {
                        cookies.insert(name.to_string(), value.to_string());
                    }
                }
            } else if key.starts_with("HTTP_") {
                let header_name = key[5..].to_lowercase().replace('_', "-");
                headers.insert(header_name, val);
            } else {
                headers.insert(key.to_lowercase(), val);
            }
        }

        let path = uri.split('?').next().unwrap_or("").to_string();
        let query = uri.split_once('?').map(|(_, q)| q.to_string()).unwrap_or_default();

        // Detect REST API
        let is_rest = path.starts_with("/wp-json") || path.starts_with("/?rest_route=");

        // Detect preview
        let is_preview = query.contains("preview=") || query.contains("preview_id=");

        // Detect feed
        let is_feed = query.contains("feed=") || path.ends_with("/feed/");

        // Detect search
        let is_search = query.contains("s=") && !query.contains("post_type=");

        // Check if user is logged in via cookie
        let user_logged_in = cookies.keys().any(|k| k.starts_with("wordpress_logged_in_"));

        // Post password (would need to be passed from PHP)
        let post_password = None;

        // Post status (would need to be passed from PHP)
        let post_status = None;

        RequestContext {
            method: method.to_string(),
            path,
            query,
            cookies,
            headers,
            server_name: server_name.to_string(),
            server_port: server_port.to_string(),
            https: https.to_string(),
            is_rest,
            is_preview,
            is_feed,
            is_search,
            user_logged_in,
            post_password,
            post_status,
        }
    }
}

/// Decorator: Adds cache control headers to HTTP responses.
pub struct CacheControlHeader {
    policy: Arc<dyn CachePolicy>,
    vary_manager: VaryManager,
    tag_manager: TagManager,
    esi_processor: EsiProcessor,
    purge_sink: Arc<dyn PurgeSink>,
}

impl CacheControlHeader {
    pub fn new(
        policy: Arc<dyn CachePolicy>,
        vary_manager: VaryManager,
        tag_manager: TagManager,
        esi_processor: EsiProcessor,
        purge_sink: Arc<dyn PurgeSink>,
    ) -> Self {
        Self {
            policy,
            vary_manager,
            tag_manager,
            esi_processor,
            purge_sink,
        }
    }

    /// Evaluate cache policy and apply headers to response using a RequestContext.
    pub fn apply_with_context(&self, req_ctx: &RequestContext, response: &mut ResponseBuilder) -> CacheControl {
        let mut cc = self.policy.evaluate(req_ctx);

        // Apply vary
        let vary_header = self.vary_manager.build_vary_header(req_ctx);
        if !vary_header.is_empty() {
            cc.vary.push(vary_header.clone());
            response.add_header("X-LiteSpeed-Vary", &vary_header);
        }

        // Apply tags
        let tag_header = self.tag_manager.build_tag_header();
        if !tag_header.is_empty() {
            cc.tags.push(tag_header.clone());
            response.add_header("X-LiteSpeed-Tag", &tag_header);
        }

        // Apply ESI
        if self.esi_processor.is_enabled() {
            cc.esi_enabled = true;
        }

        // Set main cache control header
        response.add_header("X-LiteSpeed-Cache-Control", &cc.header_value());

        // Also set standard Cache-Control for non-LiteSpeed clients
        if cc.no_cache {
            response.add_header("Cache-Control", "no-cache, no-store, must-revalidate");
        } else if cc.private || cc.shared {
            let mut cc_val = "private".to_string();
            if let Some(ttl) = cc.ttl {
                cc_val.push_str(&format!(", max-age={}", ttl));
            }
            response.add_header("Cache-Control", &cc_val);
        } else if cc.public || cc.forced_public {
            let mut cc_val = "public".to_string();
            if let Some(ttl) = cc.ttl {
                cc_val.push_str(&format!(", max-age={}", ttl));
            }
            response.add_header("Cache-Control", &cc_val);
        }

        cc
    }

    /// Convenience method that takes a PhpContext and adapts it internally.
    pub fn apply(&self, ctx: &PhpContext, response: &mut ResponseBuilder) -> CacheControl {
        let req_ctx = PhpContextAdapter::adapt(ctx);
        self.apply_with_context(&req_ctx, response)
    }

    /// Process response body for ESI.
    pub fn process_body(&self, body: &mut String, is_litespeed_server: bool) {
        self.esi_processor.process(body, is_litespeed_server);
    }

    /// Trigger a purge.
    pub fn purge(&self, target: PurgeTarget) {
        self.purge_sink.purge(target);
    }

    /// Trigger multiple purges.
    pub fn purge_multiple(&self, targets: Vec<PurgeTarget>) {
        self.purge_sink.purge_multiple(targets);
    }

    /// Parse `X-LiteSpeed-Purge` request header and execute purges.
    pub fn handle_purge_header(&self, header_value: &str) {
        let targets = parse_purge_header(header_value);
        self.purge_multiple(targets);
    }
}

/// Mutable response builder for adding headers.
#[derive(Debug, Default)]
pub struct ResponseBuilder {
    headers: BTreeMap<String, String>,
    body: Option<String>,
    status: u16,
}

impl ResponseBuilder {
    pub fn new() -> Self {
        Self {
            headers: BTreeMap::new(),
            body: None,
            status: 200,
        }
    }

    pub fn add_header(&mut self, name: &str, value: &str) {
        self.headers.insert(name.to_string(), value.to_string());
    }

    pub fn set_body(&mut self, body: String) {
        self.body = Some(body);
    }

    pub fn set_status(&mut self, status: u16) {
        self.status = status;
    }

    pub fn get_header(&self, name: &str) -> Option<&String> {
        self.headers.get(name)
    }

    pub fn build(self) -> Response {
        Response {
            headers: self.headers,
            body: self.body.unwrap_or_default(),
            status: self.status,
        }
    }
}

/// Final response with headers and body.
#[derive(Debug, Clone)]
pub struct Response {
    pub headers: BTreeMap<String, String>,
    pub body: String,
    pub status: u16,
}

impl Response {
    pub fn header(&self, name: &str) -> Option<&String> {
        self.headers.get(name)
    }

    pub fn into_parts(self) -> (BTreeMap<String, String>, String, u16) {
        (self.headers, self.body, self.status)
    }
}

/// Parse `X-LiteSpeed-Purge` request header into targets.
pub fn parse_purge_header(value: &str) -> Vec<PurgeTarget> {
    value
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| {
            let s_lower = s.to_ascii_lowercase();
            if s_lower == "all" {
                PurgeTarget::All
            } else if let Some(rest) = s.strip_prefix("tag:") {
                PurgeTarget::Tag(rest.to_string())
            } else if let Some(rest) = s.strip_prefix("url:") {
                PurgeTarget::Url(rest.to_string())
            } else if let Some(rest) = s.strip_prefix("post:") {
                if let Ok(id) = rest.parse::<u64>() {
                    PurgeTarget::Post(id)
                } else {
                    PurgeTarget::Url(s.to_string())
                }
            } else if let Some(rest) = s.strip_prefix("posttype:") {
                PurgeTarget::PostType(rest.to_string())
            } else if let Some(rest) = s.strip_prefix("category:") {
                PurgeTarget::Category(rest.to_string())
            } else if let Some(rest) = s.strip_prefix("tag_slug:") {
                PurgeTarget::TagSlug(rest.to_string())
            } else if let Some(rest) = s.strip_prefix("esi:") {
                PurgeTarget::ESI(rest.to_string())
            } else if let Some(rest) = s.strip_prefix("private:") {
                PurgeTarget::Private(rest.to_string())
            } else if s_lower == "private_all" {
                PurgeTarget::PrivateAll
            } else if s_lower == "object" || s_lower == "objectcache" {
                PurgeTarget::ObjectCache
            } else if s_lower == "ucss" {
                PurgeTarget::UCSS
            } else {
                PurgeTarget::Url(s.to_string())
            }
        })
        .collect()
}

/// Global LiteSpeed Cache manager (Singleton pattern for process-wide access).
pub struct LiteSpeedCacheManager {
    policy: Arc<dyn CachePolicy>,
    vary_manager: Mutex<VaryManager>,
    tag_manager: Mutex<TagManager>,
    esi_processor: EsiProcessor,
    purge_sink: Arc<dyn PurgeSink>,
}

impl LiteSpeedCacheManager {
    fn new(
        policy: Arc<dyn CachePolicy>,
        vary_manager: VaryManager,
        tag_manager: TagManager,
        esi_processor: EsiProcessor,
        purge_sink: Arc<dyn PurgeSink>,
    ) -> Self {
        Self {
            policy,
            vary_manager: Mutex::new(vary_manager),
            tag_manager: Mutex::new(tag_manager),
            esi_processor,
            purge_sink,
        }
    }

    /// Get the global instance, initializing with defaults if needed.
    pub fn global() -> &'static LiteSpeedCacheManager {
        static INSTANCE: OnceLock<LiteSpeedCacheManager> = OnceLock::new();
        INSTANCE.get_or_init(|| {
            Self::new(
                Arc::new(DefaultPolicy),
                VaryManager::new(),
                TagManager::new(),
                EsiProcessor::new(true, true),
                Arc::new(MemoryPurgeSink::default()),
            )
        })
    }

    /// Initialize the global instance with custom configuration.
    pub fn init_global(config: CacheConfig, enable_esi: bool, purge_sink: Arc<dyn PurgeSink>) -> Result<()> {
        static INIT: OnceLock<()> = OnceLock::new();
        INIT.get_or_init(|| {
            let policy = Arc::new(LiteSpeedCacheFactory::create_policy(Some(config)));
            let manager = Self::new(
                policy,
                VaryManager::new(),
                TagManager::new(),
                EsiProcessor::new(enable_esi, true),
                purge_sink,
            );
            let _ = unsafe { std::mem::transmute::<_, &'static LiteSpeedCacheManager>(Box::leak(Box::new(manager))) };
        });
        Ok(())
    }

    /// Create a response decorator for a request.
    pub fn decorator(&self) -> CacheControlHeader {
        CacheControlHeader::new(
            self.policy.clone(),
            self.vary_manager.lock().unwrap().clone(),
            self.tag_manager.lock().unwrap().clone(),
            EsiProcessor::new(self.esi_processor.is_enabled(), true),
            self.purge_sink.clone(),
        )
    }

    /// Get the vary manager for direct manipulation.
    pub fn vary_manager(&self) -> std::sync::MutexGuard<'_, VaryManager> {
        self.vary_manager.lock().unwrap()
    }

    /// Get the tag manager for direct manipulation.
    pub fn tag_manager(&self) -> std::sync::MutexGuard<'_, TagManager> {
        self.tag_manager.lock().unwrap()
    }

    /// Get the purge sink.
    pub fn purge_sink(&self) -> Arc<dyn PurgeSink> {
        self.purge_sink.clone()
    }

    /// Check if ESI is enabled.
    pub fn esi_enabled(&self) -> bool {
        self.esi_processor.is_enabled()
    }
}

/// Helper to create a full cache control setup from server configuration.
pub fn create_litespeed_cache(
    config: CacheConfig,
    enable_esi: bool,
    purge_sink: Option<Arc<dyn PurgeSink>>,
) -> (Arc<dyn CachePolicy>, VaryManager, TagManager, EsiProcessor, Arc<dyn PurgeSink>) {
    let policy = Arc::new(LiteSpeedCacheFactory::create_policy(Some(config)));
    let vary = VaryManager::new();
    let tags = TagManager::new();
    let esi = EsiProcessor::new(enable_esi, true);
    let sink = purge_sink.unwrap_or_else(|| Arc::new(MemoryPurgeSink::default()));
    (policy, vary, tags, esi, sink)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_default_policy_get_cacheable() {
        let policy = DefaultPolicy;
        let mut ctx = RequestContext::default();
        ctx.method = "GET".into();
        ctx.path = "/blog/post-1".into();
        let cc = policy.evaluate(&ctx);
        assert!(cc.is_cacheable());
        assert!(cc.public);
        assert_eq!(cc.ttl, Some(3600));
    }

    #[test]
    fn test_default_policy_post_no_cache() {
        let policy = DefaultPolicy;
        let mut ctx = RequestContext::default();
        ctx.method = "POST".into();
        ctx.path = "/blog/post-1".into();
        let cc = policy.evaluate(&ctx);
        assert!(!cc.is_cacheable());
        assert!(cc.no_cache);
    }

    #[test]
    fn test_default_policy_wp_admin_excluded() {
        let policy = DefaultPolicy;
        let mut ctx = RequestContext::default();
        ctx.method = "GET".into();
        ctx.path = "/wp-admin/dashboard".into();
        let cc = policy.evaluate(&ctx);
        assert!(!cc.is_cacheable());
    }

    #[test]
    fn test_default_policy_logged_in_private() {
        let policy = DefaultPolicy;
        let mut ctx = RequestContext::default();
        ctx.method = "GET".into();
        ctx.path = "/blog/post-1".into();
        ctx.cookies.insert("wordpress_logged_in_abc".into(), "value".into());
        ctx.user_logged_in = true;
        let cc = policy.evaluate(&ctx);
        assert!(cc.private);
        assert_eq!(cc.ttl, Some(1800));
    }

    #[test]
    fn test_configurable_policy_force_public() {
        let policy = ConfigurablePolicy {
            force_public_uris: vec!["/special/".into()],
            ..Default::default()
        };
        let mut ctx = RequestContext::default();
        ctx.method = "GET".into();
        ctx.path = "/special/page".into();
        let cc = policy.evaluate(&ctx);
        assert!(cc.forced_public);
        assert!(cc.public);
    }

    #[test]
    fn test_esi_block_builder() {
        let block = EsiBlock::new("/widget/recent-posts")
            .ttl(300)
            .private()
            .vary(vec!["cookie".to_string()])
            .control("private,max-age=300");
        let rendered = block.render();
        assert!(rendered.contains("src=\"/widget/recent-posts\""));
        assert!(rendered.contains("ttl=\"300\""));
        assert!(rendered.contains("private=\"1\""));
        assert!(rendered.contains("vary=\"cookie\""));
        assert!(rendered.contains("control=\"private,max-age=300\""));
    }

    #[test]
    fn test_parse_purge_header() {
        let targets = parse_purge_header("all");
        assert_eq!(targets, vec![PurgeTarget::All]);

        let targets = parse_purge_header("url:/blog/post-1,tag:post_123,post:456");
        assert_eq!(targets.len(), 3);
        assert!(matches!(targets[0], PurgeTarget::Url(_)));
        assert!(matches!(targets[1], PurgeTarget::Tag(_)));
        assert!(matches!(targets[2], PurgeTarget::Post(456)));
    }

    #[test]
    fn test_vary_manager() {
        let mut vary = VaryManager::new();
        vary.add_cookie("wordpress_logged_in_*");
        vary.add_header("Accept-Language");
        vary.set_value("currency", "USD");

        let mut ctx = RequestContext::default();
        ctx.cookies.insert("wordpress_logged_in_abc".to_string(), "user123".to_string());
        ctx.headers.insert("accept-language".to_string(), "en-US".to_string());

        let header = vary.build_vary_header(&ctx);
        assert!(header.contains("wordpress_logged_in_=user123"));
        assert!(header.contains("Accept-Language=en-US"));
        assert!(header.contains("currency=USD"));
    }

    #[test]
    fn test_tag_manager() {
        let mut tags = TagManager::new();
        tags.add_post_tag(123);
        tags.add_term_tag("category", 456);
        tags.add_post_type_tag("product");
        tags.add_home_tag();
        tags.add_http_code_tag(200);

        let header = tags.build_tag_header();
        assert!(header.contains("post_123"));
        assert!(header.contains("category_456"));
        assert!(header.contains("posttype_product"));
        assert!(header.contains("home"));
        assert!(header.contains("http_200"));
    }

    #[test]
    fn test_php_context_adapter() {
        let mut env = crate::env::PreparedEnv::new();
        env.insert(b"HTTP_COOKIE".to_vec(), b"wordpress_logged_in_abc=user123; session=xyz".to_vec());
        env.insert(b"HTTP_ACCEPT_LANGUAGE".to_vec(), b"en-US".to_vec());

        let req_ctx = PhpContextAdapter::adapt_from_parts(
            "GET",
            "/blog/post-1?foo=bar",
            "example.com",
            "80",
            "off",
            &env,
        );
        assert_eq!(req_ctx.method, "GET");
        assert_eq!(req_ctx.path, "/blog/post-1");
        assert_eq!(req_ctx.query, "foo=bar");
        assert!(req_ctx.cookies.contains_key("wordpress_logged_in_abc"));
        assert!(req_ctx.headers.contains_key("accept-language"));
        assert!(req_ctx.user_logged_in);
    }

    #[test]
    fn test_cache_control_header_value() {
        let cc = CacheControl {
            public: true,
            ttl: Some(3600),
            esi_enabled: true,
            ..Default::default()
        };
        let header = cc.header_value();
        assert_eq!(header, "public,max-age=3600,esi=on");

        let cc = CacheControl {
            private: true,
            ttl: Some(1800),
            ..Default::default()
        };
        let header = cc.header_value();
        assert_eq!(header, "private,max-age=1800");

        let cc = CacheControl {
            no_cache: true,
            ..Default::default()
        };
        let header = cc.header_value();
        assert_eq!(header, "no-cache");
    }
}