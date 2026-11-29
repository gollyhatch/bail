pub mod discovery;
pub mod imap;
pub mod mime;
pub mod pop3;
pub mod smtp;

use std::path::PathBuf;

use chrono::{DateTime, Utc};

use crate::config::{AccountConfig, Identity};

pub type AccountId = usize;

#[derive(Debug, thiserror::Error)]
pub enum MailError {
    #[error("{0}")]
    Io(String),
    #[error("{0}")]
    Tls(String),
    #[error("{0}")]
    Auth(String),
    #[error("{0}")]
    Protocol(String),
    #[error("{0}")]
    Unsupported(String),
    #[error("{0}")]
    Config(String),
}

impl MailError {
    /// Whether the error means the underlying connection is no longer usable.
    pub fn is_connection_failure(&self) -> bool {
        matches!(self, MailError::Io(_) | MailError::Tls(_))
    }
}

pub fn strip_control(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_control() || *c == '\n' || *c == '\t')
        .collect()
}

#[derive(Clone, Debug, Default)]
pub struct Flags {
    pub seen: bool,
    pub answered: bool,
    pub flagged: bool,
    pub deleted: bool,
    pub draft: bool,
}

#[derive(Clone, Debug)]
pub struct Mailbox {
    pub name: Option<String>,
    pub address: String,
}

impl Mailbox {
    pub fn display(&self) -> String {
        match &self.name {
            Some(name) if !name.is_empty() => format!("{name} <{}>", self.address),
            _ => self.address.clone(),
        }
    }

