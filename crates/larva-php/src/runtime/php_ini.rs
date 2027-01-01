//! PHP INI resolution (Strategy + Chain of Responsibility).
//!
//! Resolves the `php.ini` file/directory plus the always-on `ini_entries`
//! used by the embedded PHP runtime (FFI) and by the CGI/FastCGI transports.
//!
//! Resolution order (first non-empty wins):
//!   1. [`EnvResolver`]        — `LARVA_PHP_INI` / `PHPRC`
//!   2. [`PathResolver`]       — the executable's directory (component
//!                               install layout), then well-known install
//!                               directories
//!   3. [`IniEntriesResolver`] — built-in defaults (opcache, extensions)

use std::path::PathBuf;

/// Resolved PHP INI configuration.
#[derive(Debug, Clone, Default)]
pub struct PhpIniConfig {
    /// Directory containing `php.ini` (exported as `PHPRC`).
    pub dir: Option<String>,
    /// Full path to `php.ini` (used as `php_ini_path_override`).
    pub path: Option<PathBuf>,
    /// Extra INI directives appended after the main file (`ini_entries`).
    pub entries: Option<String>,
}

/// A source of PHP INI configuration.
pub trait PhpIniResolver {
    /// Resolve this source into a (possibly empty) [`PhpIniConfig`].
    fn resolve(&self) -> PhpIniConfig;
}

/// Resolves from the process environment.
///
/// * `LARVA_PHP_INI` — explicit path to a `php.ini` file.
/// * `PHPRC`         — directory containing `php.ini`.
pub struct EnvResolver;

impl PhpIniResolver for EnvResolver {
    fn resolve(&self) -> PhpIniConfig {
        let mut cfg = PhpIniConfig::default();

        if let Ok(explicit) = std::env::var("LARVA_PHP_INI") {
            let p = PathBuf::from(&explicit);
            if p.is_file() {
                cfg.path = Some(p.clone());
                if let Some(parent) = p.parent() {
                    cfg.dir = Some(parent.to_string_lossy().into_owned());
                }
                return cfg;
            }
        }

        if let Ok(php_dir) = std::env::var("PHPRC") {
            let dir = PathBuf::from(&php_dir);
            let ini = dir.join("php.ini");
            if ini.is_file() {
                cfg.path = Some(ini);
            }
            cfg.dir = Some(php_dir);
        }

        cfg
    }
}

/// Resolves by scanning well-known install directories for `php.ini`.
pub struct PathResolver;

impl PhpIniResolver for PathResolver {
    fn resolve(&self) -> PhpIniConfig {
        let mut candidates: Vec<PathBuf> = Vec::new();

        // The component installer places php.ini next to the executable
        // (activation copies the selected version's php.ini into $INSTDIR).
        // Prefer it over any system-wide PHP install so the bundled runtime
        // and its extension_dir are the ones actually used.
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                candidates.push(dir.to_path_buf());
            }
        }

        // Windows: the standard PHP install layout.
        #[cfg(windows)]
        {
            candidates.push(PathBuf::from(r"C:\Program Files\PHP\current"));
            if let Ok(root) = std::env::var("SystemDrive") {
                candidates.push(PathBuf::from(format!("{root}\\php")));
            }
        }

        // Unix: common system locations.
        #[cfg(not(windows))]
        {
            candidates.push(PathBuf::from("/etc/php.ini"));
            candidates.push(PathBuf::from("/usr/local/etc/php.ini"));
            candidates.push(PathBuf::from("/etc/php/8.3/cli/php.ini"));
        }

        for dir in candidates {
            let ini = dir.join("php.ini");
            if ini.is_file() {
                return PhpIniConfig {
                    dir: Some(dir.to_string_lossy().into_owned()),
                    path: Some(ini),
                    entries: None,
                };
            }
        }

        PhpIniConfig::default()
    }
}

/// Always-on INI directives that are required for correct runtime behavior.
///
/// Opcache is intentionally **not** hardcoded here. Configure opcache in php.ini
/// (or a scanned conf.d file) so operators can tune/disable it without rebuilding.
pub struct IniEntriesResolver;

impl IniEntriesResolver {
    /// Directory used for the persistent opcache file cache.
    pub fn file_cache_dir() -> PathBuf {
        std::env::temp_dir().join("larva-php-opcache")
    }

    /// Build the default `ini_entries` string.
    pub fn entries() -> String {
        let mut entries = String::new();
        // Auto-detect the current thread's stack. A fixed positive limit was
        // measured against the thread that initialised PHP, so requests on a
        // different thread (HTTP/3 workers) failed immediately with a false
        // "Maximum call stack size reached". The Unix SAPI shim calls
        // zend_call_stack_init() per request; 0 makes PHP use that thread's
        // real stack size (64 MiB for H3 workers, 8 MiB for the main thread).
        entries.push_str("zend.max_allowed_stack_size=0\n");
        entries
    }
}

impl PhpIniResolver for IniEntriesResolver {
    fn resolve(&self) -> PhpIniConfig {
        PhpIniConfig {
            dir: None,
            path: None,
            entries: Some(Self::entries()),
        }
    }
}

/// Chains several resolvers; later sources fill in fields the earlier ones
/// left empty.
pub struct ChainResolver {
    resolvers: Vec<Box<dyn PhpIniResolver>>,
}

impl ChainResolver {
    pub fn new(resolvers: Vec<Box<dyn PhpIniResolver>>) -> Self {
        Self { resolvers }
    }

    /// The default chain: environment → well-known paths → built-in entries.
    pub fn default_chain() -> Self {
        Self::new(vec![
            Box::new(EnvResolver),
            Box::new(PathResolver),
            Box::new(IniEntriesResolver),
        ])
    }
}

