//! Third-party service management (MySQL, phpMyAdmin, ...).
//!
//! Deep system integration: package install via LarvaPHP package manager,
//! service lifecycle, config file generation (my.ini / my.cnf, config.inc.php),
//! and panel-driven orchestration. No dependency on Laragon, XAMPP, or any
//! third-party stack — purely per-OS package management.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use crate::api::{
    ThirdPartyService,
};
use crate::modules::package_manager;

// ============================================================================
// OS detection (re-exported from package_manager for convenience)
// ============================================================================

pub use crate::modules::package_manager::{OsKind, detect_os};

// ============================================================================
// Config generation (deep syntax)
// ============================================================================

/// Generate MySQL `my.ini` (Windows) / `my.cnf` (Linux) config content.
pub fn generate_mysql_config(
    port: u16,
    datadir: &str,
    basedir: &str,
    socket: &str,
    log_error: &str,
    pid_file: &str,
) -> String {
    format!(
        r#"[mysqld]
# ============================================================================
# LarvaPHP-managed MySQL configuration
# ============================================================================

# Networking
port                           = {}
bind-address                   = 0.0.0.0
default-authentication-plugin  = mysql_native_password
skip-networking                = 0

# Character set
character-set-server           = utf8mb4
collation-server               = utf8mb4_unicode_ci
init-connect                   = 'SET NAMES utf8mb4'

# Paths
basedir                        = {}
datadir                        = {}
socket                         = {}
log-error                      = {}
pid-file                       = {}

# Performance
max_connections                = 500
max_allowed_packet             = 64M
table_open_cache               = 4000
sort_buffer_size               = 2M
read_buffer_size               = 2M
read_rnd_buffer_size           = 1M
myisam_sort_buffer_size        = 64M
thread_cache_size              = 100
query_cache_type               = 1
query_cache_size               = 16M
query_cache_limit              = 2M
tmp_table_size                 = 64M
max_heap_table_size            = 64M
slow_query_log                 = 1
slow_query_log_file            = {}/slow.log
long_query_time                = 2

# InnoDB
default_storage_engine         = InnoDB
innodb_buffer_pool_size        = 512M
innodb_log_file_size           = 256M
innodb_flush_log_at_trx_commit = 2
innodb_lock_wait_timeout       = 50
innodb_file_per_table          = 1

[client]
port                           = {}
default-character-set          = utf8mb4

[mysql]
default-character-set          = utf8mb4

[mysqld_safe]
log-error                      = {}
pid-file                       = {}
"#,
        port,
        basedir,
        datadir,
        socket,
        log_error,
        pid_file,
        datadir,
        port,
        log_error,
        pid_file
    )
}

