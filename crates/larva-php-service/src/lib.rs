//! Shared bootstrap for running the LarvaPHP binaries as Windows services.
//!
//! [`run`] starts the given work item either as a Windows service (when the
//! process was launched by the Service Control Manager) or as a plain console
//! program (when launched by hand). Both modes hand the work a
//! [`ServiceContext`] carrying a shutdown signal:
//!
//! * service mode: `Stop`/`Shutdown` control requests from the SCM,
//! * console mode: `Ctrl+C` (a second `Ctrl+C` forces an immediate exit).
//!
//! In service mode the process reports `StartPending` → `Running` →
//! `Stopped` to the SCM, so `net start` / `net stop` behave like they do
//! for any other Windows service. Started by hand the binary behaves
//! exactly like a normal console program.

use std::io::Write;
use std::sync::{Arc, Mutex};

use tokio::sync::watch;

/// Where the current process was started from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunMode {
    /// Started by hand (console window or double-click).
    Console,
    /// Started by the Windows Service Control Manager.
    WindowsService,
}

/// Handed to the work item by [`run`].
#[derive(Debug, Clone)]
pub struct ServiceContext {
    mode: RunMode,
    shutdown: watch::Receiver<bool>,
}

impl ServiceContext {
    /// How the process was started.
    pub fn mode(&self) -> RunMode {
        self.mode
    }

    /// `true` when running as a Windows service.
    pub fn is_service(&self) -> bool {
        self.mode == RunMode::WindowsService
    }

    /// A cloneable receiver that flips to `true` once shutdown is requested.
    pub fn shutdown_receiver(&self) -> watch::Receiver<bool> {
        self.shutdown.clone()
    }
}

/// Resolves when shutdown is requested (service `Stop`/`Shutdown`, or
/// `Ctrl+C` in console mode).
///
/// A vanished sender is *not* a shutdown: if no signal can ever arrive
/// again (for example a console without signal support) the future simply
/// waits forever, which is the pre-service behaviour of these binaries.
pub async fn wait_for_shutdown(mut rx: watch::Receiver<bool>) {
    loop {
        if *rx.borrow() {
            return;
        }
        if rx.changed().await.is_err() {
            std::future::pending::<()>().await;
        }
    }
}

/// Initialize `tracing` for the mode the process runs in.
///
/// Console mode logs to stdout, exactly like `tracing_subscriber::fmt::init()`.
/// A Windows service has no console, so it logs to
/// `<exe dir>\logs\<log_name>.log` instead (falling back to stdout when the
/// file cannot be opened). The file is rotated to `<log_name>.old.log` once
/// it exceeds 16 MiB.
pub fn init_logging(ctx: &ServiceContext, log_name: &str, debug: bool) {
    let level = if debug {
        tracing::Level::DEBUG
    } else {
        tracing::Level::INFO
    };
    // `try_init` instead of `init`: a second call must not panic.
    let subscriber = tracing_subscriber::fmt().with_max_level(level);

    match ctx.mode() {
        RunMode::Console => {
            let _ = subscriber.try_init();
        }
        RunMode::WindowsService => match service_log_file(log_name) {
            Some(file) => {
                let file = Arc::new(Mutex::new(file));
                let _ = subscriber
                    .with_writer(move || FileWriter(file.clone()))
                    .try_init();
            }
            None => {
                let _ = subscriber.try_init();
            }
        },
    }
}

/// Writer handed to the fmt layer; forwards to a shared append-only log file.
struct FileWriter(Arc<Mutex<std::fs::File>>);

impl Write for FileWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .write(buf)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .flush()
    }
}

/// Open (creating if needed) the service log file, rotating a large
/// previous log out of the way first.
fn service_log_file(log_name: &str) -> Option<std::fs::File> {
    let dir = log_dir()?;
    let path = dir.join(format!("{}.log", log_name));
    if let Ok(meta) = std::fs::metadata(&path) {
        if meta.len() > 16 * 1024 * 1024 {
            let _ = std::fs::rename(&path, dir.join(format!("{}.old.log", log_name)));
        }
    }
    std::fs::File::options()
        .create(true)
        .append(true)
        .open(path)
        .ok()
}

/// Directory service logs are written to: `<exe dir>\logs`, falling back to
/// the temp directory when the install directory is not writable.
fn log_dir() -> Option<std::path::PathBuf> {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let dir = dir.join("logs");
            if std::fs::create_dir_all(&dir).is_ok() {
                return Some(dir);
            }
        }
    }
    let dir = std::env::temp_dir().join("larva-php");
    std::fs::create_dir_all(&dir).ok().map(|_| dir)
}

mod manage;
pub use manage::{manage, ServiceSpec};

