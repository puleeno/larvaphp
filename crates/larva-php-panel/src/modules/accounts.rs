//! Account provisioning for the MySQL / PostgreSQL / FTP pages.
//!
//! Input validation lives here so every accounts endpoint rejects the
//! same names, and the system-level calls (psql, `net user`, `useradd`)
//! are kept in one place. The panel only ever touches accounts it can
//! name safely: identifiers are restricted to a conservative charset
//! before they reach SQL or a command line.

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use crate::modules::package_manager::{detect_os, OsKind};

// ============================================================================
// Validation (shared by all accounts endpoints)
// ============================================================================

/// Validate an account name: 1-32 chars of letters, digits, `_`, `.`,
/// `-`, starting with a letter, digit or `_`. This charset is safe for
/// MySQL/PostgreSQL identifiers (quoted where needed) and for Windows
/// / Linux account names, and it keeps user input out of shell/SQL
/// structure entirely.
pub fn validate_username(raw: &str) -> Result<String, String> {
    let u = raw.trim();
    if u.is_empty() || u.len() > 32 {
        return Err("username must be 1-32 characters".to_string());
    }
    let first_ok = u
        .chars()
        .next()
        .map(|c| c.is_ascii_alphanumeric() || c == '_')
        .unwrap_or(false);
    if !first_ok {
        return Err("username must start with a letter, digit or '_'".to_string());
    }
    if !u
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.' || c == '-')
    {
        return Err(
            "username may only contain letters, digits, '_', '.' and '-'".to_string(),
        );
    }
    Ok(u.to_string())
}

/// Validate a password: 6-127 characters (Windows local accounts cap
/// at 127; most DB servers cap well above that).
pub fn validate_password(raw: &str) -> Result<String, String> {
    if raw.len() < 6 {
        return Err("password must be at least 6 characters".to_string());
    }
    if raw.len() > 127 {
        return Err("password must be at most 127 characters".to_string());
    }
    Ok(raw.to_string())
}

/// Escape a value for a single-quoted SQL literal. PostgreSQL treats
/// backslashes literally (standard_conforming_strings), so only quotes
/// need doubling.
fn escape_pg_literal(s: &str) -> String {
    s.replace('\'', "''")
}

// ============================================================================
// PostgreSQL (via psql as the `postgres` superuser)
// ============================================================================

/// Find the psql client: PATH first, then the common install locations
/// per OS.
pub(crate) fn find_psql() -> Option<PathBuf> {
    if let Ok(p) = which::which("psql") {
        return Some(p);
    }
    match detect_os() {
        OsKind::Windows => {
            // Default layout of the EDB installer: <root>\<ver>\bin\psql.exe
            for root in [
                r"C:\Program Files\PostgreSQL",
                r"C:\Program Files (x86)\PostgreSQL",
            ] {
                let Ok(dir) = std::fs::read_dir(root) else {
                    continue;
                };
                let mut versions: Vec<PathBuf> = dir
                    .flatten()
                    .map(|e| e.path())
                    .filter(|p| p.is_dir())
                    .collect();
                versions.sort();
                versions.reverse(); // try 17 before 14
                for v in versions {
                    let candidate = v.join("bin").join("psql.exe");
                    if candidate.is_file() {
                        return Some(candidate);
                    }
                }
            }
            None
        }
        OsKind::Linux => ["/usr/bin/psql", "/usr/local/bin/psql"]
            .iter()
            .map(PathBuf::from)
            .find(|p| p.is_file()),
        OsKind::Macos => [
            "/opt/homebrew/opt/postgresql/bin/psql",
            "/usr/local/opt/postgresql/bin/psql",
            "/usr/local/bin/psql",
        ]
        .iter()
        .map(PathBuf::from)
        .find(|p| p.is_file()),
        _ => None,
    }
}