/// Generate phpMyAdmin `config.inc.php` content.
pub fn generate_pma_config(
    _pma_dir: &str,
    mysql_host: &str,
    mysql_port: u16,
    blowfish_secret: &str,
) -> String {
    format!(
        r#"<?php
// ============================================================================
// LarvaPHP-managed phpMyAdmin configuration
// ============================================================================

$cfg['blowfish_secret'] = '{}';
$i = 0;
$i++;

$cfg['Servers'][$i]['auth_type']               = 'cookie';
$cfg['Servers'][$i]['host']                    = '{}';
$cfg['Servers'][$i]['port']                    = {};
$cfg['Servers'][$i]['connect_type']            = 'tcp';
$cfg['Servers'][$i]['compress']                = false;
$cfg['Servers'][$i]['AllowNoPassword']         = false;
$cfg['Servers'][$i]['AllowRoot']               = true;
$cfg['Servers'][$i]['OnlyDb']                  = '';
$cfg['Servers'][$i]['HideDb']                  = 'information_schema|mysql|performance_schema|sys';

$cfg['Servers'][$i]['pmadb']                   = 'phpmyadmin';
$cfg['Servers'][$i]['bookmarktable']           = 'pma__bookmark';
$cfg['Servers'][$i]['relation']                = 'pma__relation';
$cfg['Servers'][$i]['table_info']              = 'pma__table_info';
$cfg['Servers'][$i]['table_coords']            = 'pma__table_coords';
$cfg['Servers'][$i]['pdf_pages']               = 'pma__pdf_pages';
$cfg['Servers'][$i]['column_info']             = 'pma__column_info';
$cfg['Servers'][$i]['history']                 = 'pma__history';
$cfg['Servers'][$i]['table_uiprefs']           = 'pma__table_uiprefs';
$cfg['Servers'][$i]['tracking']                = 'pma__tracking';
$cfg['Servers'][$i]['userconfig']              = 'pma__userconfig';
$cfg['Servers'][$i]['recent']                  = 'pma__recent';
$cfg['Servers'][$i]['favorite']                = 'pma__favorite';
$cfg['Servers'][$i]['users']                   = 'pma__users';
$cfg['Servers'][$i]['usergroups']              = 'pma__usergroups';
$cfg['Servers'][$i]['navigationhiding']        = 'pma__navigationhiding';
$cfg['Servers'][$i]['savedsearches']           = 'pma__savedsearches';
$cfg['Servers'][$i]['central_columns']         = 'pma__central_columns';
$cfg['Servers'][$i]['designer_settings']       = 'pma__designer_settings';
$cfg['Servers'][$i]['export_templates']        = 'pma__export_templates';

$cfg['Servers'][$i]['AllowArbitraryServer']    = true;

$cfg['Servers'][$i]['SignonScript']            = '';
$cfg['Servers'][$i]['SignonSession']           = '';
$cfg['Servers'][$i]['SignonURL']               = '';
$cfg['Servers'][$i]['LogoutURL']               = '';

$cfg['Servers'][$i]['verbose']                 = 'MySQL (LarvaPHP)';

$cfg['DefaultLang']                            = 'en';
$cfg['DefaultConnectionCollation']             = 'utf8mb4_unicode_ci';
$cfg['ServerDefault']                          = 1;
$cfg['PmaAbsoluteUri']                         = '';
$cfg['UploadDir']                              = '';
$cfg['SaveDir']                                = '';
$cfg['blowfish_secret']                        = '{}';

/* End of configuration */
?>"#,
        blowfish_secret,
        mysql_host,
        mysql_port,
        blowfish_secret
    )
}

// ============================================================================
// Binary discovery (PATH + common locations, no Laragon hardcoding)
// ============================================================================

/// Find the mysqld binary path via PATH or common OS locations.
fn find_mysqld() -> Option<PathBuf> {
    // First check PATH
    if which::which("mysqld").ok().is_some() {
        return which::which("mysqld").ok();
    }
    let os = detect_os();
    match os {
        OsKind::Windows => {
            let candidates = [
                PathBuf::from(r"C:\Program Files\MySQL\MySQL Server 8.0\bin\mysqld.exe"),
                PathBuf::from(r"C:\Program Files\MySQL\MySQL Server 8.4\bin\mysqld.exe"),
                PathBuf::from(r"C:\Program Files\MySQL\MySQL Server 9.0\bin\mysqld.exe"),
            ];
            for c in &candidates {
                if c.is_file() {
                    return Some(c.clone());
                }
            }
            None
        }
        OsKind::Linux => {
            for c in ["/usr/sbin/mysqld", "/usr/bin/mysqld", "/usr/local/mysql/bin/mysqld"] {
                if Path::new(c).is_file() {
                    return Some(PathBuf::from(c));
                }
            }
            None
        }
        OsKind::Macos => {
            for c in ["/usr/local/mysql/bin/mysqld", "/opt/homebrew/bin/mysqld", "/usr/bin/mysqld"] {
                if Path::new(c).is_file() {
                    return Some(PathBuf::from(c));
                }
            }
            None
        }
        _ => None,
    }
}

