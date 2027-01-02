//! SQLite database for the control panel.
//! Stores websites, SSL certificates, users, settings, and audit logs.

use rusqlite::{Connection, OpenFlags};
use std::path::PathBuf;
use std::fs;
use std::sync::{Arc, Mutex};
use tracing::{info};

/// Wrapper around a SQLite connection for safe shared access.
#[derive(Clone)]
pub struct PanelDb {
    pub(crate) inner: Arc<Mutex<Connection>>,
}

// Built-in OpenLiteSpeed-style virtual host template contents (fallback when
// the template files are not present on disk).
const DEFAULT_TEMPLATE: &str = r#"# OpenLiteSpeed default virtual host template
# Variables: $VH_NAME $VH_ROOT $DOC_ROOT $SERVER_ROOT $LISTEN_ADDR

vhRoot $SERVER_ROOT/$VH_NAME/
configFile $SERVER_ROOT/conf/vhosts/$VH_NAME/vhconf.conf
allowSymbolLink 1
enableScript 1
restrained 1
setUIDMode 0
chrootMode 0

virtualHostConfig {
  enableGzip 1
  docRoot $DOC_ROOT/

  index {
    useServer 0
    autoIndex 0
    indexFiles index.html index.php
  }

  rewrite {
    enable 0
    logLevel 0
  }

  expires {
    enableExpires 1
  }

  accessControl {
    allow *
  }

  hotlinkCtrl {
    enableHotlinkCtrl 0
  }
}

accessLog $SERVER_ROOT/logs/$VH_NAME.access.log {
  useServer 0
  keepDays 30
  rollingSize 100M
  compressArchive 1
  logUserAgent 1
  logReferer 1
}

errorlog {
  useServer 1
}

context / {
  allowBrowse 1
  location $DOC_ROOT/
  rewrite {
    RewriteFile .htaccess
  }
}

context /cgi-bin/ {
  type cgi
  location $VH_ROOT/cgi-bin/
  allowBrowse 1
}

awstats {
  updateMode 0
  siteAliases 127.0.0.1 localhost
  updateInterval 86400
  updateOffset 0
  siteDomain localhost
  workingDir $VH_ROOT/awstats
  awstatsURI /awstats/
}"#;

const PHP_TEMPLATE: &str = r#"# OpenLiteSpeed PHP virtual host template
# Optimized for PHP applications (LarvaPHP, WordPress, etc.)
# Variables: $VH_NAME $VH_ROOT $DOC_ROOT $SERVER_ROOT $LISTEN_ADDR

vhRoot $SERVER_ROOT/$VH_NAME/
configFile $SERVER_ROOT/conf/vhosts/$VH_NAME/vhconf.conf
allowSymbolLink 1
enableScript 1
restrained 1
setUIDMode 0
chrootMode 0

virtualHostConfig {
  enableGzip 1
  docRoot $DOC_ROOT/

  index {
    useServer 0
    autoIndex 0
    indexFiles index.php index.html
  }

  rewrite {
    enable 1
    logLevel 0
  }

  expires {
    enableExpires 1
  }

  accessControl {
    allow *
  }

  hotlinkCtrl {
    enableHotlinkCtrl 0
  }
}

accessLog $SERVER_ROOT/logs/$VH_NAME.access.log {
  useServer 0
  keepDays 30
  rollingSize 100M
  compressArchive 1
  logUserAgent 1
  logReferer 1
}

errorlog {
  useServer 1
}

context / {
  allowBrowse 1
  location $DOC_ROOT/
  rewrite {
    RewriteFile .htaccess
  }

  php {
    # PHP handler via LarvaPHP LSAPI
  }
}

context /cgi-bin/ {
  type cgi
  location $VH_ROOT/cgi-bin/
  allowBrowse 1
}"#;

const STATIC_TEMPLATE: &str = r#"# OpenLiteSpeed static file virtual host template
# Optimized for static assets (CSS, JS, images, HTML)
# Variables: $VH_NAME $VH_ROOT $DOC_ROOT $SERVER_ROOT $LISTEN_ADDR

vhRoot $SERVER_ROOT/$VH_NAME/
configFile $SERVER_ROOT/conf/vhosts/$VH_NAME/vhconf.conf
allowSymbolLink 1
enableScript 0
restrained 1
setUIDMode 0
chrootMode 0

