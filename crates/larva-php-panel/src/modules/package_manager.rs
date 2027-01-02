//! LarvaPHP package manager - per-OS package installation for third-party services.
//!
//! Detects the host OS and available package manager, then installs packages
//! using the appropriate backend:
//! - Linux/Debian:   `apt install <pkg>`
//! - Linux/RHEL:     `dnf install <pkg>` / `yum install <pkg>`
//! - Linux/Arch:     `pacman -S <pkg>`
//! - Linux/Alpine:   `apk add <pkg>`
//! - macOS:          `brew install <pkg>`
//! - Windows:        `choco` / `winget`, falling back to direct .msi/.exe download
//!
//! No dependency on Laragon, XAMPP, or any third-party stack — purely per-OS
//! package management, like apt on Debian.

use std::fs;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use reqwest::Url;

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
    WindowsDirect, // download .msi/.exe directly on Windows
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
            PkgManager::WindowsDirect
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

pub fn pkg_manager_name(pm: PkgManager) -> &'static str {
    match pm {
        PkgManager::Choco => "chocolatey (choco)",
        PkgManager::Winget => "winget",
        PkgManager::AptGet => "apt-get",
        PkgManager::Apt => "apt",
        PkgManager::Dnf => "dnf",
        PkgManager::Yum => "yum",
        PkgManager::Pacman => "pacman",
        PkgManager::Apk => "apk",
        PkgManager::Brew => "homebrew (brew)",
        PkgManager::WindowsDirect => "direct download (.msi/.exe)",
        PkgManager::None => "none",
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
            "mysql-server" => Some("mysql"),
            "postgresql" => Some("postgresql"),
            "phpmyadmin" => Some("phpmyadmin"),
            "php" => Some("php"),
            "php-embed" => Some("php-embed"),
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
            "mysql-server" => Some("mysql-server"),
            "postgresql" => Some("postgresql"),
            "phpmyadmin" => Some("phpmyadmin"),
            "php" => Some("php"),
            "php-embed" => Some("php-embed"),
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
            "mysql-server" => Some("mysql"),
            "postgresql" => Some("postgresql"),
            "phpmyadmin" => Some("phpmyadmin"),
            "php" => Some("php"),
            "php-embed" => Some("php@8.3"),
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

/// Returns a human-readable display name for a software package.
pub fn software_display_name(software: &str) -> String {
    match software {
        "mysql" => "MySQL Server".to_string(),
        "mysql-server" => "MySQL Server".to_string(),
        "postgresql" => "PostgreSQL".to_string(),
        "phpmyadmin" => "phpMyAdmin".to_string(),
        "php" => "PHP".to_string(),
        "php-embed" => "PHP Embed".to_string(),
        "nginx" => "Nginx".to_string(),
        "redis" => "Redis".to_string(),
        "nodejs" => "Node.js".to_string(),
        "python" => "Python".to_string(),
        "git" => "Git".to_string(),
        "curl" => "cURL".to_string(),
        "unzip" => "unzip".to_string(),
        _ => software.to_string(),
    }
}

/// List all software packages that can be installed on the current OS.
pub fn list_available_packages() -> Vec<&'static str> {
    let os = detect_os();
    match os {
        OsKind::Windows => vec![
            "mysql", "postgresql", "phpmyadmin", "php", "php-embed", "nginx", "redis",
            "nodejs", "python", "git", "curl", "unzip",
        ],
        OsKind::Linux => vec![
            "mysql", "mysql-server", "postgresql", "phpmyadmin", "php", "php-embed", "nginx",
            "redis", "nodejs", "python", "git", "curl", "unzip",
        ],
        OsKind::Macos => vec![
            "mysql", "postgresql", "phpmyadmin", "php", "php-embed", "nginx", "redis",
            "nodejs", "python", "git", "curl", "unzip",
        ],
        OsKind::Unknown => vec![],
    }
}

// ============================================================================
// Windows direct download installer URLs (.msi / .exe)
// ============================================================================

/// Known direct download URLs for Windows installers (used when choco/winget are unavailable).
struct WindowsInstaller {
    pub software: &'static str,
    pub url: &'static str,
    pub kind: InstallerKind,
    pub silent_args: &'static [&'static str],
    pub _check_binary: &'static str,
}

