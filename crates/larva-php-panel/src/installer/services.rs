//! Service catalog: known third-party services/apps the panel can manage.

use std::path::Path;
use std::process::Command;

use crate::installer::{OsKind, Service};

pub fn catalog() -> Vec<Service> {
    let pkgs: &[(&str, &str, &str, &str)] = &[
        ("php", "PHP", "PHP runtime", "php"),
        ("mysql", "MySQL", "MySQL database server", "mysql"),
        ("postgresql", "PostgreSQL", "PostgreSQL database server", "psql"),
        ("ssh", "OpenSSH", "SSH client/server", "ssh"),
        ("ftp", "vsftpd", "FTP server", "ftp"),
        ("curl", "curl", "HTTP client utility", "curl"),
        ("git", "Git", "Version control", "git"),
        ("nginx", "Nginx", "Web server (optional)", "nginx"),
    ];
    pkgs
        .iter()
        .map(|(id, name, desc, bin)| Service {
            id: id.to_string(),
            name: name.to_string(),
            description: desc.to_string(),
            installed: is_installed(id, bin),
            version: None,
            install_cmd: format!("{}", id),
        })
        .collect()
}

/// Presence check for a catalog entry.
///
/// A bare PATH lookup is not enough for the entries the SPA uses to hide
/// nav items and third-party rows:
/// - `mysql` usually lives in `Program Files` without being on PATH;
/// - `psql` sits under a versioned directory on Windows;
/// - Windows ships an FTP *client* (`ftp.exe`), which would otherwise be
///   mistaken for an FTP server and keep the FTP page visible forever.
fn is_installed(id: &str, bin: &str) -> bool {
    match id {
        "mysql" => crate::modules::thirdparty::find_mysql_client().is_some(),
        "postgresql" => crate::modules::accounts::find_psql().is_some(),
        "ftp" => ftp_server_present(),
        _ => which::which(bin).is_ok(),
    }
}

/// True when an actual FTP server is present (vsftpd/proftpd on Unix,
/// the IIS FTP service or FileZilla Server on Windows).
fn ftp_server_present() -> bool {
    if which::which("vsftpd").is_ok() || which::which("proftpd").is_ok() {
        return true;
    }
    match OsKind::detect() {
        OsKind::Windows => {
            let iis_ftp = Command::new("sc")
                .args(["query", "ftpsvc"])
                .output()
                .map(|o| o.status.success())
                .unwrap_or(false);
            let filezilla = [
                r"C:\Program Files\FileZilla Server\FileZilla Server.exe",
                r"C:\Program Files (x86)\FileZilla Server\FileZilla Server.exe",
            ]
            .iter()
            .any(|p| Path::new(p).is_file());
            iis_ftp || filezilla
        }
        _ => false,
    }
}
