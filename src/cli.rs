use clap::{ArgAction, Args};

use crate::config::{AccountConfig, Config, Identity};
use crate::mail::OutgoingMessage;

#[derive(Args, Debug)]
pub struct WatchArgs {
    /// Detach from the terminal and keep watching in the background
    #[arg(short = 'd', long = "daemon")]
    pub daemon: bool,
}

#[derive(Args, Debug)]
pub struct ComposeArgs {
    /// Recipient (repeatable)
    #[arg(short = 't', long = "to", action = ArgAction::Append)]
    pub to: Vec<String>,
    /// Subject line
    #[arg(short = 's', long = "subject")]
    pub subject: Option<String>,
}

/// Set on the detached child spawned by `watch --daemon`.
const DAEMON_ENV: &str = "BAIL_WATCH_DAEMON";

/// True for the detached child spawned by `watch --daemon`.
pub fn is_daemon_child() -> bool {
    std::env::var_os(DAEMON_ENV).is_some()
}

/// Re-run this command detached from the terminal, returning the child PID.
pub fn spawn_daemon() -> Result<u32, String> {
    use std::process::{Command, Stdio};

    let exe = std::env::current_exe()
        .map_err(|error| format!("cannot locate the bail executable: {error}"))?;
    let mut command = Command::new(exe);
    command
        .args(std::env::args_os().skip(1))
        .env(DAEMON_ENV, "1")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // A separate process group keeps the watcher alive when the terminal closes.
        command.process_group(0);
    }
    let child = command
        .spawn()
        .map_err(|error| format!("cannot start the background watcher: {error}"))?;
    Ok(child.id())
}

#[derive(Args, Debug)]
pub struct SendArgs {
    /// Subject line
    #[arg(short = 's', long = "subject")]
    pub subject: Option<String>,
    /// Recipient (repeatable)
    #[arg(short = 't', long = "to", action = ArgAction::Append)]
    pub to: Vec<String>,
    /// Cc recipient (repeatable)
    #[arg(short = 'c', long = "cc", action = ArgAction::Append)]
    pub cc: Vec<String>,
    /// Bcc recipient (repeatable)
    #[arg(short = 'b', long = "bcc", action = ArgAction::Append)]
    pub bcc: Vec<String>,
    /// Attachment path (repeatable)
    #[arg(short = 'a', long = "attachment", action = ArgAction::Append)]
    pub attachment: Vec<String>,
    /// Sender identity email or name
    #[arg(short = 'f', long = "from")]
    pub from: Option<String>,
}

fn select_identity(
    config: &Config,
    from: Option<&str>,
) -> Result<(AccountConfig, Identity), String> {
    if config.accounts.is_empty() {
        return Err("no accounts configured".to_string());
    }
    let Some(from) = from.map(str::trim).filter(|from| !from.is_empty()) else {
        let account = config.accounts[0].clone();
        let identity = Config::effective_identities(&account)
            .get(account.default_identity_index())
            .cloned()
            .ok_or_else(|| "no sender identity configured".to_string())?;
        return Ok((account, identity));
    };

    let target = crate::external::address(from);
    let mut email_matches = Vec::new();
    let mut name_matches = Vec::new();
    for (account_index, account) in config.accounts.iter().enumerate() {
        for (identity_index, identity) in Config::effective_identities(account)
            .into_iter()
            .enumerate()
        {
            if identity.email.eq_ignore_ascii_case(&target) {
                email_matches.push((account_index, identity_index, identity));
            } else if identity.name.eq_ignore_ascii_case(from) {
                name_matches.push((account_index, identity_index, identity));
            }
        }
    }
    let matches = if email_matches.is_empty() {
        name_matches
    } else {
        email_matches
    };
    match matches.len() {
        0 => Err(format!("no configured identity matches {from:?}")),
        1 => {
            let (account_index, _, identity) = matches.into_iter().next().unwrap();
            Ok((config.accounts[account_index].clone(), identity))
        }
        _ => Err(format!("multiple configured identities match {from:?}")),
    }
}