#[derive(Clone, Copy, PartialEq)]
enum InstallerKind {
    Msi,
    Exe,
    Zip,
}

const WINDOWS_INSTALLERS: &[WindowsInstaller] = &[
    WindowsInstaller {
        software: "mysql",
        url: "https://dev.mysql.com/get/Downloads/MySQL-8.4/mysql-installer-community-8.4.34.msi",
        kind: InstallerKind::Msi,
        silent_args: &["/quiet", "/qn", "/norestart"],
        _check_binary: "mysqld",
    },
    WindowsInstaller {
        software: "php",
        url: "https://windows.php.net/downloads/releases/php-8.3.30-Win32-vs16-x64.zip",
        kind: InstallerKind::Zip,
        silent_args: &[],
        _check_binary: "php",
    },
    WindowsInstaller {
        software: "php-embed",
        url: "https://windows.php.net/downloads/releases/php-8.3.30-Win32-vs16-x64.zip",
        kind: InstallerKind::Zip,
        silent_args: &[],
        _check_binary: "php",
    },
    WindowsInstaller {
        software: "phpmyadmin",
        url: "https://github.com/phpmyadmin/phpmyadmin/releases/download/STABLE_5_2_1/phpMyAdmin-5.2.1-all-languages.zip",
        kind: InstallerKind::Zip,
        silent_args: &[],
        _check_binary: "index.php",
    },
    WindowsInstaller {
        software: "nginx",
        url: "https://nginx.org/packages/mainline/windows/nginx-1.25.4.zip",
        kind: InstallerKind::Zip,
        silent_args: &[],
        _check_binary: "nginx",
    },
    WindowsInstaller {
        software: "redis",
        url: "https://github.com/microsoftarchive/redis/releases/download/win-3.2.100/Redis-x64-3.2.100.msi",
        kind: InstallerKind::Msi,
        silent_args: &["/quiet", "/qn", "/norestart"],
        _check_binary: "redis-server",
    },
    WindowsInstaller {
        software: "nodejs",
        url: "https://nodejs.org/dist/v20.11.0/node-v20.11.0-x64.msi",
        kind: InstallerKind::Msi,
        silent_args: &["/quiet", "/qn", "/norestart"],
        _check_binary: "node",
    },
    WindowsInstaller {
        software: "python",
        url: "https://www.python.org/ftp/python/3.11.0/python-3.11.0-amd64.exe",
        kind: InstallerKind::Exe,
        silent_args: &["/quiet", "InstallAllUsers=1", "PrependPath=1"],
        _check_binary: "python",
    },
    WindowsInstaller {
        software: "git",
        url: "https://github.com/git-for-windows/git/releases/download/v2.43.0.windows.1/Git-2.43.0.2-64-bit.exe",
        kind: InstallerKind::Exe,
        silent_args: &["/VERYSILENT", "/NORESTART", "/NOCANCEL", "/SP-"],
        _check_binary: "git",
    },
    WindowsInstaller {
        software: "curl",
        url: "https://curl.se/windows/dl-8.4.0/curl-8.4.0_1-win64-mingw.zip",
        kind: InstallerKind::Zip,
        silent_args: &[],
        _check_binary: "curl",
    },
    WindowsInstaller {
        software: "unzip",
        url: "",
        kind: InstallerKind::Msi,
        silent_args: &[],
        _check_binary: "unzip",
    },
];

fn find_windows_installer(software: &str) -> Option<&'static WindowsInstaller> {
    WINDOWS_INSTALLERS.iter().find(|i| i.software == software)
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
        PkgManager::WindowsDirect => run_windows_direct_install(software),
        PkgManager::None => Err(format!(
            "No package manager found on this OS. Please install '{}' ({}) manually.",
            software,
            software_display_name(software)
        )),
    }
}

