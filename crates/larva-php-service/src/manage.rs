//! Service lifecycle management for the LarvaPHP binaries.
//!
//! Both binaries expose a `service` subcommand handled here, so installing,
//! repairing and removing the Windows services needs no external script:
//!
//! ```text
//! larva-php.exe        service install|uninstall|status|start|stop|restart
//! larva-php-panel.exe  service install|uninstall|status|start|stop|restart
//! ```
//!
//! `install` registers (or rewrites in place) the SCM entry with the current
//! executable path, applies the description and restart-on-failure actions,
//! makes sure the runtime directories exist and then starts the service.
//!
//! Mutating actions need administrator rights; when the process is not
//! elevated it relaunches itself through UAC (`ShellExecuteEx` "runas"),
//! waits for the elevated copy and reports the result it logged, so the
//! whole flow stays inside the binary.

use std::ffi::OsString;
use std::path::Path;

/// The Windows service a binary owns: how it is registered in the SCM.
#[derive(Debug, Clone)]
pub struct ServiceSpec {
    /// Service name (the SCM registry key), e.g. `LarvaPHP Panel`.
    pub name: &'static str,
    /// User-facing display name shown in `services.msc`.
    pub display_name: &'static str,
    /// Long description of the service.
    pub description: &'static str,
    /// Builds the arguments the SCM passes to the executable when starting
    /// the service. The directory handed in is where the executable will
    /// live (the install directory), so `install --dir <path>` deployments
    /// derive `--root`/`--db` paths from the right place.
    pub launch_arguments: fn(&Path) -> Vec<OsString>,
}

/// Handle the `service ...` subcommand; `argv` are the tokens after `service`.
///
/// Returns the process exit code (0 on success).
pub fn manage(spec: &ServiceSpec, argv: &[String]) -> std::process::ExitCode {
    #[cfg(windows)]
    {
        windows_impl::manage(spec, argv)
    }
    #[cfg(not(windows))]
    {
        let _ = (spec, argv);
        eprintln!("service management is only available on Windows");
        std::process::ExitCode::from(1)
    }
}

#[cfg(windows)]
mod windows_impl {
    use std::ffi::OsStr;
    use std::os::raw::c_void;
    use std::os::windows::ffi::OsStrExt;
    use std::path::{Path, PathBuf};
    use std::ptr;
    use std::time::{Duration, Instant};