pub async fn send(config: &Config, args: SendArgs, body: String) -> Result<(), String> {
    let (account, identity) = select_identity(config, args.from.as_deref())?;
    if args.to.is_empty() && args.cc.is_empty() && args.bcc.is_empty() {
        return Err("at least one -t/--to, -c/--cc, or -b/--bcc is required".to_string());
    }
    for (kind, list) in [
        ("recipient", &args.to),
        ("Cc recipient", &args.cc),
        ("Bcc recipient", &args.bcc),
    ] {
        for address in list {
            if address.parse::<lettre::Address>().is_err() {
                return Err(format!("invalid {kind} address: {address}"));
            }
        }
    }
    let subject = args.subject.unwrap_or_default();
    if subject.contains('\r') || subject.contains('\n') {
        return Err("subject contains a line break".to_string());
    }

    let mut attachments = Vec::new();
    let mut total = 0u64;
    for raw in &args.attachment {
        let (path, size) = crate::app::resolve_attachment(raw)?;
        total += size;
        if total > crate::mail::smtp::MAX_ATTACHMENT_BYTES {
            return Err("attachments exceed 25 MiB in total".to_string());
        }
        attachments.push(path);
    }

    let message = OutgoingMessage {
        identity,
        to: args.to,
        cc: args.cc,
        bcc: args.bcc,
        subject,
        body,
        attachments,
        in_reply_to: Vec::new(),
        references: Vec::new(),
    };
    let password = if account.outgoing_password().is_empty() {
        crate::config::resolve_password(&account).await?
    } else {
        account.outgoing_password().to_string()
    };
    crate::mail::smtp::send(&account, &message, &password)
        .await
        .map_err(|error| error.to_string())?;
    Ok(())
}

pub async fn check(config: &Config) -> Result<(), String> {
    if config.accounts.is_empty() {
        return Err("no accounts configured".to_string());
    }
    let path = crate::watch::cache_path()?;
    let mut cache = crate::watch::load_cache(&path)?;
    let notifier = crate::watch::DesktopNotifier;
    let mut errors = Vec::new();
    for (index, account) in config.accounts.iter().enumerate() {
        let password = match crate::config::resolve_password(account).await {
            Ok(password) if !password.is_empty() => password,
            Ok(_) => {
                errors.push(format!("{}: incoming password is empty", account.name));
                continue;
            }
            Err(error) => {
                errors.push(format!("{}: {error}", account.name));
                continue;
            }
        };
        let mail = crate::accounts::build_mail(index, account, &password);
        if let Err(error) = crate::watch::scan(
            account,
            mail.as_ref(),
            config.page_size,
            &mut cache,
            &notifier,
        )
        .await
        {
            errors.push(format!("{}: {error}", account.name));
        }
    }
    crate::watch::save_cache(&path, &cache)?;
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("; "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{IncomingConfig, IncomingProtocol, OutgoingConfig, Security};

    fn account(name: &str, identity_name: &str, identity_email: &str) -> AccountConfig {
        AccountConfig {
            name: name.to_string(),
            email: identity_email.to_string(),
            password: "secret".to_string(),
            identities: vec![Identity {
                name: identity_name.to_string(),
                email: identity_email.to_string(),
                signature: None,
            }],
            default_identity: 0,
            incoming: IncomingConfig {
                protocol: IncomingProtocol::Imap,
                host: "imap.example.com".to_string(),
                port: 993,
                security: Security::Ssl,
                username: identity_email.to_string(),
                password: None,
                ca_file: None,
            },
            outgoing: OutgoingConfig {
                host: "smtp.example.com".to_string(),
                port: 465,
                security: Security::Ssl,
                username: identity_email.to_string(),
                password: None,
                ca_file: None,
            },
            trash_folder: None,
            archive_folder: None,
            sent_folder: None,
            drafts_folder: None,
            password_command: None,
        }
    }

    #[test]
    fn selects_identity_by_email_or_name() {
        let config = Config {
            accounts: vec![
                account("one", "First", "first@example.com"),
                account("two", "Second", "second@example.com"),
            ],
            ..Default::default()
        };
        let (_, identity) = select_identity(&config, Some("second@example.com")).unwrap();
        assert_eq!(identity.email, "second@example.com");
        let (_, identity) = select_identity(&config, Some("First")).unwrap();
        assert_eq!(identity.email, "first@example.com");
        assert!(select_identity(&config, Some("missing@example.com")).is_err());
    }

    #[test]
    fn defaults_to_first_account_identity() {
        let config = Config {
            accounts: vec![account("one", "First", "first@example.com")],
            ..Default::default()
        };
        let (account, identity) = select_identity(&config, None).unwrap();
        assert_eq!(account.name, "one");
        assert_eq!(identity.email, "first@example.com");
    }
}
