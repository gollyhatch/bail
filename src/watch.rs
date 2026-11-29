use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;

use crate::config::{AccountConfig, Config, IncomingProtocol};
use crate::mail::{AccountId, Envelope, MailAccount};

/// Wait before retrying a dropped IDLE connection.
pub const RETRY_DELAY: Duration = Duration::from_secs(30);
/// Poll interval for POP3 accounts and IMAP servers without IDLE.
pub const POLL_INTERVAL: Duration = Duration::from_secs(60);
/// Re-issue IDLE well before the 30 minute server inactivity limit.
const IDLE_REFRESH: Duration = Duration::from_secs(29 * 60);

/// Mail already reported to the user, shared by `check` and `watch`.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct SeenCache {
    pub seen: BTreeSet<String>,
}

pub fn cache_path() -> Result<PathBuf, String> {
    let dir = dirs::cache_dir().ok_or_else(|| "cannot locate XDG cache directory".to_string())?;
    Ok(dir.join("bail").join("check-seen.toml"))
}

pub fn load_cache(path: &Path) -> Result<SeenCache, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => toml::from_str(&text)
            .map_err(|error| format!("cannot parse {}: {error}", path.display())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(SeenCache::default()),
        Err(error) => Err(format!("cannot read {}: {error}", path.display())),
    }
}

pub fn save_cache(path: &Path, cache: &SeenCache) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("cannot create {}: {error}", parent.display()))?;
    }
    let text = toml::to_string_pretty(cache)
        .map_err(|error| format!("cannot serialize seen-mail cache: {error}"))?;
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, text)
        .map_err(|error| format!("cannot write {}: {error}", tmp.display()))?;
    std::fs::rename(&tmp, path)
        .map_err(|error| format!("cannot replace {}: {error}", path.display()))?;
    Ok(())
}

pub fn mail_key(account: &AccountConfig, envelope: &Envelope) -> String {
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

fn display_subject(envelope: &Envelope) -> &str {
    let subject = envelope.subject.trim();
    if subject.is_empty() {
        "(no subject)"
    } else {
        subject
    }
}

/// Delivery channel for new mail; the watcher only observes envelopes.
#[async_trait::async_trait]
pub trait Notifier: Send + Sync {
    async fn notify(&self, account: &AccountConfig, envelope: &Envelope) -> Result<(), String>;
}

/// True when desktop notifications are switched off for this process.
///
/// `BAIL_NO_NOTIFY=1` keeps the stdout output (useful for scripts, tests and
/// `watch --daemon` under a compositor without a notification daemon).
pub fn notifications_disabled() -> bool {
    notify_off(std::env::var("BAIL_NO_NOTIFY").ok().as_deref())
}

fn notify_off(value: Option<&str>) -> bool {
    match value {
        Some(value) => {
            let value = value.trim();
            !value.is_empty() && value != "0"
        }
        None => false,
    }
}

/// Prints new mail and raises a desktop notification.
pub struct DesktopNotifier;

#[async_trait::async_trait]
impl Notifier for DesktopNotifier {
    async fn notify(&self, account: &AccountConfig, envelope: &Envelope) -> Result<(), String> {
        let subject = display_subject(envelope).to_string();
        let summary = format!("New mail: {subject}");
        let body = format!("{} · {}", envelope.sender(), account.name);
        println!(
            "New mail: {subject} — {} ({})",
            envelope.sender(),
            account.name
        );
        if notifications_disabled() {
            return Ok(());
        }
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
}

/// Apply an action chosen on a desktop notification to a single message.
pub async fn run_notification_action(
    mail: &dyn MailAccount,
    folder: &str,
    uid: u32,
    action: &str,
    archive: Option<&str>,
) -> Result<(), String> {
    match action {
        "mark-read" => mail
            .set_flags(folder, uid, &[crate::mail::Flag::Seen], &[])
            .await
            .map_err(|error| error.to_string()),
        "archive" => {
            let dest = archive.ok_or_else(|| "no archive folder configured".to_string())?;
            mail.move_message(folder, uid, dest)
                .await
                .map_err(|error| error.to_string())
        }
        _ => Ok(()),
    }
}

/// Desktop notifications that can mark a message read or archive it.
pub struct WatchNotifier {
    pub mail: Arc<dyn MailAccount>,
    pub archive: Option<String>,
}

#[async_trait::async_trait]
impl Notifier for WatchNotifier {
    async fn notify(&self, account: &AccountConfig, envelope: &Envelope) -> Result<(), String> {
        let subject = display_subject(envelope).to_string();
        let summary = format!("New mail: {subject}");
        let body = format!("{} · {}", envelope.sender(), account.name);
        println!(
            "New mail: {subject} — {} ({})",
            envelope.sender(),
            account.name
        );
        if notifications_disabled() {
            return Ok(());
        }
        let uid = envelope.uid;
        let folder = "INBOX".to_string();
        let mail = self.mail.clone();
        let archive = self.archive.clone();
        // `wait_for_action` blocks, so it runs on a blocking thread. The handle
        // captured here lets that closure queue the action on the async side.
        let runtime = tokio::runtime::Handle::current();
        let (shown_tx, shown_rx) = tokio::sync::oneshot::channel::<Result<(), String>>();
        tokio::task::spawn_blocking(move || {
            let mut notification = notify_rust::Notification::new();
            notification
                .appname("bail")
                .summary(&summary)
                .body(&body)
                .icon("mail-unread")
                .action("mark-read", "Mark read");
            if archive.is_some() {
                notification.action("archive", "Archive");
            }
            let handle = match notification.show() {
                Ok(handle) => handle,
                Err(error) => {
                    let _ = shown_tx.send(Err(format!("notification failed: {error}")));
                    return;
                }
            };
            let _ = shown_tx.send(Ok(()));
            handle.wait_for_action(move |action| {
                let action = action.to_string();
                let mail = mail.clone();
                let archive = archive.clone();
                let folder = folder.clone();
                let runtime = runtime.clone();
                runtime.spawn(async move {
                    if let Err(error) = run_notification_action(
                        mail.as_ref(),
                        &folder,
                        uid,
                        &action,
                        archive.as_deref(),
                    )
                    .await
                    {
                        tracing::warn!("notification action failed: {error}");
                    }
                });
            });
        });
        shown_rx
            .await
            .map_err(|_| "notification task failed".to_string())?
    }
}

/// Envelopes the cache has not reported yet, oldest first.
pub fn pending<'a>(
    cache: &SeenCache,
    account: &AccountConfig,
    envelopes: &'a [Envelope],
) -> Vec<&'a Envelope> {
    envelopes
        .iter()
        .rev()
        .filter(|envelope| !cache.seen.contains(&mail_key(account, envelope)))
        .collect()
}