/// Run `work` on the calling thread, wiring `Ctrl+C` to its shutdown signal.
///
/// The first `Ctrl+C` asks the work to stop gracefully; if it has not
/// finished 15 seconds later the process is force-exited. A second
/// `Ctrl+C` exits immediately.
fn run_console<F>(service_name: &str, work: F) -> std::process::ExitCode
where
    F: FnOnce(ServiceContext) -> std::process::ExitCode,
{
    eprintln!(
        "[{}] running in console mode; press Ctrl+C to stop",
        service_name
    );

    let (tx, rx) = watch::channel(false);
    let name = service_name.to_string();

    std::thread::spawn(move || {
        let rt = match tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        {
            Ok(rt) => rt,
            Err(_) => return,
        };
        rt.block_on(async move {
            let mut stopping = false;
            while tokio::signal::ctrl_c().await.is_ok() {
                if stopping {
                    eprintln!("[{}] second Ctrl+C: forcing exit", name);
                    std::process::exit(130);
                }
                stopping = true;
                let _ = tx.send(true);
                let watchdog = name.clone();
                tokio::spawn(async move {
                    tokio::time::sleep(std::time::Duration::from_secs(15)).await;
                    eprintln!("[{}] shutdown timed out; forcing exit", watchdog);
                    std::process::exit(130);
                });
            }
            // No more signals can arrive; keep the sender alive so the work
            // item never mistakes a vanished channel for a shutdown request.
            std::mem::forget(tx);
        });
    });

    work(ServiceContext {
        mode: RunMode::Console,
        shutdown: rx,
    })
}

