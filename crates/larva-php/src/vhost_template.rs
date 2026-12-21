//! Virtual host template system.
//!
//! Mirrors OpenLiteSpeed virtual host templates with variable substitution
//! (`$VH_NAME`, `$VH_ROOT`, `$DOC_ROOT`, `$SERVER_ROOT`, `$LISTEN_ADDR`).
//!
//! Design patterns used:
//! - Strategy: `VHostTemplate` trait with one adapter per template syntax
//! - Adapter: each adapter maps its native template format to the internal
//!   `TemplateConfig` that LarvaPHP understands
//! - Builder: `TemplateConfigBuilder` for step-by-step construction
//!
//! Template files live in `dist/conf/templates/` (OpenLiteSpeed convention).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use dashmap::DashMap;
use once_cell::sync::Lazy;

use crate::errors::{Error, Result};

// ============================================================================
// Internal template configuration (Flyweight + Adapter target)
// ============================================================================

/// Canonical virtual host template configuration produced by any adapter.
#[derive(Debug, Clone)]
pub struct TemplateConfig {
    /// Template name (e.g. "default", "php", "static", "rails")
    pub name: String,
    /// Virtual host name / primary domain
    pub vh_name: String,
    /// Virtual host root directory
    pub vh_root: PathBuf,
    /// Document root
    pub doc_root: PathBuf,
    /// Listen address (host:port)
    pub listen_addr: String,
    /// Server root (LarvaPHP install dir)
    pub server_root: PathBuf,
    /// Additional aliases
    pub aliases: Vec<String>,
    /// Raw template directives (key -> value / block)
    pub directives: HashMap<String, String>,
    /// Named config blocks (e.g. "virtualHostConfig", "accessControl")
    pub blocks: HashMap<String, String>,
}

impl TemplateConfig {
    pub fn new(name: &str, vh_name: &str, vh_root: PathBuf, doc_root: PathBuf) -> Self {
        Self {
            name: name.to_string(),
            vh_name: vh_name.to_string(),
            vh_root,
            doc_root,
            listen_addr: "0.0.0.0:80".to_string(),
            server_root: PathBuf::from("."),
            aliases: Vec::new(),
            directives: HashMap::new(),
            blocks: HashMap::new(),
        }
    }

    /// Substitute OpenLiteSpeed variables in a template string.
    pub fn substitute(&self, input: &str) -> String {
        let mut out = input.to_string();
        out = out.replace("$VH_NAME", &self.vh_name);
        out = out.replace("$VH_ROOT", &self.vh_root.to_string_lossy());
        out = out.replace("$DOC_ROOT", &self.doc_root.to_string_lossy());
        out = out.replace("$SERVER_ROOT", &self.server_root.to_string_lossy());
        out = out.replace("$LISTEN_ADDR", &self.listen_addr);
        out
    }
}

impl Default for TemplateConfig {
    fn default() -> Self {
        Self::new("default", "localhost", PathBuf::from("."), PathBuf::from("."))
    }
}

// ============================================================================
// Strategy: VHostTemplate
// ============================================================================

/// Strategy interface for parsing a virtual host template into TemplateConfig.
pub trait VHostTemplate: Send + Sync {
    /// Format identifier (e.g. "openlitespeed", "apache", "nginx", "caddy").
    fn format(&self) -> &str;
    /// Parse the raw template string into a TemplateConfig.
    fn parse(&self, source: &str, config: &TemplateConfig) -> Result<TemplateConfig>;
}

/// OpenLiteSpeed-style virtual host template adapter.
///
/// OpenLiteSpeed templates use directives like:
///   virtualHostConfig { ... }
///   context / { ... }
///   accessLog $SERVER_ROOT/logs/$VH_NAME.access.log { ... }
pub struct OpenLiteSpeedTemplateAdapter;

impl VHostTemplate for OpenLiteSpeedTemplateAdapter {
    fn format(&self) -> &str { "openlitespeed" }

    fn parse(&self, source: &str, config: &TemplateConfig) -> Result<TemplateConfig> {
        let mut result = config.clone();
        let mut block_stack: Vec<(String, Vec<String>)> = Vec::new();

        for line in source.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') { continue; }

            // Block start: directiveName [args] { ... }
            if let Some(rest) = trimmed.strip_suffix('{') {
                let mut parts = rest.trim().split_whitespace();
                let name = parts.next();
                let args = parts.collect::<Vec<_>>().join(" ");
                if let Some(name) = name {
                    if !name.is_empty() {
                        // Store block args as a directive (e.g. accessLog path)
                        if !args.is_empty() {
                            result.directives.insert(name.to_string(), config.substitute(&args));
                        }
                        block_stack.push((name.to_string(), Vec::new()));
                    }
                }
                continue;
            }
            // Block end: close the innermost open block
            if trimmed == "}" {
                if let Some((name, content)) = block_stack.pop() {
                    let joined = content.join("\n");
                    result.blocks.insert(name, config.substitute(&joined));
                }
                continue;
            }
            // Inside a block, collect body lines (substituted at block close)
            if let Some((_, content)) = block_stack.last_mut() {
                content.push(trimmed.to_string());
                continue;
            }
            // Top-level directive: key value...
            if let Some((key, rest)) = trimmed.split_once(char::is_whitespace) {
                let value = rest.trim();
                match key {
                    "vhRoot" | "configFile" => {
                        // Referenced paths; stored as directives, not overriding
                        // the vh_root/doc_root set via the builder.
                        result.directives.insert(key.to_string(), config.substitute(value));
                    }
                    "allowSymbolLink" | "enableScript" | "restrained" | "setUIDMode" | "chrootMode" => {
                        result.directives.insert(key.to_string(), config.substitute(value));
                    }
                    _ => {
                        result.directives.insert(key.to_string(), config.substitute(value));
                    }
                }
            }
        }