/// Fetch the inbox once and notify about every previously unreported message.
pub async fn scan(
    account: &AccountConfig,
    mail: &dyn MailAccount,
    page_size: usize,
    cache: &mut SeenCache,
    notifier: &dyn Notifier,
) -> Result<usize, String> {
    let envelopes = mail
        .fetch_envelopes("INBOX", page_size)
        .await
        .map_err(|error| error.to_string())?;
    let mut delivered = 0;
    let mut errors = Vec::new();
    for envelope in pending(cache, account, &envelopes) {
        match notifier.notify(account, envelope).await {
            Ok(()) => {
                cache.seen.insert(mail_key(account, envelope));
                delivered += 1;
            }
            Err(error) => errors.push(error),
        }
    }
    if errors.is_empty() {
        Ok(delivered)
    } else {
        Err(errors.join("; "))
    }
}

async fn scan_once(
    account: &AccountConfig,
    mail: &dyn MailAccount,
    page_size: usize,
    cache: &Mutex<SeenCache>,
    cache_path: &Path,
    notifier: &dyn Notifier,
) {
    let mut cache = cache.lock().await;
    match scan(account, mail, page_size, &mut cache, notifier).await {
        Ok(0) => {}
        Ok(delivered) => {
            tracing::info!(account = %account.name, delivered, "reported new mail");
            if let Err(error) = save_cache(cache_path, &cache) {
                tracing::warn!("watch: {error}");
            }
        }
        Err(error) => tracing::warn!(account = %account.name, "watch: scan failed: {error}"),
    }
}

enum IdleEnd {
    Unsupported,
    Disconnected,
}

/// Keep one account watched: IDLE when possible, polling otherwise.
pub async fn watch_account(
    account: &AccountConfig,
    password: &str,
    mail: Arc<dyn MailAccount>,
    page_size: usize,
    cache: &Mutex<SeenCache>,
    cache_path: &Path,
    notifier: &dyn Notifier,
) -> Result<(), String> {
    if password.is_empty() {
        return Err("incoming password is empty".to_string());
    }
    if account.incoming.protocol == IncomingProtocol::Pop3 {
        poll(
            account,
            mail.as_ref(),
            page_size,
            cache,
            cache_path,
            notifier,
        )
        .await;
    }
    loop {
        match idle_until_change(
            account,
            password,
            mail.as_ref(),
            page_size,
            cache,
            cache_path,
            notifier,
        )
        .await
        {
            IdleEnd::Unsupported => {
                tracing::warn!(
                    account = %account.name,
                    "server does not support IDLE; polling every {}s",
                    POLL_INTERVAL.as_secs()
                );
                poll(
                    account,
                    mail.as_ref(),
                    page_size,
                    cache,
                    cache_path,
                    notifier,
                )
                .await;
            }
            IdleEnd::Disconnected => tokio::time::sleep(RETRY_DELAY).await,
        }
    }
}

