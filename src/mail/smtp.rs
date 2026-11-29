use std::time::Duration;

use lettre::message::header::ContentType;
use lettre::message::{Attachment, Mailbox as LettreMailbox, Message, MultiPart, SinglePart};
use lettre::transport::smtp::authentication::Credentials;
use lettre::transport::smtp::client::{Certificate, Tls, TlsParameters};
use lettre::{Address, AsyncSmtpTransport, AsyncTransport, Tokio1Executor};

use crate::config::{AccountConfig, OutgoingConfig, Security};

use super::{MailError, OutgoingMessage, sanitize_filename, strip_control};

pub const MAX_ATTACHMENT_BYTES: u64 = 25 * 1024 * 1024;

fn proto(message: impl Into<String>) -> MailError {
    MailError::Config(strip_control(&message.into()))
}

pub fn build_transport(
    cfg: &OutgoingConfig,
    password: &str,
) -> Result<AsyncSmtpTransport<Tokio1Executor>, MailError> {
    let tls = match cfg.security {
        Security::None => Tls::None,
        Security::Ssl | Security::Starttls => {
            let mut params = TlsParameters::builder(cfg.host.clone());
            if let Some(path) = &cfg.ca_file {
                let pem = std::fs::read(path).map_err(|e| {
                    MailError::Tls(format!("cannot read ca_file {}: {e}", path.display()))
                })?;
                let cert = Certificate::from_pem(&pem).map_err(|e| {
                    MailError::Tls(format!("invalid ca_file {}: {e}", path.display()))
                })?;
                params = params.add_root_certificate(cert);
            }
            let params = params
                .build()
                .map_err(|e| MailError::Tls(strip_control(&e.to_string())))?;
            match cfg.security {
                Security::Ssl => Tls::Wrapper(params),
                _ => Tls::Required(params),
            }
        }
    };
    let mut builder = AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(&cfg.host)
        .port(cfg.port)
        .tls(tls);
    if !password.is_empty() {
        builder = builder.credentials(Credentials::new(cfg.username.clone(), password.to_string()));
    }
    Ok(builder.build())
}

fn parse_address(kind: &str, value: &str) -> Result<Address, MailError> {
    value
        .trim()
        .parse::<Address>()
        .map_err(|_| proto(format!("invalid {kind} address: {value}")))
}

fn parse_mailbox(kind: &str, value: &str) -> Result<LettreMailbox, MailError> {
    Ok(LettreMailbox::new(None, parse_address(kind, value)?))
}

fn email_domain(address: &str) -> String {
    address
        .rsplit_once('@')
        .map(|(_, domain)| domain.to_string())
        .filter(|d| !d.is_empty())
        .unwrap_or_else(|| "localhost".to_string())
}

pub fn build_message(msg: &OutgoingMessage) -> Result<Message, MailError> {
    build_message_with_bcc(msg, false, false)
}

pub fn build_draft_message(msg: &OutgoingMessage) -> Result<Vec<u8>, MailError> {
    let needs_placeholder = msg.to.is_empty() && msg.cc.is_empty() && msg.bcc.is_empty();
    let message = build_message_with_bcc(msg, !needs_placeholder, needs_placeholder)?;
    Ok(message.formatted())
}

fn build_message_with_bcc(
    msg: &OutgoingMessage,
    keep_bcc: bool,
    placeholder_recipient: bool,
) -> Result<Message, MailError> {
    let from_email = parse_address("sender", &msg.identity.email)?;
    let from = LettreMailbox::new(Some(msg.identity.name.clone()), from_email);
    let mut builder = Message::builder()
        .from(from)
        .subject(msg.subject.clone())
        .date_now()
        .message_id(Some(format!(
            "<{}@{}>",
            uuid::Uuid::new_v4(),
            email_domain(&msg.identity.email)
        )));
    if keep_bcc {
        builder = builder.keep_bcc();
    }
    if placeholder_recipient {
        // Lettre requires an envelope recipient even for a raw draft. This Bcc
        // is not kept in the formatted message (keep_bcc is false here).
        builder = builder.bcc(parse_mailbox("draft", "bail-draft@localhost")?);
    }
    for recipient in &msg.to {
        builder = builder.to(parse_mailbox("recipient", recipient)?);
    }
    for recipient in &msg.cc {
        builder = builder.cc(parse_mailbox("cc", recipient)?);
    }
    for recipient in &msg.bcc {
        builder = builder.bcc(parse_mailbox("bcc", recipient)?);
    }
    for id in &msg.in_reply_to {
        builder = builder.in_reply_to(id.clone());
    }
    for id in &msg.references {
        builder = builder.references(id.clone());
    }
    if msg.attachments.is_empty() {
        return builder
            .singlepart(SinglePart::plain(msg.body.clone()))
            .map_err(|e| proto(e.to_string()));
    }
    let mut total = 0u64;
    let mut parts = Vec::new();
    for path in &msg.attachments {
        let metadata = std::fs::metadata(path).map_err(|e| {
            MailError::Io(format!("cannot read attachment {}: {e}", path.display()))
        })?;
        if !metadata.is_file() {
            return Err(MailError::Io(format!(
                "attachment {} is not a file",
                path.display()
            )));
        }
        if metadata.len() > MAX_ATTACHMENT_BYTES {
            return Err(MailError::Config(format!(
                "attachment {} exceeds 25 MiB",
                path.display()
            )));
        }
        total += metadata.len();
        if total > MAX_ATTACHMENT_BYTES {
            return Err(MailError::Config(
                "attachments exceed 25 MiB in total".to_string(),
            ));
        }
        let bytes = std::fs::read(path).map_err(|e| {
            MailError::Io(format!("cannot read attachment {}: {e}", path.display()))
        })?;
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "attachment".to_string());
        let mime = mime_guess::from_path(path).first_or_octet_stream();
        let content_type = ContentType::parse(mime.as_ref())
            .map_err(|e| proto(format!("unsupported attachment type: {e}")))?;
        parts.push(Attachment::new(sanitize_filename(&name)).body(bytes, content_type));
    }
    let mixed = parts.into_iter().fold(
        MultiPart::mixed().singlepart(SinglePart::plain(msg.body.clone())),
        |mp, part: SinglePart| mp.singlepart(part),
    );
    builder.multipart(mixed).map_err(|e| proto(e.to_string()))
}