/// Find the mysql client binary path via PATH or common OS locations.
pub(crate) fn find_mysql_client() -> Option<PathBuf> {
    // First check PATH
    if let Ok(p) = which::which("mysql") {
        return Some(p);
    }
    let os = detect_os();
    match os {
        OsKind::Windows => {
            let candidates = [
                PathBuf::from(r"C:\Program Files\MySQL\MySQL Server 8.0\bin\mysql.exe"),
                PathBuf::from(r"C:\Program Files\MySQL\MySQL Server 8.4\bin\mysql.exe"),
                PathBuf::from(r"C:\Program Files\MySQL\MySQL Server 9.0\bin\mysql.exe"),
            ];
            for c in &candidates {
                if c.is_file() {
                    return Some(c.clone());
                }
            }
            None
        }
        OsKind::Linux => {
            for c in ["/usr/bin/mysql", "/usr/local/bin/mysql"] {
                if Path::new(c).is_file() {
                    return Some(PathBuf::from(c));
                }
            }
            None
        }
        OsKind::Macos => {
            for c in ["/usr/local/mysql/bin/mysql", "/opt/homebrew/bin/mysql", "/usr/bin/mysql"] {
                if Path::new(c).is_file() {
                    return Some(PathBuf::from(c));
                }
            }
            None
        }
        _ => None,
    }
}

/// Check if mysqld process is running.
fn is_mysqld_running() -> bool {
    let os = detect_os();
    match os {
        OsKind::Windows => {
            let out = Command::new("tasklist")
                .args(["/FI", "IMAGENAME eq mysqld.exe"])
                .output();
            match out {
                Ok(o) => {
                    let s = String::from_utf8_lossy(&o.stdout);
                    s.contains("mysqld.exe")
                }
                Err(_) => false,
            }
        }
        OsKind::Linux | OsKind::Macos => {
            let out = Command::new("pgrep").args(["mysqld"]).output();
            match out {
                Ok(o) => !o.stdout.is_empty(),
                Err(_) => false,
            }
        }
        _ => false,
    }
}

// ============================================================================
// MySQL install / configure / lifecycle
// ============================================================================

/// Ensure MySQL is installed (detect existing or install via package manager).
pub fn ensure_mysql_installed(_version: &str) -> Result<String, String> {
    if let Some(mysqld) = find_mysqld() {
        return Ok(mysqld.to_string_lossy().to_string());
    }

    // Install via LarvaPHP package manager (per-OS)
    package_manager::ensure_installed("mysql")?;

    if let Some(p) = find_mysqld() {
        return Ok(p.to_string_lossy().to_string());
    }

    Err(format!(
        "MySQL not found and auto-install failed. Install MySQL manually and point the panel to its install path."
    ))
}

/// Write MySQL config file (my.ini / my.cnf).
pub fn write_mysql_config(
    config_path: &Path,
    port: u16,
    datadir: &str,
    basedir: &str,
    socket: &str,
    log_error: &str,
    pid_file: &str,
) -> Result<(), String> {
    let content = generate_mysql_config(port, datadir, basedir, socket, log_error, pid_file);
    if let Some(parent) = config_path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("create config dir failed: {}", e))?;
    }
    fs::write(config_path, &content)
        .map_err(|e| format!("write mysql config failed: {}", e))?;
    Ok(())
}

