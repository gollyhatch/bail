use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader, ReadBuf};
use tokio::net::TcpStream;

use crate::config::{IncomingConfig, Security};

use super::{
    AccountId, Envelope, Flag, Folder, FolderKind, MailAccount, MailError, ParsedMessage,
    build_tls_connector, mime, strip_control,
};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

pub enum Pop3Stream {
    Plain(TcpStream),
    Tls(tokio_native_tls::TlsStream<TcpStream>),
}

impl fmt::Debug for Pop3Stream {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Pop3Stream::Plain(_) => f.write_str("Pop3Stream::Plain"),
            Pop3Stream::Tls(_) => f.write_str("Pop3Stream::Tls"),
        }
    }
}

impl AsyncRead for Pop3Stream {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        match self.get_mut() {
            Pop3Stream::Plain(s) => Pin::new(s).poll_read(cx, buf),
            Pop3Stream::Tls(s) => Pin::new(s).poll_read(cx, buf),
        }
    }
}

impl AsyncWrite for Pop3Stream {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        match self.get_mut() {
            Pop3Stream::Plain(s) => Pin::new(s).poll_write(cx, buf),
            Pop3Stream::Tls(s) => Pin::new(s).poll_write(cx, buf),
        }
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        match self.get_mut() {
            Pop3Stream::Plain(s) => Pin::new(s).poll_flush(cx),
            Pop3Stream::Tls(s) => Pin::new(s).poll_flush(cx),
        }
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        match self.get_mut() {
            Pop3Stream::Plain(s) => Pin::new(s).poll_shutdown(cx),
            Pop3Stream::Tls(s) => Pin::new(s).poll_shutdown(cx),
        }
    }
}

fn proto(message: impl Into<String>) -> MailError {
    MailError::Protocol(strip_control(&message.into()))
}

fn ensure_single_line(field: &str, value: &str) -> Result<(), MailError> {
    if value.contains('\r') || value.contains('\n') {
        return Err(proto(format!("{field} must not contain line breaks")));
    }
    Ok(())
}

pub struct Pop3Client<S> {
    reader: BufReader<S>,
}