    pub fn short(&self) -> String {
        match &self.name {
            Some(name) if !name.is_empty() => name.clone(),
            _ => self.address.clone(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Unsubscribe {
    pub http: Vec<String>,
    pub mailto: Vec<String>,
    pub one_click: bool,
}

#[derive(Clone, Debug)]
pub struct Envelope {
    pub uid: u32,
    pub uidl: Option<String>,
    pub subject: String,
    pub from: Vec<Mailbox>,
    pub reply_to: Vec<Mailbox>,
    pub to: Vec<Mailbox>,
    pub cc: Vec<Mailbox>,
    pub date: Option<DateTime<Utc>>,
    pub flags: Flags,
    pub message_id: Option<String>,
    pub in_reply_to: Option<String>,
    pub references: Vec<String>,
    pub newsletter: bool,
    pub unsubscribe: Option<Unsubscribe>,
}

impl Default for Envelope {
    fn default() -> Self {
        Self {
            uid: 0,
            uidl: None,
            subject: "(no subject)".to_string(),
            from: Vec::new(),
            reply_to: Vec::new(),
            to: Vec::new(),
            cc: Vec::new(),
            date: None,
            flags: Flags::default(),
            message_id: None,
            in_reply_to: None,
            references: Vec::new(),
            newsletter: false,
            unsubscribe: None,
        }
    }
}

impl Envelope {
    pub fn sender(&self) -> String {
        self.from
            .first()
            .map(Mailbox::short)
            .unwrap_or_else(|| "(unknown sender)".to_string())
    }

    pub fn sort_date(&self) -> DateTime<Utc> {
        self.date.unwrap_or(DateTime::<Utc>::MIN_UTC)
    }

    pub fn display_date(&self) -> String {
        use chrono::{Local, TimeZone};
        let Some(date) = self.date else {
            return String::new();
        };
        let local = Local.from_utc_datetime(&date.naive_utc());
        let now = Local::now();
        if local.date_naive() == now.date_naive() {
            local.format("%H:%M").to_string()
        } else if local.year() == now.year() {
            local.format("%b %d").to_string()
        } else {
            local.format("%Y-%m-%d").to_string()
        }
    }
}

use chrono::Datelike;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FolderKind {
    Inbox,
    Trash,
    Archive,
    Sent,
    Drafts,
    Junk,
    Flagged,
    All,
    Custom,
}

impl FolderKind {
    pub fn rank(self) -> u8 {
        match self {
            FolderKind::Inbox => 0,
            FolderKind::Drafts => 1,
            FolderKind::Sent => 2,
            FolderKind::Archive => 3,
            FolderKind::Junk => 4,
            FolderKind::Trash => 5,
            FolderKind::Flagged => 6,
            FolderKind::All => 7,
            FolderKind::Custom => 8,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Folder {
    pub raw_name: String,
    pub display_name: String,
    pub delimiter: Option<char>,
    pub kind: FolderKind,
    pub unread: u32,
    pub total: u32,
}

#[derive(Clone, Debug)]
pub struct Attachment {
    pub name: String,
    pub mime: String,
    pub data: Vec<u8>,
}

impl Attachment {
    pub fn size_label(&self) -> String {
        human_size(self.data.len() as u64)
    }
}

pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut size = bytes as f64;
    let mut unit = 0;
    while size >= 1024.0 && unit + 1 < UNITS.len() {
        size /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{size:.1} {}", UNITS[unit])
    }
}

#[derive(Clone, Debug)]
pub struct ParsedMessage {
    pub envelope: Envelope,
    /// Curated headers shown by default (`From`, `To`, `Cc`, `Subject`, `Date`).
    pub headers: Vec<(String, String)>,
    /// Every header of the message, in document order.
    pub raw_headers: Vec<(String, String)>,
    pub text: String,
    pub html: Option<String>,
    pub html_converted: bool,
    pub attachments: Vec<Attachment>,
}

#[derive(Clone, Debug, Default)]
pub struct ComposeDraft {
    pub to: Vec<String>,
    pub cc: Vec<String>,
    pub subject: String,
    pub body: String,
    pub in_reply_to: Option<String>,
    pub references: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct OutgoingMessage {
    pub identity: Identity,
    pub to: Vec<String>,
    pub cc: Vec<String>,
    pub bcc: Vec<String>,
    pub subject: String,
    pub body: String,
    pub attachments: Vec<PathBuf>,
    pub in_reply_to: Vec<String>,
    pub references: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct MessageKey {
    pub account: AccountId,
    pub folder: String,
    pub uid: u32,
}

/// A message an action moved away, kept so the move can be reversed.
#[derive(Clone, Debug)]
pub struct UndoEntry {
    pub key: MessageKey,
    pub dest: String,
    pub message_id: Option<String>,
    pub subject: String,
    pub sender: String,
}

/// Find the UID a moved message landed on in its destination folder.
///
/// The message id is authoritative; subject and sender are the fallback for
/// servers or messages without one.
pub fn match_undo_uid(envelopes: &[Envelope], entry: &UndoEntry) -> Option<u32> {
    if let Some(target) = entry.message_id.as_deref() {
        let target = mime::normalize_message_id(target);
        let found = envelopes.iter().find(|envelope| {
            envelope
                .message_id
                .as_deref()
                .map(|id| mime::normalize_message_id(id).eq_ignore_ascii_case(&target))
                .unwrap_or(false)
        });
        if let Some(envelope) = found {
            return Some(envelope.uid);
        }
    }
    envelopes
        .iter()
        .find(|envelope| envelope.subject == entry.subject && envelope.sender() == entry.sender)
        .map(|envelope| envelope.uid)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flag {
    Seen,
    Answered,
    Flagged,
    Deleted,
    Draft,
}

impl Flag {
    pub fn imap_name(self) -> &'static str {
        match self {
            Flag::Seen => "\\Seen",
            Flag::Answered => "\\Answered",
            Flag::Flagged => "\\Flagged",
            Flag::Deleted => "\\Deleted",
            Flag::Draft => "\\Draft",
        }
    }
}

#[async_trait::async_trait]
pub trait MailAccount: Send + Sync {
    fn id(&self) -> AccountId;
    async fn list_folders(&self) -> Result<Vec<Folder>, MailError>;
    async fn fetch_envelopes(&self, folder: &str, limit: usize)
    -> Result<Vec<Envelope>, MailError>;
    async fn fetch_message(&self, folder: &str, uid: u32) -> Result<ParsedMessage, MailError>;
    async fn set_flags(
        &self,
        folder: &str,
        uid: u32,
        add: &[Flag],
        remove: &[Flag],
    ) -> Result<(), MailError>;
    async fn move_message(&self, folder: &str, uid: u32, dest: &str) -> Result<(), MailError>;
    async fn delete_permanently(&self, folder: &str, uid: u32) -> Result<(), MailError>;
    /// Server-side search within one folder, newest matches first.
    async fn search(
        &self,
        folder: &str,
        query: &str,
        limit: usize,
    ) -> Result<Vec<Envelope>, MailError> {
        let _ = (folder, query, limit);
        Err(MailError::Unsupported(
            "searching is not supported".to_string(),
        ))
    }
    async fn append(&self, folder: &str, raw: &[u8]) -> Result<(), MailError> {
        let _ = (folder, raw);
        Err(MailError::Unsupported(
            "appending messages is not supported".to_string(),
        ))
    }

    async fn append_draft(&self, folder: &str, raw: &[u8]) -> Result<(), MailError> {
        self.append(folder, raw).await
    }

    /// Best-effort logout for connection-oriented backends.
    async fn logout(&self) {}
}

#[derive(Clone, Debug, Default)]
pub struct FolderOverrides {
    pub trash: Option<String>,
    pub archive: Option<String>,
    pub sent: Option<String>,
    pub drafts: Option<String>,
}

impl FolderOverrides {
    pub fn from_account(account: &AccountConfig) -> Self {
        Self {
            trash: account.trash_folder.clone(),
            archive: account.archive_folder.clone(),
            sent: account.sent_folder.clone(),
            drafts: account.drafts_folder.clone(),
        }
    }
}

/// Assign folder kinds using config overrides, special-use attributes, then common names.
///
/// `special_use` carries per-folder flags collected by the backend for raw names.
pub fn resolve_folder_kinds(
    folders: &mut [Folder],
    overrides: &FolderOverrides,
    special_use: &std::collections::HashMap<String, Vec<String>>,
) {
    for folder in folders.iter_mut() {
        if folder.raw_name.eq_ignore_ascii_case("INBOX") {
            folder.kind = FolderKind::Inbox;
            continue;
        }
        let lowered_raw = folder.raw_name.to_lowercase();
        let lowered_display = folder.display_name.to_lowercase();
        let attrs: Vec<String> = special_use
            .get(&folder.raw_name)
            .map(|v| v.iter().map(|a| a.to_lowercase()).collect())
            .unwrap_or_default();

        let override_hit = [
            (FolderKind::Trash, overrides.trash.as_deref()),
            (FolderKind::Archive, overrides.archive.as_deref()),
            (FolderKind::Sent, overrides.sent.as_deref()),
            (FolderKind::Drafts, overrides.drafts.as_deref()),
        ]
        .into_iter()
        .find(|(_, name)| {
            name.map(|n| {
                let n = n.to_lowercase();
                n == lowered_raw || n == lowered_display
            })
            .unwrap_or(false)
        });
        if let Some((kind, _)) = override_hit {
            folder.kind = kind;
            continue;
        }

        let attr_kind = [
            ("trash", FolderKind::Trash),
            ("archive", FolderKind::Archive),
            ("sent", FolderKind::Sent),
            ("drafts", FolderKind::Drafts),
            ("junk", FolderKind::Junk),
            ("flagged", FolderKind::Flagged),
            ("all", FolderKind::All),
        ]
        .into_iter()
        .find(|(attr, _)| attrs.iter().any(|a| a == attr))
        .map(|(_, kind)| kind);
        if let Some(kind) = attr_kind {
            folder.kind = kind;
            continue;
        }

        folder.kind = kind_from_name(&lowered_display).unwrap_or(FolderKind::Custom);
    }
}

fn kind_from_name(name: &str) -> Option<FolderKind> {
    let name = name.trim();
    let kind = match name {
        "trash" | "deleted items" | "deleted messages" | "bin" | "wastebasket" => FolderKind::Trash,
        "archive" | "archives" => FolderKind::Archive,
        "sent" | "sent items" | "sent messages" | "sent mail" => FolderKind::Sent,
        "drafts" | "draft" => FolderKind::Drafts,
        "junk" | "spam" | "junk email" => FolderKind::Junk,
        _ => return None,
    };
    Some(kind)
}

pub fn sort_folders(folders: &mut [Folder]) {
    folders.sort_by(|a, b| {
        a.kind.rank().cmp(&b.kind.rank()).then_with(|| {
            a.display_name
                .to_lowercase()
                .cmp(&b.display_name.to_lowercase())
        })
    });
}

pub fn find_kind(folders: &[Folder], kind: FolderKind) -> Option<&Folder> {
    folders.iter().find(|f| f.kind == kind)
}

/// Strip path separators and parent components from an attachment name.
pub fn sanitize_filename(name: &str) -> String {
    let cleaned: Vec<String> = name
        .split(['/', '\\'])
        .filter(|part| !part.is_empty() && *part != "." && *part != "..")
        .map(|part| {
            part.chars()
                .map(|c| if c == '\0' || c.is_control() { '_' } else { c })
                .collect::<String>()
        })
        .collect();
    let joined = cleaned.join("_");
    let trimmed = joined.trim().trim_matches('.').trim().to_string();
    if trimmed.is_empty() {
        "attachment".to_string()
    } else {
        trimmed
    }
}

/// Build a native TLS connector, optionally trusting an extra PEM root certificate.
pub fn build_tls_connector(
    ca_file: Option<&std::path::Path>,
) -> Result<native_tls::TlsConnector, MailError> {
    let mut builder = native_tls::TlsConnector::builder();
    if let Some(path) = ca_file {
        let pem = std::fs::read(path)
            .map_err(|e| MailError::Tls(format!("cannot read ca_file {}: {e}", path.display())))?;
        let cert = native_tls::Certificate::from_pem(&pem)
            .map_err(|e| MailError::Tls(format!("invalid ca_file {}: {e}", path.display())))?;
        builder.add_root_certificate(cert);
    }
    builder
        .build()
        .map_err(|e| MailError::Tls(strip_control(&e.to_string())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn folder(raw: &str) -> Folder {
        Folder {
            raw_name: raw.to_string(),
            display_name: raw.to_string(),
            delimiter: Some('/'),
            kind: FolderKind::Custom,
            unread: 0,
            total: 0,
        }
    }

    #[test]
    fn resolves_kinds_by_override_attribute_and_name() {
        let mut folders = vec![
            folder("INBOX"),
            folder("Deleted Items"),
            folder("[Gmail]/All Mail"),
            folder("Projects"),
            folder("custom-sent"),
        ];
        let mut attrs = HashMap::new();
        attrs.insert("[Gmail]/All Mail".to_string(), vec!["all".to_string()]);
        let overrides = FolderOverrides {
            sent: Some("custom-sent".to_string()),
            ..Default::default()
        };
        resolve_folder_kinds(&mut folders, &overrides, &attrs);
        assert_eq!(folders[0].kind, FolderKind::Inbox);
        assert_eq!(folders[1].kind, FolderKind::Trash);
        assert_eq!(folders[2].kind, FolderKind::All);
        assert_eq!(folders[3].kind, FolderKind::Custom);
        assert_eq!(folders[4].kind, FolderKind::Sent);
    }

    #[test]
    fn sorts_in_expected_order() {
        let mut folders = vec![
            folder("Zebra"),
            folder("Trash"),
            folder("INBOX"),
            folder("Archive"),
            folder("Drafts"),
            folder("Sent"),
        ];
        for f in folders.iter_mut() {
            f.kind = kind_from_name(&f.raw_name.to_lowercase()).unwrap_or(FolderKind::Custom);
            if f.raw_name == "INBOX" {
                f.kind = FolderKind::Inbox;
            }
        }
        sort_folders(&mut folders);
        let names: Vec<&str> = folders.iter().map(|f| f.raw_name.as_str()).collect();
        assert_eq!(
            names,
            ["INBOX", "Drafts", "Sent", "Archive", "Trash", "Zebra"]
        );
    }

    #[test]
    fn sanitizes_attachment_names() {
        assert_eq!(sanitize_filename("../../etc/passwd"), "etc_passwd");
        assert_eq!(sanitize_filename("a/b\\c"), "a_b_c");
        assert_eq!(sanitize_filename(".."), "attachment");
        assert_eq!(sanitize_filename(""), "attachment");
        assert_eq!(sanitize_filename("report.pdf"), "report.pdf");
    }

    #[test]
    fn human_sizes() {
        assert_eq!(human_size(12), "12 B");
        assert_eq!(human_size(2048), "2.0 KiB");
    }

    fn undo_envelope(uid: u32, subject: &str, sender: &str, id: Option<&str>) -> Envelope {
        Envelope {
            uid,
            subject: subject.to_string(),
            from: vec![Mailbox {
                name: None,
                address: sender.to_string(),
            }],
            message_id: id.map(str::to_string),
            ..Envelope::default()
        }
    }

    fn undo_entry(subject: &str, sender: &str, id: Option<&str>) -> UndoEntry {
        UndoEntry {
            key: MessageKey {
                account: 0,
                folder: "INBOX".to_string(),
                uid: 1,
            },
            dest: "Archive".to_string(),
            message_id: id.map(str::to_string),
            subject: subject.to_string(),
            sender: sender.to_string(),
        }
    }

    #[test]
    fn undo_matches_the_message_id_before_the_subject() {
        let envelopes = vec![
            undo_envelope(4, "Same subject", "ann@example.org", Some("<other@x>")),
            undo_envelope(9, "Renamed", "ann@example.org", Some("<target@x>")),
        ];
        let entry = undo_entry("Same subject", "ann@example.org", Some("target@x"));
        assert_eq!(match_undo_uid(&envelopes, &entry), Some(9));
    }

    #[test]
    fn undo_falls_back_to_subject_and_sender() {
        let envelopes = vec![
            undo_envelope(4, "Other", "bob@example.org", None),
            undo_envelope(6, "Same subject", "ann@example.org", None),
        ];
        let entry = undo_entry("Same subject", "ann@example.org", None);
        assert_eq!(match_undo_uid(&envelopes, &entry), Some(6));
    }

    #[test]
    fn undo_without_a_match_returns_nothing() {
        let envelopes = vec![undo_envelope(1, "Other", "bob@example.org", None)];
        let entry = undo_entry("Same subject", "ann@example.org", Some("<gone@x>"));
        assert_eq!(match_undo_uid(&envelopes, &entry), None);
    }
}