/// Uninstall a software package using the detected package manager.
/// Only packages installed *through* a package manager can be removed
/// this way; direct-download installs must be removed from Windows
/// Settings > Apps (reported with a clear error instead of failing
/// halfway).
pub fn uninstall_package(software: &str) -> Result<(), String> {
    let pkg_name = package_name_for(software)
        .ok_or_else(|| format!("No package mapping for '{}' on this OS", software))?;
    let (program, args): (&str, Vec<&str>) = match detect_pkg_manager() {
        PkgManager::Choco => ("choco", vec!["uninstall", pkg_name, "-y"]),
        PkgManager::Winget => ("winget", vec!["uninstall", pkg_name, "--silent"]),
        PkgManager::AptGet => ("apt-get", vec!["remove", "-y", pkg_name]),
        PkgManager::Apt => ("apt", vec!["remove", "-y", pkg_name]),
        PkgManager::Dnf => ("dnf", vec!["remove", "-y", pkg_name]),
        PkgManager::Yum => ("yum", vec!["remove", "-y", pkg_name]),
        PkgManager::Pacman => ("pacman", vec!["-R", "--noconfirm", pkg_name]),
        PkgManager::Apk => ("apk", vec!["del", pkg_name]),
        PkgManager::Brew => ("brew", vec!["uninstall", pkg_name]),
        PkgManager::WindowsDirect => {
            return Err(format!(
                "'{}' was installed by direct download and cannot be removed automatically; uninstall it from Windows Settings > Apps.",
                software
            ));
        }
        PkgManager::None => {
            return Err(format!(
                "no package manager available to uninstall '{}'",
                software
            ));
        }
    };
    let status = Command::new(program)
        .args(&args)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| format!("{} uninstall of '{}' failed: {}", program, software, e))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!(
            "{} could not uninstall '{}' (package not installed, or the removal was refused)",
            program, pkg_name
        ))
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
        .args([
            "install",
            pkg,
            "--silent",
            "--accept-package-agreements",
            "--accept-source-agreements",
        ])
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
    // Ensure package lists are fresh
    let _ = Command::new("apt-get")
        .args(["update"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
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
    let _ = Command::new("apt")
        .args(["update"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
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
// Windows direct download (.msi / .exe / .zip)
// ============================================================================

/// Download and install a package on Windows directly from a known URL,
/// used when neither choco nor winget is available.
fn run_windows_direct_install(software: &str) -> Result<(), String> {
    let installer = match find_windows_installer(software) {
        Some(i) => i,
        None => {
            return Err(format!(
                "No direct download URL known for '{}' ({}) on Windows. Install manually.",
                software,
                software_display_name(software)
            ));
        }
    };

    if installer.url.is_empty() {
        return Err(format!(
            "Direct download not available for '{}' ({}) on Windows. Install manually.",
            software,
            software_display_name(software)
        ));
    }

    let temp_dir = match std::env::temp_dir().to_str() {
        Some(p) => PathBuf::from(p),
        None => return Err("Cannot determine temp directory".to_string()),
    };
    let file_name = installer.url.split('/').last().unwrap_or("installer");
    let download_path = temp_dir.join(format!("larva-{}-{}", software, file_name));

    // Download
    let mut file = fs::File::create(&download_path)
        .map_err(|e| format!("create temp file failed: {}", e))?;
    let response = reqwest::blocking::get(Url::parse(installer.url).map_err(|e| format!("invalid URL: {}", e))?)
        .map_err(|e| format!("download failed for {}: {}", software, e))?;
    if !response.status().is_success() {
        return Err(format!(
            "download failed for {}: HTTP {}",
            software,
            response.status()
        ));
    }
    let mut content = BufReader::new(response);
    std::io::copy(&mut content, &mut file)
        .map_err(|e| format!("write download failed: {}", e))?;
    drop(file);

    match installer.kind {
        InstallerKind::Msi => run_msi_install(&download_path, installer.silent_args),
        InstallerKind::Exe => run_exe_install(&download_path, installer.silent_args),
        InstallerKind::Zip => run_zip_install(&download_path, software),
    }
}

fn run_msi_install(path: &Path, args: &[&str]) -> Result<(), String> {
    let status = Command::new("msiexec")
        .args(std::iter::once("/i").chain(args.iter().copied()).chain(std::iter::once(path.to_str().unwrap())))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| format!("msiexec failed: {}", e))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("msiexec install did not succeed for {:?}", path))
    }
}

fn run_exe_install(path: &Path, args: &[&str]) -> Result<(), String> {
    let status = Command::new(path)
        .args(args)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| format!("exe install failed: {}", e))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("exe install did not succeed for {:?}", path))
    }
}

