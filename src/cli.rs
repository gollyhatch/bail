use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use clap::{ArgAction, Args};
use serde::{Deserialize, Serialize};

use crate::config::{AccountConfig, Config, Identity};
use crate::mail::{Envelope, OutgoingMessage};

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
    crate::mail::smtp::send(&account, &message)
        .await
        .map_err(|error| error.to_string())?;
    Ok(())
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct SeenCache {
    seen: BTreeSet<String>,
}

fn cache_path() -> Result<PathBuf, String> {
    let dir = dirs::cache_dir().ok_or_else(|| "cannot locate XDG cache directory".to_string())?;
    Ok(dir.join("bail").join("check-seen.json"))
}

fn load_cache(path: &Path) -> Result<SeenCache, String> {
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map_err(|error| format!("cannot parse {}: {error}", path.display())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(SeenCache::default()),
        Err(error) => Err(format!("cannot read {}: {error}", path.display())),
    }
}

fn save_cache(path: &Path, cache: &SeenCache) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("cannot create {}: {error}", parent.display()))?;
    }
    let bytes = serde_json::to_vec_pretty(cache)
        .map_err(|error| format!("cannot serialize seen-mail cache: {error}"))?;
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, bytes)
        .map_err(|error| format!("cannot write {}: {error}", tmp.display()))?;
    std::fs::rename(&tmp, path)
        .map_err(|error| format!("cannot replace {}: {error}", path.display()))?;
    Ok(())
}

fn mail_key(account: &AccountConfig, envelope: &Envelope) -> String {
    let id = envelope
        .uidl
        .as_deref()
        .map(|uidl| format!("uidl:{uidl}"))
        .unwrap_or_else(|| format!("uid:{}", envelope.uid));
    format!(
        "{}\u{1f}{}\u{1f}INBOX\u{1f}{id}",
        account.name, account.email
    )
}

async fn notify(account: &AccountConfig, envelope: &Envelope) -> Result<(), String> {
    let subject = if envelope.subject.trim().is_empty() {
        "(no subject)"
    } else {
        envelope.subject.trim()
    };
    let summary = format!("New mail: {subject}");
    let body = format!("{} · {}", envelope.sender(), account.name);
    tokio::task::spawn_blocking(move || {
        notify_rust::Notification::new()
            .appname("bail")
            .summary(&summary)
            .body(&body)
            .icon("mail-unread")
            .show()
            .map(|_| ())
            .map_err(|error| format!("notification failed: {error}"))
    })
    .await
    .map_err(|error| format!("notification task failed: {error}"))?
}

pub async fn check(config: &Config) -> Result<(), String> {
    if config.accounts.is_empty() {
        return Err("no accounts configured".to_string());
    }
    let path = cache_path()?;
    let mut cache = load_cache(&path)?;
    let mut errors = Vec::new();
    for (index, account) in config.accounts.iter().enumerate() {
        let password = account.incoming_password();
        if password.is_empty() {
            errors.push(format!("{}: incoming password is empty", account.name));
            continue;
        }
        let mail = crate::accounts::build_mail(index, account, password);
        match mail.fetch_envelopes("INBOX", config.page_size).await {
            Ok(envelopes) => {
                for envelope in envelopes.iter().rev() {
                    let key = mail_key(account, envelope);
                    if cache.seen.contains(&key) {
                        continue;
                    }
                    let subject = if envelope.subject.trim().is_empty() {
                        "(no subject)"
                    } else {
                        envelope.subject.trim()
                    };
                    println!(
                        "New mail: {subject} — {} ({})",
                        envelope.sender(),
                        account.name
                    );
                    match notify(account, envelope).await {
                        Ok(()) => {
                            cache.seen.insert(key);
                        }
                        Err(error) => errors.push(format!("{}: {error}", account.name)),
                    }
                }
            }
            Err(error) => errors.push(format!("{}: {error}", account.name)),
        }
    }
    save_cache(&path, &cache)?;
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

    #[test]
    fn seen_cache_roundtrips() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested").join("check-seen.json");
        let mut cache = SeenCache::default();
        cache.seen.insert("one".to_string());
        cache.seen.insert("two".to_string());
        save_cache(&path, &cache).unwrap();
        let loaded = load_cache(&path).unwrap();
        assert_eq!(loaded.seen, cache.seen);
    }

    #[test]
    fn mail_keys_include_account_and_stable_id() {
        let account = account("one", "First", "first@example.com");
        let mut envelope = Envelope {
            uid: 7,
            ..Envelope::default()
        };
        let by_uid = mail_key(&account, &envelope);
        envelope.uidl = Some("stable".to_string());
        let by_uidl = mail_key(&account, &envelope);
        assert_ne!(by_uid, by_uidl);
        assert!(by_uidl.contains("first@example.com"));
        assert!(by_uidl.contains("stable"));
    }
}
