//! Launch-time OS dependency self-check with offline-first repair.
//!
//! The component installer lays down offline bundles next to the binaries:
//!
//! * `$INSTDIR\redist\vc_redist.x64.exe` — VC++ 2015-2022 runtime
//! * `$INSTDIR\php\<ver>\`              — bundled PHP embed components
//! * `$INSTDIR\larva-php-setup.exe`      — the component installer itself
//!
//! On startup the panel verifies the runtime the binaries actually need
//! (VC++ DLLs for `php8.dll`, the active `php8.dll`/`php.ini`, the
//! `extension_dir` and the enabled extension DLLs) and — when the session
//! is interactive — offers to repair the gaps from those bundles. In
//! service mode (no console) the same report is served over `/api/deps`
//! so the dashboard can show the invitation instead.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// A dependency the panel/server needs at runtime.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MissingDep {
    /// Stable identifier: `vcruntime`, `php_runtime`, `php_ini`,
    /// `extension_dir`, `ext_dlls`.
    pub id: String,
    /// Short human-readable name for dialogs and the dashboard banner.
    pub title: String,
    /// What exactly is missing (paths, DLL names, ...).
    pub detail: String,
    /// Repair strategy: `redist`, `activate`, `setup` or `manual`.
    pub repair: String,
}

/// Result of a dependency scan.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DepsReport {
    /// True when nothing is missing.
    pub ok: bool,
    /// Install directory (the executable's directory).
    pub exe_dir: String,
    /// Missing dependencies, in check order.
    pub missing: Vec<MissingDep>,
}

/// Result of repairing one dependency.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RepairOutcome {
    pub id: String,
    pub ok: bool,
    pub message: String,
}

/// Directory containing the running executable.
fn exe_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// The VC++ 2015-2022 DLLs `php8.dll` and the bundled extensions link
/// against (`dumpbin /imports` of php8.dll + ext/*.dll).
#[cfg(windows)]
const REQUIRED_VC_DLLS: &[&str] = &["vcruntime140.dll", "vcruntime140_1.dll", "msvcp140.dll"];

#[cfg(windows)]
fn check_vcruntime(exe_dir: &Path, missing: &mut Vec<MissingDep>) {
    let sys32 = std::env::var("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(r"C:\Windows"))
        .join("System32");
    let absent: Vec<&str> = REQUIRED_VC_DLLS
        .iter()
        .copied()
        .filter(|d| !sys32.join(d).exists())
        .collect();
    if !absent.is_empty() {
        missing.push(MissingDep {
            id: "vcruntime".into(),
            title: "Microsoft Visual C++ runtime".into(),
            detail: format!(
                "{} not found in {} (required by php8.dll)",
                absent.join(", "),
                sys32.display()
            ),
            repair: if exe_dir.join("redist").join("vc_redist.x64.exe").is_file() {
                "redist".into()
            } else {
                "manual".into()
            },
        });
    }
}

#[cfg(not(windows))]
fn check_vcruntime(_exe_dir: &Path, _missing: &mut Vec<MissingDep>) {}

/// Read `extension_dir` from a php.ini and parse the enabled extensions.
/// Returns `(extension_dir, enabled extension names)`.
fn parse_ini(ini: &Path) -> (Option<PathBuf>, Vec<String>) {
    let content = match std::fs::read_to_string(ini) {
        Ok(c) => c,
        Err(_) => return (None, Vec::new()),
    };
    let mut ext_dir = None;
    let mut enabled = Vec::new();
    for line in content.lines() {
        let line = line.trim();
        if line.starts_with(';') || line.starts_with('#') {
            continue;
        }
        if let Some(rest) = line.strip_prefix("extension_dir") {
            let rest = rest.trim_start().trim_start_matches('=').trim();
            // Keep the first occurrence (a duplicate would be a config
            // error; the first value wins like PHP's own parser reports).
            if ext_dir.is_none() {
                ext_dir = Some(PathBuf::from(rest.trim_matches('"')));
            }
        } else if let Some(rest) = line.strip_prefix("zend_extension") {
            let name = ini_value(rest);
            if !name.is_empty() {
                enabled.push(name);
            }
        } else if let Some(rest) = line.strip_prefix("extension") {
            // Guard against `extension_dir` handled above.
            let rest = rest.trim_start();
            if rest.starts_with('=') {
                let name = ini_value(rest);
                if !name.is_empty() {
                    enabled.push(name);
                }
            }
        }
    }
    (ext_dir, enabled)
}

/// Strip `= value` and quotes/comments from an INI value fragment.
fn ini_value(rest: &str) -> String {
    rest.trim_start()
        .trim_start_matches('=')
        .trim()
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .trim_matches('"')
        .trim()
        .to_string()
}

/// Map an enabled extension name to its DLL file name
/// (`curl` → `php_curl.dll`, `opcache` → `php_opcache.dll`).
fn ext_dll_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let base = base.trim_end_matches(".dll");
    if base.starts_with("php_") {
        format!("{}.dll", base)
    } else {
        format!("php_{}.dll", base)
    }
}

