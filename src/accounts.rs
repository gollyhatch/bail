use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use tokio::sync::mpsc::UnboundedSender;

use crate::app::AppEvent;
use crate::config::AccountConfig;
use crate::mail::imap::ImapAccount;
use crate::mail::pop3::Pop3Account;
use crate::mail::{
    AccountId, Envelope, Folder, FolderOverrides, MailAccount, MessageKey, UndoEntry,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AccountStatus {
    Connecting,
    Ready,
    Error(String),
    NeedsPassword,
}

pub struct AccountRuntime {
    pub cfg: AccountConfig,
    pub password: String,
    pub mail: Arc<dyn MailAccount>,
    pub status: AccountStatus,
    pub folders: Vec<Folder>,
    pub inbox: Vec<Envelope>,
    pub syncing: bool,
    pub folders_loaded: bool,
    pub idle_started: bool,
    pub idle_epoch: Arc<AtomicU64>,
}

impl AccountRuntime {
    pub fn new(id: AccountId, cfg: AccountConfig) -> Self {
        let password = cfg.incoming_password().to_string();
        let mail = build_mail(id, &cfg, &password);
        let status = if password.is_empty() {
            AccountStatus::NeedsPassword
        } else {
            AccountStatus::Connecting
        };
        Self {
            cfg,
            password,
            mail,
            status,
            folders: Vec::new(),
            inbox: Vec::new(),
            syncing: false,
            folders_loaded: false,
            idle_started: false,
            idle_epoch: Arc::new(AtomicU64::new(1)),
        }
    }

    pub fn set_password(&mut self, id: AccountId, password: String) {
        self.password = password;
        self.mail = build_mail(id, &self.cfg, &self.password);
        self.status = AccountStatus::Connecting;
        self.folders_loaded = false;
        self.idle_started = false;
        self.idle_epoch.fetch_add(1, Ordering::SeqCst);
    }
}

pub fn build_mail(id: AccountId, cfg: &AccountConfig, password: &str) -> Arc<dyn MailAccount> {
    match cfg.incoming.protocol {
        crate::config::IncomingProtocol::Imap => Arc::new(ImapAccount::new(
            id,
            cfg.incoming.clone(),
            password.to_string(),
            FolderOverrides::from_account(cfg),
        )),
        crate::config::IncomingProtocol::Pop3 => Arc::new(Pop3Account::new(
            id,
            cfg.incoming.clone(),
            password.to_string(),
        )),
    }
}

pub fn spawn_initial_sync(
    tx: &UnboundedSender<AppEvent>,
    account: AccountId,
    mail: Arc<dyn MailAccount>,
    limit: usize,
) {
    let tx = tx.clone();
    tokio::spawn(async move {
        let inbox = mail
            .fetch_envelopes("INBOX", limit)
            .await
            .map_err(|e| e.to_string());
        if tx
            .send(AppEvent::Inbox {
                account,
                result: inbox,
            })
            .is_err()
        {
            return;
        }
        let folders = mail.list_folders().await.map_err(|e| e.to_string());
        let _ = tx.send(AppEvent::Folders {
            account,
            result: folders,
        });
    });
}

pub fn spawn_folder_envelopes(
    tx: &UnboundedSender<AppEvent>,
    account: AccountId,
    folder: String,
    mail: Arc<dyn MailAccount>,
    limit: usize,
) {
    let tx = tx.clone();
    tokio::spawn(async move {
        let result = mail
            .fetch_envelopes(&folder, limit)
            .await
            .map_err(|e| e.to_string());
        let _ = tx.send(AppEvent::FolderEnvelopes {
            account,
            folder,
            result,
        });
    });
}

pub fn spawn_body(tx: &UnboundedSender<AppEvent>, key: MessageKey, mail: Arc<dyn MailAccount>) {
    let tx = tx.clone();
    tokio::spawn(async move {
        let result = mail
            .fetch_message(&key.folder, key.uid)
            .await
            .map_err(|e| e.to_string());
        let _ = tx.send(AppEvent::Body {
            key,
            result: Box::new(result),
        });
    });
}

enum IdleResult {
    Unsupported,
    Closed,
    Disconnected,
}

/// Keep an IMAP IDLE connection open and report mailbox activity.
pub fn spawn_idle(
    tx: &UnboundedSender<AppEvent>,
    account: AccountId,
    cfg: crate::config::IncomingConfig,
    password: String,
    epoch: Arc<AtomicU64>,
    generation: u64,
) {
    let tx = tx.clone();
    tokio::spawn(async move {
        loop {
            if tx.is_closed() || epoch.load(Ordering::SeqCst) != generation {
                break;
            }
            match idle_connection(&cfg, &password, &tx, account, &epoch, generation).await {
                IdleResult::Unsupported => {
                    let _ = tx.send(AppEvent::ShowToast {
                        kind: crate::app::ToastKind::Warning,
                        text: "IMAP server does not support IDLE; polling every 60 seconds"
                            .to_string(),
                    });
                    break;
                }
                IdleResult::Closed => break,
                IdleResult::Disconnected => {
                    if tx.is_closed() {
                        break;
                    }
                    tokio::time::sleep(Duration::from_secs(30)).await;
                }
            }
        }
    });
}

async fn idle_connection(
    cfg: &crate::config::IncomingConfig,
    password: &str,
    tx: &UnboundedSender<AppEvent>,
    account: AccountId,
    epoch: &AtomicU64,
    generation: u64,
) -> IdleResult {
    use async_imap::extensions::idle::IdleResponse;

    let mut session = match crate::mail::imap::connect(cfg, password).await {
        Ok(session) => session,
        Err(_) => return IdleResult::Disconnected,
    };
    let capabilities = match session.capabilities().await {
        Ok(capabilities) => capabilities,
        Err(_) => {
            let _ = session.logout().await;
            return IdleResult::Disconnected;
        }
    };
    if !capabilities.has_str("IDLE") {
        let _ = session.logout().await;
        return IdleResult::Unsupported;
    }
    if session.select("INBOX").await.is_err() {
        let _ = session.logout().await;
        return IdleResult::Disconnected;
    }
    if tx.send(AppEvent::IdleRefresh { account }).is_err() {
        let _ = session.logout().await;
        return IdleResult::Closed;
    }

    loop {
        if epoch.load(Ordering::SeqCst) != generation {
            let _ = session.logout().await;
            return IdleResult::Closed;
        }
        let mut handle = session.idle();
        if handle.init().await.is_err() {
            return IdleResult::Disconnected;
        }
        let response = {
            let (wait, _stop) = handle.wait_with_timeout(Duration::from_secs(29 * 60));
            wait.await
        };
        if epoch.load(Ordering::SeqCst) != generation {
            let _ = handle.done().await;
            return IdleResult::Closed;
        }
        let activity = matches!(response, Ok(IdleResponse::NewData(_)));
        if activity && tx.send(AppEvent::IdleActivity { account }).is_err() {
            let _ = handle.done().await;
            return IdleResult::Closed;
        }
        session = match handle.done().await {
            Ok(session) => session,
            Err(_) => return IdleResult::Disconnected,
        };
        if tx.is_closed() {
            let _ = session.logout().await;
            return IdleResult::Closed;
        }
    }
}

pub fn spawn_append(
    tx: &UnboundedSender<AppEvent>,
    account: AccountId,
    mail: Arc<dyn MailAccount>,
    folder: String,
    raw: Vec<u8>,
) {
    let tx = tx.clone();
    tokio::spawn(async move {
        let result = mail.append(&folder, &raw).await.map_err(|e| e.to_string());
        let _ = tx.send(AppEvent::AppendDone { account, result });
    });
}

pub fn spawn_draft_append(
    tx: &UnboundedSender<AppEvent>,
    account: AccountId,
    mail: Arc<dyn MailAccount>,
    folder: String,
    raw: Vec<u8>,
) {
    let tx = tx.clone();
    tokio::spawn(async move {
        let result = mail
            .append_draft(&folder, &raw)
            .await
            .map_err(|e| e.to_string());
        let _ = tx.send(AppEvent::DraftSaved { account, result });
    });
}

/// Search a folder on the server; the overlay owns the results.
pub fn spawn_search(
    tx: &UnboundedSender<AppEvent>,
    account: AccountId,
    folder: String,
    mail: Arc<dyn MailAccount>,
    query: String,
    limit: usize,
) {
    let tx = tx.clone();
    tokio::spawn(async move {
        let result = mail
            .search(&folder, &query, limit)
            .await
            .map_err(|error| error.to_string());
        let _ = tx.send(AppEvent::SearchDone {
            account,
            folder,
            result,
        });
    });
}

/// Move a previously moved batch back, grouped by destination folder.
pub fn spawn_undo(
    tx: &UnboundedSender<AppEvent>,
    jobs: Vec<(AccountId, Arc<dyn MailAccount>, Vec<UndoEntry>)>,
    limit: usize,
) {
    let tx = tx.clone();
    tokio::spawn(async move {
        let mut restored = Vec::new();
        let mut errors = Vec::new();
        for (_, mail, entries) in jobs {
            let mut by_dest: HashMap<String, Vec<UndoEntry>> = HashMap::new();
            for entry in entries {
                by_dest.entry(entry.dest.clone()).or_default().push(entry);
            }
            for (dest, entries) in by_dest {
                let envelopes = match mail.fetch_envelopes(&dest, limit).await {
                    Ok(envelopes) => envelopes,
                    Err(error) => {
                        for entry in &entries {
                            errors.push(format!("{}: {error}", entry.subject));
                        }
                        continue;
                    }
                };
                for entry in entries {
                    let Some(uid) = crate::mail::match_undo_uid(&envelopes, &entry) else {
                        errors.push(format!("{}: not found in {dest}", entry.subject));
                        continue;
                    };
                    match mail.move_message(&dest, uid, &entry.key.folder).await {
                        Ok(()) => restored.push(entry.key),
                        Err(error) => errors.push(format!("{}: {error}", entry.subject)),
                    }
                }
            }
        }
        let _ = tx.send(AppEvent::UndoDone { restored, errors });
    });
}