fn run_zip_install(path: &Path, software: &str) -> Result<(), String> {
    // Extract zip using PowerShell Expand-Archive to a staging dir, then move binaries
    // to a well-known location under %PROGRAMFILES%\LarvaPHP\<software>
    let program_files = std::env::var("ProgramFiles").unwrap_or_else(|_| "C:\\Program Files".to_string());
    let target_dir = PathBuf::from(&program_files).join("LarvaPHP").join(software);

    let staging = std::env::temp_dir().join(format!("larva-{}-staging", software));

    // Extract with PowerShell
    let ps_script = format!(
        "Expand-Archive -Path '{}' -DestinationPath '{}' -Force",
        path.display(),
        staging.display()
    );
    let status = Command::new("powershell")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &ps_script])
        .status()
        .map_err(|e| format!("powershell expand-archive failed: {}", e))?;
    if !status.success() {
        return Err(format!("extract zip failed for {:?}", path));
    }

    fs::create_dir_all(&target_dir).map_err(|e| format!("create target dir failed: {}", e))?;

    // Move all extracted files to target dir
    for entry in fs::read_dir(&staging).map_err(|e| format!("read staging dir failed: {}", e))? {
        let entry = entry.map_err(|e| format!("staging entry failed: {}", e))?;
        let src = entry.path();
        let dst = target_dir.join(entry.file_name());
        if src.is_dir() {
            let _ = fs::remove_dir_all(&dst);
            fs::rename(&src, &dst).map_err(|e| format!("move dir failed: {}", e))?;
        } else {
            let _ = fs::remove_file(&dst);
            fs::rename(&src, &dst).map_err(|e| format!("move file failed: {}", e))?;
        }
    }

    // Clean up staging and zip
    let _ = fs::remove_dir_all(&staging);
    let _ = fs::remove_file(path);

    Ok(())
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

/// A lazily-installable component for the detected OS.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Component {
    pub key: String,
    pub name: String,
    pub description: String,
    pub installed: bool,
}

/// Lists installable components for the current OS. Does not install anything.
pub fn components() -> Vec<Component> {
    let specs: &[(&str, &str, &str)] = &[
        ("php", "PHP", "Runtime PHP 8.2+"),
        ("mysql", "MySQL Server", "Database server"),
        ("nginx", "Nginx", "Web server / reverse proxy"),
        ("redis", "Redis", "Cache / message broker"),
        ("nodejs", "Node.js", "JavaScript runtime"),
        ("python", "Python", "Scripting runtime"),
        ("git", "Git", "Version control"),
        ("curl", "cURL", "HTTP client"),
        ("unzip", "unzip", "Archive extractor"),
        ("phpmyadmin", "phpMyAdmin", "Database admin UI"),
    ];
    let mut out = Vec::new();
    for (key, name, desc) in specs.iter().copied() {
        let installed = binary_hint(key).iter().any(|b| is_binary_available(b))
            || (key == "phpmyadmin" && is_binary_available("phpmyadmin"));
        out.push(Component {
            key: key.to_string(),
            name: name.to_string(),
            description: desc.to_string(),
            installed,
        });
    }
    out
}

/// Install a single component on demand (lazy, like an Android Studio component).
/// Returns Ok(()) only when the component is installed or already present.
pub fn install_component(key: &str) -> Result<String, String> {
    if binary_hint(key).iter().any(|b| is_binary_available(b)) {
        return Ok(format!("{} already installed", key));
    }
    install_package(key)?;
    Ok(format!("{} installed", key))
}

fn binary_hint(software: &str) -> Vec<&'static str> {
    match software {
        "mysql" => vec!["mysqld", "mysql"],
        "mysql-server" => vec!["mysqld", "mysql"],
        "phpmyadmin" => vec![],
        "php" => vec!["php"],
        "php-embed" => vec!["php"],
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