/// Scan the runtime dependencies of the installed binaries.
pub fn check() -> DepsReport {
    let dir = exe_dir();
    let mut missing = Vec::new();

    check_vcruntime(&dir, &mut missing);

    let php_dll = dir.join("php8.dll");
    let ini = dir.join("php.ini");

    if !php_dll.is_file() {
        // Repair depends on what the installer laid down: an intact PHP
        // component just needs re-activation; otherwise re-run setup.
        let repair = if find_bundled_version(&dir).is_some() {
            "activate"
        } else if dir.join("larva-php-setup.exe").is_file() {
            "setup"
        } else {
            "manual"
        };
        missing.push(MissingDep {
            id: "php_runtime".into(),
            title: "PHP embed runtime (php8.dll)".into(),
            detail: format!("{} is missing", php_dll.display()),
            repair: repair.into(),
        });
    }

    if !ini.is_file() {
        let repair = if find_bundled_version(&dir).is_some() {
            "activate"
        } else if dir.join("larva-php-setup.exe").is_file() {
            "setup"
        } else {
            "manual"
        };
        missing.push(MissingDep {
            id: "php_ini".into(),
            title: "php.ini".into(),
            detail: format!("{} is missing", ini.display()),
            repair: repair.into(),
        });
    }

    // The remaining checks need a readable php.ini.
    if ini.is_file() {
        let (ext_dir, enabled) = parse_ini(&ini);
        match ext_dir {
            Some(d) if d.as_os_str().is_empty() || !d.is_dir() => {
                missing.push(MissingDep {
                    id: "extension_dir".into(),
                    title: "PHP extension_dir".into(),
                    detail: if d.as_os_str().is_empty() {
                        "extension_dir is not set in php.ini".into()
                    } else {
                        format!("{} does not exist", d.display())
                    },
                    repair: if find_bundled_version(&dir).is_some() {
                        "activate".into()
                    } else {
                        "setup".into()
                    },
                });
            }
            Some(d) => {
                // Every extension the ini enables must exist in ext\.
                let absent: Vec<String> = enabled
                    .iter()
                    .map(|e| ext_dll_name(e))
                    .filter(|dll| !d.join(dll).is_file())
                    .collect();
                if !absent.is_empty() {
                    missing.push(MissingDep {
                        id: "ext_dlls".into(),
                        title: "PHP extension DLLs".into(),
                        detail: format!(
                            "missing from {}: {}",
                            d.display(),
                            absent.join(", ")
                        ),
                        repair: "setup".into(),
                    });
                }
            }
            None => {
                missing.push(MissingDep {
                    id: "extension_dir".into(),
                    title: "PHP extension_dir".into(),
                    detail: "extension_dir is not set in php.ini".into(),
                    repair: if find_bundled_version(&dir).is_some() {
                        "activate".into()
                    } else {
                        "setup".into()
                    },
                });
            }
        }
    }

    DepsReport {
        ok: missing.is_empty(),
        exe_dir: dir.to_string_lossy().into_owned(),
        missing,
    }
}

/// Pick the PHP version folder to (re-)activate: `php.active` if it still
/// exists, otherwise the highest bundled version that has a `php8.dll`.
fn find_bundled_version(dir: &Path) -> Option<String> {
    let php_dir = dir.join("php");

    if let Ok(active) = std::fs::read_to_string(dir.join("php.active")) {
        let v = active.trim().to_string();
        if !v.is_empty() && php_dir.join(&v).join("php8.dll").is_file() {
            return Some(v);
        }
    }

    let mut best: Option<(u64, u64, u64, String)> = None;
    let entries = std::fs::read_dir(&php_dir).ok()?;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !entry.path().join("php8.dll").is_file() {
            continue;
        }
        let mut nums = name.split('.').map(|p| p.parse::<u64>().unwrap_or(0));
        let key = (nums.next().unwrap_or(0), nums.next().unwrap_or(0), nums.next().unwrap_or(0));
        if best.as_ref().map(|b| key > (b.0, b.1, b.2)).unwrap_or(true) {
            best = Some((key.0, key.1, key.2, name));
        }
    }
    best.map(|(_, _, _, name)| name)
}

