//! Installer module - LarvaPHP package manager driven software installation.
//!
//! Installs common web stack components (PHP, MySQL, Nginx, Redis, etc.)
//! using the per-OS package manager. No dependency on Laragon, XAMPP, or
//! any third-party stack.

use crate::modules::package_manager;

/// List of installable software packages.
pub const AVAILABLE_PACKAGES: &[(&str, &str)] = &[
    ("mysql", "MySQL Server"),
    ("phpmyadmin", "phpMyAdmin"),
    ("php", "PHP"),
    ("nginx", "Nginx"),
    ("redis", "Redis"),
    ("nodejs", "Node.js"),
    ("python", "Python"),
    ("git", "Git"),
    ("curl", "cURL"),
    ("unzip", "unzip"),
];

/// Install a software package via the LarvaPHP package manager.
pub fn install(software: &str) -> Result<(), String> {
    package_manager::install_package(software)
}

/// Lazily install a single component on demand (does not install anything else).
pub fn install_component(key: &str) -> Result<String, String> {
    package_manager::install_component(key)
}

/// List lazily-installable components for the detected OS.
pub fn components() -> Vec<package_manager::Component> {
    package_manager::components()
}

/// Check if a software package is already installed.
pub fn is_installed(software: &str) -> bool {
    package_manager::is_binary_available(software)
}

/// Ensure a software package is installed, installing it if missing.
pub fn ensure(software: &str) -> Result<(), String> {
    package_manager::ensure_installed(software)
}