impl<S> Pop3Client<S>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    pub fn new(stream: S) -> Self {
        Self {
            reader: BufReader::new(stream),
        }
    }

    pub fn into_inner(self) -> S {
        self.reader.into_inner()
    }

    async fn read_line(&mut self) -> Result<String, MailError> {
        let mut line = String::new();
        let n = self
            .reader
            .read_line(&mut line)
            .await
            .map_err(|e| MailError::Io(strip_control(&e.to_string())))?;
        if n == 0 {
            return Err(MailError::Io(
                "server closed the connection unexpectedly".to_string(),
            ));
        }
        while line.ends_with('\n') || line.ends_with('\r') {
            line.pop();
        }
        Ok(line)
    }

    async fn send_raw(&mut self, line: &str) -> Result<(), MailError> {
        ensure_single_line("command", line)?;
        let mut buf = Vec::with_capacity(line.len() + 2);
        buf.extend_from_slice(line.as_bytes());
        buf.extend_from_slice(b"\r\n");
        self.reader
            .get_mut()
            .write_all(&buf)
            .await
            .map_err(|e| MailError::Io(strip_control(&e.to_string())))?;
        self.reader
            .get_mut()
            .flush()
            .await
            .map_err(|e| MailError::Io(strip_control(&e.to_string())))?;
        Ok(())
    }

    /// Read a status line. `Ok(Err(server_text))` means the server answered `-ERR`.
    async fn read_status(&mut self) -> Result<Result<(), String>, MailError> {
        let line = self.read_line().await?;
        if line.starts_with("+OK") {
            Ok(Ok(()))
        } else if let Some(rest) = line.strip_prefix("-ERR") {
            Ok(Err(rest.trim().to_string()))
        } else {
            Err(proto(format!("unexpected POP3 response: {line}")))
        }
    }

    async fn command(&mut self, line: &str) -> Result<(), MailError> {
        self.send_raw(line).await?;
        match self.read_status().await? {
            Ok(()) => Ok(()),
            Err(text) => Err(proto(format!("{line}: {text}"))),
        }
    }

    async fn multiline(&mut self) -> Result<Vec<String>, MailError> {
        let mut lines = Vec::new();
        loop {
            let line = self.read_line().await?;
            if line == "." {
                break;
            }
            if let Some(stripped) = line.strip_prefix("..") {
                lines.push(format!(".{stripped}"));
            } else {
                lines.push(line);
            }
        }
        Ok(lines)
    }

    pub async fn greeting(&mut self) -> Result<(), MailError> {
        match self.read_status().await? {
            Ok(()) => Ok(()),
            Err(text) => Err(proto(format!("server rejected connection: {text}"))),
        }
    }

    pub async fn user(&mut self, username: &str) -> Result<(), MailError> {
        ensure_single_line("username", username)?;
        self.command(&format!("USER {username}")).await
    }

    pub async fn pass(&mut self, password: &str) -> Result<(), MailError> {
        ensure_single_line("password", password)?;
        // Deliberately do not include the command line in errors: it holds the password.
        self.send_raw(&format!("PASS {password}")).await?;
        match self.read_status().await? {
            Ok(()) => Ok(()),
            Err(text) => Err(MailError::Auth(format!(
                "authentication failed: {}",
                text.replace(password, "<redacted>")
            ))),
        }
    }

    pub async fn stls(&mut self) -> Result<(), MailError> {
        self.command("STLS").await
    }

    pub async fn stat(&mut self) -> Result<(u32, u64), MailError> {
        self.send_raw("STAT").await?;
        let text = match self.read_status_with_text().await? {
            Ok(text) => text,
            Err(text) => return Err(proto(format!("STAT: {text}"))),
        };
        let mut parts = text.split_whitespace();
        let count = parts
            .next()
            .and_then(|s| s.parse::<u32>().ok())
            .ok_or_else(|| proto("malformed STAT response"))?;
        let size = parts
            .next()
            .and_then(|s| s.parse::<u64>().ok())
            .ok_or_else(|| proto("malformed STAT response"))?;
        Ok((count, size))
    }

    pub async fn list(&mut self) -> Result<Vec<(u32, u64)>, MailError> {
        self.command("LIST").await?;
        let lines = self.multiline().await?;
        let mut out = Vec::new();
        for line in lines {
            let mut parts = line.split_whitespace();
            let Some(n) = parts.next().and_then(|s| s.parse::<u32>().ok()) else {
                continue;
            };
            let size = parts
                .next()
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or(0);
            out.push((n, size));
        }
        Ok(out)
    }

    pub async fn uidl(&mut self) -> Result<Vec<(u32, String)>, MailError> {
        self.command("UIDL").await?;
        let lines = self.multiline().await?;
        let mut out = Vec::new();
        for line in lines {
            let mut parts = line.split_whitespace();
            let Some(n) = parts.next().and_then(|s| s.parse::<u32>().ok()) else {
                continue;
            };
            let Some(uidl) = parts.next() else {
                continue;
            };
            out.push((n, uidl.to_string()));
        }
        Ok(out)
    }

    /// Fetch headers via TOP; fall back to RETR when the server rejects TOP.
    pub async fn top(&mut self, n: u32) -> Result<String, MailError> {
        self.send_raw(&format!("TOP {n} 0")).await?;
        match self.read_status().await? {
            Ok(()) => {
                let lines = self.multiline().await?;
                Ok(lines.join("\r\n"))
            }
            Err(_) => self.retr(n).await,
        }
    }

    pub async fn retr(&mut self, n: u32) -> Result<String, MailError> {
        self.command(&format!("RETR {n}")).await?;
        let lines = self.multiline().await?;
        let mut out = lines.join("\r\n");
        out.push_str("\r\n");
        Ok(out)
    }

    pub async fn dele(&mut self, n: u32) -> Result<(), MailError> {
        self.command(&format!("DELE {n}")).await
    }

    pub async fn rset(&mut self) -> Result<(), MailError> {
        self.command("RSET").await
    }

    pub async fn quit(&mut self) -> Result<(), MailError> {
        self.command("QUIT").await
    }

    /// Number of lines still buffered. Only used to assert no data is lost on STLS.
    pub fn buffered(&self) -> usize {
        self.reader.buffer().len()
    }
}

// `stat` needs the text of the +OK line, captured during `read_status`.
impl<S> Pop3Client<S>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    async fn read_status_with_text(&mut self) -> Result<Result<String, String>, MailError> {
        let line = self.read_line().await?;
        if let Some(rest) = line.strip_prefix("+OK") {
            Ok(Ok(rest.trim().to_string()))
        } else if let Some(rest) = line.strip_prefix("-ERR") {
            Ok(Err(rest.trim().to_string()))
        } else {
            Err(proto(format!("unexpected POP3 response: {line}")))
        }
    }
}

pub struct Pop3Account {
    id: AccountId,
    cfg: IncomingConfig,
    password: String,
}

impl fmt::Debug for Pop3Account {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Pop3Account")
            .field("id", &self.id)
            .field("cfg", &self.cfg)
            .finish()
    }
}