/// Run `work` as a Windows service when the process was started by the
/// Service Control Manager, otherwise (console, or any dispatcher failure)
/// run it directly with `Ctrl+C` wired to its shutdown signal.
///
/// Returns the exit code of `work`.
pub fn run<F>(service_name: &'static str, work: F) -> std::process::ExitCode
where
    F: FnOnce(ServiceContext) -> std::process::ExitCode + Send + 'static,
{
    #[cfg(windows)]
    {
        windows_impl::run(service_name, work)
    }
    #[cfg(not(windows))]
    {
        run_console(service_name, work)
    }
}

#[cfg(windows)]
mod windows_impl {
    use std::ffi::OsString;
    use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
    use std::sync::{Mutex, OnceLock};
    use std::time::Duration;

    use tokio::sync::watch;
    use windows_service::{
        define_windows_service,
        service::{
            ServiceControl, ServiceControlAccept, ServiceExitCode, ServiceState, ServiceStatus,
            ServiceType,
        },
        service_control_handler::{self, ServiceControlHandlerResult, ServiceStatusHandle},
        service_dispatcher,
    };

    use super::{run_console, ServiceContext, RunMode};

    const SERVICE_TYPE: ServiceType = ServiceType::OWN_PROCESS;
    /// How long the SCM is told to wait while we start or drain.
    const WAIT_HINT: Duration = Duration::from_secs(30);

    type WorkItem = Box<dyn FnOnce(ServiceContext) -> std::process::ExitCode + Send>;

    /// The work item stashed here before the dispatcher connects; taken by
    /// [`service_main`] on the SCM thread, or by [`run`] if the process was
    /// not started by the SCM after all.
    static WORK: Mutex<Option<WorkItem>> = Mutex::new(None);
    static SERVICE_NAME: OnceLock<&'static str> = OnceLock::new();
    static STATUS_HANDLE: OnceLock<ServiceStatusHandle> = OnceLock::new();
    /// Set by the control handler so `run_service` can tell an operator
    /// requested stop apart from the work item giving up on its own.
    static STOP_REQUESTED: AtomicBool = AtomicBool::new(false);
    static EXIT_CODE: AtomicI32 = AtomicI32::new(0);

    // `define_windows_service!` generates the `ffi_service_main` entry point
    // the SCM calls; `service_main` below is the real one.
    define_windows_service!(ffi_service_main, service_main);

    pub(super) fn run<F>(service_name: &'static str, work: F) -> std::process::ExitCode
    where
        F: FnOnce(ServiceContext) -> std::process::ExitCode + Send + 'static,
    {
        let _ = SERVICE_NAME.set(service_name);
        *WORK.lock().unwrap_or_else(|e| e.into_inner()) = Some(Box::new(work));

        // Blocks until the service is stopped. On failure the process was
        // not started by the SCM (error 1063 when launched from a console),
        // so fall back to plain console behaviour.
        match service_dispatcher::start(service_name, ffi_service_main) {
            Ok(()) => {
                let code = EXIT_CODE.load(Ordering::SeqCst);
                std::process::ExitCode::from(if code == 0 { 0 } else { 1 })
            }
            Err(err) => {
                // Typically error 1063 (ERROR_FAILED_SERVICE_CONTROLLER_CONNECT):
                // the process was not started by the SCM.
                let detail = match &err {
                    windows_service::Error::Winapi(e) => e.to_string(),
                    other => other.to_string(),
                };
                eprintln!(
                    "[{}] not started by the service control manager ({}); \
                     falling back to console mode",
                    service_name, detail
                );
                let work = WORK
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .take();
                match work {
                    Some(work) => run_console(service_name, work),
                    None => {
                        eprintln!("[{}] work item already consumed", service_name);
                        std::process::ExitCode::from(1)
                    }
                }
            }
        }
    }

    /// Called by the dispatcher on a background thread with the service
    /// arguments. Runs the work item and reports the final state.
    fn service_main(_arguments: Vec<OsString>) {
        let code = run_service();
        EXIT_CODE.store(code, Ordering::SeqCst);
    }

    fn run_service() -> i32 {
        let name = SERVICE_NAME.get().copied().unwrap_or("LarvaPHP");

        let (tx, rx) = watch::channel(false);

        // Runs on the SCM's callback thread while `run_service` below blocks
        // in the work item.
        let event_handler = move |control: ServiceControl| -> ServiceControlHandlerResult {
            match control {
                // Always acknowledge, even though we have nothing to report.
                ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,

                ServiceControl::Stop | ServiceControl::Shutdown | ServiceControl::Preshutdown => {
                    STOP_REQUESTED.store(true, Ordering::SeqCst);
                    let _ = tx.send(true);
                    // Tell the SCM we noticed the request while the server
                    // drains, so the stop is not timed out from under us.
                    if let Some(handle) = STATUS_HANDLE.get() {
                        let _ = handle.set_service_status(ServiceStatus {
                            service_type: SERVICE_TYPE,
                            current_state: ServiceState::StopPending,
                            controls_accepted: ServiceControlAccept::empty(),
                            exit_code: ServiceExitCode::NO_ERROR,
                            checkpoint: 1,
                            wait_hint: WAIT_HINT,
                            process_id: None,
                        });
                    }
                    ServiceControlHandlerResult::NoError
                }

                _ => ServiceControlHandlerResult::NotImplemented,
            }
        };

        let handle = match service_control_handler::register(name, event_handler) {
            Ok(handle) => handle,
            Err(err) => {
                eprintln!("[{}] failed to register control handler: {}", name, err);
                return 1;
            }
        };
        let _ = STATUS_HANDLE.set(handle);

        // StartPending → Running. The work item binds its listeners right
        // away; if that fails it stops again immediately and the failure
        // actions configured on the service take over.
        let _ = handle.set_service_status(ServiceStatus {
            service_type: SERVICE_TYPE,
            current_state: ServiceState::StartPending,
            controls_accepted: ServiceControlAccept::empty(),
            exit_code: ServiceExitCode::NO_ERROR,
            checkpoint: 1,
            wait_hint: WAIT_HINT,
            process_id: None,
        });
        let _ = handle.set_service_status(ServiceStatus {
            service_type: SERVICE_TYPE,
            current_state: ServiceState::Running,
            controls_accepted: ServiceControlAccept::STOP
                | ServiceControlAccept::SHUTDOWN
                | ServiceControlAccept::PRESHUTDOWN,
            exit_code: ServiceExitCode::NO_ERROR,
            checkpoint: 0,
            wait_hint: Duration::default(),
            process_id: None,
        });

        let ctx = ServiceContext {
            mode: RunMode::WindowsService,
            shutdown: rx,
        };

        let work = WORK.lock().unwrap_or_else(|e| e.into_inner()).take();
        let code = match work {
            Some(work) => {
                match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(ctx))) {
                    // The servers only ever return on their own when
                    // something went wrong (bad port, bad config); a
                    // requested stop counts as clean.
                    Ok(_) => {
                        if STOP_REQUESTED.load(Ordering::SeqCst) {
                            0
                        } else {
                            1
                        }
                    }
                    Err(_) => 1,
                }
            }
            None => 1,
        };

        let _ = handle.set_service_status(ServiceStatus {
            service_type: SERVICE_TYPE,
            current_state: ServiceState::Stopped,
            controls_accepted: ServiceControlAccept::empty(),
            exit_code: if code == 0 {
                ServiceExitCode::NO_ERROR
            } else {
                ServiceExitCode::ServiceSpecific(code as u32)
            },
            checkpoint: 0,
            wait_hint: Duration::default(),
            process_id: None,
        });

        code
    }
}