/// Open an IDLE connection, report activity, and reconnect when it drops.
async fn idle_until_change(
    account: &AccountConfig,
    password: &str,
    mail: &dyn MailAccount,
    page_size: usize,
    cache: &Mutex<SeenCache>,
    cache_path: &Path,
    notifier: &dyn Notifier,
) -> IdleEnd {
    use async_imap::extensions::idle::IdleResponse;

    let mut session = match crate::mail::imap::connect(&account.incoming, password).await {
        Ok(session) => session,
        Err(error) => {
            tracing::warn!(account = %account.name, "watch: connect failed: {error}");
            return IdleEnd::Disconnected;
        }
    };
    let capabilities = match session.capabilities().await {
        Ok(capabilities) => capabilities,
        Err(error) => {
            tracing::warn!(account = %account.name, "watch: capability check failed: {error}");
            let _ = session.logout().await;
            return IdleEnd::Disconnected;
        }
    };
    if !capabilities.has_str("IDLE") {
        let _ = session.logout().await;
        return IdleEnd::Unsupported;
    }
    if let Err(error) = session.select("INBOX").await {
        tracing::warn!(account = %account.name, "watch: cannot select INBOX: {error}");
        let _ = session.logout().await;
        return IdleEnd::Disconnected;
    }
    // Catch up on anything that arrived while the watcher was away.
    scan_once(account, mail, page_size, cache, cache_path, notifier).await;
    loop {
        let mut handle = session.idle();
        if let Err(error) = handle.init().await {
            tracing::warn!(account = %account.name, "watch: IDLE failed: {error}");
            return IdleEnd::Disconnected;
        }
        let (wait, _interrupt) = handle.wait_with_timeout(IDLE_REFRESH);
        let response = wait.await;
        session = match handle.done().await {
            Ok(session) => session,
            Err(error) => {
                tracing::warn!(account = %account.name, "watch: IDLE close failed: {error}");
                return IdleEnd::Disconnected;
            }
        };
        match response {
            Ok(IdleResponse::NewData(_)) => {
                scan_once(account, mail, page_size, cache, cache_path, notifier).await;
            }
            Ok(_) => {}
            Err(error) => {
                tracing::warn!(account = %account.name, "watch: IDLE wait failed: {error}");
                return IdleEnd::Disconnected;
            }
        }
    }
}

async fn poll(
    account: &AccountConfig,
    mail: &dyn MailAccount,
    page_size: usize,
    cache: &Mutex<SeenCache>,
    cache_path: &Path,
    notifier: &dyn Notifier,
) -> ! {
    loop {
        scan_once(account, mail, page_size, cache, cache_path, notifier).await;
        tokio::time::sleep(POLL_INTERVAL).await;
    }
}

