use std::collections::HashMap;
use std::fmt;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

use async_imap::Session;
use async_imap::types::{Capabilities, Fetch, Flag as ImapFlag, Name, NameAttribute};
use chrono::Utc;
use futures_util::TryStreamExt;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;

use crate::config::{IncomingConfig, Security};

use super::{
    AccountId, Envelope, Flag, Folder, FolderKind, FolderOverrides, MailAccount, MailError,
    ParsedMessage, build_tls_connector, mime, resolve_folder_kinds, sort_folders, strip_control,
};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

pub enum NetStream {
    Plain(TcpStream),
    Tls(tokio_native_tls::TlsStream<TcpStream>),
}

impl fmt::Debug for NetStream {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NetStream::Plain(_) => f.write_str("NetStream::Plain"),
            NetStream::Tls(_) => f.write_str("NetStream::Tls"),
        }
    }
}

impl AsyncRead for NetStream {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        match self.get_mut() {
            NetStream::Plain(s) => Pin::new(s).poll_read(cx, buf),
            NetStream::Tls(s) => Pin::new(s).poll_read(cx, buf),
        }
    }
}

impl AsyncWrite for NetStream {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        match self.get_mut() {
            NetStream::Plain(s) => Pin::new(s).poll_write(cx, buf),
            NetStream::Tls(s) => Pin::new(s).poll_write(cx, buf),
        }
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        match self.get_mut() {
            NetStream::Plain(s) => Pin::new(s).poll_flush(cx),
            NetStream::Tls(s) => Pin::new(s).poll_flush(cx),
        }
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        match self.get_mut() {
            NetStream::Plain(s) => Pin::new(s).poll_shutdown(cx),
            NetStream::Tls(s) => Pin::new(s).poll_shutdown(cx),
        }
    }
}

pub struct ImapAccount {
    id: AccountId,
    cfg: IncomingConfig,
    password: String,
    overrides: FolderOverrides,
    state: tokio::sync::Mutex<ImapState>,
}

struct ImapState {
    session: Option<Session<NetStream>>,
    selected: Option<String>,
    selected_exists: u32,
    supports_move: bool,
    supports_uidplus: bool,
}

impl fmt::Debug for ImapAccount {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ImapAccount")
            .field("id", &self.id)
            .field("cfg", &self.cfg)
            .finish()
    }
}

fn proto_error(err: impl fmt::Display) -> MailError {
    MailError::Protocol(strip_control(&err.to_string()))
}

fn map_error(err: async_imap::error::Error) -> MailError {
    use async_imap::error::Error;
    match err {
        Error::Io(e) => MailError::Io(strip_control(&e.to_string())),
        Error::ConnectionLost => MailError::Io("connection lost".to_string()),
        other => proto_error(other),
    }
}

async fn tcp_connect(host: &str, port: u16) -> Result<TcpStream, MailError> {
    match tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect((host, port))).await {
        Ok(Ok(stream)) => Ok(stream),
        Ok(Err(e)) => Err(MailError::Io(format!(
            "cannot connect to {host}:{port}: {}",
            strip_control(&e.to_string())
        ))),
        Err(_) => Err(MailError::Io(format!(
            "timed out connecting to {host}:{port}"
        ))),
    }
}

async fn tls_connect(
    cfg: &IncomingConfig,
    stream: TcpStream,
) -> Result<tokio_native_tls::TlsStream<TcpStream>, MailError> {
    let connector = build_tls_connector(cfg.ca_file.as_deref())?;
    let connector = tokio_native_tls::TlsConnector::from(connector);
    match tokio::time::timeout(CONNECT_TIMEOUT, connector.connect(&cfg.host, stream)).await {
        Ok(Ok(stream)) => Ok(stream),
        Ok(Err(e)) => Err(MailError::Tls(format!(
            "TLS handshake with {} failed: {}",
            cfg.host,
            strip_control(&e.to_string())
        ))),
        Err(_) => Err(MailError::Tls(format!(
            "timed out during TLS handshake with {}",
            cfg.host
        ))),
    }
}

