//! MySQL helpers shared by the panel: client discovery and the SQL
//! operations behind the MySQL Accounts page.
//!
//! The retired Third-Party Services feature (service provisioning,
//! lifecycle, config generation) used to live here; installation is now
//! handled by the Installer page through the OS package manager.

use std::path::{Path, PathBuf};
use std::process::Command;

// ============================================================================
// OS detection (re-exported from package_manager for convenience)
// ============================================================================

pub use crate::modules::package_manager::{OsKind, detect_os};

// ============================================================================
// Client discovery
// ============================================================================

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