/// Watch every configured account until the process is terminated.
pub async fn run(config: &Config) -> Result<(), String> {
    if config.accounts.is_empty() {
        return Err("no accounts configured".to_string());
    }
    let path = cache_path()?;
    let cache = Mutex::new(load_cache(&path)?);
    let mut watchable: Vec<(AccountId, &AccountConfig, String)> = Vec::new();
    for (index, account) in config.accounts.iter().enumerate() {
        if account.incoming_password().is_empty() && account.password_command.is_none() {
            continue;
        }
        match crate::config::resolve_password(account).await {
            Ok(password) if !password.is_empty() => watchable.push((index, account, password)),
            Ok(_) => tracing::error!(account = %account.name, "incoming password is empty"),
            Err(error) => tracing::error!(account = %account.name, "watch: {error}"),
        }
    }
    if watchable.is_empty() {
        return Err("no accounts have an incoming password".to_string());
    }
    for (_, account, _) in &watchable {
        tracing::info!(account = %account.name, "watching INBOX");
    }
    let mails: Vec<Arc<dyn MailAccount>> = watchable
        .iter()
        .map(|(index, account, password)| crate::accounts::build_mail(*index, account, password))
        .collect();
    let notifiers: Vec<WatchNotifier> = watchable
        .iter()
        .enumerate()
        .map(|(slot, (_, account, _))| WatchNotifier {
            mail: mails[slot].clone(),
            archive: account.archive_folder.clone(),
        })
        .collect();
    let workers = watchable
        .iter()
        .enumerate()
        .map(|(slot, (_, account, password))| {
            watch_account(
                account,
                password,
                mails[slot].clone(),
                config.page_size,
                &cache,
                &path,
                &notifiers[slot],
            )
        });
    for result in futures_util::future::join_all(workers).await {
        if let Err(error) = result {
            tracing::error!("watch stopped: {error}");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Identity, IncomingConfig, OutgoingConfig, Security};

    fn account(name: &str, email: &str) -> AccountConfig {
        AccountConfig {
            name: name.to_string(),
            email: email.to_string(),
            password: "secret".to_string(),
            identities: vec![Identity {
                name: name.to_string(),
                email: email.to_string(),
                signature: None,
            }],
            default_identity: 0,
            incoming: IncomingConfig {
                protocol: IncomingProtocol::Imap,
                host: "imap.example.com".to_string(),
                port: 993,
                security: Security::Ssl,
                username: email.to_string(),
                password: None,
                ca_file: None,
            },
            outgoing: OutgoingConfig {
                host: "smtp.example.com".to_string(),
                port: 465,
                security: Security::Ssl,
                username: email.to_string(),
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

    fn envelope(uid: u32, subject: &str) -> Envelope {
        Envelope {
            uid,
            subject: subject.to_string(),
            ..Envelope::default()
        }
    }

    #[test]
    fn seen_cache_roundtrips() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested").join("check-seen.toml");
        let account = account("one", "first@example.com");
        let mut envelope = envelope(7, "subject");
        let mut cache = SeenCache::default();
        cache.seen.insert("one".to_string());
        cache.seen.insert("two".to_string());
        cache.seen.insert(mail_key(&account, &envelope));
        envelope.uidl = Some("stable".to_string());
        cache.seen.insert(mail_key(&account, &envelope));
        save_cache(&path, &cache).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(
            text.contains("seen = ["),
            "TOML table with an array: {text}"
        );
        let loaded = load_cache(&path).unwrap();
        assert_eq!(loaded.seen, cache.seen);
    }

    #[test]
    fn mail_keys_include_account_and_stable_id() {
        let account = account("one", "first@example.com");
        let mut envelope = envelope(7, "subject");
        let by_uid = mail_key(&account, &envelope);
        envelope.uidl = Some("stable".to_string());
        let by_uidl = mail_key(&account, &envelope);
        assert_ne!(by_uid, by_uidl);
        assert!(by_uidl.contains("first@example.com"));
        assert!(by_uidl.contains("stable"));
    }

    #[test]
    fn pending_reports_oldest_first_and_skips_seen() {
        let account = account("one", "first@example.com");
        let envelopes = vec![envelope(1, "newest"), envelope(2, "oldest")];
        let mut cache = SeenCache::default();
        assert_eq!(
            pending(&cache, &account, &envelopes)
                .iter()
                .map(|envelope| envelope.subject.as_str())
                .collect::<Vec<_>>(),
            ["oldest", "newest"]
        );
        cache.seen.insert(mail_key(&account, &envelopes[1]));
        assert_eq!(
            pending(&cache, &account, &envelopes)
                .iter()
                .map(|envelope| envelope.subject.as_str())
                .collect::<Vec<_>>(),
            ["newest"]
        );
    }

    #[test]
    fn blank_subjects_fall_back() {
        let mut envelope = envelope(1, "   ");
        assert_eq!(display_subject(&envelope), "(no subject)");
        envelope.subject = " Hello ".to_string();
        assert_eq!(display_subject(&envelope), "Hello");
    }

    struct FakeMail {
        envelopes: Vec<Envelope>,
        actions: std::sync::Mutex<Vec<String>>,
    }

    impl FakeMail {
        fn new(envelopes: Vec<Envelope>) -> Self {
            Self {
                envelopes,
                actions: std::sync::Mutex::new(Vec::new()),
            }
        }
    }

    #[async_trait::async_trait]
    impl MailAccount for FakeMail {
        fn id(&self) -> AccountId {
            0
        }

        async fn list_folders(&self) -> Result<Vec<crate::mail::Folder>, crate::mail::MailError> {
            Ok(Vec::new())
        }

        async fn fetch_envelopes(
            &self,
            _folder: &str,
            _limit: usize,
        ) -> Result<Vec<Envelope>, crate::mail::MailError> {
            Ok(self.envelopes.clone())
        }

        async fn fetch_message(
            &self,
            _folder: &str,
            _uid: u32,
        ) -> Result<crate::mail::ParsedMessage, crate::mail::MailError> {
            Err(crate::mail::MailError::Unsupported(
                "not used by watch".to_string(),
            ))
        }

        async fn set_flags(
            &self,
            folder: &str,
            uid: u32,
            add: &[crate::mail::Flag],
            remove: &[crate::mail::Flag],
        ) -> Result<(), crate::mail::MailError> {
            self.actions.lock().unwrap().push(format!(
                "flags {folder} {uid} +{} -{}",
                add.len(),
                remove.len()
            ));
            Ok(())
        }

        async fn move_message(
            &self,
            folder: &str,
            uid: u32,
            dest: &str,
        ) -> Result<(), crate::mail::MailError> {
            self.actions
                .lock()
                .unwrap()
                .push(format!("move {folder} {uid} {dest}"));
            Ok(())
        }

        async fn delete_permanently(
            &self,
            _folder: &str,
            _uid: u32,
        ) -> Result<(), crate::mail::MailError> {
            Err(crate::mail::MailError::Unsupported(
                "not used by watch".to_string(),
            ))
        }
    }

    #[derive(Default)]
    struct Recording {
        notified: std::sync::Mutex<Vec<String>>,
    }

    #[async_trait::async_trait]
    impl Notifier for Recording {
        async fn notify(
            &self,
            _account: &AccountConfig,
            envelope: &Envelope,
        ) -> Result<(), String> {
            self.notified.lock().unwrap().push(envelope.subject.clone());
            Ok(())
        }
    }

    struct Refusing;

    #[async_trait::async_trait]
    impl Notifier for Refusing {
        async fn notify(
            &self,
            _account: &AccountConfig,
            _envelope: &Envelope,
        ) -> Result<(), String> {
            Err("no notification daemon".to_string())
        }
    }

    #[tokio::test]
    async fn scan_notifies_each_new_message_once() {
        let account = account("one", "first@example.com");
        let mail = FakeMail::new(vec![envelope(1, "newest"), envelope(2, "oldest")]);
        let notifier = Recording::default();
        let mut cache = SeenCache::default();
        assert_eq!(
            scan(&account, &mail, 10, &mut cache, &notifier)
                .await
                .unwrap(),
            2
        );
        assert_eq!(
            *notifier.notified.lock().unwrap(),
            ["oldest".to_string(), "newest".to_string()]
        );
        assert_eq!(
            scan(&account, &mail, 10, &mut cache, &notifier)
                .await
                .unwrap(),
            0
        );
        assert_eq!(notifier.notified.lock().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn failed_notifications_are_retried() {
        let account = account("one", "first@example.com");
        let mail = FakeMail::new(vec![envelope(1, "subject")]);
        let mut cache = SeenCache::default();
        assert!(
            scan(&account, &mail, 10, &mut cache, &Refusing)
                .await
                .is_err()
        );
        assert!(cache.seen.is_empty(), "unreported mail is not cached");
        let notifier = Recording::default();
        assert_eq!(
            scan(&account, &mail, 10, &mut cache, &notifier)
                .await
                .unwrap(),
            1
        );
    }

    #[tokio::test]
    async fn notification_actions_update_the_mailbox() {
        let mail = FakeMail::new(Vec::new());
        run_notification_action(&mail, "INBOX", 7, "mark-read", None)
            .await
            .unwrap();
        assert_eq!(
            *mail.actions.lock().unwrap(),
            ["flags INBOX 7 +1 -0".to_string()]
        );
        run_notification_action(&mail, "INBOX", 7, "archive", Some("Archive"))
            .await
            .unwrap();
        assert_eq!(
            mail.actions.lock().unwrap().last().map(String::as_str),
            Some("move INBOX 7 Archive")
        );
        let error = run_notification_action(&mail, "INBOX", 7, "archive", None)
            .await
            .unwrap_err();
        assert!(error.contains("no archive folder"), "{error}");
        run_notification_action(&mail, "INBOX", 7, "__closed", None)
            .await
            .unwrap();
        assert_eq!(
            mail.actions.lock().unwrap().len(),
            2,
            "dismissals do not touch the mailbox"
        );
    }

    #[test]
    fn notify_opt_out_reads_like_a_switch() {
        assert!(!notify_off(None));
        assert!(!notify_off(Some("")));
        assert!(!notify_off(Some("  ")));
        assert!(!notify_off(Some("0")));
        assert!(notify_off(Some("1")));
        assert!(notify_off(Some("yes")));
    }
}