        Ok(result)
    }
}

// ============================================================================
// TemplateLoader - Strategy dispatcher
// ============================================================================

/// Loads virtual host templates using the appropriate adapter strategy.
pub struct TemplateLoader {
    adapters: HashMap<String, Box<dyn VHostTemplate>>,
}

impl Clone for TemplateLoader {
    fn clone(&self) -> Self {
        let mut adapters: HashMap<String, Box<dyn VHostTemplate>> = HashMap::new();
        adapters.insert("openlitespeed".to_string(), Box::new(OpenLiteSpeedTemplateAdapter));
        Self { adapters }
    }
}

impl TemplateLoader {
    pub fn new() -> Self {
        let mut adapters: HashMap<String, Box<dyn VHostTemplate>> = HashMap::new();
        adapters.insert("openlitespeed".to_string(), Box::new(OpenLiteSpeedTemplateAdapter));
        Self { adapters }
    }

    pub fn register(&mut self, name: &str, adapter: Box<dyn VHostTemplate>) {
        self.adapters.insert(name.to_string(), adapter);
    }

    pub fn parse(&self, format: &str, source: &str, config: &TemplateConfig) -> Result<TemplateConfig> {
        self.adapters
            .get(format)
            .ok_or_else(|| Error::Ffi(format!("unknown template format: {}", format)))
            .and_then(|a| a.parse(source, config))
    }

    /// Load a template file from disk and parse it.
    pub fn load_file<P: AsRef<Path>>(
        &self,
        format: &str,
        path: P,
        config: &TemplateConfig,
    ) -> Result<TemplateConfig> {
        let path_ref = path.as_ref();
        let source = std::fs::read_to_string(path_ref)
            .map_err(|e| Error::Ffi(format!("failed to read template {}: {}", path_ref.display(), e)))?;
        self.parse(format, &source, config)
    }
}

impl Default for TemplateLoader {
    fn default() -> Self { Self::new() }
}

// ============================================================================
// Builder pattern for TemplateConfig
// ============================================================================

/// Builder for constructing TemplateConfig step by step.
pub struct TemplateConfigBuilder {
    config: TemplateConfig,
}

impl TemplateConfigBuilder {
    pub fn new() -> Self {
        Self {
            config: TemplateConfig::default(),
        }
    }

    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.config.name = name.into();
        self
    }

    pub fn vh_name(mut self, name: impl Into<String>) -> Self {
        self.config.vh_name = name.into();
        self
    }

    pub fn vh_root<P: Into<PathBuf>>(mut self, root: P) -> Self {
        self.config.vh_root = root.into();
        self
    }

    pub fn doc_root<P: Into<PathBuf>>(mut self, root: P) -> Self {
        self.config.doc_root = root.into();
        self
    }

    pub fn listen_addr(mut self, addr: impl Into<String>) -> Self {
        self.config.listen_addr = addr.into();
        self
    }

    pub fn server_root<P: Into<PathBuf>>(mut self, root: P) -> Self {
        self.config.server_root = root.into();
        self
    }

    pub fn alias(mut self, alias: impl Into<String>) -> Self {
        self.config.aliases.push(alias.into());
        self
    }

    pub fn directive(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.config.directives.insert(key.into(), value.into());
        self
    }

    pub fn block(mut self, name: impl Into<String>, content: impl Into<String>) -> Self {
        self.config.blocks.insert(name.into(), content.into());
        self
    }

    pub fn build(self) -> TemplateConfig {
        self.config
    }
}

impl Default for TemplateConfigBuilder {
    fn default() -> Self { Self::new() }
}

// ============================================================================
// Global template registry (Singleton-like)
// ============================================================================

static GLOBAL_TEMPLATE_CONFIGS: Lazy<DashMap<String, Arc<TemplateConfig>>> =
    Lazy::new(|| DashMap::new());

/// Register a named template config globally.
pub fn register_template_config(name: impl Into<String>, config: Arc<TemplateConfig>) {
    GLOBAL_TEMPLATE_CONFIGS.insert(name.into(), config);
}

