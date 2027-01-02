//! Axum-based web control panel server.
//! Serves the SPA HTML and JSON API for managing LarvaPHP v2.

use std::net::SocketAddr;
use axum::{
    Router,
    routing::{get, post, put, delete},
    extract::{State, Query, Path},
    response::{Html, Json, IntoResponse},
    http::{Method, header, StatusCode, Request},
    middleware,
};
use tower_http::cors::CorsLayer;
use serde::Deserialize;
use crate::db::PanelDb;
use crate::modules::file_manager::file_manager_routes;
use crate::api::{
    Website, CreateWebsite, UpdateWebsite, SslCertificate, AcmeRequest,
    WorkerStatus, DashboardStats, User, CreateUser, LoginRequest, LoginResponse,
    Setting, UpdateSetting, VHostTemplate, CreateVHostTemplate, UpdateVHostTemplate,
    ThirdPartyService, CreateThirdPartyService, UpdateThirdPartyService, ThirdPartyAction,
    ProxyRoute, CreateProxyRoute, UpdateProxyRoute,
    DbAccount, CreateMysqlAccount, CreatePgAccount, CreateFtpAccount, InstallerAction,
    ApiResponse, api_json, api_err, short_id, now_iso,
};
use crate::modules::thirdparty;

/// Panel state shared across handlers.
#[derive(Clone)]
pub struct PanelState {
    pub db: PanelDb,
    /// Optional hot-reload callback into the live server's vhost router.
    pub reloader: Option<std::sync::Arc<dyn crate::VHostReloader>>,
    /// Optional worker status provider.
    pub worker_provider: Option<std::sync::Arc<dyn crate::WorkerProvider>>,
    /// Optional database provider for modules.
    pub db_provider: Option<std::sync::Arc<dyn crate::DbProvider>>,
    /// Optional module menu provider.
    pub menu_provider: Option<std::sync::Arc<dyn crate::ModuleMenuProvider>>,
}

/// Query params for file listing.
#[derive(Deserialize)]
pub struct FileQuery {
    pub dir: Option<String>,
    pub path: Option<String>,
}

impl PanelState {
    pub fn new(db: PanelDb, reloader: Option<std::sync::Arc<dyn crate::VHostReloader>>, worker_provider: Option<std::sync::Arc<dyn crate::WorkerProvider>>, db_provider: Option<std::sync::Arc<dyn crate::DbProvider>>, menu_provider: Option<std::sync::Arc<dyn crate::ModuleMenuProvider>>) -> Self {
        Self { db, reloader, worker_provider, db_provider, menu_provider }
    }

    /// Rebuild the live vhost routing table from the current website list.
    /// Called after any website create/update/delete so the main server
    /// immediately serves the new site set on the shared port.
    fn reload_vhosts(&self) {
        if let Some(reloader) = &self.reloader {
            let websites = self.list_websites_sync();
            reloader.reload(websites);
        }
    }

    /// Synchronous read of all websites (for the reload callback).
    fn list_websites_sync(&self) -> Vec<Website> {
        let conn = self.db.inner.lock().unwrap();
        let mut stmt = match conn.prepare(
            "SELECT id, name, domain, document_root, php_version, ssl_enabled, ssl_cert_path, ssl_key_path, acme_email, acme_domains, worker_count, listen_port, is_active, created_at, updated_at FROM websites ORDER BY created_at ASC"
        ) {
            Ok(s) => s,
            Err(_) => return Vec::new(),
        };
        let rows = stmt.query_map([], |r| {
            Ok(Website {
                id: r.get(0)?,
                name: r.get(1)?,
                domain: r.get(2)?,
                document_root: r.get(3)?,
                php_version: r.get(4)?,
                ssl_enabled: r.get::<_, i64>(5)? != 0,
                ssl_cert_path: r.get(6)?,
                ssl_key_path: r.get(7)?,
                acme_email: r.get(8)?,
                acme_domains: r.get(9)?,
                worker_count: r.get::<_, i64>(10)? as u32,
                listen_port: r.get::<_, Option<i64>>(11)?.map(|v| v as u16),
                is_active: r.get::<_, i64>(12)? != 0,
                created_at: r.get(12)?,
                updated_at: r.get(13)?,
            })
        });
        let mut out = Vec::new();
        if let Ok(rows) = rows {
            for row in rows {
                if let Ok(w) = row {
                    out.push(w);
                }
            }
        }
        out
    }

    pub fn router(self) -> Router {
        let state = self.clone();
        Router::new()
            .route("/api/stats", get(stats_handler))
            .route("/api/websites", get(list_websites).post(create_website))
            .route(
                "/api/websites/{id}",
                get(get_website).put(update_website).delete(delete_website),
            )
            .route("/api/ssl", get(list_ssl))
            .route("/api/ssl/issue", post(issue_ssl))
            .route("/api/ssl/{id}", delete(delete_ssl_cert))
            .route("/api/ssl/{id}/renew", post(renew_ssl_cert))
            .route("/api/workers", get(list_workers))
            .route("/api/workers/{id}/restart", post(restart_worker))
            .route("/api/workers/{id}/stop", post(stop_worker))
            .route("/api/users", get(list_users).post(create_user))
            .route("/api/users/{id}/role", axum::routing::put(update_user_role))
            .route("/api/roles", get(list_roles))
            .route("/api/roles/{role}/permissions", axum::routing::put(update_role_permissions))
            .merge(file_manager_routes())
            .route("/api/settings", get(list_settings).put(update_setting))
            .route("/api/listeners", get(list_listeners).post(create_listener))
            .route("/api/listeners/{id}", delete(delete_listener))
            .route("/api/modules/menus", get(list_module_menus))
            .route("/api/shorten-links", get(list_shorten_links).post(create_shorten_link))
            .route("/api/shorten-links/{code}", delete(delete_shorten_link))
            .route("/api/settings/all", get(list_all_settings).put(save_setting))
            .route("/api/vhost-templates", get(list_vhost_templates).post(create_vhost_template))
            .route("/api/vhost-templates/{id}", get(get_vhost_template).put(update_vhost_template).delete(delete_vhost_template))
            .route("/api/thirdparty", get(list_thirdparty).post(create_thirdparty))
            .route("/api/thirdparty/{id}", get(get_thirdparty).put(update_thirdparty).delete(delete_thirdparty))
            .route("/api/thirdparty/{id}/action", post(thirdparty_action))
            .route("/api/thirdparty/{id}/config", get(get_thirdparty_config).put(save_thirdparty_config))
            .route("/api/components", get(list_components))
            .route("/api/components/{key}", post(install_component_route))
            .route("/api/server/reload", post(reload_server))
            .route("/api/deps", get(deps_report))
            .route("/api/deps/repair", post(deps_repair))
            .route("/api/proxy", get(list_proxy_routes).post(create_proxy_route))
            .route("/api/proxy/{id}", put(update_proxy_route).delete(delete_proxy_route))
            .route("/api/installer/services", get(installer_services))
            .route("/api/installer/install", post(installer_install))
            .route("/api/installer/uninstall", post(installer_uninstall))
            .route("/api/mysql/accounts", get(mysql_list_accounts).post(mysql_create_account))
            .route("/api/mysql/accounts/{username}", delete(mysql_delete_account))
            .route("/api/postgres/accounts", get(pg_list_accounts).post(pg_create_account))
            .route("/api/postgres/accounts/{username}", delete(pg_delete_account))
            .route("/api/ftp/accounts", get(ftp_list_accounts).post(ftp_create_account))
            .route("/api/ftp/accounts/{username}", delete(ftp_delete_account))
            .route("/api/auth/login", post(login))
            .route("/api/auth/me", get(me))
            .route_layer(middleware::from_fn_with_state(state.clone(), auth_middleware))
            .fallback(spa_fallback)
            .with_state(state)
            .layer(
                CorsLayer::new()
                    .allow_origin(tower_http::cors::Any)
                    .allow_methods([Method::GET, Method::POST, Method::PUT, Method::DELETE])
                    .allow_headers([header::CONTENT_TYPE]),
            )
    }

    pub async fn run(self, addr: SocketAddr) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        self.run_inner(addr, None).await
    }

    /// Like [`run`], but stops accepting connections as soon as `shutdown`
    /// flips to `true`, draining in-flight requests first. Used by the
    /// Windows service bootstrap so `net stop` shuts the panel down cleanly.
    pub async fn run_with_shutdown(
        self,
        addr: SocketAddr,
        shutdown: tokio::sync::watch::Receiver<bool>,
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        self.run_inner(addr, Some(shutdown)).await
    }

    async fn run_inner(
        self,
        addr: SocketAddr,
        shutdown: Option<tokio::sync::watch::Receiver<bool>>,
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let app = self.router();
        let listener = tokio::net::TcpListener::bind(addr).await?;
        tracing::info!("LarvaPHP Panel listening on http://{}", addr);
        match shutdown {
            Some(mut rx) => {
                axum::serve(listener, app)
                    .with_graceful_shutdown(async move {
                        while !*rx.borrow() {
                            if rx.changed().await.is_err() {
                                break;
                            }
                        }
                        tracing::info!("Panel shutdown requested; draining connections");
                    })
                    .await?;
            }
            None => {
                axum::serve(listener, app).await?;
            }
        }
        Ok(())
    }
}