fn tcp_connect(host: &str, port: u16) -> impl Future<Output = Result<TcpStream, MailError>> {
    let host = host.to_string();
    async move {
        match tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect((host.as_str(), port))).await
        {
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
}

async fn tls_wrap(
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

pub async fn connect(
    cfg: &IncomingConfig,
    password: &str,
) -> Result<Pop3Client<Pop3Stream>, MailError> {
    let tcp = tcp_connect(&cfg.host, cfg.port).await?;
    let mut client = match cfg.security {
        Security::Ssl => {
            let tls = tls_wrap(cfg, tcp).await?;
            let mut client = Pop3Client::new(Pop3Stream::Tls(tls));
            client.greeting().await?;
            client
        }
        Security::None => {
            let mut client = Pop3Client::new(Pop3Stream::Plain(tcp));
            client.greeting().await?;
            client
        }
        Security::Starttls => {
            let mut client = Pop3Client::new(Pop3Stream::Plain(tcp));
            client.greeting().await?;
            client.stls().await?;
            let plain = client.into_inner();
            let Pop3Stream::Plain(tcp) = plain else {
                return Err(proto("STLS connection is already encrypted"));
            };
            let tls = tls_wrap(cfg, tcp).await?;
            Pop3Client::new(Pop3Stream::Tls(tls))
        }
    };
    client.user(&cfg.username).await?;
    client.pass(password).await?;
    Ok(client)
}

impl Pop3Account {
    pub fn new(id: AccountId, cfg: IncomingConfig, password: String) -> Self {
        Self { id, cfg, password }
    }

    pub fn config(&self) -> &IncomingConfig {
        &self.cfg
    }

    async fn open(&self) -> Result<Pop3Client<Pop3Stream>, MailError> {
        connect(&self.cfg, &self.password).await
    }

    async fn resolve_number(
        client: &mut Pop3Client<Pop3Stream>,
        uid: u32,
    ) -> Result<u32, MailError> {
        match client.uidl().await {
            Ok(uidls) => {
                let Some((_, uidl)) = uidls.iter().find(|(n, _)| *n == uid) else {
                    return Err(proto(format!("message {uid} is no longer on the server")));
                };
                match uidls.iter().find(|(_, u)| u == uidl) {
                    Some((n, _)) => Ok(*n),
                    None => Err(proto(format!("message {uid} is no longer on the server"))),
                }
            }
            Err(_) => Ok(uid),
        }
    }
}

#[async_trait::async_trait]
impl MailAccount for Pop3Account {
    fn id(&self) -> AccountId {
        self.id
    }

    async fn list_folders(&self) -> Result<Vec<Folder>, MailError> {
        let mut client = self.open().await?;
        let result = client.stat().await;
        let _ = client.quit().await;
        let (count, _) = result?;
        Ok(vec![Folder {
            raw_name: "INBOX".to_string(),
            display_name: "INBOX".to_string(),
            delimiter: None,
            kind: FolderKind::Inbox,
            unread: count,
            total: count,
        }])
    }

    async fn fetch_envelopes(
        &self,
        _folder: &str,
        limit: usize,
    ) -> Result<Vec<Envelope>, MailError> {
        let mut client = self.open().await?;
        let result = async {
            let (_, _) = client.stat().await?;
            let mut list = client.list().await?;
            let uidls = client.uidl().await.ok();
            list.sort_by_key(|(n, _)| *n);
            if limit == 0 {
                return Ok(Vec::new());
            }
            let start = list.len().saturating_sub(limit);
            let mut selected: Vec<(u32, u64)> = list[start..].to_vec();
            selected.reverse();
            let mut envelopes = Vec::new();
            for (n, _) in selected {
                let raw = client.top(n).await?;
                let mut envelope = mime::parse_headers(raw.as_bytes(), None);
                envelope.uid = n;
                envelope.uidl = uidls
                    .as_ref()
                    .and_then(|u| u.iter().find(|(num, _)| *num == n))
                    .map(|(_, uidl)| uidl.clone());
                envelopes.push(envelope);
            }
            Ok(envelopes)
        }
        .await;
        let _ = client.quit().await;
        result
    }

    async fn fetch_message(&self, _folder: &str, uid: u32) -> Result<ParsedMessage, MailError> {
        let mut client = self.open().await?;
        let result = async {
            let number = Self::resolve_number(&mut client, uid).await?;
            let raw = client.retr(number).await?;
            let mut parsed = mime::parse_message(raw.as_bytes(), None);
            parsed.envelope.uid = uid;
            if let Ok(uidls) = client.uidl().await {
                parsed.envelope.uidl = uidls
                    .iter()
                    .find(|(n, _)| *n == number)
                    .map(|(_, uidl)| uidl.clone());
            }
            Ok(parsed)
        }
        .await;
        let _ = client.quit().await;
        result
    }

    async fn set_flags(
        &self,
        _folder: &str,
        _uid: u32,
        _add: &[Flag],
        _remove: &[Flag],
    ) -> Result<(), MailError> {
        Err(MailError::Unsupported(
            "POP3 does not support flags".to_string(),
        ))
    }

    async fn move_message(&self, _folder: &str, _uid: u32, _dest: &str) -> Result<(), MailError> {
        Err(MailError::Unsupported(
            "POP3 does not support moving messages".to_string(),
        ))
    }

    async fn delete_permanently(&self, _folder: &str, uid: u32) -> Result<(), MailError> {
        let mut client = self.open().await?;
        let result = async {
            let number = Self::resolve_number(&mut client, uid).await?;
            client.dele(number).await
        }
        .await;
        let _ = client.quit().await;
        result
    }

    async fn append(&self, _folder: &str, _raw: &[u8]) -> Result<(), MailError> {
        Err(MailError::Unsupported(
            "POP3 does not support appending messages".to_string(),
        ))
    }
}
