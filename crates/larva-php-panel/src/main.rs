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

fn main() -> ExitCode {
    let args = Args::parse();

    tracing_subscriber::fmt::init();

    let rt = match tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("larva-panel")
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("failed to create tokio runtime: {}", e);
            return ExitCode::from(1);
        }
    };

    let result = rt.block_on(async {
        larva_php_panel::start_with_all(&args.addr, None, None, None, None, &args.db).await
    });

    match result {
        Ok(()) => {
            tracing::info!("Panel server stopped");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("Panel server error: {}", e);
            ExitCode::from(1)
        }
    }
}