/// Connect and authenticate, returning a logged-in session.
pub async fn connect(
    cfg: &IncomingConfig,
    password: &str,
) -> Result<Session<NetStream>, MailError> {
    let tcp = tcp_connect(&cfg.host, cfg.port).await?;
    let session = match cfg.security {
        Security::Ssl => {
            let tls = tls_connect(cfg, tcp).await?;
            let mut client = async_imap::Client::new(NetStream::Tls(tls));
            read_greeting(&mut client).await?;
            login(client, &cfg.username, password).await?
        }
        Security::None => {
            let mut client = async_imap::Client::new(NetStream::Plain(tcp));
            read_greeting(&mut client).await?;
            login(client, &cfg.username, password).await?
        }
        Security::Starttls => {
            let mut client = async_imap::Client::new(NetStream::Plain(tcp));
            read_greeting(&mut client).await?;
            client
                .run_command_and_check_ok("STARTTLS", None)
                .await
                .map_err(map_error)?;
            let plain = client.into_inner();
            let NetStream::Plain(tcp) = plain else {
                return Err(MailError::Protocol(
                    "STARTTLS connection is already encrypted".to_string(),
                ));
            };
            let tls = tls_connect(cfg, tcp).await?;
            let client = async_imap::Client::new(NetStream::Tls(tls));
            login(client, &cfg.username, password).await?
        }
    };
    Ok(session)
}

async fn read_greeting(client: &mut async_imap::Client<NetStream>) -> Result<(), MailError> {
    match client.read_response().await {
        Ok(Some(_)) => Ok(()),
        Ok(None) => Err(MailError::Protocol(
            "server closed the connection before greeting".to_string(),
        )),
        Err(e) => Err(MailError::Io(strip_control(&e.to_string()))),
    }
}

async fn login(
    client: async_imap::Client<NetStream>,
    username: &str,
    password: &str,
) -> Result<Session<NetStream>, MailError> {
    client.login(username, password).await.map_err(|(e, _)| {
        MailError::Auth(strip_control(&e.to_string()).replace(password, "<redacted>"))
    })
}

impl ImapAccount {
    pub fn new(
        id: AccountId,
        cfg: IncomingConfig,
        password: String,
        overrides: FolderOverrides,
    ) -> Self {
        Self {
            id,
            cfg,
            password,
            overrides,
            state: tokio::sync::Mutex::new(ImapState {
                session: None,
                selected: None,
                selected_exists: 0,
                supports_move: false,
                supports_uidplus: false,
            }),
        }
    }

    pub fn config(&self) -> &IncomingConfig {
        &self.cfg
    }

    async fn ensure_connected(&self, state: &mut ImapState) -> Result<(), MailError> {
        if state.session.is_some() {
            return Ok(());
        }
        let mut session = connect(&self.cfg, &self.password).await?;
        let caps: Capabilities = session.capabilities().await.map_err(map_error)?;
        state.supports_move = caps.has_str("MOVE");
        state.supports_uidplus = caps.has_str("UIDPLUS");
        state.selected = None;
        state.selected_exists = 0;
        state.session = Some(session);
        Ok(())
    }

    fn invalidate_if_dead(state: &mut ImapState, result: &Result<impl Sized, MailError>) {
        if let Err(err) = result
            && err.is_connection_failure()
        {
            state.session = None;
            state.selected = None;
        }
    }

    async fn select(state: &mut ImapState, folder: &str) -> Result<(), MailError> {
        if state.selected.as_deref() == Some(folder) {
            return Ok(());
        }
        Self::select_fresh(state, folder).await?;
        Ok(())
    }

    async fn select_fresh(state: &mut ImapState, folder: &str) -> Result<u32, MailError> {
        let mailbox = state
            .session
            .as_mut()
            .ok_or_else(|| MailError::Io("not connected".to_string()))?
            .select(folder)
            .await
            .map_err(map_error)?;
        state.selected = Some(folder.to_string());
        state.selected_exists = mailbox.exists;
        Ok(mailbox.exists)
    }