/// Rewrite (or insert) `extension_dir` in a php.ini, preserving the rest
/// of the file byte-for-byte apart from that one line.
fn set_extension_dir(ini: &Path, ext_dir: &Path) -> Result<(), String> {
    let content = std::fs::read_to_string(ini).map_err(|e| format!("read {}: {}", ini.display(), e))?;
    let crlf = content.contains("\r\n");
    let mut lines: Vec<String> = content.lines().map(str::to_string).collect();
    let new_line = format!("extension_dir = \"{}\"", ext_dir.display());

    let mut replaced = false;
    for line in lines.iter_mut() {
        let t = line.trim_start();
        let t = t.strip_prefix(';').unwrap_or(t).trim_start();
        if t.starts_with("extension_dir") && t[13..].trim_start().starts_with('=') {
            *line = new_line.clone();
            replaced = true;
            break;
        }
    }
    if !replaced {
        // Insert right after the [PHP] section header (globals), or at the
        // very top when the file has no such section.
        let idx = lines
            .iter()
            .position(|l| l.trim().eq_ignore_ascii_case("[PHP]"))
            .map(|i| i + 1)
            .unwrap_or(0);
        lines.insert(idx, new_line);
    }

    let joined = if crlf {
        lines.join("\r\n")
    } else {
        lines.join("\n")
    };
    std::fs::write(ini, joined).map_err(|e| format!("write {}: {}", ini.display(), e))
}

/// Copy the selected version's runtime next to the binaries and record the
/// choice — the Rust twin of the installer's `ActivatePhpVersion` macro.
fn activate(dir: &Path) -> Result<String, String> {
    let ver = find_bundled_version(dir)
        .ok_or_else(|| "no bundled PHP version found under php\\".to_string())?;
    let src = dir.join("php").join(&ver);

    let mut copied = 0usize;
    let entries = std::fs::read_dir(&src).map_err(|e| format!("read {}: {}", src.display(), e))?;
    for entry in entries.flatten() {
        let path = entry.path();
        let is_dll = path
            .extension()
            .map(|e| e.eq_ignore_ascii_case("dll"))
            .unwrap_or(false);
        if path.is_file() && is_dll {
            let dest = dir.join(path.file_name().unwrap());
            std::fs::copy(&path, &dest)
                .map_err(|e| format!("copy {} failed: {}", path.display(), e))?;
            copied += 1;
        }
    }

    let ini_src = src.join("php.ini");
    let ini_dst = dir.join("php.ini");
    if ini_src.is_file() {
        std::fs::copy(&ini_src, &ini_dst)
            .map_err(|e| format!("copy php.ini failed: {}", e))?;
    }
    if !ini_dst.is_file() {
        return Err(format!(
            "php.ini not found in {} and none could be copied",
            src.display()
        ));
    }
    set_extension_dir(&ini_dst, &src.join("ext"))?;
    std::fs::write(dir.join("php.active"), &ver)
        .map_err(|e| format!("write php.active failed: {}", e))?;

    Ok(format!(
        "PHP {} activated: {} DLLs + php.ini copied to {}",
        ver,
        copied,
        dir.display()
    ))
}

/// Install the bundled VC++ runtime silently.
fn run_redist(dir: &Path) -> Result<String, String> {
    let redist = dir.join("redist").join("vc_redist.x64.exe");
    if !redist.is_file() {
        return Err(format!("{} not found", redist.display()));
    }
    let status = std::process::Command::new(&redist)
        .args(["/install", "/quiet", "/norestart"])
        .status()
        .map_err(|e| format!("failed to start {}: {}", redist.display(), e))?;
    // 0 = installed, 3010 = installed, reboot required.
    if status.success() || status.code() == Some(3010) {
        Ok("Microsoft Visual C++ runtime installed".into())
    } else {
        Err(format!(
            "vc_redist.x64.exe exited with {:?} (run it as administrator)",
            status.code()
        ))
    }
}

/// Re-launch the main server service so it picks up the repaired runtime.
/// Best-effort: the service may not be installed (console-only setup).
fn restart_main_service(dir: &Path) -> Option<String> {
    let exe = dir.join("larva-php.exe");
    if !exe.is_file() {
        return None;
    }
    let status = std::process::Command::new(&exe)
        .args(["service", "restart"])
        .status()
        .ok()?;
    if status.success() {
        Some("LarvaPHP service restarted".into())
    } else {
        Some("note: start the 'LarvaPHP' service to use the repaired runtime".into())
    }
}