/// Run one SQL statement through psql as `postgres` in the `postgres`
/// database, returning raw (unformatted, no header) output.
pub fn run_psql(sql: &str) -> Result<String, String> {
    let psql = find_psql().ok_or_else(|| {
        "psql client not found — install PostgreSQL from the Installer page first".to_string()
    })?;
    let out = Command::new(&psql)
        .args([
            "-U",
            "postgres",
            "-d",
            "postgres",
            "-v",
            "ON_ERROR_STOP=1",
            "-t",
            "-A",
            "-F",
            "\t",
            "-c",
            sql,
        ])
        .output()
        .map_err(|e| format!("psql exec failed: {}", e))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).to_string())
    } else {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
        Err(if stderr.is_empty() { stdout } else { stderr })
    }
}

/// List PostgreSQL login roles.
pub fn list_pg_users() -> Result<Vec<String>, String> {
    let out = run_psql("SELECT usename FROM pg_user ORDER BY usename")?;
    Ok(out
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(String::from)
        .collect())
}

/// Create a PostgreSQL login role plus a database of the same name
/// (mirroring the MySQL page's one-database-per-account convention).
pub fn create_pg_user(username: &str, password: &str) -> Result<(), String> {
    let u = validate_username(username)?;
    let p = validate_password(password)?;

    let exists = run_psql(&format!("SELECT 1 FROM pg_roles WHERE rolname = '{}'", u))?;
    if !exists.trim().is_empty() {
        return Err(format!("account '{u}' already exists"));
    }

    run_psql(&format!(
        "CREATE ROLE \"{u}\" WITH LOGIN PASSWORD '{}'",
        escape_pg_literal(&p)
    ))?;

    let db_exists = run_psql(&format!("SELECT 1 FROM pg_database WHERE datname = '{u}'"))?;
    if db_exists.trim().is_empty() {
        run_psql(&format!("CREATE DATABASE \"{u}\""))?;
    }
    // Best effort: older PostgreSQL versions grant connect by default.
    let _ = run_psql(&format!(
        "GRANT ALL PRIVILEGES ON DATABASE \"{u}\" TO \"{u}\""
    ));
    Ok(())
}

/// Drop a PostgreSQL login role plus the panel-created database that
/// carries its name (created by [`create_pg_user`]). PostgreSQL refuses
/// to drop a role that still owns objects, so the same-named database
/// goes first; anything else the role owns is left alone and surfaces
/// as psql's own error.
pub fn drop_pg_user(username: &str) -> Result<(), String> {
    let u = validate_username(username)?;
    let exists = run_psql(&format!("SELECT 1 FROM pg_roles WHERE rolname = '{}'", u))?;
    if exists.trim().is_empty() {
        return Err(format!("account '{u}' not found"));
    }
    // Only the database this panel created for the account (same name).
    let db_exists = run_psql(&format!("SELECT 1 FROM pg_database WHERE datname = '{u}'"))?;
    if !db_exists.trim().is_empty() {
        run_psql(&format!("DROP DATABASE IF EXISTS \"{u}\""))?;
    }
    run_psql(&format!("DROP ROLE IF EXISTS \"{u}\""))?;
    Ok(())
}

// ============================================================================
// FTP accounts (system users an FTP server can authenticate against)
// ============================================================================