/// Initialize MySQL data directory (mysqld --initialize-insecure).
pub fn init_mysql_datadir(mysqld: &Path, datadir: &Path) -> Result<(), String> {
    if datadir.join("mysql").is_dir() && datadir.join("user").is_dir() {
        return Ok(()); // already initialized
    }
    fs::create_dir_all(datadir).map_err(|e| format!("create datadir failed: {}", e))?;
    let status = Command::new(mysqld)
        .args([
            "--initialize-insecure",
            &format!("--datadir={}", datadir.display()),
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| format!("mysqld --initialize failed: {}", e))?;
    if !status.success() {
        return Err("mysqld --initialize-insecure failed".to_string());
    }
    Ok(())
}

/// Start MySQL service.
pub fn start_mysql() -> Result<(), String> {
    let os = detect_os();
    match os {
        OsKind::Windows => {
            // Try net start first (service), then mysqld directly
            let s = Command::new("net").args(["start", "mysql"]).status();
            match s {
                Ok(st) if st.success() => return Ok(()),
                _ => {}
            }
            // Fallback: start mysqld directly
            if let Some(mysqld) = find_mysqld() {
                let datadir = find_mysqld()
                    .and_then(|p| p.parent().map(|pp| pp.join("..").join("data")))
                    .unwrap_or_else(|| PathBuf::from("data"));
                let _ = init_mysql_datadir(&mysqld, &datadir);
                let _ = Command::new(&mysqld)
                    .args([
                        "--defaults-file=my.ini",
                        &format!("--datadir={}", datadir.display()),
                    ])
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn();
                std::thread::sleep(Duration::from_secs(3));
                if is_mysqld_running() {
                    return Ok(());
                }
                return Err("MySQL failed to start".to_string());
            }
            Err("mysqld not found".to_string())
        }
        OsKind::Linux => {
            let s = Command::new("systemctl").args(["start", "mysql"]).status();
            match s {
                Ok(st) if st.success() => return Ok(()),
                _ => {}
            }
            let s = Command::new("service").args(["mysql", "start"]).status();
            match s {
                Ok(st) if st.success() => return Ok(()),
                _ => return Err("MySQL failed to start".to_string()),
            }
        }
        OsKind::Macos => {
            let s = Command::new("brew").args(["services", "start", "mysql"]).status();
            match s {
                Ok(st) if st.success() => return Ok(()),
                _ => {}
            }
            Err("MySQL failed to start".to_string())
        }
        _ => Err("Unsupported OS".to_string()),
    }
}

/// Stop MySQL service.
pub fn stop_mysql() -> Result<(), String> {
    let os = detect_os();
    match os {
        OsKind::Windows => {
            let s = Command::new("net").args(["stop", "mysql"]).status();
            match s {
                Ok(st) if st.success() => return Ok(()),
                _ => {}
            }
            // Fallback: taskkill
            let s = Command::new("taskkill")
                .args(["/F", "/IM", "mysqld.exe"])
                .status();
            match s {
                Ok(st) if st.success() => return Ok(()),
                _ => return Err("MySQL failed to stop".to_string()),
            }
        }
        OsKind::Linux => {
            let s = Command::new("systemctl").args(["stop", "mysql"]).status();
            match s {
                Ok(st) if st.success() => return Ok(()),
                _ => {}
            }
            let s = Command::new("service").args(["mysql", "stop"]).status();
            match s {
                Ok(st) if st.success() => return Ok(()),
                _ => return Err("MySQL failed to stop".to_string()),
            }
        }
        OsKind::Macos => {
            let s = Command::new("brew").args(["services", "stop", "mysql"]).status();
            match s {
                Ok(st) if st.success() => return Ok(()),
                _ => return Err("MySQL failed to stop".to_string()),
            }
        }
        _ => Err("Unsupported OS".to_string()),
    }
}

/// Restart MySQL service.
pub fn restart_mysql() -> Result<(), String> {
    stop_mysql()?;
    std::thread::sleep(Duration::from_secs(2));
    start_mysql()
}

/// Get MySQL status string.
pub fn mysql_status() -> String {
    if is_mysqld_running() {
        "running".to_string()
    } else {
        "stopped".to_string()
    }
}

// ============================================================================
// phpMyAdmin install / configure
// ============================================================================

/// Install phpMyAdmin via the LarvaPHP package manager.
pub fn install_phpmyadmin(dest_dir: &Path) -> Result<(), String> {
    fs::create_dir_all(dest_dir).map_err(|e| format!("create pma dir failed: {}", e))?;

    // If already has index.php, consider installed
    if dest_dir.join("index.php").is_file() {
        return Ok(());
    }

    // Install via LarvaPHP package manager (per-OS)
    package_manager::ensure_installed("phpmyadmin")?;

    if dest_dir.join("index.php").is_file() {
        return Ok(());
    }

    Err(format!(
        "phpMyAdmin installed via package manager but index.php not found at {}",
        dest_dir.display()
    ))
}

/// Write phpMyAdmin config.inc.php.
pub fn write_pma_config(
    config_path: &Path,
    mysql_host: &str,
    mysql_port: u16,
    blowfish_secret: &str,
) -> Result<(), String> {
    if let Some(parent) = config_path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("create pma config dir failed: {}", e))?;
    }
    let content = generate_pma_config(".", mysql_host, mysql_port, blowfish_secret);
    fs::write(config_path, &content)
        .map_err(|e| format!("write pma config failed: {}", e))?;
    Ok(())
}