    async fn do_list_folders(&self, state: &mut ImapState) -> Result<Vec<Folder>, MailError> {
        self.ensure_connected(state).await?;
        let session = state
            .session
            .as_mut()
            .ok_or_else(|| MailError::Io("not connected".to_string()))?;
        let names: Vec<Name> = {
            let stream = session.list(None, Some("*")).await.map_err(map_error)?;
            stream.try_collect().await.map_err(map_error)?
        };
        let mut special_use: HashMap<String, Vec<String>> = HashMap::new();
        let mut folders = Vec::new();
        for name in names {
            let mut skip = false;
            let mut attrs: Vec<String> = Vec::new();
            for attr in name.attributes() {
                match attr {
                    NameAttribute::NoSelect => skip = true,
                    NameAttribute::Trash => attrs.push("trash".to_string()),
                    NameAttribute::Archive => attrs.push("archive".to_string()),
                    NameAttribute::Sent => attrs.push("sent".to_string()),
                    NameAttribute::Drafts => attrs.push("drafts".to_string()),
                    NameAttribute::Junk => attrs.push("junk".to_string()),
                    NameAttribute::Flagged => attrs.push("flagged".to_string()),
                    NameAttribute::All => attrs.push("all".to_string()),
                    _ => {}
                }
            }
            if skip {
                continue;
            }
            let raw = name.name().to_string();
            let display = utf7_imap::decode_utf7_imap(raw.clone());
            let delimiter = name.delimiter().and_then(|d| d.chars().next());
            let (total, unread) = match state
                .session
                .as_mut()
                .ok_or_else(|| MailError::Io("not connected".to_string()))?
                .status(raw.clone(), "(MESSAGES UNSEEN)")
                .await
            {
                Ok(mailbox) => (mailbox.exists, mailbox.unseen.unwrap_or(0)),
                Err(_) => (0, 0),
            };
            special_use.insert(raw.clone(), attrs);
            folders.push(Folder {
                raw_name: raw,
                display_name: display,
                delimiter,
                kind: FolderKind::Custom,
                unread,
                total,
            });
        }
        resolve_folder_kinds(&mut folders, &self.overrides, &special_use);
        sort_folders(&mut folders);
        Ok(folders)
    }

    async fn do_fetch_envelopes(
        &self,
        state: &mut ImapState,
        folder: &str,
        limit: usize,
    ) -> Result<Vec<Envelope>, MailError> {
        self.ensure_connected(state).await?;
        // Use the message count from SELECT and fetch the last sequence range
        // directly. This avoids downloading every UID from large mailboxes.
        let total = Self::select_fresh(state, folder).await?;
        if total == 0 || limit == 0 {
            return Ok(Vec::new());
        }
        let start = total.saturating_sub(limit as u32) + 1;
        let set = format!("{start}:*");
        let fetched: Vec<Fetch> = {
            let session = state
                .session
                .as_mut()
                .ok_or_else(|| MailError::Io("not connected".to_string()))?;
            let stream = session
                .fetch(set, "(UID FLAGS INTERNALDATE BODY.PEEK[HEADER])")
                .await
                .map_err(map_error)?;
            stream.try_collect().await.map_err(map_error)?
        };
        let mut envelopes = Vec::new();
        for fetch in fetched {
            if let Some(envelope) = envelope_from_fetch(fetch) {
                envelopes.push(envelope);
            }
        }
        Ok(envelopes)
    }

