//! LarvaPHP package manager - per-OS package installation for third-party services.
//!
//! Detects the host OS and available package manager, then installs packages
//! using the appropriate backend with per-OS package name mappings.
//! No dependency on Laragon, XAMPP, or any third-party stack.

use std::process::{Command, Stdio};

// ============================================================================
// OS detection
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum OsKind {
    Windows,
    Linux,
    Macos,
    Unknown,
}

pub fn detect_os() -> OsKind {
    if cfg!(windows) {
        OsKind::Windows
    } else if cfg!(target_os = "linux") {
        OsKind::Linux
    } else if cfg!(target_os = "macos") {
        OsKind::Macos
    } else {
        OsKind::Unknown
    }
}

// ============================================================================
// Package manager detection
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PkgManager {
    Choco,
    Winget,
    Apt,
    AptGet,
    Yum,
    Dnf,
    Pacman,
    Apk,
    Brew,
    None,
}

pub fn detect_pkg_manager() -> PkgManager {
    let os = detect_os();
    match os {
        OsKind::Windows => {
            if command_exists("choco") {
                return PkgManager::Choco;
            }
            if command_exists("winget") {
                return PkgManager::Winget;
            }
            PkgManager::None
        }
        OsKind::Linux => {
            if command_exists("apt-get") {
                return PkgManager::AptGet;
            }
            if command_exists("apt") {
                return PkgManager::Apt;
            }
            if command_exists("dnf") {
                return PkgManager::Dnf;
            }
            if command_exists("yum") {
                return PkgManager::Yum;
            }
            if command_exists("pacman") {
                return PkgManager::Pacman;
            }
            if command_exists("apk") {
                return PkgManager::Apk;
            }
            PkgManager::None
        }
        OsKind::Macos => {
            if command_exists("brew") {
                return PkgManager::Brew;
            }
            PkgManager::None
        }
        OsKind::Unknown => PkgManager::None,
    }
}

fn command_exists(cmd: &str) -> bool {
    Command::new(cmd).arg("--version").output().is_ok()
}

// ============================================================================
// Package name mapping per OS / package manager
// ============================================================================

/// Returns the package name(s) to install for a given software on the current OS.
pub fn package_name_for(software: &str) -> Option<&'static str> {
    let os = detect_os();
    match os {
        OsKind::Windows => match software {
            "mysql" => Some("mysql"),
            "phpmyadmin" => Some("phpmyadmin"),
            "php" => Some("php"),
            "nginx" => Some("nginx"),
            "redis" => Some("redis"),
            "nodejs" => Some("nodejs"),
            "python" => Some("python"),
            "git" => Some("git"),
            "curl" => Some("curl"),
            "unzip" => Some("unzip"),
            _ => None,
        },
        OsKind::Linux => match software {
            "mysql" => Some("mysql-server"),
            "phpmyadmin" => Some("phpmyadmin"),
            "php" => Some("php"),
            "nginx" => Some("nginx"),
            "redis" => Some("redis"),
            "nodejs" => Some("nodejs"),
            "python" => Some("python3"),
            "git" => Some("git"),
            "curl" => Some("curl"),
            "unzip" => Some("unzip"),
            _ => None,
        },
        OsKind::Macos => match software {
            "mysql" => Some("mysql"),
            "phpmyadmin" => Some("phpmyadmin"),
            "php" => Some("php"),
            "nginx" => Some("nginx"),
            "redis" => Some("redis"),
            "nodejs" => Some("node"),
            "python" => Some("python"),
            "git" => Some("git"),
            "curl" => Some("curl"),
            "unzip" => Some("unzip"),
            _ => None,
        },
        OsKind::Unknown => None,
    }
}

// ============================================================================
// Installation
// ============================================================================