/// Create the system user an FTP server (IIS FTP, vsftpd, ...) can
/// authenticate against. On Windows this is a local account created
/// with `net user`; on Linux a regular account with a home directory.
pub fn create_ftp_user(username: &str, password: &str) -> Result<(), String> {
    let u = validate_username(username)?;
    let p = validate_password(password)?;
    match detect_os() {
        OsKind::Windows => {
            // `net user` prints its errors on stdout, not stderr.
            let out = Command::new("net")
                .args(["user", &u, &p, "/add"])
                .output()
                .map_err(|e| format!("net user failed: {}", e))?;
            if out.status.success() {
                Ok(())
            } else {
                let msg = format!(
                    "{}{}",
                    String::from_utf8_lossy(&out.stdout),
                    String::from_utf8_lossy(&out.stderr)
                );
                Err(format!("net user: {}", msg.trim()))
            }
        }
        OsKind::Linux => {
            let status = Command::new("useradd")
                .args(["-m", "-s", "/bin/bash", &u])
                .status()
                .map_err(|e| format!("useradd failed: {}", e))?;
            if !status.success() {
                return Err(format!("useradd: account '{u}' could not be created"));
            }
            // Set the password through chpasswd (plaintext over stdin,
            // no shell involved).
            let mut child = Command::new("chpasswd")
                .stdin(Stdio::piped())
                .spawn()
                .map_err(|e| format!("chpasswd failed: {}", e))?;
            child
                .stdin
                .take()
                .ok_or_else(|| "chpasswd stdin unavailable".to_string())?
                .write_all(format!("{u}:{p}\n").as_bytes())
                .map_err(|e| format!("chpasswd write failed: {}", e))?;
            let status = child
                .wait()
                .map_err(|e| format!("chpasswd wait failed: {}", e))?;
            if status.success() {
                Ok(())
            } else {
                Err("chpasswd: could not set the password".to_string())
            }
        }
        OsKind::Macos => Err("creating FTP accounts is not supported on macOS yet".to_string()),
        OsKind::Unknown => Err("unsupported OS".to_string()),
    }
}

/// Delete a system user created by [`create_ftp_user`].
pub fn delete_ftp_user(username: &str) -> Result<(), String> {
    let u = validate_username(username)?;
    match detect_os() {
        OsKind::Windows => {
            let out = Command::new("net")
                .args(["user", &u, "/delete"])
                .output()
                .map_err(|e| format!("net user failed: {}", e))?;
            if out.status.success() {
                Ok(())
            } else {
                let msg = format!(
                    "{}{}",
                    String::from_utf8_lossy(&out.stdout),
                    String::from_utf8_lossy(&out.stderr)
                );
                Err(format!("net user: {}", msg.trim()))
            }
        }
        OsKind::Linux => {
            let status = Command::new("userdel")
                .args(["-r", &u])
                .status()
                .map_err(|e| format!("userdel failed: {}", e))?;
            if status.success() {
                Ok(())
            } else {
                Err(format!("userdel: account '{u}' could not be removed"))
            }
        }
        OsKind::Macos => Err("deleting FTP accounts is not supported on macOS yet".to_string()),
        OsKind::Unknown => Err("unsupported OS".to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn username_accepts_safe_names() {
        assert_eq!(validate_username("alice").unwrap(), "alice");
        assert_eq!(validate_username(" bob_01 ").unwrap(), "bob_01");
        assert_eq!(validate_username("site-1.example").unwrap(), "site-1.example");
    }

    #[test]
    fn username_rejects_injection_shapes() {
        assert!(validate_username("").is_err());
        assert!(validate_username("   ").is_err());
        assert!(validate_username("a; DROP TABLE x").is_err());
        assert!(validate_username("root' OR '1'='1").is_err());
        assert!(validate_username("-leading").is_err());
        assert!(validate_username(&"x".repeat(33)).is_err());
        assert!(validate_username("user name").is_err());
    }

    #[test]
    fn password_length_bounds() {
        assert!(validate_password("12345").is_err()); // < 6
        assert_eq!(validate_password("123456").unwrap(), "123456");
        assert_eq!(validate_password(&"p".repeat(127)).unwrap(), "p".repeat(127));
        assert!(validate_password(&"p".repeat(128)).is_err()); // > 127
    }

    #[test]
    fn pg_literal_doubles_quotes_only() {
        assert_eq!(escape_pg_literal("plain"), "plain");
        assert_eq!(escape_pg_literal("it's"), "it''s");
        // PostgreSQL standard strings keep backslashes literally.
        assert_eq!(escape_pg_literal(r"a\b'c"), r"a\b''c");
    }
}