    async fn do_fetch_message(
        &self,
        state: &mut ImapState,
        folder: &str,
        uid: u32,
    ) -> Result<ParsedMessage, MailError> {
        self.ensure_connected(state).await?;
        Self::select(state, folder).await?;
        let session = state
            .session
            .as_mut()
            .ok_or_else(|| MailError::Io("not connected".to_string()))?;
        let fetched: Vec<Fetch> = {
            let stream = session
                .uid_fetch(uid.to_string(), "(UID FLAGS INTERNALDATE BODY.PEEK[])")
                .await
                .map_err(map_error)?;
            stream.try_collect().await.map_err(map_error)?
        };
        let fetch = fetched
            .into_iter()
            .next()
            .ok_or_else(|| MailError::Protocol(format!("message {uid} not found")))?;
        let body = fetch
            .body()
            .ok_or_else(|| MailError::Protocol(format!("message {uid} has no body")))?;
        let date = fetch.internal_date().map(|d| d.with_timezone(&Utc));
        let flags = flags_from(fetch.flags());
        let mut parsed = mime::parse_message(body, date);
        parsed.envelope.uid = uid;
        parsed.envelope.flags = flags;
        Ok(parsed)
    }

    async fn do_search(
        &self,
        state: &mut ImapState,
        folder: &str,
        query: &str,
        limit: usize,
    ) -> Result<Vec<Envelope>, MailError> {
        self.ensure_connected(state).await?;
        Self::select(state, folder).await?;
        if limit == 0 {
            return Ok(Vec::new());
        }
        // Newest first, then fetch the surviving UIDs in one ascending command.
        let mut uids: Vec<u32> = {
            let session = state
                .session
                .as_mut()
                .ok_or_else(|| MailError::Io("not connected".to_string()))?;
            session
                .uid_search(search_criteria(query))
                .await
                .map_err(map_error)?
                .into_iter()
                .collect()
        };
        uids.sort_unstable_by(|a, b| b.cmp(a));
        uids.truncate(limit);
        uids.sort_unstable();
        if uids.is_empty() {
            return Ok(Vec::new());
        }
        let set = uids
            .iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(",");
        let fetched: Vec<Fetch> = {
            let session = state
                .session
                .as_mut()
                .ok_or_else(|| MailError::Io("not connected".to_string()))?;
            let stream = session
                .uid_fetch(set, "(UID FLAGS INTERNALDATE BODY.PEEK[HEADER])")
                .await
                .map_err(map_error)?;
            stream.try_collect().await.map_err(map_error)?
        };
        let mut envelopes: Vec<Envelope> = fetched
            .into_iter()
            .filter_map(envelope_from_fetch)
            .collect();
        envelopes.reverse();
        Ok(envelopes)
    }

    async fn do_store(
        &self,
        state: &mut ImapState,
        folder: &str,
        uid: u32,
        add: &[Flag],
        remove: &[Flag],
    ) -> Result<(), MailError> {
        self.ensure_connected(state).await?;
        Self::select(state, folder).await?;
        if !add.is_empty() {
            let query = format!(
                "+FLAGS.SILENT ({})",
                add.iter()
                    .map(|f| f.imap_name())
                    .collect::<Vec<_>>()
                    .join(" ")
            );
            let session = state
                .session
                .as_mut()
                .ok_or_else(|| MailError::Io("not connected".to_string()))?;
            let stream = session
                .uid_store(uid.to_string(), query)
                .await
                .map_err(map_error)?;
            stream.try_collect::<Vec<_>>().await.map_err(map_error)?;
        }
        if !remove.is_empty() {
            let query = format!(
                "-FLAGS.SILENT ({})",
                remove
                    .iter()
                    .map(|f| f.imap_name())
                    .collect::<Vec<_>>()
                    .join(" ")
            );
            let session = state
                .session
                .as_mut()
                .ok_or_else(|| MailError::Io("not connected".to_string()))?;
            let stream = session
                .uid_store(uid.to_string(), query)
                .await
                .map_err(map_error)?;
            stream.try_collect::<Vec<_>>().await.map_err(map_error)?;
        }
        Ok(())
    }