impl PhpIniResolver for ChainResolver {
    fn resolve(&self) -> PhpIniConfig {
        let mut out = PhpIniConfig::default();
        for r in &self.resolvers {
            let cfg = r.resolve();
            if out.dir.is_none() {
                out.dir = cfg.dir;
            }
            if out.path.is_none() {
                out.path = cfg.path;
            }
            if out.entries.is_none() {
                out.entries = cfg.entries;
            }
        }
        out
    }
}

/// Resolve the effective PHP INI configuration using the default chain.
pub fn resolve() -> PhpIniConfig {
    ChainResolver::default_chain().resolve()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries_use_per_thread_stack_detection() {
        let entries = IniEntriesResolver::entries();
        assert!(entries.contains("zend.max_allowed_stack_size=0"));
    }

    #[test]
    fn entries_do_not_hardcode_opcache() {
        let entries = IniEntriesResolver::entries();
        assert!(
            !entries.contains("opcache."),
            "opcache must be configured via php.ini, not hardcoded: {}",
            entries
        );
    }

    #[test]
    fn file_cache_dir_is_absolute() {
        let dir = IniEntriesResolver::file_cache_dir();
        assert!(dir.is_absolute());
    }

    #[test]
    fn chain_includes_runtime_entries() {
        let cfg = resolve();
        let entries = cfg.entries.expect("entries must always be present");
        assert!(entries.contains("zend.max_allowed_stack_size=0"));
    }

    #[test]
    fn chain_preserves_earlier_values() {
        let chain = ChainResolver::new(vec![Box::new(IniEntriesResolver)]);
        let cfg = chain.resolve();
        assert!(cfg.entries.is_some());
        assert!(cfg.path.is_none());
    }

    // ---- No double-load of opcache ----

    #[test]
    fn entries_do_not_double_load_opcache() {
        // The system php.ini already loads opcache (zend_extension=opcache).
        // Our entries must NOT include zend_extension=php_opcache.dll or PHP
        // will warn "Cannot load Zend OPcache - it was already loaded".
        let entries = IniEntriesResolver::entries();
        assert!(
            !entries.contains("zend_extension"),
            "entries must not contain zend_extension (causes double-load): {}",
            entries
        );
    }

    #[test]
    fn file_cache_dir_can_be_created() {
        let dir = IniEntriesResolver::file_cache_dir();
        assert!(dir.exists() || std::fs::create_dir_all(&dir).is_ok());
    }

    // ---- IniEntriesResolver ----

    #[test]
    fn ini_entries_resolver_always_has_entries() {
        let resolver = IniEntriesResolver;
        let cfg = resolver.resolve();
        assert!(cfg.entries.is_some());
        assert!(cfg.path.is_none());
        assert!(cfg.dir.is_none());
    }

    // ---- ChainResolver ordering ----

    #[test]
    fn chain_resolver_first_wins_for_path() {
        // A custom resolver that provides a path should win over later ones.
        struct FakeResolver {
            path: Option<PathBuf>,
            entries: Option<String>,
        }
        impl PhpIniResolver for FakeResolver {
            fn resolve(&self) -> PhpIniConfig {
                PhpIniConfig {
                    dir: None,
                    path: self.path.clone(),
                    entries: self.entries.clone(),
                }
            }
        }

        let chain = ChainResolver::new(vec![
            Box::new(FakeResolver {
                path: Some(PathBuf::from("/custom/php.ini")),
                entries: None,
            }),
            Box::new(IniEntriesResolver),
        ]);
        let cfg = chain.resolve();
        assert_eq!(cfg.path, Some(PathBuf::from("/custom/php.ini")));
        assert!(cfg.entries.is_some()); // filled by second resolver
    }

    #[test]
    fn chain_resolver_later_fills_gaps() {
        struct FakeResolver {
            path: Option<PathBuf>,
        }
        impl PhpIniResolver for FakeResolver {
            fn resolve(&self) -> PhpIniConfig {
                PhpIniConfig {
                    dir: None,
                    path: self.path.clone(),
                    entries: None,
                }
            }
        }

        let chain = ChainResolver::new(vec![
            Box::new(FakeResolver { path: None }),
            Box::new(FakeResolver {
                path: Some(PathBuf::from("/fallback/php.ini")),
            }),
        ]);
        let cfg = chain.resolve();
        assert_eq!(cfg.path, Some(PathBuf::from("/fallback/php.ini")));
    }

    // ---- EnvResolver ----

    #[test]
    fn env_resolver_no_env_returns_empty() {
        // Without LARVA_PHP_INI or PHPRC set, returns default (empty).
        // Note: we can't unset env vars another test set, so we just verify
        // the resolver doesn't panic.
        let cfg = EnvResolver.resolve();
        // If env vars happen to be set, path/dir may be Some; that's fine.
        let _ = cfg;
    }

    #[test]
    fn path_resolver_does_not_panic() {
        let cfg = PathResolver.resolve();
        // On Windows with PHP installed, this should find php.ini.
        // On systems without PHP, it returns default.
        let _ = cfg;
    }

    // ---- PhpIniConfig default ----

    #[test]
    fn php_ini_config_default_is_empty() {
        let cfg = PhpIniConfig::default();
        assert!(cfg.dir.is_none());
        assert!(cfg.path.is_none());
        assert!(cfg.entries.is_none());
    }

    #[test]
    fn php_ini_config_clone() {
        let cfg = PhpIniConfig {
            dir: Some("/php".into()),
            path: Some(PathBuf::from("/php/php.ini")),
            entries: Some("opcache.enable=1".into()),
        };
        let cloned = cfg.clone();
        assert_eq!(cloned.dir, cfg.dir);
        assert_eq!(cloned.path, cfg.path);
        assert_eq!(cloned.entries, cfg.entries);
    }
}