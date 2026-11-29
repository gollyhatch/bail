use std::io::Read;
use std::process::ExitCode;

use bail::app::App;
use bail::cli::{ComposeArgs, SendArgs, WatchArgs};
use bail::config::{Config, resolve_path};
use clap::{Parser, Subcommand};
use tracing_subscriber::EnvFilter;

#[derive(Parser)]
struct Cli {
    /// Override config file path
    #[arg(long, global = true)]
    config: Option<std::path::PathBuf>,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Send a message without starting the TUI; body is read from stdin
    Send(SendArgs),
    /// Open the compose screen without the mailbox views
    Compose(ComposeArgs),
    /// Check configured inboxes and notify about new mail
    Check,
    /// Watch inboxes over IDLE and notify about new mail as it arrives
    Watch(WatchArgs),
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
    let cli = Cli::parse();
    let path = resolve_path(cli.config);
    let config = match Config::load(&path) {
        Ok(config) => config,
        Err(error) => {
            eprintln!("bail: config {}: {error}", path.display());
            return ExitCode::from(2);
        }
    };
    let _guard = init_tracing();

    if let Some(Command::Watch(args)) = &cli.command
        && args.daemon
        && !bail::cli::is_daemon_child()
    {
        return match bail::cli::spawn_daemon() {
            Ok(pid) => {
                println!("bail: watching in the background (pid {pid})");
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("bail: watch: {error}");
                ExitCode::FAILURE
            }
        };
    }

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

    match cli.command {
        Some(Command::Send(args)) => {
            let mut body = String::new();
            if let Err(error) = std::io::stdin().read_to_string(&mut body) {
                eprintln!("bail: cannot read message body from stdin: {error}");
                return ExitCode::FAILURE;
            }
            return match runtime.block_on(bail::cli::send(&config, args, body)) {
                Ok(()) => {
                    println!("Message sent");
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("bail: send: {error}");
                    ExitCode::FAILURE
                }
            };
        }
        Some(Command::Check) => {
            return match runtime.block_on(bail::cli::check(&config)) {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    eprintln!("bail: check: {error}");
                    ExitCode::FAILURE
                }
            };
        }
        Some(Command::Watch(_)) => {
            return match runtime.block_on(bail::watch::run(&config)) {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    eprintln!("bail: watch: {error}");
                    ExitCode::FAILURE
                }
            };
        }
        Some(Command::Compose(args)) => {
            let draft = bail::mail::ComposeDraft {
                to: args.to,
                subject: args.subject.unwrap_or_default(),
                ..Default::default()
            };
            let result = run_tui(&runtime, config, path, Some(draft));
            return match result {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    eprintln!("bail: {error:#}");
                    ExitCode::FAILURE
                }
            };
        }
        None => {}
    }

    let result = run_tui(&runtime, config, path, None);
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("bail: {error:#}");
            ExitCode::FAILURE
        }
    }
}

fn run_tui(
    runtime: &tokio::runtime::Runtime,
    config: Config,
    path: std::path::PathBuf,
    draft: Option<bail::mail::ComposeDraft>,
) -> anyhow::Result<()> {
    runtime.block_on(async {
        let mut terminal = ratatui::init();
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            ratatui::restore();
            previous(info);
        }));
        let outcome = async {
            let mut app = match draft {
                Some(draft) => App::new_compose(config, path.clone(), draft).await?,
                None => App::new(config, path.clone()).await?,
            };
            app.run(&mut terminal).await
        }
        .await;
        ratatui::restore();
        outcome
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_check_command() {
        let cli = Cli::try_parse_from(["bail", "check"]).unwrap();
        assert!(matches!(cli.command, Some(Command::Check)));
    }

    #[test]
    fn parses_watch_command_and_daemon_flag() {
        let cli = Cli::try_parse_from(["bail", "watch"]).unwrap();
        let Some(Command::Watch(args)) = cli.command else {
            panic!("expected watch command");
        };
        assert!(!args.daemon);

        let cli = Cli::try_parse_from(["bail", "watch", "-d"]).unwrap();
        let Some(Command::Watch(args)) = cli.command else {
            panic!("expected watch command");
        };
        assert!(args.daemon);

        let cli =
            Cli::try_parse_from(["bail", "--config", "/tmp/c.toml", "watch", "--daemon"]).unwrap();
        assert_eq!(
            cli.config.as_deref(),
            Some(std::path::Path::new("/tmp/c.toml"))
        );
        let Some(Command::Watch(args)) = cli.command else {
            panic!("expected watch command");
        };
        assert!(args.daemon);
    }

    #[test]
    fn parses_compose_command() {
        let cli = Cli::try_parse_from(["bail", "compose"]).unwrap();
        let Some(Command::Compose(args)) = cli.command else {
            panic!("expected compose command");
        };
        assert!(args.to.is_empty());
        assert!(args.subject.is_none());

        let cli = Cli::try_parse_from([
            "bail",
            "--config",
            "/tmp/c.toml",
            "compose",
            "-t",
            "one@example.com",
            "--to",
            "two@example.com",
            "-s",
            "Hello",
        ])
        .unwrap();
        assert_eq!(
            cli.config.as_deref(),
            Some(std::path::Path::new("/tmp/c.toml"))
        );
        let Some(Command::Compose(args)) = cli.command else {
            panic!("expected compose command");
        };
        assert_eq!(args.to, ["one@example.com", "two@example.com"]);
        assert_eq!(args.subject.as_deref(), Some("Hello"));
    }

    #[test]
    fn parses_repeatable_send_options() {
        let cli = Cli::try_parse_from([
            "bail",
            "--config",
            "/tmp/config.toml",
            "send",
            "-s",
            "Subject",
            "-t",
            "one@example.com",
            "--to",
            "two@example.com",
            "-c",
            "cc@example.com",
            "-b",
            "bcc@example.com",
            "-a",
            "/tmp/one.txt",
            "--attachment",
            "/tmp/two.txt",
            "-f",
            "me@example.com",
        ])
        .unwrap();
        let Some(Command::Send(args)) = cli.command else {
            panic!("expected send command");
        };
        assert_eq!(args.subject.as_deref(), Some("Subject"));
        assert_eq!(args.to, ["one@example.com", "two@example.com"]);
        assert_eq!(args.cc, ["cc@example.com"]);
        assert_eq!(args.bcc, ["bcc@example.com"]);
        assert_eq!(args.attachment, ["/tmp/one.txt", "/tmp/two.txt"]);
        assert_eq!(args.from.as_deref(), Some("me@example.com"));
    }
}
