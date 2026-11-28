use std::process::ExitCode;

use bail::app::App;
use bail::config::{Config, resolve_path};
use clap::Parser;
use tracing_subscriber::EnvFilter;

#[derive(Parser)]
struct Args {
    /// Override config file path
    #[arg(long)]
    config: Option<std::path::PathBuf>,
}

fn init_tracing() -> Option<tracing_appender::non_blocking::WorkerGuard> {
    let dir = dirs::state_dir()
        .or_else(|| dirs::home_dir().map(|home| home.join(".local/state")))
        .map(|dir| dir.join("bail"))?;
    std::fs::create_dir_all(&dir).ok()?;
    let appender = tracing_appender::rolling::never(&dir, "bail.log");
    let (writer, guard) = tracing_appender::non_blocking(appender);
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(writer)
        .with_ansi(false)
        .try_init();
    Some(guard)
}

fn main() -> ExitCode {
    let args = Args::parse();
    let path = resolve_path(args.config);
    let config = match Config::load(&path) {
        Ok(config) => config,
        Err(error) => {
            eprintln!("bail: config {}: {error}", path.display());
            return ExitCode::from(2);
        }
    };
    let _guard = init_tracing();

    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("bail: cannot start async runtime: {error}");
            return ExitCode::FAILURE;
        }
    };

    let result: anyhow::Result<()> = runtime.block_on(async {
        let mut terminal = ratatui::init();
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            ratatui::restore();
            previous(info);
        }));
        let outcome = async {
            let mut app = App::new(config, path.clone()).await?;
            app.run(&mut terminal).await
        }
        .await;
        ratatui::restore();
        outcome
    });

    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("bail: {error:#}");
            ExitCode::FAILURE
        }
    }
}