    async fn do_move(
        &self,
        state: &mut ImapState,
        folder: &str,
        uid: u32,
        dest: &str,
    ) -> Result<(), MailError> {
        self.ensure_connected(state).await?;
        Self::select(state, folder).await?;
        if state.supports_move {
            let session = state
                .session
                .as_mut()
                .ok_or_else(|| MailError::Io("not connected".to_string()))?;
            session
                .uid_mv(uid.to_string(), dest)
                .await
                .map_err(map_error)?;
            return Ok(());
        }
        let session = state
            .session
            .as_mut()
            .ok_or_else(|| MailError::Io("not connected".to_string()))?;
        session
            .uid_copy(uid.to_string(), dest)
            .await
            .map_err(map_error)?;
        let session = state
            .session
            .as_mut()
            .ok_or_else(|| MailError::Io("not connected".to_string()))?;
        let stream = session
            .uid_store(uid.to_string(), "+FLAGS.SILENT (\\Deleted)")
            .await
            .map_err(map_error)?;
        stream.try_collect::<Vec<_>>().await.map_err(map_error)?;
        self.expunge_uid(state, uid).await
    }

    async fn expunge_uid(&self, state: &mut ImapState, uid: u32) -> Result<(), MailError> {
        let supports_uidplus = state.supports_uidplus;
        let session = state
            .session
            .as_mut()
            .ok_or_else(|| MailError::Io("not connected".to_string()))?;
        if supports_uidplus {
            let stream = session
                .uid_expunge(uid.to_string())
                .await
                .map_err(map_error)?;
            stream.try_collect::<Vec<_>>().await.map_err(map_error)?;
        } else {
            let stream = session.expunge().await.map_err(map_error)?;
            stream.try_collect::<Vec<_>>().await.map_err(map_error)?;
        }
        Ok(())
    }

    async fn do_delete_permanently(
        &self,
        state: &mut ImapState,
        folder: &str,
        uid: u32,
    ) -> Result<(), MailError> {
        self.ensure_connected(state).await?;
        Self::select(state, folder).await?;
        let session = state
            .session
            .as_mut()
            .ok_or_else(|| MailError::Io("not connected".to_string()))?;
        let stream = session
            .uid_store(uid.to_string(), "+FLAGS.SILENT (\\Deleted)")
            .await
            .map_err(map_error)?;
        stream.try_collect::<Vec<_>>().await.map_err(map_error)?;
        self.expunge_uid(state, uid).await
    }

    async fn do_append(
        &self,
        state: &mut ImapState,
        folder: &str,
        flags: &str,
        raw: &[u8],
    ) -> Result<(), MailError> {
        self.ensure_connected(state).await?;
        let session = state
            .session
            .as_mut()
            .ok_or_else(|| MailError::Io("not connected".to_string()))?;
        session
            .append(folder, Some(flags), None, raw)
            .await
            .map_err(map_error)
    }

    /// Best-effort logout. Errors are ignored.
    pub async fn logout(&self) {
        let mut state = self.state.lock().await;
        if let Some(mut session) = state.session.take() {
            let _ = session.logout().await;
        }
        state.selected = None;
    }
}

/// IMAP search expression matching `query` anywhere in the message text.
pub fn search_criteria(query: &str) -> String {
    let escaped = query.replace('\\', "\\\\").replace('"', "\\\"");
    format!("TEXT \"{escaped}\"")
}

fn envelope_from_fetch(fetch: Fetch) -> Option<Envelope> {
    let uid = fetch.uid?;
    let header = fetch.header()?;
    let flags = flags_from(fetch.flags());
    let date = fetch.internal_date().map(|d| d.with_timezone(&Utc));
    let mut envelope = mime::parse_headers(header, date);
    envelope.uid = uid;
    envelope.flags = flags;
    Some(envelope)
}

fn flags_from<'a>(flags: impl Iterator<Item = ImapFlag<'a>>) -> super::Flags {
    let mut out = super::Flags::default();
    for flag in flags {
        match flag {
            ImapFlag::Seen => out.seen = true,
            ImapFlag::Answered => out.answered = true,
            ImapFlag::Flagged => out.flagged = true,
            ImapFlag::Deleted => out.deleted = true,
            ImapFlag::Draft => out.draft = true,
            _ => {}
        }
    }
    out
}