    use windows_service::service::{
        Service, ServiceAccess, ServiceAction, ServiceActionType, ServiceErrorControl,
        ServiceFailureActions, ServiceFailureResetPeriod, ServiceInfo, ServiceStartType,
        ServiceState, ServiceType,
    };
    use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};
    use windows_service::Error as ScError;

    use super::ServiceSpec;

    // Win32 error codes we match on.
    const ERROR_SERVICE_ALREADY_RUNNING: i32 = 1056;
    const ERROR_SERVICE_DOES_NOT_EXIST: i32 = 1060;
    const ERROR_SERVICE_EXISTS: i32 = 1073;
    /// UAC prompt declined.
    const ERROR_CANCELLED: i32 = 1223;

    const WAIT_STATE_TIMEOUT: Duration = Duration::from_secs(30);

    /// What an action produced: controls both the exit code and whether the
    /// message goes to stdout (a valid answer) or stderr (a failure).
    enum Outcome {
        Success(String),
        /// Valid answer, but the answer is "not running" (exit code 1).
        NotRunning(String),
        Failure(String),
    }

    pub(super) fn manage(spec: &ServiceSpec, argv: &[String]) -> std::process::ExitCode {
        // The elevated relaunch passes `--elevate-log <path>`; strip it here
        // so the action dispatch never sees it, and remember where to mirror
        // the final result (the non-elevated parent prints it after the UAC
        // child exits, because the child's console window closes at once).
        let mut argv: Vec<String> = argv.to_vec();
        let mut elevate_log: Option<PathBuf> = None;
        if let Some(pos) = argv.iter().position(|a| a == "--elevate-log") {
            if let Some(path) = argv.get(pos + 1) {
                elevate_log = Some(PathBuf::from(path));
                argv.drain(pos..pos + 2);
            } else {
                argv.drain(pos..);
            }
        }

        // `install --dir <path>`: deploy into another directory (copy the
        // binaries there first) instead of registering the running copy.
        let mut target_dir: Option<PathBuf> = None;
        if let Some(pos) = argv.iter().position(|a| a == "--dir") {
            if let Some(path) = argv.get(pos + 1) {
                let p = PathBuf::from(path);
                let abs = if p.is_absolute() {
                    p
                } else {
                    std::env::current_dir()
                        .map(|cwd| cwd.join(&p))
                        .unwrap_or(p)
                };
                target_dir = Some(abs);
                argv.drain(pos..pos + 2);
            } else {
                argv.drain(pos..);
            }
        }

        let action = argv.first().map(String::as_str).unwrap_or("");
        match action {
            "install" | "uninstall" | "start" | "stop" | "restart" => {
                if !is_elevated() {
                    return relaunch_elevated(&argv, target_dir.as_deref());
                }
            }
            "status" => {}
            _ => {
                eprintln!(
                    "Usage: {} service install [--dir <path>] | uninstall | \
                     status | start | stop | restart",
                    spec.name
                );
                return std::process::ExitCode::from(2);
            }
        }

        let outcome = match action {
            "install" => install(spec, target_dir),
            "uninstall" => uninstall(spec),
            "start" => start(spec),
            "stop" => stop(spec),
            "restart" => restart(spec),
            "status" => status(spec),
            _ => unreachable!(),
        };

        let (code, message, stderr) = match outcome {
            Outcome::Success(msg) => (0u8, msg, false),
            Outcome::NotRunning(msg) => (1, msg, false),
            Outcome::Failure(msg) => (1, msg, true),
        };

        // Mirror into the elevation log so the parent can show it.
        if let Some(log) = &elevate_log {
            let _ = std::fs::write(log, format!("{}\n", message));
        }

        if stderr {
            eprintln!("{}", message);
        } else {
            println!("{}", message);
        }
        std::process::ExitCode::from(code)
    }

    // ---------------------------------------------------------------
    // Actions
    // ---------------------------------------------------------------

    fn install(spec: &ServiceSpec, target_dir: Option<PathBuf>) -> Outcome {
        let r: Result<String, String> = (|| {
            let current_exe = std::env::current_exe()
                .map_err(|e| format!("cannot locate own executable: {}", e))?;
            let source_dir = current_exe
                .parent()
                .ok_or_else(|| "executable has no parent directory".to_string())?
                .to_path_buf();
            let target_dir = target_dir.unwrap_or_else(|| source_dir.clone());

            // Deploying into another directory: stop whatever would lock the
            // executable files, then copy the binaries (this one plus its
            // companion) over before registering the service.
            let mut stopped: Vec<&'static str> = vec![];
            if !same_dir(&source_dir, &target_dir) {
                stopped = stop_for_upgrade();
                copy_binaries(&source_dir, &target_dir)?;
            }

            let exe_name = current_exe
                .file_name()
                .ok_or_else(|| "executable has no file name".to_string())?;
            let info = ServiceInfo {
                name: spec.name.into(),
                display_name: spec.display_name.into(),
                service_type: ServiceType::OWN_PROCESS,
                start_type: ServiceStartType::AutoStart,
                error_control: ServiceErrorControl::Normal,
                executable_path: target_dir.join(exe_name),
                launch_arguments: (spec.launch_arguments)(&target_dir),
                dependencies: vec![],
                account_name: None,
                account_password: None,
            };

            ensure_layout(&target_dir)?;

            let mgr = ServiceManager::local_computer(
                None::<&OsStr>,
                ServiceManagerAccess::CREATE_SERVICE | ServiceManagerAccess::CONNECT,
            )
            .map_err(|e| format!("cannot access the service control manager: {}", e))?;

            // Register, or rewrite an existing (possibly broken) entry in
            // place so ImagePath and arguments always match this executable.
            let service = match mgr.create_service(&info, ServiceAccess::ALL_ACCESS) {
                Ok(service) => service,
                Err(ScError::Winapi(e)) if e.raw_os_error() == Some(ERROR_SERVICE_EXISTS) => {
                    let service = mgr
                        .open_service(spec.name, ServiceAccess::ALL_ACCESS)
                        .map_err(|e| format!("cannot open existing service: {}", e))?;
                    service
                        .change_config(&info)
                        .map_err(|e| format!("cannot update service configuration: {}", e))?;
                    service
                }
                Err(e) => return Err(format!("cannot create service: {}", e)),
            };

            service
                .set_description(spec.description)
                .map_err(|e| format!("cannot set description: {}", e))?;

            // Restart on failure (three times, 5 s apart), counter reset daily.
            let restart = || ServiceAction {
                action_type: ServiceActionType::Restart,
                delay: Duration::from_secs(5),
            };
            service
                .update_failure_actions(ServiceFailureActions {
                    reset_period: ServiceFailureResetPeriod::After(Duration::from_secs(86_400)),
                    reboot_msg: None,
                    command: None,
                    actions: Some(vec![restart(), restart(), restart()]),
                })
                .map_err(|e| format!("cannot set failure actions: {}", e))?;

            // Start it unless it is already up.
            if query_state(&service)? != ServiceState::Running {
                start_service(&service)?;
            }

            let mut message = format!(
                "Service '{}' installed and running ({}).",
                spec.name, spec.display_name
            );
            // Services stopped to unlock their executables are not restarted
            // by this command; tell the operator how to bring them back.
            let others: Vec<&str> = stopped
                .into_iter()
                .filter(|name| *name != spec.name)
                .collect();
            if !others.is_empty() {
                message.push_str(&format!(
                    "\nnote: {} was stopped so its executable could be replaced; \
                     run its 'service install' to start it again",
                    others.join(" and ")
                ));
            }
            Ok(message)
        })();
        match r {
            Ok(msg) => Outcome::Success(msg),
            Err(err) => Outcome::Failure(err),
        }
    }

    fn uninstall(spec: &ServiceSpec) -> Outcome {
        let r: Result<String, String> = (|| {
            let mgr = connect()?;
            let service = match mgr.open_service(spec.name, ServiceAccess::ALL_ACCESS) {
                Ok(service) => service,
                Err(ScError::Winapi(e))
                    if e.raw_os_error() == Some(ERROR_SERVICE_DOES_NOT_EXIST) =>
                {
                    return Ok(format!("Service '{}' is not installed.", spec.name));
                }
                Err(e) => return Err(format!("cannot open service: {}", e)),
            };

            if query_state(&service)? != ServiceState::Stopped {
                // Ignore "not active" races; the delete below is what matters.
                let _ = service.stop();
                if !wait_for_state(&service, ServiceState::Stopped, WAIT_STATE_TIMEOUT) {
                    return Err(format!(
                        "service '{}' did not stop within {}s",
                        spec.name,
                        WAIT_STATE_TIMEOUT.as_secs()
                    ));
                }
            }

            service
                .delete()
                .map_err(|e| format!("cannot remove service: {}", e))?;
            Ok(format!("Service '{}' stopped and removed.", spec.name))
        })();
        match r {
            Ok(msg) => Outcome::Success(msg),
            Err(err) => Outcome::Failure(err),
        }
    }

    fn start(spec: &ServiceSpec) -> Outcome {
        let r: Result<String, String> = (|| {
            let service = open(spec, ServiceAccess::START | ServiceAccess::QUERY_STATUS)?;
            if query_state(&service)? == ServiceState::Running {
                return Ok(format!("Service '{}' is already running.", spec.name));
            }
            start_service(&service)?;
            Ok(format!("Service '{}' started.", spec.name))
        })();
        match r {
            Ok(msg) => Outcome::Success(msg),
            Err(err) => Outcome::Failure(err),
        }
    }

    fn stop(spec: &ServiceSpec) -> Outcome {
        let r: Result<String, String> = (|| {
            let service = open(spec, ServiceAccess::STOP | ServiceAccess::QUERY_STATUS)?;
            if query_state(&service)? == ServiceState::Stopped {
                return Ok(format!("Service '{}' is already stopped.", spec.name));
            }
            service
                .stop()
                .map_err(|e| format!("stop request failed: {}", e))?;
            if !wait_for_state(&service, ServiceState::Stopped, WAIT_STATE_TIMEOUT) {
                return Err(format!(
                    "service '{}' is still stopping after {}s",
                    spec.name,
                    WAIT_STATE_TIMEOUT.as_secs()
                ));
            }
            Ok(format!("Service '{}' stopped.", spec.name))
        })();
        match r {
            Ok(msg) => Outcome::Success(msg),
            Err(err) => Outcome::Failure(err),
        }
    }

    fn restart(spec: &ServiceSpec) -> Outcome {
        let r: Result<String, String> = (|| {
            let service = open(
                spec,
                ServiceAccess::START | ServiceAccess::STOP | ServiceAccess::QUERY_STATUS,
            )?;
            if query_state(&service)? != ServiceState::Stopped {
                let _ = service.stop();
                if !wait_for_state(&service, ServiceState::Stopped, WAIT_STATE_TIMEOUT) {
                    return Err(format!(
                        "service '{}' did not stop within {}s",
                        spec.name,
                        WAIT_STATE_TIMEOUT.as_secs()
                    ));
                }
            }
            start_service(&service)?;
            Ok(format!("Service '{}' restarted.", spec.name))
        })();
        match r {
            Ok(msg) => Outcome::Success(msg),
            Err(err) => Outcome::Failure(err),
        }
    }

    fn status(spec: &ServiceSpec) -> Outcome {
        let service = match open(spec, ServiceAccess::QUERY_STATUS) {
            Ok(service) => service,
            Err(err) => return Outcome::Failure(err),
        };
        match query_state(&service) {
            Ok(ServiceState::Running) => {
                Outcome::Success(format!("Service '{}': RUNNING", spec.name))
            }
            Ok(state) => Outcome::NotRunning(format!(
                "Service '{}': {}",
                spec.name,
                state_name(state)
            )),
            Err(err) => Outcome::Failure(err),
        }
    }

    // ---------------------------------------------------------------
    // SCM helpers
    // ---------------------------------------------------------------

    fn connect() -> Result<ServiceManager, String> {
        ServiceManager::local_computer(None::<&OsStr>, ServiceManagerAccess::CONNECT)
            .map_err(|e| format!("cannot access the service control manager: {}", e))
    }

    fn open(spec: &ServiceSpec, access: ServiceAccess) -> Result<Service, String> {
        connect()?
            .open_service(spec.name, access)
            .map_err(|e| match &e {
                ScError::Winapi(io) if io.raw_os_error() == Some(ERROR_SERVICE_DOES_NOT_EXIST) => {
                    format!(
                        "service '{}' is not installed (run 'service install')",
                        spec.name
                    )
                }
                other => format!("cannot open service '{}': {}", spec.name, other),
            })
    }

    fn query_state(service: &Service) -> Result<ServiceState, String> {
        service
            .query_status()
            .map(|s| s.current_state)
            .map_err(|e| format!("cannot query service state: {}", e))
    }

    fn state_name(state: ServiceState) -> &'static str {
        match state {
            ServiceState::Stopped => "STOPPED",
            ServiceState::StartPending => "START_PENDING",
            ServiceState::StopPending => "STOP_PENDING",
            ServiceState::Running => "RUNNING",
            ServiceState::ContinuePending => "CONTINUE_PENDING",
            ServiceState::PausePending => "PAUSE_PENDING",
            ServiceState::Paused => "PAUSED",
        }
    }

    /// Start the service and verify it *stays* up: our binaries report
    /// `Running` before binding their ports, so a busy port or a bad
    /// document root shows up as the process exiting right afterwards.
    fn start_service(service: &Service) -> Result<(), String> {
        if let Err(e) = service.start(&[] as &[&OsStr]) {
            match &e {
                ScError::Winapi(io)
                    if io.raw_os_error() == Some(ERROR_SERVICE_ALREADY_RUNNING) => {}
                other => return Err(format!("start request failed: {}", other)),
            }
        }

        if !wait_for_state(service, ServiceState::Running, WAIT_STATE_TIMEOUT) {
            return Err("service did not reach RUNNING".to_string());
        }
        // Give the work item time to bind its listeners.
        std::thread::sleep(Duration::from_millis(1500));
        let state = query_state(service)?;
        if state != ServiceState::Running {
            return Err(format!(
                "service exited right after starting ({}); check the log in \
                 the 'logs' folder next to the executable and that the port \
                 is free",
                state_name(state)
            ));
        }
        Ok(())
    }

    fn wait_for_state(service: &Service, target: ServiceState, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        loop {
            match service.query_status() {
                Ok(status) if status.current_state == target => return true,
                Ok(_) => {}
                Err(_) => return false,
            }
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    }

    // ---------------------------------------------------------------
    // Install layout: the directories the services expect to find
    // ---------------------------------------------------------------

    fn ensure_layout(dir: &Path) -> Result<(), String> {
        for sub in ["data", "logs", "config", "sites/default"] {
            let path = dir.join(sub);
            std::fs::create_dir_all(&path)
                .map_err(|e| format!("cannot create {}: {}", path.display(), e))?;
        }

        // Default document root for the main server (it refuses to start
        // without --root). Never overwrite an existing site.
        let index = dir.join("sites/default/index.php");
        if !index.exists() {
            std::fs::write(
                &index,
                "<?php\n\
                 // Default LarvaPHP site. Replace with your application, or\n\
                 // manage sites from the panel at http://<host>:9000/\n\
                 phpinfo();\n",
            )
            .map_err(|e| format!("cannot write {}: {}", index.display(), e))?;
        }
        Ok(())
    }

    // ---------------------------------------------------------------
    // `install --dir <path>`: deploy the binaries elsewhere
    // ---------------------------------------------------------------

    /// The LarvaPHP services and their executables; an upgrade into another
    /// directory must stop whichever of them is running (Windows keeps the
    /// image file of a running executable locked) before copying.
    const LARVA_SERVICES: [&str; 2] = ["LarvaPHP", "LarvaPHP Panel"];
    const COMPANION_EXES: [&str; 2] = ["larva-php.exe", "larva-php-panel.exe"];

    /// Stop every running LarvaPHP service; returns the ones actually
    /// stopped. Best effort: a service that will not stop simply makes the
    /// subsequent copy fail with a clear error.
    fn stop_for_upgrade() -> Vec<&'static str> {
        let mut stopped = Vec::new();
        for name in LARVA_SERVICES {
            let mgr = match ServiceManager::local_computer(
                None::<&OsStr>,
                ServiceManagerAccess::CONNECT,
            ) {
                Ok(mgr) => mgr,
                Err(_) => continue,
            };
            let service =
                match mgr.open_service(name, ServiceAccess::STOP | ServiceAccess::QUERY_STATUS) {
                    Ok(service) => service,
                    Err(_) => continue,
                };
            match service.query_status() {
                Ok(status) if status.current_state != ServiceState::Stopped => {}
                _ => continue,
            }
            let _ = service.stop();
            if wait_for_state(&service, ServiceState::Stopped, WAIT_STATE_TIMEOUT) {
                stopped.push(name);
            }
        }
        stopped
    }

    /// Copy this binary and its companion (when present) into `target`.
    fn copy_binaries(source: &Path, target: &Path) -> Result<(), String> {
        std::fs::create_dir_all(target)
            .map_err(|e| format!("cannot create {}: {}", target.display(), e))?;
        for name in COMPANION_EXES {
            let src = source.join(name);
            if !src.exists() {
                continue;
            }
            let dst = target.join(name);
            std::fs::copy(&src, &dst).map_err(|e| {
                format!(
                    "cannot copy {} to {}: {} (is a service still running?)",
                    src.display(),
                    dst.display(),
                    e
                )
            })?;
        }
        Ok(())
    }

    /// Windows paths compare case-insensitively; ignore trailing separators.
    fn same_dir(a: &Path, b: &Path) -> bool {
        let normalize = |p: &Path| {
            p.to_string_lossy()
                .trim_end_matches(['\\', '/'])
                .to_ascii_lowercase()
        };
        normalize(a) == normalize(b)
    }

    // ---------------------------------------------------------------
    // Elevation (UAC)
    // ---------------------------------------------------------------

    fn is_elevated() -> bool {
        unsafe {
            let mut token: *mut c_void = ptr::null_mut();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
                return false;
            }
            let mut elevated: u32 = 0;
            let mut needed: u32 = 0;
            let ok = GetTokenInformation(
                token,
                TOKEN_ELEVATION_CLASS,
                &mut elevated as *mut u32 as *mut c_void,
                std::mem::size_of::<u32>() as u32,
                &mut needed,
            );
            CloseHandle(token);
            ok != 0 && elevated != 0
        }
    }

    /// Re-run this same subcommand in an elevated process (UAC prompt) and
    /// mirror its output back through the temp log file it writes.
    fn relaunch_elevated(argv: &[String], target_dir: Option<&Path>) -> std::process::ExitCode {
        let exe = match std::env::current_exe() {
            Ok(exe) => exe,
            Err(e) => {
                eprintln!("cannot locate own executable: {}", e);
                return std::process::ExitCode::from(1);
            }
        };

        let log = std::env::temp_dir().join(format!("larva-elevate-{}.log", std::process::id()));
        let _ = std::fs::remove_file(&log);

        let mut tokens: Vec<String> = vec!["service".to_string()];
        tokens.extend(argv.iter().cloned());
        if let Some(dir) = target_dir {
            tokens.push("--dir".to_string());
            tokens.push(dir.to_string_lossy().into_owned());
        }
        tokens.push("--elevate-log".to_string());
        tokens.push(log.to_string_lossy().into_owned());
        let params = tokens
            .iter()
            .map(|t| quote_arg(t))
            .collect::<Vec<_>>()
            .join(" ");

        println!("Administrator privileges are required; requesting elevation (UAC)...");
        let result = unsafe { shell_execute_elevated(&exe, &params) };

        let code = match result {
            Ok(code) => code,
            Err(msg) => {
                eprintln!("{}", msg);
                return std::process::ExitCode::from(1);
            }
        };

        // The elevated copy logs its result; show it here because its own
        // console window closes as soon as it exits.
        match std::fs::read_to_string(&log) {
            Ok(text) => {
                let _ = std::fs::remove_file(&log);
                if code == 0 {
                    print!("{}", text);
                } else {
                    eprint!("{}", text);
                }
            }
            Err(_) if code == 0 => {
                println!("Elevated process finished (exit code {}).", code);
            }
            Err(_) => {
                eprintln!("Elevated process failed (exit code {}).", code);
            }
        }
        std::process::ExitCode::from(code as u8)
    }

    /// Quote one argument for the `lpParameters` command line.
    fn quote_arg(arg: &str) -> String {
        if arg.is_empty() || arg.contains(' ') || arg.contains('"') {
            format!("\"{}\"", arg.replace('"', "\\\""))
        } else {
            arg.to_string()
        }
    }

    /// `ShellExecuteEx("runas")` → wait → exit code of the elevated process.
    unsafe fn shell_execute_elevated(exe: &Path, params: &str) -> Result<u32, String> {
        let verb: Vec<u16> = "runas".encode_utf16().chain(std::iter::once(0)).collect();
        let file: Vec<u16> = exe
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let parameters: Vec<u16> = params.encode_utf16().chain(std::iter::once(0)).collect();

        let mut info = ShellExecuteInfoW {
            cb_size: std::mem::size_of::<ShellExecuteInfoW>() as u32,
            f_mask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_FLAG_NO_UI,
            hwnd: ptr::null_mut(),
            lp_verb: verb.as_ptr(),
            lp_file: file.as_ptr(),
            lp_parameters: parameters.as_ptr(),
            lp_directory: ptr::null(),
            n_show: SW_SHOWNORMAL,
            h_inst_app: ptr::null_mut(),
            lp_id_list: ptr::null_mut(),
            lp_class: ptr::null(),
            hkey_class: ptr::null_mut(),
            dw_hot_key: 0,
            h_icon: ptr::null_mut(),
            h_process: ptr::null_mut(),
        };

        if ShellExecuteExW(&mut info) == 0 {
            let err = std::io::Error::last_os_error();
            return Err(match err.raw_os_error() {
                Some(ERROR_CANCELLED) => {
                    "elevation was cancelled (UAC prompt declined)".to_string()
                }
                _ => format!("cannot launch elevated process: {}", err),
            });
        }
        if info.h_process.is_null() {
            return Err("no process handle from the elevated launch".to_string());
        }
        WaitForSingleObject(info.h_process, INFINITE);
        let mut code: u32 = 1;
        GetExitCodeProcess(info.h_process, &mut code);
        CloseHandle(info.h_process);
        Ok(code)
    }

    // ---------------------------------------------------------------
    // Minimal Win32 FFI (the libraries are already linked by the
    // windows-service crate dependency)
    // ---------------------------------------------------------------

    const TOKEN_QUERY: u32 = 0x0008;
    /// `TokenElevation` in the TOKEN_INFORMATION_CLASS enum.
    const TOKEN_ELEVATION_CLASS: i32 = 20;
    const SEE_MASK_NOCLOSEPROCESS: u32 = 0x0000_0040;
    const SEE_MASK_FLAG_NO_UI: u32 = 0x0000_0400;
    const SW_SHOWNORMAL: i32 = 1;
    const INFINITE: u32 = 0xFFFF_FFFF;

    #[repr(C)]
    struct ShellExecuteInfoW {
        cb_size: u32,
        f_mask: u32,
        hwnd: *mut c_void,
        lp_verb: *const u16,
        lp_file: *const u16,
        lp_parameters: *const u16,
        lp_directory: *const u16,
        n_show: i32,
        h_inst_app: *mut c_void,
        lp_id_list: *mut c_void,
        lp_class: *const u16,
        hkey_class: *mut c_void,
        dw_hot_key: u32,
        h_icon: *mut c_void,
        h_process: *mut c_void,
    }

    #[link(name = "shell32")]
    extern "system" {
        fn ShellExecuteExW(info: *mut ShellExecuteInfoW) -> i32;
    }

    #[link(name = "advapi32")]
    extern "system" {
        fn OpenProcessToken(process: *mut c_void, access: u32, token: *mut *mut c_void) -> i32;
        fn GetTokenInformation(
            token: *mut c_void,
            info_class: i32,
            info: *mut c_void,
            info_len: u32,
            return_len: *mut u32,
        ) -> i32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentProcess() -> *mut c_void;
        fn CloseHandle(handle: *mut c_void) -> i32;
        fn WaitForSingleObject(handle: *mut c_void, millis: u32) -> u32;
        fn GetExitCodeProcess(handle: *mut c_void, code: *mut u32) -> i32;
    }
}