/// Lookup a named template config.
pub fn get_template_config(name: &str) -> Option<Arc<TemplateConfig>> {
    GLOBAL_TEMPLATE_CONFIGS.get(name).map(|v| v.clone())
}

// ============================================================================
// Tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn openlitespeed_adapter_format() {
        let adapter = OpenLiteSpeedTemplateAdapter;
        assert_eq!(adapter.format(), "openlitespeed");
    }

    #[test]
    fn openlitespeed_adapter_parse_basic() {
        let adapter = OpenLiteSpeedTemplateAdapter;
        let source = r#"
vhRoot $SERVER_ROOT/$VH_NAME/
configFile $SERVER_ROOT/conf/vhosts/$VH_NAME/vhconf.conf
allowSymbolLink 1
enableScript 1

virtualHostConfig {
  enableGzip 1
  docRoot $VH_ROOT/html/
  index {
    indexFiles index.html index.php
  }
}

accessLog $VH_ROOT/logs/$VH_NAME.access.log {
  keepDays 30
  rollingSize 100M
}
"#;
        let config = TemplateConfig::new("default", "example.com",
            PathBuf::from("/var/www/example.com"),
            PathBuf::from("/var/www/example.com/html"));
        let result = adapter.parse(source, &config).unwrap();
        assert_eq!(result.vh_name, "example.com");
        assert_eq!(result.vh_root, PathBuf::from("/var/www/example.com"));
        assert_eq!(result.doc_root, PathBuf::from("/var/www/example.com/html"));
        assert_eq!(result.directives.get("allowSymbolLink"), Some(&"1".to_string()));
        assert_eq!(result.directives.get("enableScript"), Some(&"1".to_string()));
        assert!(result.blocks.contains_key("virtualHostConfig"));
        assert!(result.blocks.contains_key("accessLog"));
        let vhc = result.blocks.get("virtualHostConfig").unwrap();
        assert!(vhc.contains("enableGzip 1"));
        assert!(vhc.contains("docRoot /var/www/example.com/html/"));
        let al = result.blocks.get("accessLog").unwrap();
        assert!(al.contains("keepDays 30"));
        assert!(al.contains("rollingSize 100M"));
        // Block args (path) stored as directive
        assert!(result
            .directives
            .get("accessLog")
            .unwrap()
            .contains("/var/www/example.com/logs/example.com.access.log"));
        // Nested block: index { ... } lives inside virtualHostConfig
        let idx = result.blocks.get("index").unwrap();
        assert!(idx.contains("indexFiles index.html index.php"));
    }

    #[test]
    fn template_config_substitute() {
        let config = TemplateConfig::new("php", "mysite.local",
            PathBuf::from("/srv/mysite"),
            PathBuf::from("/srv/mysite/public"));
        let out = config.substitute("accessLog $VH_ROOT/logs/$VH_NAME.access.log");
        assert!(out.contains("/srv/mysite"));
        assert!(out.contains("mysite.local"));
        assert!(!out.contains("$VH_NAME"));
        assert!(!out.contains("$VH_ROOT"));
    }

    #[test]
    fn template_loader_dispatches() {
        let loader = TemplateLoader::default();
        let config = TemplateConfig::new("default", "test.local",
            PathBuf::from("/srv/test"),
            PathBuf::from("/srv/test"));
        let result = loader.parse("openlitespeed", "vhRoot $SERVER_ROOT/$VH_NAME/\n", &config).unwrap();
        assert_eq!(result.vh_root, PathBuf::from("/srv/test"));
    }

    #[test]
    fn template_loader_unknown_format() {
        let loader = TemplateLoader::default();
        let config = TemplateConfig::default();
        let result = loader.parse("unknown", "", &config);
        assert!(result.is_err());
    }

    #[test]
    fn builder_chain() {
        let config = TemplateConfigBuilder::new()
            .name("php")
            .vh_name("app.local")
            .vh_root("/srv/app")
            .doc_root("/srv/app/public")
            .listen_addr("0.0.0.0:8080")
            .alias("www.app.local")
            .directive("enableGzip", "1")
            .block("virtualHostConfig", "docRoot $DOC_ROOT/")
            .build();
        assert_eq!(config.name, "php");
        assert_eq!(config.vh_name, "app.local");
        assert_eq!(config.listen_addr, "0.0.0.0:8080");
        assert!(config.aliases.contains(&"www.app.local".to_string()));
        assert_eq!(config.directives.get("enableGzip"), Some(&"1".to_string()));
        assert!(config.blocks.contains_key("virtualHostConfig"));
    }

    #[test]
    fn global_template_config_register_and_get() {
        let config = Arc::new(TemplateConfig::new("php", "reg.local",
            PathBuf::from("/srv/reg"), PathBuf::from("/srv/reg")));
        register_template_config("mysite", config.clone());
        let got = get_template_config("mysite").unwrap();
        assert_eq!(got.vh_name, "reg.local");
        assert!(Arc::ptr_eq(&got, &config));
    }
}