// ============================================================================
// API Handlers
// ============================================================================

async fn stats_handler(
    State(state): State<PanelState>,
) -> Json<ApiResponse<DashboardStats>> {
    let result: Result<_, rusqlite::Error> = (move || {
        let conn = state.db.inner.lock().unwrap();
        let total: i64 = conn.query_row("SELECT COUNT(*) FROM websites", [], |r| r.get(0)).unwrap_or(0);
        let active: i64 = conn.query_row("SELECT COUNT(*) FROM websites WHERE is_active = 1", [], |r| r.get(0)).unwrap_or(0);
        let ssl_count: i64 = conn.query_row("SELECT COUNT(*) FROM ssl_certificates", [], |r| r.get(0)).unwrap_or(0);
        Ok(DashboardStats {
            total_websites: total as u64,
            active_websites: active as u64,
            total_workers: 0,
            running_workers: 0,
            ssl_certificates: ssl_count as u64,
            requests_today: 0,
            cpu_usage: 0.0,
            memory_usage: 0.0,
            disk_usage: 0.0,
        })
    })();
    match result {
        Ok(s) => api_json(s),
        Err(e) => api_err(&format!("stats error: {}", e)),
    }
}

async fn list_websites(
    State(state): State<PanelState>,
) -> Json<ApiResponse<Vec<Website>>> {
    let result: Result<_, rusqlite::Error> = (move || {
        let conn = state.db.inner.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, name, domain, document_root, php_version, ssl_enabled, ssl_cert_path, ssl_key_path, acme_email, acme_domains, worker_count, listen_port, is_active, created_at, updated_at FROM websites ORDER BY created_at DESC"
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(Website {
                id: r.get(0)?,
                name: r.get(1)?,
                domain: r.get(2)?,
                document_root: r.get(3)?,
                php_version: r.get(4)?,
                ssl_enabled: r.get::<_, i64>(5)? != 0,
                ssl_cert_path: r.get(6)?,
                ssl_key_path: r.get(7)?,
                acme_email: r.get(8)?,
                acme_domains: r.get(9)?,
                worker_count: r.get::<_, i64>(10)? as u32,
                listen_port: r.get::<_, Option<i64>>(11)?.map(|v| v as u16),
                is_active: r.get::<_, i64>(12)? != 0,
                created_at: r.get(12)?,
                updated_at: r.get(13)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows { out.push(row?); }
        Ok(out)
    })();
    match result {
        Ok(w) => api_json(w),
        Err(e) => api_err(&format!("list websites: {}", e)),
    }
}

async fn create_website(
    State(state): State<PanelState>,
    Json(payload): Json<CreateWebsite>,
) -> Json<ApiResponse<Website>> {
    let id = short_id();
    let now = now_iso();
    let php_version = payload.php_version.clone().unwrap_or_else(|| "8.3".into());
    let worker_count = payload.worker_count.unwrap_or(1);
    let db = state.db.clone();
    let result: Result<_, rusqlite::Error> = (move || {
        let conn = db.inner.lock().unwrap();
        conn.execute(
            "INSERT INTO websites (id, name, domain, document_root, php_version, ssl_enabled, acme_email, acme_domains, worker_count, listen_port, is_active, created_at, updated_at)
              VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            rusqlite::params![
id,
payload.name,
payload.domain,
payload.document_root,
php_version,
payload.ssl_enabled.unwrap_or(false) as i64,
payload.acme_email,
payload.acme_domains,
worker_count,
payload.listen_port.map(|v| v as i64),
1,
now,
now,
],
        )?;
        Ok(Website {
            id,
            name: payload.name,
            domain: payload.domain,
            document_root: payload.document_root,
            php_version,
            ssl_enabled: payload.ssl_enabled.unwrap_or(false),
            ssl_cert_path: None,
            ssl_key_path: None,
            acme_email: payload.acme_email,
            acme_domains: payload.acme_domains,
            worker_count,
            listen_port: payload.listen_port,
            is_active: true,
            created_at: now.clone(),
            updated_at: now,
        })
    })();
    match result {
        Ok(w) => {
            state.reload_vhosts();
            api_json(w)
        }
        Err(e) => api_err(&format!("create website: {}", e)),
    }
}

async fn get_website(
    State(state): State<PanelState>,
    Path(id): Path<String>,
) -> Json<ApiResponse<Website>> {
    let result: Result<_, rusqlite::Error> = (move || {
        let conn = state.db.inner.lock().unwrap();
        conn.query_row(
            "SELECT id, name, domain, document_root, php_version, ssl_enabled, ssl_cert_path, ssl_key_path, acme_email, acme_domains, worker_count, listen_port, is_active, created_at, updated_at FROM websites WHERE id = ?1",
            rusqlite::params![id],
            |r| Ok(Website {
                id: r.get(0)?,
                name: r.get(1)?,
                domain: r.get(2)?,
                document_root: r.get(3)?,
                php_version: r.get(4)?,
                ssl_enabled: r.get::<_, i64>(5)? != 0,
                ssl_cert_path: r.get(6)?,
                ssl_key_path: r.get(7)?,
                acme_email: r.get(8)?,
                acme_domains: r.get(9)?,
                worker_count: r.get::<_, i64>(10)? as u32,
                listen_port: r.get::<_, Option<i64>>(11)?.map(|v| v as u16),
                is_active: r.get::<_, i64>(12)? != 0,
                created_at: r.get(12)?,
                updated_at: r.get(13)?,
            }),
        )
    })();
    match result {
        Ok(w) => api_json(w),
        Err(e) => api_err(&format!("website not found: {}", e)),
    }
}

async fn update_website(
    State(state): State<PanelState>,
    Path(id): Path<String>,
    Json(payload): Json<UpdateWebsite>,
) -> Json<ApiResponse<Website>> {
    let db = state.db.clone();
    let result: Result<_, rusqlite::Error> = (move || {
        let conn = db.inner.lock().unwrap();
        let now = now_iso();
        let id_clone = id.clone();
        conn.execute(
            "UPDATE websites SET
                name = COALESCE(NULLIF(?1, ''), name),
                document_root = COALESCE(NULLIF(?2, ''), document_root),
                php_version = COALESCE(NULLIF(?3, ''), php_version),
                ssl_enabled = COALESCE(?4, ssl_enabled),
                ssl_cert_path = COALESCE(NULLIF(?5, ''), ssl_cert_path),
                ssl_key_path = COALESCE(NULLIF(?6, ''), ssl_key_path),
                acme_email = COALESCE(NULLIF(?7, ''), acme_email),
                acme_domains = COALESCE(NULLIF(?8, ''), acme_domains),
                worker_count = COALESCE(?9, worker_count),
                listen_port = COALESCE(?10, listen_port),
                is_active = COALESCE(?11, is_active),
                updated_at = ?12
              WHERE id = ?13",
            rusqlite::params![
                payload.name.clone().unwrap_or_default(),
                payload.document_root.clone().unwrap_or_default(),
                payload.php_version.clone().unwrap_or_default(),
                payload.ssl_enabled.map(|v| v as i64),
                payload.ssl_cert_path.clone().unwrap_or_default(),
                payload.ssl_key_path.clone().unwrap_or_default(),
                payload.acme_email.clone().unwrap_or_default(),
                payload.acme_domains.clone().unwrap_or_default(),
                payload.worker_count.map(|v| v as i64),
                payload.listen_port.map(|v| v as i64),
                payload.is_active.map(|v| v as i64),
                now,
                id_clone,
            ],
        )?;

        conn.query_row(
            "SELECT id, name, domain, document_root, php_version, ssl_enabled, ssl_cert_path, ssl_key_path, acme_email, acme_domains, worker_count, listen_port, is_active, created_at, updated_at FROM websites WHERE id = ?1",
            rusqlite::params![id],
            |r| Ok(Website {
                id: r.get(0)?,
                name: r.get(1)?,
                domain: r.get(2)?,
                document_root: r.get(3)?,
                php_version: r.get(4)?,
                ssl_enabled: r.get::<_, i64>(5)? != 0,
                ssl_cert_path: r.get(6)?,
                ssl_key_path: r.get(7)?,
                acme_email: r.get(8)?,
                acme_domains: r.get(9)?,
                worker_count: r.get::<_, i64>(10)? as u32,
                listen_port: r.get::<_, Option<i64>>(11)?.map(|v| v as u16),
                is_active: r.get::<_, i64>(12)? != 0,
                created_at: r.get(12)?,
                updated_at: r.get(13)?,
            }),
        )
    })();
    match result {
        Ok(w) => {
            state.reload_vhosts();
            api_json(w)
        }
        Err(e) => api_err(&format!("update website: {}", e)),
    }
}

async fn delete_website(
    State(state): State<PanelState>,
    Path(id): Path<String>,
) -> Json<ApiResponse<()>> {
    let db = state.db.clone();
    let result: Result<_, rusqlite::Error> = (move || {
        let conn = db.inner.lock().unwrap();
        conn.execute("DELETE FROM websites WHERE id = ?1", rusqlite::params![id])?;
        Ok(())
    })();
    match result {
        Ok(()) => {
            state.reload_vhosts();
            api_json(())
        }
        Err(e) => api_err(&format!("delete website: {}", e)),
    }
}

async fn list_ssl(
    State(state): State<PanelState>,
) -> Json<ApiResponse<Vec<SslCertificate>>> {
    let result: Result<_, rusqlite::Error> = (move || {
        let conn = state.db.inner.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, domain, cert_path, key_path, issuer, expires_at, auto_renew, created_at FROM ssl_certificates ORDER BY created_at DESC"
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(SslCertificate {
                id: r.get(0)?,
                domain: r.get(1)?,
                cert_path: r.get(2)?,
                key_path: r.get(3)?,
                issuer: r.get(4)?,
                expires_at: r.get(5)?,
                auto_renew: r.get::<_, i64>(6)? != 0,
                created_at: r.get(7)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows { out.push(row?); }
        Ok(out)
    })();
    match result {
        Ok(c) => api_json(c),
        Err(e) => api_err(&format!("list ssl: {}", e)),
    }
}

async fn issue_ssl(
    State(state): State<PanelState>,
    Json(payload): Json<AcmeRequest>,
) -> Json<ApiResponse<SslCertificate>> {
    let id = short_id();
    let now = now_iso();
    let domain = payload.domains.first().cloned().unwrap_or_default();
    let result: Result<_, rusqlite::Error> = (move || {
        let conn = state.db.inner.lock().unwrap();
        conn.execute(
            "INSERT INTO ssl_certificates (id, domain, cert_path, key_path, issuer, expires_at, auto_renew, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            rusqlite::params![
                id.clone(),
                domain,
                format!("{}/cert.pem", id),
                format!("{}/key.pem", id),
                "letsencrypt-staging",
                Option::<String>::None,
                1,
                now,
            ],
        )?;
        let cert_path = format!("{}/cert.pem", id);
        let key_path = format!("{}/key.pem", id);
        Ok(SslCertificate {
            id,
            domain,
            cert_path,
            key_path,
            issuer: "letsencrypt-staging".into(),
            expires_at: None,
            auto_renew: true,
            created_at: now,
        })
    })();
    match result {
        Ok(c) => api_json(c),
        Err(e) => api_err(&format!("issue ssl: {}", e)),
    }
}

async fn delete_ssl_cert(
    State(state): State<PanelState>,
    Path(id): Path<String>,
) -> Json<ApiResponse<()>> {
    let result: Result<_, rusqlite::Error> = (move || {
        let conn = state.db.inner.lock().unwrap();
        conn.execute("DELETE FROM ssl_certificates WHERE id = ?1", rusqlite::params![id])?;
        Ok(())
    })();
    match result {
        Ok(()) => api_json(()),
        Err(e) => api_err(&format!("delete ssl: {}", e)),
    }
}

async fn renew_ssl_cert(
    State(_state): State<PanelState>,
    Path(_id): Path<String>,
) -> Json<ApiResponse<()>> {
    api_json(())
}

async fn list_workers(
    State(state): State<PanelState>,
) -> Json<ApiResponse<Vec<WorkerStatus>>> {
    if let Some(wp) = state.worker_provider {
        api_json(wp.list_workers())
    } else {
        api_json(vec![])
    }
}

async fn restart_worker(
    State(_state): State<PanelState>,
    Path(_id): Path<String>,
) -> Json<ApiResponse<()>> {
    api_json(())
}

async fn stop_worker(
    State(_state): State<PanelState>,
    Path(_id): Path<String>,
) -> Json<ApiResponse<()>> {
    api_json(())
}

async fn list_users(
    State(state): State<PanelState>,
) -> Json<ApiResponse<Vec<User>>> {
    let result: Result<_, rusqlite::Error> = (move || {
        let conn = state.db.inner.lock().unwrap();
        let mut stmt = conn.prepare("SELECT id, username, role, email, is_active, created_at FROM users ORDER BY created_at DESC")?;
        let rows = stmt.query_map([], |r| {
            Ok(User {
                id: r.get(0)?,
                username: r.get(1)?,
                role: r.get(2)?,
                email: r.get(3)?,
                is_active: r.get::<_, i64>(4)? != 0,
                created_at: r.get(5)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows { out.push(row?); }
        Ok(out)
    })();
    match result {
        Ok(u) => api_json(u),
        Err(e) => api_err(&format!("list users: {}", e)),
    }
}

async fn create_user(
    State(state): State<PanelState>,
    Json(payload): Json<CreateUser>,
) -> Json<ApiResponse<User>> {
    let id = short_id();
    let now = now_iso();
    let role = payload.role.clone().unwrap_or_else(|| "viewer".into());
    let result: Result<_, rusqlite::Error> = (move || {
        let conn = state.db.inner.lock().unwrap();
        conn.execute(
            "INSERT INTO users (id, username, password, role, email, is_active, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            rusqlite::params![
                id,
                payload.username,
                payload.password,
                role,
                payload.email,
                1,
                now,
            ],
        )?;
        Ok(User {
            id,
            username: payload.username,
            role,
            email: payload.email,
            is_active: true,
            created_at: now,
        })
    })();
    match result {
        Ok(u) => api_json(u),
        Err(e) => api_err(&format!("create user: {}", e)),
    }
}

async fn update_user_role(
    State(state): State<PanelState>,
    Path(id): Path<String>,
    Json(payload): Json<serde_json::Value>,
) -> Json<ApiResponse<String>> {
    let role = payload.get("role").and_then(|v| v.as_str()).unwrap_or("viewer").to_string();
    let result: Result<(), rusqlite::Error> = (move || {
        let conn = state.db.inner.lock().unwrap();
        conn.execute("UPDATE users SET role = ?1 WHERE id = ?2", rusqlite::params![role, id])?;
        Ok(())
    })();
    match result {
        Ok(_) => api_json("ok".to_string()),
        Err(e) => api_err(&format!("update role: {}", e)),
    }
}

async fn list_roles(State(state): State<PanelState>) -> Json<ApiResponse<serde_json::Value>> {
    let result: Result<_, rusqlite::Error> = (move || {
        let conn = state.db.inner.lock().unwrap();
        let mut stmt = conn.prepare("SELECT DISTINCT role FROM role_permissions UNION SELECT DISTINCT role FROM users")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        let mut roles = Vec::new();
        for row in rows { roles.push(row?); }
        let mut out = serde_json::Map::new();
        for role in &roles {
            let mut pStmt = conn.prepare("SELECT permission FROM role_permissions WHERE role = ?1")?;
            let perms: Vec<String> = pStmt.query_map([role], |r| r.get(0))?.filter_map(|r| r.ok()).collect();
            out.insert(role.clone(), serde_json::json!(perms));
        }
        Ok(serde_json::Value::Object(out))
    })();
    match result {
        Ok(v) => api_json(v),
        Err(e) => api_err(&format!("list roles: {}", e)),
    }
}

async fn update_role_permissions(
    State(state): State<PanelState>,
    Path(role): Path<String>,
    Json(payload): Json<serde_json::Value>,
) -> Json<ApiResponse<String>> {
    let perms = payload.get("permissions").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    let result: Result<(), rusqlite::Error> = (move || {
        let conn = state.db.inner.lock().unwrap();
        conn.execute("DELETE FROM role_permissions WHERE role = ?1", rusqlite::params![role])?;
        for p in perms {
            if let Some(s) = p.as_str() {
                conn.execute("INSERT OR IGNORE INTO role_permissions (role, permission) VALUES (?1, ?2)", rusqlite::params![role, s])?;
            }
        }
        Ok(())
    })();
    match result {
        Ok(_) => api_json("ok".to_string()),
        Err(e) => api_err(&format!("update role perms: {}", e)),
    }
}

async fn list_listeners(State(state): State<PanelState>) -> Json<ApiResponse<serde_json::Value>> {
    let result: Result<_, rusqlite::Error> = (move || {
        let conn = state.db.inner.lock().unwrap();
        let mut stmt = conn.prepare("SELECT id, name, address, port, protocol, is_active FROM listeners ORDER BY port")?;
        let rows = stmt.query_map([], |r| Ok(serde_json::json!({
            "id": r.get::<_,String>(0)?,
            "name": r.get::<_,String>(1)?,
            "address": r.get::<_,String>(2)?,
            "port": r.get::<_,i64>(3)?,
            "protocol": r.get::<_,String>(4)?,
            "is_active": r.get::<_,i64>(5)? != 0,
        })))?;
        let mut out = Vec::new();
        for row in rows { out.push(row?); }
        Ok(serde_json::Value::Array(out))
    })();
    match result {
        Ok(v) => api_json(v),
        Err(e) => api_err(&format!("list listeners: {}", e)),
    }
}

async fn create_listener(State(state): State<PanelState>, Json(payload): Json<serde_json::Value>) -> Json<ApiResponse<String>> {
    let id = short_id();
    let name = payload.get("name").and_then(|v| v.as_str()).unwrap_or("listener").to_string();
    let address = payload.get("address").and_then(|v| v.as_str()).unwrap_or("0.0.0.0").to_string();
    let port = payload.get("port").and_then(|v| v.as_i64()).unwrap_or(8080);
    let protocol = payload.get("protocol").and_then(|v| v.as_str()).unwrap_or("http").to_string();
    let result: Result<(), rusqlite::Error> = (move || {
        let conn = state.db.inner.lock().unwrap();
        conn.execute("INSERT INTO listeners (id, name, address, port, protocol, is_active) VALUES (?1,?2,?3,?4,?5,1)",
            rusqlite::params![id, name, address, port, protocol])?;
        Ok(())
    })();
    match result {
        Ok(_) => api_json("ok".to_string()),
        Err(e) => api_err(&format!("create listener: {}", e)),
    }
}

async fn delete_listener(State(state): State<PanelState>, Path(id): Path<String>) -> Json<ApiResponse<String>> {
    let result: Result<(), rusqlite::Error> = (move || {
        let conn = state.db.inner.lock().unwrap();
        conn.execute("DELETE FROM listeners WHERE id = ?1", rusqlite::params![id])?;
        Ok(())
    })();
    match result {
        Ok(_) => api_json("ok".to_string()),
        Err(e) => api_err(&format!("delete listener: {}", e)),
    }
}

async fn read_file(Query(query): Query<FileQuery>) -> Json<ApiResponse<String>> {
    let mut path = query.path.unwrap_or_default();
    // Normalize Unix-style paths on Windows
    if path.starts_with('/') { path = path.trim_start_matches('/').replace('/', "\\"); }
    if path.is_empty() { path = ".".into(); }
    match std::fs::read_to_string(&path) {
        Ok(c) => api_json(c),
        Err(_) => api_json(String::new()),
    }
}

async fn write_file(Json(payload): Json<serde_json::Value>) -> Json<ApiResponse<String>> {
    let mut path = payload.get("path").and_then(|v| v.as_str()).unwrap_or("").to_string();
    if path.starts_with('/') { path = path.trim_start_matches('/').replace('/', "\\"); }
    let content = payload.get("content").and_then(|v| v.as_str()).unwrap_or("").to_string();
    match std::fs::write(&path, content) {
        Ok(_) => api_json("saved".to_string()),
        Err(e) => api_err(&format!("write file: {}", e)),
    }
}

async fn list_files(
    Query(query): Query<FileQuery>,
) -> Json<ApiResponse<Vec<serde_json::Value>>> {
    let dir = query.dir.unwrap_or_else(|| "/".into());
    api_json(vec![
        serde_json::json!({"name": "index.php", "type": "file", "size": "1.2 KB", "modified": "2026-11-24", "path": format!("{}/index.php", dir)}),
        serde_json::json!({"name": ".htaccess", "type": "file", "size": "0.8 KB", "modified": "2026-11-24", "path": format!("{}/.htaccess", dir)}),
    ])
}

async fn list_settings(
    State(state): State<PanelState>,
) -> Json<ApiResponse<Vec<Setting>>> {
    let result: Result<_, rusqlite::Error> = (move || {
        let conn = state.db.inner.lock().unwrap();
        let mut stmt = conn.prepare("SELECT key, value FROM settings ORDER BY key")?;
        let rows = stmt.query_map([], |r| Ok(Setting { key: r.get(0)?, value: r.get(1)? }))?;
        let mut out = Vec::new();
        for row in rows { out.push(row?); }
        Ok(out)
    })();
    match result {
        Ok(s) => api_json(s),
        Err(e) => api_err(&format!("list settings: {}", e)),
    }
}

async fn update_setting(
    State(_state): State<PanelState>,
    Json(_payload): Json<UpdateSetting>,
) -> Json<ApiResponse<()>> {
    api_json(())
}

async fn login(
    State(state): State<PanelState>,
    Json(payload): Json<LoginRequest>,
) -> Json<ApiResponse<LoginResponse>> {
    let state2 = state.clone();
    let result: Result<_, rusqlite::Error> = (move || {
        let conn = state.db.inner.lock().unwrap();
        conn.query_row(
            "SELECT id, username, role, email, is_active FROM users WHERE username = ?1 AND password = ?2",
            rusqlite::params![payload.username, payload.password],
            |r| Ok(User {
                id: r.get(0)?,
                username: r.get(1)?,
                role: r.get(2)?,
                email: r.get(3)?,
                is_active: r.get::<_, i64>(4)? != 0,
                created_at: String::new(),
            }),
        )
    })();
    match result {
        Ok(user) => {
            if !user.is_active {
                return api_err("Account disabled");
            }
            let token = format!("larva_{}", short_id());
            // Persist session (RBAC)
            let conn = state2.db.inner.lock().unwrap();
            let expires = chrono::Utc::now() + chrono::Duration::minutes(15);
            let _ = conn.execute(
                "INSERT INTO sessions (token, user_id, username, role, expires_at) VALUES (?1, ?2, ?3, ?4, ?5)",
                rusqlite::params![token, user.id, user.username, user.role, expires.to_rfc3339()],
            );
            api_json(LoginResponse { token, user })
        }
        Err(_) => api_err("Invalid credentials"),
    }
}

async fn me(State(state): State<PanelState>, req: axum::http::Request<axum::body::Body>) -> Json<ApiResponse<User>> {
    let token = req.headers().get(header::AUTHORIZATION)
        .and_then(|h| h.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .unwrap_or("");
    let result: Result<User, rusqlite::Error> = (move || {
        let conn = state.db.inner.lock().unwrap();
        conn.query_row(
            "SELECT u.id, u.username, u.role, u.email, u.is_active FROM users u JOIN sessions s ON s.user_id = u.id WHERE s.token = ?1 AND s.expires_at > datetime('now')",
            rusqlite::params![token],
            |r| Ok(User {
                id: r.get(0)?,
                username: r.get(1)?,
                role: r.get(2)?,
                email: r.get(3)?,
                is_active: r.get::<_, i64>(4)? != 0,
                created_at: String::new(),
            }),
        )
    })();
    match result {
        Ok(u) => api_json(u),
        Err(_) => api_err("unauthorized"),
    }
}

async fn reload_server(State(state): State<PanelState>) -> Json<ApiResponse<String>> {
    state.reload_vhosts();
    Json(ApiResponse { success: true, data: Some("reloaded".into()), error: None })
}

// ----------------------------------------------------------------------------
// Dependency self-check (see installer::deps)
// ----------------------------------------------------------------------------

/// Current OS/PHP dependency status, used by the dashboard banner.
async fn deps_report() -> Json<ApiResponse<crate::installer::deps::DepsReport>> {
    api_json(crate::installer::deps::check())
}

/// Repair missing dependencies from the offline bundles the installer
/// laid down. UI-dependent actions (re-running the component installer)
/// are refused here: the panel has no visible desktop in service mode.
async fn deps_repair() -> Json<ApiResponse<Vec<crate::installer::deps::RepairOutcome>>> {
    let report = crate::installer::deps::check();
    api_json(crate::installer::deps::repair(&report, false))
}

// ----------------------------------------------------------------------------
// Reverse proxy routes (GUI)
// ----------------------------------------------------------------------------

/// Mirror the enabled routes into the shared route file the `larva-php`
/// server watches (`config/proxy-routes`), so GUI edits reach the live
/// router within a couple of seconds without a service restart.
fn sync_proxy_routes(state: &PanelState) -> Result<(), String> {
    let routes = {
        let conn = state.db.inner.lock().unwrap();
        let mut stmt = conn
            .prepare("SELECT host, upstream FROM proxy_routes WHERE enabled = 1 ORDER BY created_at")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|e| e.to_string())?);
        }
        out
    };
    crate::proxy::write_routes_file(&routes)
}

async fn list_proxy_routes(
    State(state): State<PanelState>,
) -> Json<ApiResponse<Vec<ProxyRoute>>> {
    let result: Result<_, rusqlite::Error> = (move || {
        let conn = state.db.inner.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, host, upstream, enabled, created_at, updated_at FROM proxy_routes ORDER BY created_at",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(ProxyRoute {
                id: r.get(0)?,
                host: r.get(1)?,
                upstream: r.get(2)?,
                enabled: r.get::<_, i64>(3)? != 0,
                created_at: r.get(4)?,
                updated_at: r.get(5)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    })();
    match result {
        Ok(routes) => api_json(routes),
        Err(e) => api_err(&format!("list proxy routes: {}", e)),
    }
}

async fn create_proxy_route(
    State(state): State<PanelState>,
    Json(payload): Json<CreateProxyRoute>,
) -> Json<ApiResponse<ProxyRoute>> {
    let host = match crate::proxy::normalize_host(&payload.host) {
        Some(h) => h,
        None => {
            return api_err("invalid host: expected a domain like agents.example.com");
        }
    };
    let upstream = match crate::proxy::normalize_upstream(&payload.upstream) {
        Ok(u) => u,
        Err(e) => return api_err(&e),
    };
    let id = short_id();
    let now = now_iso();
    let enabled = payload.enabled.unwrap_or(true);
    let db = state.db.clone();
    let result: Result<ProxyRoute, String> = (move || {
        let conn = db.inner.lock().unwrap();
        let exists: bool = conn
            .query_row(
                "SELECT COUNT(*) FROM proxy_routes WHERE host = ?1",
                rusqlite::params![host],
                |r| r.get::<_, i64>(0),
            )
            .map_err(|e| e.to_string())?
            > 0;
        if exists {
            return Err(format!("a route for '{host}' already exists"));
        }
        conn.execute(
            "INSERT INTO proxy_routes (id, host, upstream, enabled, created_at, updated_at)
              VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            rusqlite::params![id, host, upstream, enabled as i64, now, now],
        )
        .map_err(|e| e.to_string())?;
        Ok(ProxyRoute {
            id,
            host,
            upstream,
            enabled,
            created_at: now.clone(),
            updated_at: now,
        })
    })();
    match result {
        Ok(route) => {
            if let Err(e) = sync_proxy_routes(&state) {
                tracing::warn!("proxy route saved but route file not updated: {}", e);
            }
            api_json(route)
        }
        Err(e) => api_err(&format!("create proxy route: {}", e)),
    }
}

async fn update_proxy_route(
    State(state): State<PanelState>,
    Path(id): Path<String>,
    Json(payload): Json<UpdateProxyRoute>,
) -> Json<ApiResponse<ProxyRoute>> {
    let new_host = match payload.host {
        Some(raw) => match crate::proxy::normalize_host(&raw) {
            Some(h) => Some(h),
            None => {
                return api_err("invalid host: expected a domain like agents.example.com");
            }
        },
        None => None,
    };
    let new_upstream = match payload.upstream {
        Some(raw) => match crate::proxy::normalize_upstream(&raw) {
            Ok(u) => Some(u),
            Err(e) => return api_err(&e),
        },
        None => None,
    };
    let now = now_iso();
    let db = state.db.clone();
    let result: Result<ProxyRoute, String> = (move || {
        let conn = db.inner.lock().unwrap();
        let current: ProxyRoute = conn
            .query_row(
                "SELECT id, host, upstream, enabled, created_at, updated_at FROM proxy_routes WHERE id = ?1",
                rusqlite::params![id],
                |r| {
                    Ok(ProxyRoute {
                        id: r.get(0)?,
                        host: r.get(1)?,
                        upstream: r.get(2)?,
                        enabled: r.get::<_, i64>(3)? != 0,
                        created_at: r.get(4)?,
                        updated_at: r.get(5)?,
                    })
                },
            )
            .map_err(|e| format!("proxy route not found: {}", e))?;
        let host = new_host.unwrap_or(current.host);
        let upstream = new_upstream.unwrap_or(current.upstream);
        let enabled = payload.enabled.unwrap_or(current.enabled);
        conn.execute(
            "UPDATE proxy_routes SET host = ?2, upstream = ?3, enabled = ?4, updated_at = ?5 WHERE id = ?1",
            rusqlite::params![id, host, upstream, enabled as i64, now],
        )
        .map_err(|e| e.to_string())?;
        Ok(ProxyRoute {
            id: current.id,
            host,
            upstream,
            enabled,
            created_at: current.created_at,
            updated_at: now,
        })
    })();
    match result {
        Ok(route) => {
            if let Err(e) = sync_proxy_routes(&state) {
                tracing::warn!("proxy route saved but route file not updated: {}", e);
            }
            api_json(route)
        }
        Err(e) => api_err(&format!("update proxy route: {}", e)),
    }
}

async fn delete_proxy_route(
    State(state): State<PanelState>,
    Path(id): Path<String>,
) -> Json<ApiResponse<String>> {
    let db = state.db.clone();
    let result: Result<usize, rusqlite::Error> = (move || {
        let conn = db.inner.lock().unwrap();
        conn.execute("DELETE FROM proxy_routes WHERE id = ?1", rusqlite::params![id])
    })();
    match result {
        Ok(0) => api_err("proxy route not found"),
        Ok(_) => {
            if let Err(e) = sync_proxy_routes(&state) {
                tracing::warn!("proxy route deleted but route file not updated: {}", e);
            }
            api_json("deleted".to_string())
        }
        Err(e) => api_err(&format!("delete proxy route: {}", e)),
    }
}

// ----------------------------------------------------------------------------
// Installer page (OS package catalog)
// ----------------------------------------------------------------------------

/// The service catalog the Installer page renders. Each entry carries
/// its live `installed` flag, which the SPA also uses to hide nav items
/// and third-party rows for components that are not present.
async fn installer_services() -> Json<ApiResponse<Vec<crate::installer::Service>>> {
    api_json(crate::installer::services::catalog())
}

async fn installer_install(Json(payload): Json<InstallerAction>) -> Json<ApiResponse<String>> {
    let svc = payload.service;
    if !crate::installer::services::catalog().iter().any(|s| s.id == svc) {
        return api_err(&format!("unknown service '{svc}'"));
    }
    if crate::modules::package_manager::package_name_for(&svc).is_none() {
        return api_err(&format!(
            "automatic install of '{svc}' is not available on this OS — install it manually; the panel will detect it once present"
        ));
    }
    // Package installs run external tools for minutes: keep them off the
    // async worker threads so the panel stays responsive.
    let id = svc.clone();
    match tokio::task::spawn_blocking(move || {
        crate::modules::package_manager::install_package(&id)
    })
    .await
    {
        Ok(Ok(())) => api_json(format!("{svc} installed")),
        Ok(Err(e)) => api_err(&e),
        Err(e) => api_err(&format!("install task failed: {}", e)),
    }
}

async fn installer_uninstall(Json(payload): Json<InstallerAction>) -> Json<ApiResponse<String>> {
    let svc = payload.service;
    if !crate::installer::services::catalog().iter().any(|s| s.id == svc) {
        return api_err(&format!("unknown service '{svc}'"));
    }
    if crate::modules::package_manager::package_name_for(&svc).is_none() {
        return api_err(&format!(
            "automatic uninstall of '{svc}' is not available on this OS"
        ));
    }
    let id = svc.clone();
    match tokio::task::spawn_blocking(move || {
        crate::modules::package_manager::uninstall_package(&id)
    })
    .await
    {
        Ok(Ok(())) => api_json(format!("{svc} uninstalled")),
        Ok(Err(e)) => api_err(&e),
        Err(e) => api_err(&format!("uninstall task failed: {}", e)),
    }
}

// ----------------------------------------------------------------------------
// Database & FTP accounts
// ----------------------------------------------------------------------------

/// Normalize/validate a MySQL host scope (`localhost`, `%`, hostname, IP).
fn valid_host_scope(raw: Option<&str>) -> Result<String, String> {
    let host = raw.map(str::trim).filter(|s| !s.is_empty()).unwrap_or("localhost");
    if host.len() > 255
        || !host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '%' | '-'))
    {
        return Err("invalid host: use localhost, %, or a hostname/IP".to_string());
    }
    Ok(host.to_string())
}

async fn mysql_list_accounts() -> Json<ApiResponse<Vec<DbAccount>>> {
    match crate::modules::thirdparty::list_mysql_users() {
        Ok(users) => api_json(
            users
                .into_iter()
                .map(|(username, host)| DbAccount {
                    username,
                    host: Some(host),
                    created_at: None,
                })
                .collect(),
        ),
        Err(e) => api_err(&format!("list MySQL accounts: {}", e)),
    }
}

async fn mysql_create_account(
    Json(payload): Json<CreateMysqlAccount>,
) -> Json<ApiResponse<DbAccount>> {
    let username = match crate::modules::accounts::validate_username(&payload.username) {
        Ok(u) => u,
        Err(e) => return api_err(&e),
    };
    let password = match crate::modules::accounts::validate_password(&payload.password) {
        Ok(p) => p,
        Err(e) => return api_err(&e),
    };
    let host = match valid_host_scope(payload.host.as_deref()) {
        Ok(h) => h,
        Err(e) => return api_err(&e),
    };
    let result: Result<(), String> = (|| {
        let exists = crate::modules::thirdparty::list_mysql_users()?
            .iter()
            .any(|(u, h)| *u == username && *h == host);
        if exists {
            return Err(format!("account '{}'@'{}' already exists", username, host));
        }
        // One database per account, fully privileged on it only.
        crate::modules::thirdparty::create_mysql_database(&username)?;
        crate::modules::thirdparty::create_mysql_user(&username, &host, &password, Some(&username))
    })();
    match result {
        Ok(()) => api_json(DbAccount {
            username,
            host: Some(host),
            created_at: None,
        }),
        Err(e) => api_err(&format!("create MySQL account: {}", e)),
    }
}

async fn mysql_delete_account(Path(username): Path<String>) -> Json<ApiResponse<String>> {
    let username = match crate::modules::accounts::validate_username(&username) {
        Ok(u) => u,
        Err(e) => return api_err(&e),
    };
    match crate::modules::thirdparty::drop_mysql_user(&username) {
        Ok(()) => api_json("deleted".to_string()),
        Err(e) => api_err(&format!("delete MySQL account: {}", e)),
    }
}

async fn pg_list_accounts() -> Json<ApiResponse<Vec<DbAccount>>> {
    match crate::modules::accounts::list_pg_users() {
        Ok(users) => api_json(
            users
                .into_iter()
                .map(|username| DbAccount {
                    username,
                    host: None,
                    created_at: None,
                })
                .collect(),
        ),
        Err(e) => api_err(&format!("list PostgreSQL accounts: {}", e)),
    }
}

async fn pg_create_account(Json(payload): Json<CreatePgAccount>) -> Json<ApiResponse<DbAccount>> {
    let username = match crate::modules::accounts::validate_username(&payload.username) {
        Ok(u) => u,
        Err(e) => return api_err(&e),
    };
    if let Err(e) = crate::modules::accounts::validate_password(&payload.password) {
        return api_err(&e);
    }
    match crate::modules::accounts::create_pg_user(&username, &payload.password) {
        Ok(()) => api_json(DbAccount {
            username,
            host: None,
            created_at: None,
        }),
        Err(e) => api_err(&format!("create PostgreSQL account: {}", e)),
    }
}

async fn pg_delete_account(Path(username): Path<String>) -> Json<ApiResponse<String>> {
    let username = match crate::modules::accounts::validate_username(&username) {
        Ok(u) => u,
        Err(e) => return api_err(&e),
    };
    match crate::modules::accounts::drop_pg_user(&username) {
        Ok(()) => api_json("deleted".to_string()),
        Err(e) => api_err(&format!("delete PostgreSQL account: {}", e)),
    }
}

async fn ftp_list_accounts(State(state): State<PanelState>) -> Json<ApiResponse<Vec<DbAccount>>> {
    let result: Result<Vec<DbAccount>, rusqlite::Error> = (move || {
        let conn = state.db.inner.lock().unwrap();
        let mut stmt = conn.prepare("SELECT username, created_at FROM ftp_accounts ORDER BY username")?;
        let rows = stmt.query_map([], |r| {
            Ok(DbAccount {
                username: r.get(0)?,
                host: None,
                created_at: Some(r.get(1)?),
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    })();
    match result {
        Ok(accounts) => api_json(accounts),
        Err(e) => api_err(&format!("list FTP accounts: {}", e)),
    }
}

async fn ftp_create_account(
    State(state): State<PanelState>,
    Json(payload): Json<CreateFtpAccount>,
) -> Json<ApiResponse<DbAccount>> {
    let username = match crate::modules::accounts::validate_username(&payload.username) {
        Ok(u) => u,
        Err(e) => return api_err(&e),
    };
    let password = match crate::modules::accounts::validate_password(&payload.password) {
        Ok(p) => p,
        Err(e) => return api_err(&e),
    };
    // System account first: never track an account we failed to create.
    if let Err(e) = crate::modules::accounts::create_ftp_user(&username, &password) {
        return api_err(&format!("create FTP account: {}", e));
    }
    let now = now_iso();
    let created = now.clone();
    let tracked_name = username.clone();
    let result: Result<(), rusqlite::Error> = (move || {
        let conn = state.db.inner.lock().unwrap();
        conn.execute(
            "INSERT INTO ftp_accounts (username, created_at) VALUES (?1, ?2)
             ON CONFLICT(username) DO UPDATE SET created_at = excluded.created_at",
            rusqlite::params![tracked_name, created],
        )?;
        Ok(())
    })();
    match result {
        Ok(()) => api_json(DbAccount {
            username,
            host: None,
            created_at: Some(now),
        }),
        Err(e) => api_err(&format!("track FTP account: {}", e)),
    }
}

async fn ftp_delete_account(
    State(state): State<PanelState>,
    Path(username): Path<String>,
) -> Json<ApiResponse<String>> {
    let username = match crate::modules::accounts::validate_username(&username) {
        Ok(u) => u,
        Err(e) => return api_err(&e),
    };
    // Only accounts the panel provisioned may be deleted — never an
    // arbitrary system user that happens to match the path.
    let tracked: bool = {
        let conn = state.db.inner.lock().unwrap();
        conn.query_row(
            "SELECT COUNT(*) FROM ftp_accounts WHERE username = ?1",
            rusqlite::params![username],
            |r| r.get::<_, i64>(0),
        )
        .map(|c| c > 0)
        .unwrap_or(false)
    };
    if !tracked {
        return api_err("unknown FTP account (only panel-created accounts can be deleted)");
    }
    if let Err(e) = crate::modules::accounts::delete_ftp_user(&username) {
        return api_err(&format!("delete FTP account: {}", e));
    }
    let result: Result<usize, rusqlite::Error> = (move || {
        let conn = state.db.inner.lock().unwrap();
        conn.execute("DELETE FROM ftp_accounts WHERE username = ?1", rusqlite::params![username])
    })();
    match result {
        Ok(_) => api_json("deleted".to_string()),
        Err(e) => api_err(&format!("delete FTP account: {}", e)),
    }
}

// ============================================================================
// SPA Fallback
// ============================================================================


async fn auth_middleware(
    State(state): State<PanelState>,
    req: Request<axum::body::Body>,
    next: middleware::Next,
) -> axum::response::Response {
    let state2 = state.clone();
    if req.method() == Method::OPTIONS {
        return next.run(req).await;
    }
    if req.uri().path() == "/api/auth/login" {
        return next.run(req).await;
    }
    let token = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|h| h.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .unwrap_or("");
    let valid = (move || {
        let conn = state.db.inner.lock().unwrap();
        conn.query_row(
            "SELECT 1 FROM sessions WHERE token = ?1 AND expires_at > datetime('now')",
            rusqlite::params![token],
            |_| Ok(()),
        )
        .is_ok()
    })();
    if !valid {
        return (StatusCode::UNAUTHORIZED, "unauthorized").into_response();
    }
    // Sliding session: refresh expiry on activity (15 min inactivity timeout)
    let _ = (move || {
        let conn = state2.db.inner.lock().unwrap();
        conn.execute("UPDATE sessions SET expires_at = ?1 WHERE token = ?2", rusqlite::params![(chrono::Utc::now() + chrono::Duration::minutes(15)).to_rfc3339(), token])?;
        Ok::<_, rusqlite::Error>(())
    })();
    next.run(req).await
}

async fn spa_fallback() -> axum::response::Response {
    use axum::response::IntoResponse;
    ([
        (header::CACHE_CONTROL, "no-store, no-cache, must-revalidate, max-age=0"),
        (header::PRAGMA, "no-cache"),
        (header::EXPIRES, "0"),
    ], Html(crate::html::panel_html())).into_response()
}

async fn list_module_menus(State(state): State<PanelState>) -> Json<Vec<serde_json::Value>> {
    let mut out = Vec::new();
    if let Some(mp) = &state.menu_provider {
        for (label, path) in mp.menus() {
            out.push(serde_json::json!({"label": label, "path": path}));
        }
    }
    Json(out)
}



async fn create_shorten_link(State(state): State<PanelState>, Json(body): Json<serde_json::Value>) -> StatusCode {
    let url = body.get("url").and_then(|v| v.as_str()).unwrap_or("").to_string();
    if url.is_empty() { return StatusCode::BAD_REQUEST; }
    let conn = state.db.inner.lock().unwrap();
    let _ = conn.execute_batch("CREATE TABLE IF NOT EXISTS shorten_links (code TEXT PRIMARY KEY, url TEXT NOT NULL, clicks INTEGER DEFAULT 0, created_at TEXT DEFAULT (datetime('now')))") ;
    // generate code
    let code = uuid::Uuid::new_v4().to_string().replace("-", "").chars().take(8).collect::<String>();
    let _ = conn.execute("INSERT INTO shorten_links (code, url) VALUES (?1, ?2)", rusqlite::params![code, url]);
    StatusCode::CREATED
}

async fn list_shorten_links(State(state): State<PanelState>) -> Json<Vec<serde_json::Value>> {
    let mut out = Vec::new();
    let conn = state.db.inner.lock().unwrap();
    let mut stmt = match conn.prepare("SELECT code, url, clicks, created_at FROM shorten_links ORDER BY created_at DESC") {
        Ok(s) => s,
        Err(_) => return Json(out),
    };
    let rows = stmt.query_map([], |r| {
        Ok(serde_json::json!({
            "code": r.get::<_, String>(0).unwrap_or_default(),
            "url": r.get::<_, String>(1).unwrap_or_default(),
            "clicks": r.get::<_, i64>(2).unwrap_or(0),
            "created_at": r.get::<_, String>(3).unwrap_or_default(),
        }))
    });
    if let Ok(rows) = rows {
        for row in rows.flatten() { out.push(row); }
    }
    Json(out)
}

async fn delete_shorten_link(State(state): State<PanelState>, Path(code): Path<String>) -> StatusCode {
    let conn = state.db.inner.lock().unwrap();
    let _ = conn.execute("DELETE FROM shorten_links WHERE code = ?1", rusqlite::params![code]);
    StatusCode::NO_CONTENT
}


async fn list_all_settings(State(state): State<PanelState>) -> Json<Vec<serde_json::Value>> {
    let mut out = Vec::new();
    let conn = state.db.inner.lock().unwrap();
    let _ = conn.execute_batch("CREATE TABLE IF NOT EXISTS module_settings (module TEXT NOT NULL, key TEXT NOT NULL, value TEXT, PRIMARY KEY(module,key))");
    let mut stmt = match conn.prepare("SELECT module, key, value FROM module_settings") { Ok(s)=>s, Err(_)=>return Json(out) };
    let rows = stmt.query_map([], |r| Ok(serde_json::json!({"module":r.get::<_,String>(0).unwrap_or_default(),"key":r.get::<_,String>(1).unwrap_or_default(),"value":r.get::<_,String>(2).unwrap_or_default()})));
    if let Ok(rows)=rows { for r in rows.flatten() { out.push(r); } }
    Json(out)
}

async fn save_setting(State(state): State<PanelState>, Json(body): Json<serde_json::Value>) -> StatusCode {
    let module = body.get("module").and_then(|v|v.as_str()).unwrap_or("core");
    let key = body.get("key").and_then(|v|v.as_str()).unwrap_or("");
    let value = body.get("value").and_then(|v|v.as_str()).unwrap_or("");
    if key.is_empty() { return StatusCode::BAD_REQUEST; }
    let conn = state.db.inner.lock().unwrap();
    let _ = conn.execute_batch("CREATE TABLE IF NOT EXISTS module_settings (module TEXT NOT NULL, key TEXT NOT NULL, value TEXT, PRIMARY KEY(module,key))");
    let _ = conn.execute("INSERT INTO module_settings (module,key,value) VALUES (?1,?2,?3) ON CONFLICT(module,key) DO UPDATE SET value=excluded.value", rusqlite::params![module,key,value]);
    StatusCode::NO_CONTENT
}

// ============================================================================
// Virtual Host Templates API
// ============================================================================

async fn list_vhost_templates(State(state): State<PanelState>) -> Json<ApiResponse<Vec<VHostTemplate>>> {
    let result: Result<_, rusqlite::Error> = (move || {
        let conn = state.db.inner.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, name, format, content, description, is_builtin, created_at, updated_at FROM vhost_templates ORDER BY name ASC"
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(VHostTemplate {
                id: r.get(0)?,
                name: r.get(1)?,
                format: r.get(2)?,
                content: r.get(3)?,
                description: r.get(4)?,
                is_builtin: r.get::<_, i64>(5)? != 0,
                created_at: r.get(6)?,
                updated_at: r.get(7)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows { out.push(row?); }
        Ok(out)
    })();
    match result {
        Ok(t) => api_json(t),
        Err(e) => api_err(&format!("list vhost templates: {}", e)),
    }
}

async fn get_vhost_template(
    State(state): State<PanelState>,
    Path(id): Path<String>,
) -> Json<ApiResponse<VHostTemplate>> {
    let result: Result<_, rusqlite::Error> = (move || {
        let conn = state.db.inner.lock().unwrap();
        conn.query_row(
            "SELECT id, name, format, content, description, is_builtin, created_at, updated_at FROM vhost_templates WHERE id = ?1",
            rusqlite::params![id],
            |r| Ok(VHostTemplate {
                id: r.get(0)?,
                name: r.get(1)?,
                format: r.get(2)?,
                content: r.get(3)?,
                description: r.get(4)?,
                is_builtin: r.get::<_, i64>(5)? != 0,
                created_at: r.get(6)?,
                updated_at: r.get(7)?,
            }),
        )
    })();
    match result {
        Ok(t) => api_json(t),
        Err(e) => api_err(&format!("vhost template not found: {}", e)),
    }
}

async fn create_vhost_template(
    State(state): State<PanelState>,
    Json(payload): Json<CreateVHostTemplate>,
) -> Json<ApiResponse<VHostTemplate>> {
    let id = short_id();
    let now = now_iso();
    let result: Result<_, rusqlite::Error> = (move || {
        let conn = state.db.inner.lock().unwrap();
        conn.execute(
            "INSERT INTO vhost_templates (id, name, format, content, description, is_builtin, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, 0, ?6, ?7)",
            rusqlite::params![
                id,
                payload.name,
                payload.format,
                payload.content,
                payload.description,
                now,
                now,
            ],
        )?;
        Ok(VHostTemplate {
            id,
            name: payload.name,
            format: payload.format,
            content: payload.content,
            description: payload.description,
            is_builtin: false,
            created_at: now.clone(),
            updated_at: now,
        })
    })();
    match result {
        Ok(t) => api_json(t),
        Err(e) => api_err(&format!("create vhost template: {}", e)),
    }
}

async fn update_vhost_template(
    State(state): State<PanelState>,
    Path(id): Path<String>,
    Json(payload): Json<UpdateVHostTemplate>,
) -> Json<ApiResponse<VHostTemplate>> {
    let db = state.db.clone();
    let result: Result<_, rusqlite::Error> = (move || {
        let conn = db.inner.lock().unwrap();
        let now = now_iso();
        let id_clone = id.clone();
        conn.execute(
            "UPDATE vhost_templates SET
                name = COALESCE(NULLIF(?1, ''), name),
                format = COALESCE(NULLIF(?2, ''), format),
                content = COALESCE(NULLIF(?3, ''), content),
                description = COALESCE(NULLIF(?4, ''), description),
                updated_at = ?5
              WHERE id = ?6",
            rusqlite::params![
                payload.name.clone().unwrap_or_default(),
                payload.format.clone().unwrap_or_default(),
                payload.content.clone().unwrap_or_default(),
                payload.description.clone().unwrap_or_default(),
                now,
                id_clone,
            ],
        )?;
        conn.query_row(
            "SELECT id, name, format, content, description, is_builtin, created_at, updated_at FROM vhost_templates WHERE id = ?1",
            rusqlite::params![id],
            |r| Ok(VHostTemplate {
                id: r.get(0)?,
                name: r.get(1)?,
                format: r.get(2)?,
                content: r.get(3)?,
                description: r.get(4)?,
                is_builtin: r.get::<_, i64>(5)? != 0,
                created_at: r.get(6)?,
                updated_at: r.get(7)?,
            }),
        )
    })();
    match result {
        Ok(t) => api_json(t),
        Err(e) => api_err(&format!("update vhost template: {}", e)),
    }
}

async fn delete_vhost_template(
    State(state): State<PanelState>,
    Path(id): Path<String>,
) -> Json<ApiResponse<()>> {
    let db = state.db.clone();
    let result: Result<_, rusqlite::Error> = (move || {
        let conn = db.inner.lock().unwrap();
        // Prevent deleting built-in templates.
        let builtin: i64 = conn.query_row(
            "SELECT is_builtin FROM vhost_templates WHERE id = ?1",
            rusqlite::params![id],
            |r| r.get(0),
        ).unwrap_or(0);
        if builtin != 0 {
            return Err(rusqlite::Error::InvalidColumnName("built-in template cannot be deleted".into()));
        }
        conn.execute("DELETE FROM vhost_templates WHERE id = ?1", rusqlite::params![id])?;
        Ok(())
    })();
    match result {
        Ok(()) => api_json(()),
        Err(e) => api_err(&format!("delete vhost template: {}", e)),
    }
}

// ============================================================================
// Third-Party Services API
// ============================================================================

async fn list_thirdparty(State(state): State<PanelState>) -> Json<ApiResponse<Vec<ThirdPartyService>>> {
    let result: Result<_, rusqlite::Error> = (move || {
        let conn = state.db.inner.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, name, type, version, install_path, config_path, port, status, is_managed, config_content, created_at, updated_at FROM thirdparty_services ORDER BY name ASC"
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(ThirdPartyService {
                id: r.get(0)?,
                name: r.get(1)?,
                r#type: r.get(2)?,
                version: r.get(3)?,
                install_path: r.get(4)?,
                config_path: r.get(5)?,
                port: r.get::<_, Option<i64>>(6)?.map(|v| v as u16),
                status: r.get(7)?,
                is_managed: r.get::<_, i64>(8)? != 0,
                config_content: r.get(9)?,
                created_at: r.get(10)?,
                updated_at: r.get(11)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows { out.push(row?); }
        Ok(out)
    })();
    match result {
        Ok(t) => api_json(t),
        Err(e) => api_err(&format!("list thirdparty: {}", e)),
    }
}

async fn get_thirdparty(
    State(state): State<PanelState>,
    Path(id): Path<String>,
) -> Json<ApiResponse<ThirdPartyService>> {
    let result: Result<_, rusqlite::Error> = (move || {
        let conn = state.db.inner.lock().unwrap();
        conn.query_row(
            "SELECT id, name, type, version, install_path, config_path, port, status, is_managed, config_content, created_at, updated_at FROM thirdparty_services WHERE id = ?1",
            rusqlite::params![id],
            |r| Ok(ThirdPartyService {
                id: r.get(0)?,
                name: r.get(1)?,
                r#type: r.get(2)?,
                version: r.get(3)?,
                install_path: r.get(4)?,
                config_path: r.get(5)?,
                port: r.get::<_, Option<i64>>(6)?.map(|v| v as u16),
                status: r.get(7)?,
                is_managed: r.get::<_, i64>(8)? != 0,
                config_content: r.get(9)?,
                created_at: r.get(10)?,
                updated_at: r.get(11)?,
            }),
        )
    })();
    match result {
        Ok(t) => api_json(t),
        Err(e) => api_err(&format!("thirdparty not found: {}", e)),
    }
}

async fn create_thirdparty(
    State(state): State<PanelState>,
    Json(payload): Json<CreateThirdPartyService>,
) -> Json<ApiResponse<ThirdPartyService>> {
    let r#type = payload.r#type.as_str();
    let name = &payload.name;
    let port = payload.port.unwrap_or(3306);
    let install_path = payload.install_path.as_deref().map(std::path::Path::new);

    // Provision via business logic (deep system integration).
    let service = match thirdparty::provision_service(r#type, name, payload.version.as_deref(), install_path, port) {
        Ok(s) => s,
        Err(e) => return api_err(&format!("provision failed: {}", e)),
    };

    // Persist to DB.
    let _now = now_iso();
    let db = state.db.clone();
    let service_clone = service.clone();
    let result: Result<_, rusqlite::Error> = (move || {
        let conn = db.inner.lock().unwrap();
        conn.execute(
            "INSERT INTO thirdparty_services (id, name, type, version, install_path, config_path, port, status, is_managed, config_content, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            rusqlite::params![
                service_clone.id,
                service_clone.name,
                service_clone.r#type,
                service_clone.version,
                service_clone.install_path,
                service_clone.config_path,
                service_clone.port.map(|v| v as i64),
                service_clone.status,
                service_clone.is_managed as i64,
                service_clone.config_content,
                service_clone.created_at,
                service_clone.updated_at,
            ],
        )?;
        Ok(())
    })();
    match result {
        Ok(_) => api_json(service),
        Err(e) => api_err(&format!("save thirdparty: {}", e)),
    }
}

async fn update_thirdparty(
    State(state): State<PanelState>,
    Path(id): Path<String>,
    Json(payload): Json<UpdateThirdPartyService>,
) -> Json<ApiResponse<ThirdPartyService>> {
    let db = state.db.clone();
    let result: Result<_, rusqlite::Error> = (move || {
        let conn = db.inner.lock().unwrap();
        let now = now_iso();
        let id_clone = id.clone();
        conn.execute(
            "UPDATE thirdparty_services SET
                name = COALESCE(NULLIF(?1, ''), name),
                version = COALESCE(NULLIF(?2, ''), version),
                install_path = COALESCE(NULLIF(?3, ''), install_path),
                config_path = COALESCE(NULLIF(?4, ''), config_path),
                port = COALESCE(?5, port),
                status = COALESCE(NULLIF(?6, ''), status),
                is_managed = COALESCE(?7, is_managed),
                config_content = COALESCE(NULLIF(?8, ''), config_content),
                updated_at = ?9
              WHERE id = ?10",
            rusqlite::params![
                payload.name.clone().unwrap_or_default(),
                payload.version.clone().unwrap_or_default(),
                payload.install_path.clone().unwrap_or_default(),
                payload.config_path.clone().unwrap_or_default(),
                payload.port.map(|v| v as i64),
                payload.status.clone().unwrap_or_default(),
                payload.is_managed.map(|v| v as i64),
                payload.config_content.clone().unwrap_or_default(),
                now,
                id_clone,
            ],
        )?;
        conn.query_row(
            "SELECT id, name, type, version, install_path, config_path, port, status, is_managed, config_content, created_at, updated_at FROM thirdparty_services WHERE id = ?1",
            rusqlite::params![id],
            |r| Ok(ThirdPartyService {
                id: r.get(0)?,
                name: r.get(1)?,
                r#type: r.get(2)?,
                version: r.get(3)?,
                install_path: r.get(4)?,
                config_path: r.get(5)?,
                port: r.get::<_, Option<i64>>(6)?.map(|v| v as u16),
                status: r.get(7)?,
                is_managed: r.get::<_, i64>(8)? != 0,
                config_content: r.get(9)?,
                created_at: r.get(10)?,
                updated_at: r.get(11)?,
            }),
        )
    })();
    match result {
        Ok(t) => api_json(t),
        Err(e) => api_err(&format!("update thirdparty: {}", e)),
    }
}

async fn delete_thirdparty(
    State(state): State<PanelState>,
    Path(id): Path<String>,
) -> Json<ApiResponse<()>> {
    let db = state.db.clone();
    let result: Result<_, rusqlite::Error> = (move || {
        let conn = db.inner.lock().unwrap();
        conn.execute("DELETE FROM thirdparty_services WHERE id = ?1", rusqlite::params![id])?;
        Ok(())
    })();
    match result {
        Ok(()) => api_json(()),
        Err(e) => api_err(&format!("delete thirdparty: {}", e)),
    }
}

async fn thirdparty_action(
    State(state): State<PanelState>,
    Path(id): Path<String>,
    Json(payload): Json<ThirdPartyAction>,
) -> Json<ApiResponse<String>> {
    let db = state.db.clone();
    let action_clone_inner = payload.action.clone();
    let action_clone_after = payload.action.clone();
    let result: Result<_, rusqlite::Error> = (move || {
        let conn = db.inner.lock().unwrap();
        let row = conn.query_row(
            "SELECT id, name, type, status, is_managed FROM thirdparty_services WHERE id = ?1",
            rusqlite::params![id],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, i64>(4)? != 0)),
        )?;
        let (svc_id, _name, r#type, _status, _managed) = row;
        let type_clone = r#type.clone();

        let action_result: Result<(), String> = (move || {
            match action_clone_inner.as_str() {
                "start" => thirdparty::start_mysql().map_err(|e| e.to_string()),
                "stop" => thirdparty::stop_mysql().map_err(|e| e.to_string()),
                "restart" => thirdparty::restart_mysql().map_err(|e| e.to_string()),
                "status" => {
                    let _st = thirdparty::get_service_status(&type_clone);
                    Ok(())
                }
                _ => Err(format!("Unknown action: {}", action_clone_inner)),
            }
        })();

        let new_status = if action_result.is_ok() {
            if r#type == "mysql" {
                thirdparty::mysql_status()
            } else {
                "running".to_string()
            }
        } else {
            "error".to_string()
        };

        let now = now_iso();
        conn.execute(
            "UPDATE thirdparty_services SET status = ?1, updated_at = ?2 WHERE id = ?3",
            rusqlite::params![new_status, now, svc_id],
        )?;
        action_result.map_err(|e| rusqlite::Error::InvalidColumnName(e.into()))
    })();

    match result {
        Ok(_) => api_json(format!("action {} executed", action_clone_after)),
        Err(e) => api_err(&format!("thirdparty action failed: {}", e)),
    }
}

async fn get_thirdparty_config(
    State(state): State<PanelState>,
    Path(id): Path<String>,
) -> Json<ApiResponse<serde_json::Value>> {
    let result: Result<_, rusqlite::Error> = (move || {
        let conn = state.db.inner.lock().unwrap();
        conn.query_row(
            "SELECT type, config_content FROM thirdparty_services WHERE id = ?1",
            rusqlite::params![id],
            |r| Ok(serde_json::json!({
                "type": r.get::<_, String>(0)?,
                "config_content": r.get::<_, Option<String>>(1)?.unwrap_or_default(),
            })),
        )
    })();
    match result {
        Ok(v) => api_json(v),
        Err(e) => api_err(&format!("get thirdparty config: {}", e)),
    }
}

async fn save_thirdparty_config(
    State(state): State<PanelState>,
    Path(id): Path<String>,
    Json(body): Json<serde_json::Value>,
) -> Json<ApiResponse<String>> {
    let config_content = body.get("config_content").and_then(|v| v.as_str()).unwrap_or("");
    let r#type = body.get("type").and_then(|v| v.as_str()).unwrap_or("");
    let now = now_iso();
    let db = state.db.clone();
    let result: Result<_, rusqlite::Error> = (move || {
        let conn = db.inner.lock().unwrap();
        conn.execute(
            "UPDATE thirdparty_services SET config_content = ?1, type = COALESCE(NULLIF(?2, ''), type), updated_at = ?3 WHERE id = ?4",
            rusqlite::params![config_content, r#type, now, id],
        )?;
        Ok(())
    })();
    match result {
        Ok(()) => api_json("config saved".to_string()),
        Err(e) => api_err(&format!("save thirdparty config: {}", e)),
    }
}

async fn list_components() -> axum::response::Json<ApiResponse<Vec<crate::modules::package_manager::Component>>> {
    api_json(crate::modules::package_manager::components())
}

async fn install_component_route(Path(key): Path<String>) -> axum::response::Json<ApiResponse<String>> {
    match crate::modules::package_manager::install_component(&key) {
        Ok(msg) => api_json(msg),
        Err(e) => api_err(&format!("install component {}: {}", key, e)),
    }
}