/// Install a software package using the detected package manager.
/// Returns Ok(()) on success, Err with a descriptive message on failure.
pub fn install_package(software: &str) -> Result<(), String> {
    let pkg_name = package_name_for(software)
        .ok_or_else(|| format!("No package mapping for '{}' on this OS", software))?;
    let pm = detect_pkg_manager();

    match pm {
        PkgManager::Choco => run_choco_install(pkg_name),
        PkgManager::Winget => run_winget_install(pkg_name),
        PkgManager::AptGet => run_apt_get_install(pkg_name),
        PkgManager::Apt => run_apt_install(pkg_name),
        PkgManager::Dnf => run_dnf_install(pkg_name),
        PkgManager::Yum => run_yum_install(pkg_name),
        PkgManager::Pacman => run_pacman_install(pkg_name),
        PkgManager::Apk => run_apk_install(pkg_name),
        PkgManager::Brew => run_brew_install(pkg_name),
        PkgManager::None => Err(format!(
            "No package manager found on this OS. Please install '{}' manually.",
            software
        )),
    }
}

fn run_choco_install(pkg: &str) -> Result<(), String> {
    let status = Command::new("choco")
        .args(["install", pkg, "-y"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| format!("choco install {} failed: {}", pkg, e))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("choco install {} did not succeed", pkg))
    }
}

fn run_winget_install(pkg: &str) -> Result<(), String> {
    let status = Command::new("winget")
        .args(["install", pkg, "--silent", "--accept-package-agreements", "--accept-source-agreements"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| format!("winget install {} failed: {}", pkg, e))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("winget install {} did not succeed", pkg))
    }
}

fn run_apt_get_install(pkg: &str) -> Result<(), String> {
    let status = Command::new("apt-get")
        .args(["install", "-y", pkg])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| format!("apt-get install {} failed: {}", pkg, e))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("apt-get install {} did not succeed", pkg))
    }
}

fn run_apt_install(pkg: &str) -> Result<(), String> {
    let status = Command::new("apt")
        .args(["install", "-y", pkg])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| format!("apt install {} failed: {}", pkg, e))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("apt install {} did not succeed", pkg))
    }
}

fn run_dnf_install(pkg: &str) -> Result<(), String> {
    let status = Command::new("dnf")
        .args(["install", "-y", pkg])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| format!("dnf install {} failed: {}", pkg, e))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("dnf install {} did not succeed", pkg))
    }
}

fn run_yum_install(pkg: &str) -> Result<(), String> {
    let status = Command::new("yum")
        .args(["install", "-y", pkg])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| format!("yum install {} failed: {}", pkg, e))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("yum install {} did not succeed", pkg))
    }
}

fn run_pacman_install(pkg: &str) -> Result<(), String> {
    let status = Command::new("pacman")
        .args(["-S", "--noconfirm", pkg])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| format!("pacman install {} failed: {}", pkg, e))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("pacman install {} did not succeed", pkg))
    }
}

fn run_apk_install(pkg: &str) -> Result<(), String> {
    let status = Command::new("apk")
        .args(["add", pkg])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| format!("apk install {} failed: {}", pkg, e))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("apk install {} did not succeed", pkg))
    }
}

fn run_brew_install(pkg: &str) -> Result<(), String> {
    let status = Command::new("brew")
        .args(["install", pkg])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| format!("brew install {} failed: {}", pkg, e))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("brew install {} did not succeed", pkg))
    }
}

// ============================================================================
// Helper: check if a package/binary is already installed
// ============================================================================

/// Check if a binary is available on PATH.
pub fn is_binary_available(name: &str) -> bool {
    Command::new(name).arg("--version").output().is_ok()
}

/// Ensure a software package is installed, installing it if missing.
/// Returns Ok(()) if installed or already present.
pub fn ensure_installed(software: &str) -> Result<(), String> {
    // Quick heuristic: check if the main binary exists
    let hint = binary_hint(software);
    if hint.iter().any(|b| is_binary_available(b)) {
        return Ok(());
    }
    install_package(software)
}

fn binary_hint(software: &str) -> Vec<&'static str> {
    match software {
        "mysql" => vec!["mysqld", "mysql"],
        "phpmyadmin" => vec![],
        "php" => vec!["php"],
        "nginx" => vec!["nginx"],
        "redis" => vec!["redis-server"],
        "nodejs" => vec!["node"],
        "python" => vec!["python", "python3"],
        "git" => vec!["git"],
        "curl" => vec!["curl"],
        "unzip" => vec!["unzip"],
        _ => vec![],
    }
}