// ============================================================================
// High-level orchestration
// ============================================================================

/// Provision a third-party service (install + configure + start).
pub fn provision_service(
    r#type: &str,
    name: &str,
    version: Option<&str>,
    install_path: Option<&Path>,
    port: u16,
) -> Result<ThirdPartyService, String> {
    match r#type {
        "mysql" => {
            let mysqld = ensure_mysql_installed(version.unwrap_or("8.0"))?;
            let basedir = install_path
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_else(|| {
                    PathBuf::from(&mysqld)
                        .parent()
                        .and_then(|p| p.parent())
                        .map(|p| p.to_string_lossy().to_string())
                        .unwrap_or_default()
                });
            let datadir = install_path
                .map(|p| p.join("data"))
                .unwrap_or_else(|| PathBuf::from(&basedir).join("data"));
            let socket = if detect_os() == OsKind::Windows {
                format!("{}/mysql.sock", datadir.display())
            } else {
                "/var/run/mysqld/mysqld.sock".to_string()
            };
            let log_error = format!("{}/error.log", datadir.display());
            let pid_file = format!("{}/mysql.pid", datadir.display());

            // Write config
            let config_path = install_path
                .map(|p| p.join("my.ini"))
                .unwrap_or_else(|| PathBuf::from("my.ini"));
            write_mysql_config(
                &config_path,
                port,
                &datadir.to_string_lossy(),
                &basedir,
                &socket,
                &log_error,
                &pid_file,
            )?;

            // Init datadir
            let mysqld_path = PathBuf::from(&mysqld);
            let _ = init_mysql_datadir(&mysqld_path, &datadir);

            // Start
            start_mysql()?;

            let status = mysql_status();
            Ok(ThirdPartyService {
                id: uuid::Uuid::new_v4().to_string(),
                name: name.to_string(),
                r#type: r#type.to_string(),
                version: version.map(|s| s.to_string()),
                install_path: Some(basedir.clone()),
                config_path: Some(config_path.to_string_lossy().to_string()),
                port: Some(port),
                status,
                is_managed: true,
                config_content: Some(generate_mysql_config(
                    port,
                    &datadir.to_string_lossy(),
                    &basedir,
                    &socket,
                    &log_error,
                    &pid_file,
                )),
                created_at: chrono::Utc::now().to_rfc3339(),
                updated_at: chrono::Utc::now().to_rfc3339(),
            })
        }
        "phpmyadmin" => {
            let pma_dir = install_path
                .map(|p| p.to_path_buf())
                .unwrap_or_else(|| PathBuf::from("phpmyadmin"));
            install_phpmyadmin(&pma_dir)?;

            let config_path = pma_dir.join("config.inc.php");
            let blowfish_secret = uuid::Uuid::new_v4().to_string().replace("-", "");
            write_pma_config(&config_path, "127.0.0.1", port, &blowfish_secret)?;

            Ok(ThirdPartyService {
                id: uuid::Uuid::new_v4().to_string(),
                name: name.to_string(),
                r#type: r#type.to_string(),
                version: Some("latest".to_string()),
                install_path: Some(pma_dir.to_string_lossy().to_string()),
                config_path: Some(config_path.to_string_lossy().to_string()),
                port: Some(port),
                status: "installed".to_string(),
                is_managed: true,
                config_content: Some(generate_pma_config(
                    pma_dir.to_str().unwrap_or("."),
                    "127.0.0.1",
                    port,
                    &blowfish_secret,
                )),
                created_at: chrono::Utc::now().to_rfc3339(),
                updated_at: chrono::Utc::now().to_rfc3339(),
            })
        }
        _ => Err(format!("Unsupported third-party type: {}", r#type)),
    }
}

/// Get status of a third-party service by type.
pub fn get_service_status(r#type: &str) -> String {
    match r#type {
        "mysql" => mysql_status(),
        _ => "unknown".to_string(),
    }
}

