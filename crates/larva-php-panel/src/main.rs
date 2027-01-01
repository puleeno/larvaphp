use std::process::ExitCode;

use clap::Parser;

/// LarvaPHP Web Control Panel
#[derive(Parser, Debug)]
#[command(version, about, long_about = None)]
struct Args {
    /// Address to bind the panel server to
    #[arg(short = 'a', long = "addr", default_value = "0.0.0.0:9000")]
    addr: String,

    /// Path to the panel SQLite database
    #[arg(long = "db", default_value = "larva-panel.db")]
    db: String,
}

/// Service name in the Windows SCM (the installer delegates registration
/// to `larva-php-panel.exe service install`, which reads this constant).
const SERVICE_NAME: &str = "LarvaPHP Panel";

/// How this binary registers itself with the Windows SCM. The paths are
/// derived from the executable location so the service always runs the
/// installed copy (same values the NSIS installer used to pass to `sc.exe`).
fn service_spec() -> larva_php_service::ServiceSpec {
    larva_php_service::ServiceSpec {
        name: SERVICE_NAME,
        display_name: "LarvaPHP Web Control Panel",
        description: "LarvaPHP v2 Web Control Panel - CyberPanel/OpenLiteSpeed style GUI",
        launch_arguments: |dir| {
            vec![
                "--addr".into(),
                "0.0.0.0:9000".into(),
                "--db".into(),
                dir.join("data").join("larva-panel.db").into_os_string(),
            ]
        },
    }
}

fn main() -> ExitCode {
    // `service ...` subcommand: manage the Windows service this binary owns.
    // Intercepted before clap so the positional arguments never swallow it.
    let argv: Vec<String> = std::env::args().collect();
    if argv.get(1).map(String::as_str) == Some("service") {
        return larva_php_service::manage(&service_spec(), &argv[2..]);
    }

    let args = Args::parse();

    // Started by the Windows SCM the process runs as a service (reporting
    // RUNNING/STOPPED to `net start`/`net stop`); started by hand it is a
    // normal console program with Ctrl+C wired to the same shutdown signal.
    larva_php_service::run(SERVICE_NAME, move |ctx| {
        larva_php_service::init_logging(&ctx, "larva-php-panel", false);

        // Launch-time OS dependency self-check: verify the VC++ runtime and
        // the active PHP embed layout, and invite an offline repair before
        // the panel serves anything (dialogs only in interactive sessions;
        // as a service the invitation is shown by the dashboard banner).
        larva_php_panel::installer::deps::startup_check();

        let rt = match tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("larva-panel")
            .enable_all()
            .build()
        {
            Ok(rt) => rt,
            Err(e) => {
                tracing::error!("failed to create tokio runtime: {}", e);
                return ExitCode::from(1);
            }
        };

        let shutdown = ctx.shutdown_receiver();
        let result = rt.block_on(larva_php_panel::start_with_shutdown(
            &args.addr,
            None,
            None,
            None,
            None,
            &args.db,
            shutdown,
        ));

        match result {
            Ok(()) => {
                tracing::info!("Panel server stopped");
                ExitCode::SUCCESS
            }
            Err(e) => {
                tracing::error!("Panel server error: {}", e);
                ExitCode::from(1)
            }
        }
    })
}