#[async_trait::async_trait]
impl MailAccount for ImapAccount {
    fn id(&self) -> AccountId {
        self.id
    }

    async fn list_folders(&self) -> Result<Vec<Folder>, MailError> {
        let mut state = self.state.lock().await;
        let result = self.do_list_folders(&mut state).await;
        Self::invalidate_if_dead(&mut state, &result);
        result
    }

    async fn fetch_envelopes(
        &self,
        folder: &str,
        limit: usize,
    ) -> Result<Vec<Envelope>, MailError> {
        let mut state = self.state.lock().await;
        let result = self.do_fetch_envelopes(&mut state, folder, limit).await;
        Self::invalidate_if_dead(&mut state, &result);
        result
    }

    async fn fetch_message(&self, folder: &str, uid: u32) -> Result<ParsedMessage, MailError> {
        let mut state = self.state.lock().await;
        let result = self.do_fetch_message(&mut state, folder, uid).await;
        Self::invalidate_if_dead(&mut state, &result);
        result
    }

    async fn set_flags(
        &self,
        folder: &str,
        uid: u32,
        add: &[Flag],
        remove: &[Flag],
    ) -> Result<(), MailError> {
        let mut state = self.state.lock().await;
        let result = self.do_store(&mut state, folder, uid, add, remove).await;
        Self::invalidate_if_dead(&mut state, &result);
        result
    }

    async fn move_message(&self, folder: &str, uid: u32, dest: &str) -> Result<(), MailError> {
        let mut state = self.state.lock().await;
        let result = self.do_move(&mut state, folder, uid, dest).await;
        Self::invalidate_if_dead(&mut state, &result);
        result
    }

    async fn delete_permanently(&self, folder: &str, uid: u32) -> Result<(), MailError> {
        let mut state = self.state.lock().await;
        let result = self.do_delete_permanently(&mut state, folder, uid).await;
        Self::invalidate_if_dead(&mut state, &result);
        result
    }

    async fn search(
        &self,
        folder: &str,
        query: &str,
        limit: usize,
    ) -> Result<Vec<Envelope>, MailError> {
        let mut state = self.state.lock().await;
        let result = self.do_search(&mut state, folder, query, limit).await;
        Self::invalidate_if_dead(&mut state, &result);
        result
    }

    async fn append(&self, folder: &str, raw: &[u8]) -> Result<(), MailError> {
        let mut state = self.state.lock().await;
        let result = self.do_append(&mut state, folder, "(\\Seen)", raw).await;
        Self::invalidate_if_dead(&mut state, &result);
        result
    }

    async fn append_draft(&self, folder: &str, raw: &[u8]) -> Result<(), MailError> {
        let mut state = self.state.lock().await;
        let result = self.do_append(&mut state, folder, "(\\Draft)", raw).await;
        Self::invalidate_if_dead(&mut state, &result);
        result
    }

    async fn logout(&self) {
        ImapAccount::logout(self).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_imap_flags() {
        let flags = flags_from(
            [
                ImapFlag::Seen,
                ImapFlag::Flagged,
                ImapFlag::Custom("custom".into()),
            ]
            .into_iter(),
        );
        assert!(flags.seen);
        assert!(flags.flagged);
        assert!(!flags.answered);
    }

    #[test]
    fn maps_errors_without_credentials() {
        let err = map_error(async_imap::error::Error::ConnectionLost);
        assert!(matches!(err, MailError::Io(_)));
        assert!(!err.to_string().contains("secret"));
    }

    #[test]
    fn escapes_search_text() {
        assert_eq!(search_criteria("plain"), "TEXT \"plain\"");
        assert_eq!(search_criteria("a\"b\\c"), "TEXT \"a\\\"b\\\\c\"");
    }
}