virtualHostConfig {
  enableGzip 1
  docRoot $DOC_ROOT/

  index {
    useServer 0
    autoIndex 1
    indexFiles index.html index.htm
  }

  rewrite {
    enable 0
    logLevel 0
  }

  expires {
    enableExpires 1
    expiresDefault A604800
  }

  accessControl {
    allow *
  }

  hotlinkCtrl {
    enableHotlinkCtrl 0
  }
}

accessLog $SERVER_ROOT/logs/$VH_NAME.access.log {
  useServer 0
  keepDays 30
  rollingSize 100M
  compressArchive 1
  logUserAgent 1
  logReferer 1
}

errorlog {
  useServer 1
}

context / {
  allowBrowse 1
  location $DOC_ROOT/
}"#;

impl PanelDb {
    /// Open (or create) the panel database at the given path.
    pub fn open(path: &PathBuf) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        // Ensure parent directory exists.
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| -> Box<dyn std::error::Error + Send + Sync> { e.into() })?;
        }

        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE,
        ).map_err(|e| -> Box<dyn std::error::Error + Send + Sync> { e.into() })?;

        // Enable WAL mode for better concurrent read performance.
        conn.pragma_update(None, "journal_mode", &"WAL")
            .map_err(|e| -> Box<dyn std::error::Error + Send + Sync> { e.into() })?;
        conn.pragma_update(None, "synchronous", &"NORMAL")
            .map_err(|e| -> Box<dyn std::error::Error + Send + Sync> { e.into() })?;
        conn.pragma_update(None, "foreign_keys", &"ON")
            .map_err(|e| -> Box<dyn std::error::Error + Send + Sync> { e.into() })?;

        Self::migrate(&conn)
            .map_err(|e| -> Box<dyn std::error::Error + Send + Sync> { e })?;

        info!("Panel database initialized at {:?}", path);

        Ok(Self {
            inner: Arc::new(Mutex::new(conn)),
        })
    }

    fn migrate(conn: &Connection) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        conn.execute_batch(
            // --- Websites ---
            r#"
            CREATE TABLE IF NOT EXISTS websites (
                id              TEXT PRIMARY KEY,
                name            TEXT NOT NULL,
                domain          TEXT NOT NULL UNIQUE,
                document_root   TEXT NOT NULL,
                php_version     TEXT NOT NULL DEFAULT '8.3',
                ssl_enabled     INTEGER NOT NULL DEFAULT 0,
                ssl_cert_path   TEXT,
                ssl_key_path    TEXT,
                acme_email      TEXT,
                acme_domains    TEXT,
                worker_count    INTEGER NOT NULL DEFAULT 1,
                is_active       INTEGER NOT NULL DEFAULT 1,
                created_at      TEXT NOT NULL DEFAULT (datetime('now')),
                updated_at      TEXT NOT NULL DEFAULT (datetime('now'))
            );
            "#,
        ).map_err(|e| -> Box<dyn std::error::Error + Send + Sync> { e.into() })?;

        let _ = conn.execute("ALTER TABLE websites ADD COLUMN listen_port INTEGER", []);

        conn.execute_batch(
            // --- SSL certificates ---
            r#"
            CREATE TABLE IF NOT EXISTS ssl_certificates (
                id           TEXT PRIMARY KEY,
                domain       TEXT NOT NULL,
                cert_path    TEXT NOT NULL,
                key_path     TEXT NOT NULL,
                issuer       TEXT NOT NULL DEFAULT 'letsencrypt',
                expires_at   TEXT,
                auto_renew   INTEGER NOT NULL DEFAULT 1,
                created_at   TEXT NOT NULL DEFAULT (datetime('now'))
            );
            "#,
        ).map_err(|e| -> Box<dyn std::error::Error + Send + Sync> { e.into() })?;

        conn.execute_batch(
            // --- Users ---
            r#"
            CREATE TABLE IF NOT EXISTS users (
                id         TEXT PRIMARY KEY,
                username   TEXT NOT NULL UNIQUE,
                password   TEXT NOT NULL,
                role       TEXT NOT NULL DEFAULT 'admin',
                email      TEXT,
                is_active  INTEGER NOT NULL DEFAULT 1,
                created_at TEXT NOT NULL DEFAULT (datetime('now'))
            );
            "#,
        ).map_err(|e| -> Box<dyn std::error::Error + Send + Sync> { e.into() })?;

        conn.execute_batch(
            // --- Settings ---
            r#"
            CREATE TABLE IF NOT EXISTS settings (
                key   TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );
            "#,
        ).map_err(|e| -> Box<dyn std::error::Error + Send + Sync> { e.into() })?;

        conn.execute_batch(
            // --- Sessions (RBAC) ---
            r#"
            CREATE TABLE IF NOT EXISTS sessions (
                token      TEXT PRIMARY KEY,
                user_id    TEXT NOT NULL,
                username   TEXT NOT NULL,
                role       TEXT NOT NULL DEFAULT 'user',
                expires_at TEXT NOT NULL,
                created_at TEXT NOT NULL DEFAULT (datetime('now'))
            );
            "#,
        ).map_err(|e| -> Box<dyn std::error::Error + Send + Sync> { e.into() })?;

        conn.execute_batch(
            // --- Role permissions (RBAC) ---
            r#"
            CREATE TABLE IF NOT EXISTS role_permissions (
                role       TEXT NOT NULL,
                permission TEXT NOT NULL,
                PRIMARY KEY (role, permission)
            );
            "#,
        ).map_err(|e| -> Box<dyn std::error::Error + Send + Sync> { e.into() })?;

        conn.execute_batch(
            // --- Listeners (OpenLiteSpeed-style) ---
            r#"
            CREATE TABLE IF NOT EXISTS listeners (
                id        TEXT PRIMARY KEY,
                name      TEXT NOT NULL,
                address   TEXT NOT NULL DEFAULT '0.0.0.0',
                port      INTEGER NOT NULL,
                protocol  TEXT NOT NULL DEFAULT 'http',
                is_active INTEGER NOT NULL DEFAULT 1
            );
            "#,
        ).map_err(|e| -> Box<dyn std::error::Error + Send + Sync> { e.into() })?;

        conn.execute_batch(
            // --- Virtual Host Templates (OpenLiteSpeed-style) ---
            r#"
            CREATE TABLE IF NOT EXISTS vhost_templates (
                id           TEXT PRIMARY KEY,
                name         TEXT NOT NULL UNIQUE,
                format       TEXT NOT NULL DEFAULT 'openlitespeed',
                content      TEXT NOT NULL DEFAULT '',
                description  TEXT,
                is_builtin   INTEGER NOT NULL DEFAULT 0,
                created_at   TEXT NOT NULL DEFAULT (datetime('now')),
                updated_at   TEXT NOT NULL DEFAULT (datetime('now'))
            );
            "#,
        ).map_err(|e| -> Box<dyn std::error::Error + Send + Sync> { e.into() })?;

        // Seed default permissions
        let seeds = [
            ("admin", "users.manage"), ("admin", "websites.manage"), ("admin", "settings.manage"), ("admin", "ssl.manage"),
            ("user", "websites.view"), ("user", "websites.manage"),
            ("viewer", "websites.view"),
        ];
        for (r, p) in seeds {
            let _ = conn.execute("INSERT OR IGNORE INTO role_permissions (role, permission) VALUES (?1, ?2)", rusqlite::params![r, p]);
        }

        conn.execute_batch(
            // --- Audit log ---
            r#"
            CREATE TABLE IF NOT EXISTS audit_log (
                id        INTEGER PRIMARY KEY AUTOINCREMENT,
                user_id   TEXT,
                action    TEXT NOT NULL,
                target    TEXT,
                details   TEXT,
                created_at TEXT NOT NULL DEFAULT (datetime('now'))
            );
            "#,
        ).map_err(|e| -> Box<dyn std::error::Error + Send + Sync> { e.into() })?;

        // Seed default admin user if none exists.
        let count: i64 = conn.query_row(
            "SELECT COUNT(*) FROM users",
            [],
            |row| row.get(0),
        ).map_err(|e| -> Box<dyn std::error::Error + Send + Sync> { e.into() })?;
        if count == 0 {
            conn.execute(
                "INSERT INTO users (id, username, password, role, email) VALUES (?1, ?2, ?3, ?4, ?5)",
                rusqlite::params![
                    uuid::Uuid::new_v4().to_string(),
                    "admin",
                    "admin",
                    "admin",
                    "admin@localhost",
                ],
            ).map_err(|e| -> Box<dyn std::error::Error + Send + Sync> { e.into() })?;
            info!("Seeded default admin user (username: admin, password: admin)");
        }

        conn.execute_batch(
            // --- Third-Party Services (MySQL, phpMyAdmin, ...) ---
            r#"
            CREATE TABLE IF NOT EXISTS thirdparty_services (
                id           TEXT PRIMARY KEY,
                name         TEXT NOT NULL,
                type         TEXT NOT NULL,
                version      TEXT,
                install_path TEXT,
                config_path  TEXT,
                port         INTEGER,
                status       TEXT NOT NULL DEFAULT 'not_installed',
                is_managed   INTEGER NOT NULL DEFAULT 1,
                config_content TEXT,
                created_at   TEXT NOT NULL DEFAULT (datetime('now')),
                updated_at   TEXT NOT NULL DEFAULT (datetime('now'))
            );
            "#,
        ).map_err(|e| -> Box<dyn std::error::Error + Send + Sync> { e.into() })?;

        conn.execute_batch(
            // --- Reverse proxy routes (GUI-managed; mirrored to the        // route file the server watches: config/proxy-routes) ---
            r#"
            CREATE TABLE IF NOT EXISTS proxy_routes (
                id         TEXT PRIMARY KEY,
                host       TEXT NOT NULL UNIQUE,
                upstream   TEXT NOT NULL,
                enabled    INTEGER NOT NULL DEFAULT 1,
                created_at TEXT NOT NULL DEFAULT (datetime('now')),
                updated_at TEXT NOT NULL DEFAULT (datetime('now'))
            );
            "#,
        ).map_err(|e| -> Box<dyn std::error::Error + Send + Sync> { e.into() })?;

        conn.execute_batch(
            // --- FTP accounts created by the panel (system users). The
            // table tracks ownership so DELETE can only remove accounts
            // the panel itself provisioned. ---
            r#"
            CREATE TABLE IF NOT EXISTS ftp_accounts (
                username   TEXT PRIMARY KEY,
                created_at TEXT NOT NULL DEFAULT (datetime('now'))
            );
            "#,
        ).map_err(|e| -> Box<dyn std::error::Error + Send + Sync> { e.into() })?;

        // Seed built-in OpenLiteSpeed-style virtual host templates if table empty.
        let tpl_count: i64 = conn.query_row("SELECT COUNT(*) FROM vhost_templates", [], |row| row.get(0)).unwrap_or(0);
        if tpl_count == 0 {
            let template_dirs = [
                PathBuf::from("openlitespeed-master/dist/conf/templates"),
                PathBuf::from("../openlitespeed-master/dist/conf/templates"),
            ];
            let template_dir = template_dirs.iter().find(|d| d.is_dir()).cloned();
            let now = chrono::Utc::now().to_rfc3339();
            let templates: Vec<(&str, &str, &str, &str)> = vec![
                ("default", "default.conf", "General-purpose virtual host", DEFAULT_TEMPLATE),
                ("php", "php.conf", "PHP applications (WordPress, Laravel, etc.)", PHP_TEMPLATE),
                ("static", "static.conf", "Static assets (CSS, JS, images)", STATIC_TEMPLATE),
            ];
            for (name, file, description, fallback) in templates {
                let content = if let Some(dir) = &template_dir {
                    let p = dir.join(file);
                    fs::read_to_string(&p).unwrap_or_else(|_| fallback.to_string())
                } else {
                    fallback.to_string()
                };
                let _ = conn.execute(
                    "INSERT INTO vhost_templates (id, name, format, content, description, is_builtin, created_at, updated_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, 1, ?6, ?7)",
                    rusqlite::params![uuid::Uuid::new_v4().to_string(), name, "openlitespeed", content, description, now, now],
                );
            }
        }

        Ok(())
    }

    /// Execute a closure with exclusive access to the connection.
    pub fn with_conn<F, R>(&self, f: F) -> R
    where
        F: FnOnce(&Connection) -> R,
    {
        let guard = self.inner.lock().expect("panel db lock poisoned");
        f(&guard)
    }
}

impl Default for PanelDb {
    fn default() -> Self {
        Self::open(&PathBuf::from("larva-panel.db")).expect("failed to open panel db")
    }
}