// ============================================================================
// SQL helpers
// ============================================================================

/// Escape a value for a single-quoted MySQL string literal: backslash is
/// an escape character in MySQL strings, and quotes are doubled.
fn escape_sql_string(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\'', "''")
}

/// Run a raw SQL statement against MySQL (requires mysql client).
pub fn run_mysql_sql(sql: &str) -> Result<String, String> {
    let client = match find_mysql_client() {
        Some(c) => c,
        None => return Err("mysql client not found".to_string()),
    };
    let mut cmd = Command::new(&client);
    cmd.args(["-u", "root", "-e", sql]);
    let out = cmd.output().map_err(|e| format!("mysql exec failed: {}", e))?;
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    if out.status.success() {
        Ok(stdout)
    } else {
        Err(format!("mysql error: {}", stderr))
    }
}

/// List MySQL accounts as `(user, host)` pairs from `mysql.user`.
/// Runs the client in batch mode (`-N -B`) so the output is plain TSV
/// without a header row or column formatting.
pub fn list_mysql_users() -> Result<Vec<(String, String)>, String> {
    let client = find_mysql_client().ok_or_else(|| "mysql client not found".to_string())?;
    let out = Command::new(&client)
        .args([
            "-u",
            "root",
            "-N",
            "-B",
            "-e",
            "SELECT user, host FROM mysql.user ORDER BY user, host",
        ])
        .output()
        .map_err(|e| format!("mysql exec failed: {}", e))?;
    if !out.status.success() {
        return Err(format!(
            "mysql error: {}",
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|l| !l.trim().is_empty())
        .filter_map(|l| {
            let mut fields = l.split('\t');
            let user = fields.next()?.to_string();
            let host = fields.next().unwrap_or("%").to_string();
            Some((user, host))
        })
        .collect())
}

/// Drop a MySQL account from every host scope it exists under.
pub fn drop_mysql_user(user: &str) -> Result<(), String> {
    let hosts: Vec<String> = list_mysql_users()?
        .into_iter()
        .filter(|(u, _)| u == user)
        .map(|(_, h)| h)
        .collect();
    if hosts.is_empty() {
        return Err(format!("account '{user}' not found"));
    }
    for host in hosts {
        run_mysql_sql(&format!("DROP USER IF EXISTS '{}'@'{}';", user, host))?;
    }
    Ok(())
}

/// Create a MySQL database.
pub fn create_mysql_database(db_name: &str) -> Result<(), String> {
    run_mysql_sql(&format!("CREATE DATABASE IF NOT EXISTS `{}` CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci;", db_name))?;
    Ok(())
}

/// Create a MySQL user and grant privileges.
pub fn create_mysql_user(user: &str, host: &str, password: &str, db: Option<&str>) -> Result<(), String> {
    run_mysql_sql(&format!(
        "CREATE USER IF NOT EXISTS '{}'@'{}' IDENTIFIED BY '{}';",
        user, host, escape_sql_string(password)
    ))?;
    if let Some(database) = db {
        run_mysql_sql(&format!(
            "GRANT ALL PRIVILEGES ON `{}`.* TO '{}'@'{}'; FLUSH PRIVILEGES;",
            database, user, host
        ))?;
    }
    Ok(())
}