/// Repair every missing dependency from the offline bundles.
///
/// `allow_ui` gates actions that need an interactive desktop (re-running
/// the component installer): from the dashboard the process runs in
/// session 0, where a GUI would be invisible.
pub fn repair(report: &DepsReport, allow_ui: bool) -> Vec<RepairOutcome> {
    let dir = PathBuf::from(&report.exe_dir);
    let mut outcomes = Vec::new();
    let mut done: Vec<&str> = Vec::new();

    for dep in &report.missing {
        if done.contains(&dep.repair.as_str()) {
            continue;
        }
        done.push(&dep.repair);

        let outcome = match dep.repair.as_str() {
            "redist" => run_redist(&dir).map(|m| RepairOutcome {
                id: dep.id.clone(),
                ok: true,
                message: m,
            }),
            "activate" => activate(&dir).map(|m| {
                let restart = restart_main_service(&dir);
                RepairOutcome {
                    id: dep.id.clone(),
                    ok: true,
                    message: match restart {
                        Some(r) => format!("{}; {}", m, r),
                        None => m,
                    },
                }
            }),
            "setup" => {
                let setup = dir.join("larva-php-setup.exe");
                if !setup.is_file() {
                    Err(format!(
                        "{} not found - re-run the LarvaPHP installer to repair this component",
                        setup.display()
                    ))
                } else if allow_ui {
                    std::process::Command::new(&setup)
                        .status()
                        .map_err(|e| format!("failed to start {}: {}", setup.display(), e))
                        .and_then(|s| {
                            if s.success() {
                                Ok("Component installer finished".into())
                            } else {
                                Err(format!("Component installer exited with {:?}", s.code()))
                            }
                        })
                        .map(|m| RepairOutcome {
                            id: dep.id.clone(),
                            ok: true,
                            message: m,
                        })
                } else {
                    Err(format!(
                        "re-run {} and select the '{}' component",
                        setup.display(),
                        dep.title
                    ))
                }
            }
            _ => Err(format!("{} must be installed manually ({})", dep.title, dep.detail)),
        };

        outcomes.push(match outcome {
            Ok(o) => o,
            Err(e) => RepairOutcome {
                id: dep.id.clone(),
                ok: false,
                message: e,
            },
        });
    }
    outcomes
}

// ----------------------------------------------------------------------------
// Startup dialog (interactive sessions only)
// ----------------------------------------------------------------------------

/// MessageBox flags/results.
#[cfg(windows)]
const MB_YESNO: u32 = 0x04;
#[cfg(windows)]
const MB_OK: u32 = 0x00;
#[cfg(windows)]
const MB_ICONWARNING: u32 = 0x30;
#[cfg(windows)]
const MB_ICONINFORMATION: u32 = 0x40;
#[cfg(windows)]
const IDYES: i32 = 6;

#[cfg(windows)]
#[link(name = "user32")]
extern "system" {
    fn MessageBoxW(hwnd: isize, text: *const u16, caption: *const u16, kind: u32) -> i32;
}

#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn GetConsoleWindow() -> isize;
}

#[cfg(windows)]
fn message_box(text: &str, caption: &str, kind: u32) -> i32 {
    use std::os::windows::ffi::OsStrExt;
    let text: Vec<u16> = std::ffi::OsStr::new(text)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let caption: Vec<u16> = std::ffi::OsStr::new(caption)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    unsafe { MessageBoxW(0, text.as_ptr(), caption.as_ptr(), kind) }
}

/// True when the process has a console the user is actually looking at.
/// Windows services (session 0) have none, so they must not block on a
/// dialog nobody can see.
#[cfg(windows)]
fn interactive() -> bool {
    unsafe { GetConsoleWindow() != 0 }
}

#[cfg(not(windows))]
fn interactive() -> bool {
    false
}

#[cfg(not(windows))]
fn message_box(_text: &str, _caption: &str, _kind: u32) -> i32 {
    0
}