pub async fn send(
    account: &AccountConfig,
    msg: &OutgoingMessage,
    password: &str,
) -> Result<Vec<u8>, MailError> {
    let transport = build_transport(&account.outgoing, password)?;
    let message = build_message(msg)?;
    let raw = message.formatted();
    transport
        .send(message)
        .await
        .map_err(|e| MailError::Protocol(strip_control(&e.to_string())))?;
    Ok(raw)
}

pub async fn test_outgoing(cfg: &OutgoingConfig, password: &str) -> Result<(), String> {
    let transport = build_transport(cfg, password).map_err(|e| e.to_string())?;
    match tokio::time::timeout(Duration::from_secs(10), transport.test_connection()).await {
        Ok(Ok(true)) => Ok(()),
        Ok(Ok(false)) => Err("SMTP server did not accept the connection".to_string()),
        Ok(Err(e)) => Err(format!("SMTP connection failed: {e}")),
        Err(_) => Err("SMTP connection timed out".to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Identity;

    fn sample(attachments: Vec<std::path::PathBuf>) -> OutgoingMessage {
        OutgoingMessage {
            identity: Identity {
                name: "Me".to_string(),
                email: "me@example.com".to_string(),
                signature: None,
            },
            to: vec!["you@example.org".to_string()],
            cc: vec!["cc@example.org".to_string()],
            bcc: vec!["secret@example.org".to_string()],
            subject: "Test subject".to_string(),
            body: "Hello body".to_string(),
            attachments,
            in_reply_to: vec!["<parent@example.com>".to_string()],
            references: vec!["<root@example.com>".to_string()],
        }
    }

    #[test]
    fn builds_singlepart_message() {
        let raw = build_message(&sample(Vec::new())).unwrap().formatted();
        let text = String::from_utf8_lossy(&raw);
        assert!(text.contains("To: you@example.org"));
        assert!(text.contains("Subject: Test subject"));
        assert!(text.contains("In-Reply-To: <parent@example.com>"));
        assert!(text.contains("References: <root@example.com>"));
        assert!(
            !text.to_lowercase().contains("\nbcc:"),
            "bcc header must be stripped"
        );
        assert!(text.contains("Hello body"));
    }

    #[test]
    fn builds_multipart_with_attachment() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("note.txt");
        std::fs::write(&path, b"attached").unwrap();
        let raw = build_message(&sample(vec![path])).unwrap().formatted();
        let text = String::from_utf8_lossy(&raw);
        assert!(text.contains("multipart/mixed"));
        assert!(text.contains("note.txt"));
    }

    #[test]
    fn draft_keeps_bcc_header() {
        let raw = build_draft_message(&sample(Vec::new())).unwrap();
        let text = String::from_utf8_lossy(&raw);
        assert!(text.to_lowercase().contains("\nbcc:"));
    }

    #[test]
    fn rejects_invalid_recipient() {
        let mut msg = sample(Vec::new());
        msg.to = vec!["not an address".to_string()];
        assert!(build_message(&msg).is_err());
    }

    #[test]
    fn rejects_oversized_attachment() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("big.bin");
        let file = std::fs::File::create(&path).unwrap();
        file.set_len(MAX_ATTACHMENT_BYTES + 1).unwrap();
        let err = build_message(&sample(vec![path])).unwrap_err();
        assert!(err.to_string().contains("25 MiB"));
    }
}