/// Run the dependency check at panel startup.
///
/// * Interactive console → confirm dialog, then repair from the bundles.
/// * Service / headless  → log only; the dashboard banner (backed by
///   `/api/deps`) carries the invitation instead.
pub fn startup_check() {
    let report = check();
    if report.ok {
        return;
    }

    let summary = report
        .missing
        .iter()
        .map(|m| format!("- {}: {}", m.title, m.detail))
        .collect::<Vec<_>>()
        .join("\n");
    tracing::warn!(
        "missing OS dependencies (offline repair available in {}):\n{}",
        report.exe_dir,
        summary
    );

    if !interactive() {
        return;
    }

    let prompt = format!(
        "LarvaPHP is missing required components:\n\n{}\n\n\
         Repair them now from the offline bundles in:\n{}",
        summary, report.exe_dir
    );
    if message_box(&prompt, "LarvaPHP Panel - missing components", MB_YESNO | MB_ICONWARNING)
        != IDYES
    {
        return;
    }

    let outcomes = repair(&report, true);
    let after = check();
    let lines: Vec<String> = outcomes
        .iter()
        .map(|o| format!("[{}] {}", if o.ok { "ok" } else { "failed" }, o.message))
        .collect();
    let body = if after.ok {
        format!(
            "All missing components were repaired:\n\n{}\n\n\
             Restart the LarvaPHP services if they were already running.",
            lines.join("\n")
        )
    } else {
        let remaining = after
            .missing
            .iter()
            .map(|m| format!("- {}: {}", m.title, m.detail))
            .collect::<Vec<_>>()
            .join("\n");
        format!(
            "Repair finished but some components are still missing:\n\n{}\n\nDetails:\n{}",
            remaining,
            lines.join("\n")
        )
    };
    message_box(
        &body,
        "LarvaPHP Panel - repair result",
        MB_OK | if after.ok { MB_ICONINFORMATION } else { MB_ICONWARNING },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ext_dll_name_maps_extension_names() {
        assert_eq!(ext_dll_name("curl"), "php_curl.dll");
        assert_eq!(ext_dll_name("opcache"), "php_opcache.dll");
        assert_eq!(ext_dll_name("zend_test"), "php_zend_test.dll");
        assert_eq!(ext_dll_name("php_zip"), "php_zip.dll");
        assert_eq!(ext_dll_name("C:\\x\\php_mbstring.dll"), "php_mbstring.dll");
    }

    #[test]
    fn parse_ini_reads_extension_dir_and_enabled_extensions() {
        let dir = std::env::temp_dir().join("larva-deps-test");
        std::fs::create_dir_all(&dir).unwrap();
        let ini = dir.join("php.ini");
        std::fs::write(
            &ini,
            "[PHP]\nextension_dir = \"C:\\php\\ext\"\nextension=curl\n;extension=gd\nzend_extension=opcache\nextension_dir = \"dup\"\n",
        )
        .unwrap();
        let (ext_dir, enabled) = parse_ini(&ini);
        assert_eq!(ext_dir.unwrap(), PathBuf::from(r"C:\php\ext"));
        assert_eq!(enabled, vec!["curl".to_string(), "opcache".to_string()]);
    }

    #[test]
    fn set_extension_dir_replaces_existing_line() {
        let dir = std::env::temp_dir().join("larva-deps-test2");
        std::fs::create_dir_all(&dir).unwrap();
        let ini = dir.join("php.ini");
        std::fs::write(&ini, "[PHP]\nextension_dir = \"old\"\nextension=curl\n").unwrap();
        set_extension_dir(&ini, Path::new(r"D:\app\php\8.3\ext")).unwrap();
        let content = std::fs::read_to_string(&ini).unwrap();
        assert!(content.contains(r#"extension_dir = "D:\app\php\8.3\ext""#));
        assert!(!content.contains(r#"extension_dir = "old""#));
        assert!(content.contains("extension=curl"));
    }

    #[test]
    fn set_extension_dir_inserts_after_php_header_when_absent() {
        let dir = std::env::temp_dir().join("larva-deps-test3");
        std::fs::create_dir_all(&dir).unwrap();
        let ini = dir.join("php.ini");
        std::fs::write(&ini, "[PHP]\nextension=curl\n").unwrap();
        set_extension_dir(&ini, Path::new(r"D:\app\ext")).unwrap();
        let content = std::fs::read_to_string(&ini).unwrap();
        let lines: Vec<&str> = content.lines().collect();
        assert_eq!(lines[0], "[PHP]");
        assert!(lines[1].contains(r#"extension_dir = "D:\app\ext""#));
    }

    #[test]
    fn check_returns_a_report() {
        let report = check();
        assert_eq!(report.exe_dir, exe_dir().to_string_lossy().into_owned());
        // The dev machine may legitimately miss things; just make sure the
        // report shape is coherent.
        assert_eq!(report.ok, report.missing.is_empty());
        for dep in &report.missing {
            assert!(!dep.id.is_empty() && !dep.title.is_empty());
            assert!(!dep.repair.is_empty());
        }
    }

    #[test]
    fn repair_of_empty_report_is_noop() {
        let report = DepsReport {
            ok: true,
            exe_dir: exe_dir().to_string_lossy().into_owned(),
            missing: vec![],
        };
        assert!(repair(&report, false).is_empty());
    }
}
