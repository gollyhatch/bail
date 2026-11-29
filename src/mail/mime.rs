use chrono::{DateTime, Local, TimeZone, Utc};
use mail_parser::{AddressList, MessageParser};

use crate::config::Identity;

use super::{
    Attachment, ComposeDraft, Envelope, Flags, Mailbox, ParsedMessage, Unsubscribe,
    sanitize_filename,
};

fn convert_mailbox(mb: mail_parser::Mailbox<'_>) -> Option<Mailbox> {
    let address = mb.address()?.to_string();
    if address.is_empty() {
        return None;
    }
    let name = mb.name().map(|n| n.to_string()).filter(|n| !n.is_empty());
    Some(Mailbox { name, address })
}

fn convert_list(list: Option<AddressList<'_>>) -> Vec<Mailbox> {
    let mut out = Vec::new();
    if let Some(list) = list {
        for mb in list.mailboxes() {
            if let Some(converted) = convert_mailbox(mb) {
                dedupe_push(&mut out, converted);
            }
        }
    }
    out
}

fn dedupe_push(out: &mut Vec<Mailbox>, mb: Mailbox) {
    let lowered = mb.address.to_lowercase();
    if !out.iter().any(|m| m.address.to_lowercase() == lowered) {
        out.push(mb);
    }
}

fn date_from_mail_parser(dt: Option<mail_parser::DateTime>) -> Option<DateTime<Utc>> {
    let dt = dt?;
    let timestamp = dt.to_timestamp();
    DateTime::from_timestamp(timestamp, 0)
}

pub fn parse_headers(raw: &[u8], fallback_date: Option<DateTime<Utc>>) -> Envelope {
    let Some(message) = MessageParser::new().parse(raw) else {
        return Envelope {
            date: fallback_date,
            ..Envelope::default()
        };
    };
    envelope_from_message(&message, fallback_date)
}

fn raw_header(message: &mail_parser::Message, name: &str) -> Option<String> {
    message
        .headers()
        .get(name)
        .map(|header| {
            String::from_utf8_lossy(header.raw_value())
                .trim()
                .to_string()
        })
        .filter(|value| !value.is_empty())
}

fn unsubscribe_targets(raw: &str) -> Vec<String> {
    let mut targets = Vec::new();
    let candidates: Vec<&str> = if raw.contains('<') {
        raw.split('<')
            .skip(1)
            .filter_map(|part| part.split_once('>').map(|(value, _)| value))
            .collect()
    } else {
        raw.split(',').collect()
    };
    for candidate in candidates {
        let target = candidate.trim();
        let lower = target.to_ascii_lowercase();
        if (lower.starts_with("http://")
            || lower.starts_with("https://")
            || lower.starts_with("mailto:"))
            && !targets.iter().any(|existing| existing == target)
        {
            targets.push(target.to_string());
        }
    }
    targets
}

fn newsletter_metadata(message: &mail_parser::Message) -> (bool, Option<Unsubscribe>) {
    let raw_unsubscribe = raw_header(message, "List-Unsubscribe").unwrap_or_default();
    let targets = unsubscribe_targets(&raw_unsubscribe);
    let mut http = Vec::new();
    let mut mailto = Vec::new();
    for target in targets {
        if target.to_ascii_lowercase().starts_with("mailto:") {
            mailto.push(target);
        } else {
            http.push(target);
        }
    }
    let one_click = raw_header(message, "List-Unsubscribe-Post").is_some_and(|value| {
        value
            .to_ascii_lowercase()
            .contains("list-unsubscribe=one-click")
    });
    let precedence = raw_header(message, "Precedence")
        .map(|value| value.to_ascii_lowercase())
        .unwrap_or_default();
    let newsletter = !http.is_empty()
        || !mailto.is_empty()
        || raw_header(message, "List-Id").is_some()
        || raw_header(message, "List-Post").is_some()
        || matches!(precedence.as_str(), "bulk" | "list" | "junk");
    let unsubscribe = if http.is_empty() && mailto.is_empty() {
        None
    } else {
        Some(Unsubscribe {
            http,
            mailto,
            one_click,
        })
    };
    (newsletter, unsubscribe)
}

fn envelope_from_message(
    message: &mail_parser::Message,
    fallback_date: Option<DateTime<Utc>>,
) -> Envelope {
    let (newsletter, unsubscribe) = newsletter_metadata(message);
    let subject = message
        .subject()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "(no subject)".to_string());
    let references = message
        .references()
        .map(|r| r.iter().map(|s| s.to_string()).collect::<Vec<String>>())
        .unwrap_or_default();
    Envelope {
        uid: 0,
        uidl: None,
        subject,
        from: convert_list(message.from()),
        reply_to: convert_list(message.reply_to()),
        to: convert_list(message.to()),
        cc: convert_list(message.cc()),
        date: date_from_mail_parser(message.date()).or(fallback_date),
        flags: Flags::default(),
        message_id: message.message_id().map(normalize_message_id),
        in_reply_to: message
            .in_reply_to()
            .and_then(|l| l.first().map(normalize_message_id)),
        references: references.iter().map(|r| normalize_message_id(r)).collect(),
        newsletter,
        unsubscribe,
    }
}

pub fn parse_message(raw: &[u8], fallback_date: Option<DateTime<Utc>>) -> ParsedMessage {
    let Some(message) = MessageParser::new().parse(raw) else {
        return ParsedMessage {
            envelope: Envelope {
                date: fallback_date,
                ..Envelope::default()
            },
            headers: Vec::new(),
            raw_headers: Vec::new(),
            text: "[no text body]".to_string(),
            html: None,
            html_converted: false,
            attachments: Vec::new(),
        };
    };
    let envelope = envelope_from_message(&message, fallback_date);
    let html = message
        .html_body()
        .find(|part| matches!(part.kind(), mail_parser::PartKind::Html))
        .and_then(|part| part.text().map(|text| text.into_owned()))
        .filter(|html| !html.trim().is_empty());
    let mut html_converted = message
        .text_body()
        .next()
        .map(|p| matches!(p.kind(), mail_parser::PartKind::Html))
        .unwrap_or(false);
    let text = match message
        .body_text(0)
        .map(|t| t.into_owned())
        .filter(|t| !t.trim().is_empty())
    {
        Some(text) => text,
        None => {
            let converted = message
                .body_html(0)
                .map(|h| html2text::from_read(h.as_bytes(), 80).unwrap_or_default())
                .unwrap_or_default();
            if converted.trim().is_empty() {
                html_converted = false;
                "[no text body]".to_string()
            } else {
                html_converted = true;
                converted
            }
        }
    };
    let mut attachments = Vec::new();
    for (index, part) in message.attachments().enumerate() {
        let name = part
            .attachment_name()
            .map(sanitize_filename)
            .unwrap_or_else(|| format!("attachment-{}", index + 1));
        let mime = part
            .content_type()
            .map(|ct| match ct.subtype() {
                Some(sub) => format!("{}/{}", ct.ctype(), sub),
                None => ct.ctype().to_string(),
            })
            .unwrap_or_else(|| "application/octet-stream".to_string());
        attachments.push(Attachment {
            name,
            mime,
            data: part.decoded().into_owned(),
        });
    }
    let headers = build_headers(&envelope);
    let raw_headers = message
        .headers()
        .iter()
        .map(|header| {
            let value = String::from_utf8_lossy(header.raw_value())
                .replace(['\r', '\n'], " ")
                .trim()
                .to_string();
            (header.raw_name().to_string(), value)
        })
        .collect();
    ParsedMessage {
        envelope,
        headers,
        raw_headers,
        text,
        html,
        html_converted,
        attachments,
    }
}

pub fn build_headers(envelope: &Envelope) -> Vec<(String, String)> {
    let join = |list: &[Mailbox]| {
        list.iter()
            .map(Mailbox::display)
            .collect::<Vec<_>>()
            .join(", ")
    };
    let mut headers = Vec::new();
    headers.push(("From".to_string(), join(&envelope.from)));
    if !envelope.to.is_empty() {
        headers.push(("To".to_string(), join(&envelope.to)));
    }
    if !envelope.cc.is_empty() {
        headers.push(("Cc".to_string(), join(&envelope.cc)));
    }
    headers.push(("Subject".to_string(), envelope.subject.clone()));
    let date = match envelope.date {
        Some(date) => {
            let local = Local.from_utc_datetime(&date.naive_utc());
            local.format("%a, %d %b %Y %H:%M:%S %z").to_string()
        }
        None => "(unknown date)".to_string(),
    };
    headers.push(("Date".to_string(), date));
    headers
}

fn has_prefix(subject: &str, prefix: &str) -> bool {
    subject
        .trim_start()
        .to_lowercase()
        .starts_with(&prefix.to_lowercase())
}

pub fn reply_subject(subject: &str) -> String {
    if has_prefix(subject, "re:") {
        subject.to_string()
    } else {
        format!("Re: {subject}")
    }
}

pub fn forward_subject(subject: &str) -> String {
    if has_prefix(subject, "fwd:") || has_prefix(subject, "fw:") {
        subject.to_string()
    } else {
        format!("Fwd: {subject}")
    }
}

pub fn normalize_message_id(id: &str) -> String {
    let trimmed = id.trim();
    if trimmed.starts_with('<') && trimmed.ends_with('>') {
        trimmed.to_string()
    } else {
        format!("<{trimmed}>")
    }
}

/// Append a signature block separated from the body by the standard `-- ` line.
///
/// A missing or blank signature leaves the body untouched.
pub fn with_signature(body: &str, signature: Option<&str>) -> String {
    let Some(signature) = signature
        .map(str::trim_end)
        .filter(|s| !s.trim().is_empty())
    else {
        return body.to_string();
    };
    let trimmed = body.trim_end_matches(['\r', '\n']);
    let mut out = String::with_capacity(trimmed.len() + signature.len() + 6);
    out.push_str(trimmed);
    if !trimmed.is_empty() {
        out.push_str("\n\n");
    }
    out.push_str("-- \n");
    out.push_str(signature);
    out.push('\n');
    out
}

fn thread_references(envelope: &Envelope) -> Vec<String> {
    let mut refs: Vec<String> = envelope
        .references
        .iter()
        .map(|r| normalize_message_id(r))
        .collect();
    if let Some(id) = &envelope.message_id {
        let id = normalize_message_id(id);
        if !refs.contains(&id) {
            refs.push(id);
        }
    }
    refs
}

fn quoted_body(envelope: &Envelope, text: &str) -> String {
    let sender = envelope
        .from
        .first()
        .map(Mailbox::display)
        .unwrap_or_else(|| "(unknown sender)".to_string());
    let date = match envelope.date {
        Some(date) => {
            let local = Local.from_utc_datetime(&date.naive_utc());
            local.format("%Y-%m-%d %H:%M").to_string()
        }
        None => "an unknown date".to_string(),
    };
    let mut body = String::new();
    body.push('\n');
    body.push_str(&format!("On {date}, {sender} wrote:\n"));
    for line in text.lines() {
        if line.is_empty() {
            body.push_str(">\n");
        } else {
            body.push_str("> ");
            body.push_str(line);
            body.push('\n');
        }
    }
    if !body.ends_with('\n') {
        body.push('\n');
    }
    body
}

/// Build a reply or reply-all draft, excluding the account's own identities.
pub fn reply_draft(
    message: &ParsedMessage,
    identities: &[Identity],
    reply_all: bool,
) -> ComposeDraft {
    let envelope = &message.envelope;
    let own: Vec<String> = identities
        .iter()
        .map(|i| i.email.trim().to_lowercase())
        .collect();
    let mut recipients: Vec<String> = Vec::new();
    let primary: Vec<Mailbox> = if envelope.reply_to.is_empty() {
        envelope.from.clone()
    } else {
        envelope.reply_to.clone()
    };
    let mut push = |list: &[Mailbox]| {
        for mb in list {
            let lowered = mb.address.to_lowercase();
            if lowered.is_empty() || own.contains(&lowered) || recipients.contains(&lowered) {
                continue;
            }
            recipients.push(lowered);
        }
    };
    push(&primary);
    if reply_all {
        push(&envelope.to);
        push(&envelope.cc);
    }
    ComposeDraft {
        to: recipients,
        cc: Vec::new(),
        subject: reply_subject(&envelope.subject),
        body: quoted_body(envelope, &message.text),
        in_reply_to: envelope.message_id.as_deref().map(normalize_message_id),
        references: thread_references(envelope),
    }
}

pub fn forward_draft(message: &ParsedMessage) -> ComposeDraft {
    let envelope = &message.envelope;
    let join = |list: &[Mailbox]| {
        list.iter()
            .map(Mailbox::display)
            .collect::<Vec<_>>()
            .join(", ")
    };
    let date = match envelope.date {
        Some(date) => {
            let local = Local.from_utc_datetime(&date.naive_utc());
            local.format("%Y-%m-%d %H:%M").to_string()
        }
        None => "(unknown date)".to_string(),
    };
    let mut body = String::new();
    body.push_str("---------- Forwarded message ----------\n");
    body.push_str(&format!("From: {}\n", join(&envelope.from)));
    body.push_str(&format!("Date: {date}\n"));
    body.push_str(&format!("Subject: {}\n", envelope.subject));
    body.push_str(&format!("To: {}\n", join(&envelope.to)));
    body.push('\n');
    body.push_str(&message.text);
    if !body.ends_with('\n') {
        body.push('\n');
    }
    ComposeDraft {
        to: Vec::new(),
        cc: Vec::new(),
        subject: forward_subject(&envelope.subject),
        body,
        in_reply_to: None,
        references: thread_references(envelope),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Identity;

    fn identity(name: &str, email: &str) -> Identity {
        Identity {
            name: name.to_string(),
            email: email.to_string(),
            signature: None,
        }
    }

    const MULTIPART: &[u8] = b"From: =?UTF-8?B?QW5uIExlZQ==?= <ann@example.com>\r\n\
To: Me <me@example.com>, Other <other@example.com>\r\n\
Cc: Boss <boss@example.com>\r\n\
Subject: =?UTF-8?B?SGVsbG8gV29ybGQ=?=\r\n\
Date: Tue, 02 Jan 2024 03:04:05 +0000\r\n\
Message-ID: <root@example.com>\r\n\
References: <prev@example.com>\r\n\
MIME-Version: 1.0\r\n\
Content-Type: multipart/mixed; boundary=\"BOUND\"\r\n\
\r\n\
--BOUND\r\n\
Content-Type: text/plain; charset=utf-8\r\n\
\r\n\
Hello plain\r\n\
--BOUND\r\n\
Content-Type: text/html; charset=utf-8\r\n\
\r\n\
<p>Hello <b>html</b></p>\r\n\
--BOUND\r\n\
Content-Type: application/pdf; name=\"report.pdf\"\r\n\
Content-Disposition: attachment; filename=\"report.pdf\"\r\n\
Content-Transfer-Encoding: base64\r\n\
\r\n\
aGVsbG8=\r\n\
--BOUND--\r\n";

    #[test]
    fn parses_multipart_with_attachment() {
        let parsed = parse_message(MULTIPART, None);
        assert_eq!(parsed.envelope.subject, "Hello World");
        assert_eq!(parsed.envelope.from[0].name.as_deref(), Some("Ann Lee"));
        assert_eq!(parsed.envelope.from[0].address, "ann@example.com");
        assert_eq!(parsed.envelope.to.len(), 2);
        assert_eq!(parsed.envelope.cc.len(), 1);
        assert!(parsed.text.contains("Hello plain"));
        assert!(!parsed.html_converted);
        assert!(
            parsed
                .html
                .as_deref()
                .is_some_and(|html| html.contains("Hello <b>html</b>")),
            "{:?}",
            parsed.html
        );
        assert_eq!(parsed.attachments.len(), 1);
        assert_eq!(parsed.attachments[0].name, "report.pdf");
        assert_eq!(parsed.attachments[0].mime, "application/pdf");
        assert_eq!(parsed.attachments[0].data, b"hello");
        assert_eq!(
            parsed.envelope.message_id.as_deref(),
            Some("<root@example.com>")
        );
        assert!(
            parsed
                .raw_headers
                .iter()
                .any(|(name, value)| name.eq_ignore_ascii_case("Message-ID")
                    && value == "<root@example.com>"),
            "{:?}",
            parsed.raw_headers
        );
        assert!(
            parsed
                .raw_headers
                .iter()
                .any(|(name, _)| name.eq_ignore_ascii_case("MIME-Version")),
            "headers outside the curated set are kept: {:?}",
            parsed.raw_headers
        );
        assert_eq!(parsed.headers[0].0, "From");
    }

    #[test]
    fn detects_newsletter_unsubscribe_metadata() {
        let raw = b"From: News <news@example.com>\r\n\
To: me@example.com\r\n\
Subject: Weekly\r\n\
List-Id: <weekly.example.com>\r\n\
List-Unsubscribe: <https://example.com/unsub?id=1>, <mailto:unsub@example.com?subject=unsubscribe>\r\n\
List-Unsubscribe-Post: List-Unsubscribe=One-Click\r\n\
\r\nbody\r\n";
        let parsed = parse_message(raw, None);
        assert!(parsed.envelope.newsletter);
        let unsubscribe = parsed.envelope.unsubscribe.expect("unsubscribe metadata");
        assert_eq!(unsubscribe.http, ["https://example.com/unsub?id=1"]);
        assert_eq!(unsubscribe.mailto.len(), 1);
        assert!(unsubscribe.one_click);
    }

    #[test]
    fn falls_back_to_html() {
        let raw = b"From: a@example.com\r\nSubject: html\r\nMIME-Version: 1.0\r\nContent-Type: text/html\r\n\r\n<p>Only <b>html</b></p>\r\n";
        let parsed = parse_message(raw, None);
        assert!(parsed.html_converted);
        assert!(
            parsed.text.to_lowercase().contains("html"),
            "{}",
            parsed.text
        );
        assert!(parsed.text.contains("Only"));
    }

    #[test]
    fn missing_bodies_get_placeholder() {
        let raw = b"From: a@example.com\r\nSubject: empty\r\n\r\n";
        let parsed = parse_message(raw, None);
        assert_eq!(parsed.text, "[no text body]");
    }

    #[test]
    fn reply_prefix_dedup() {
        assert_eq!(reply_subject("Hello"), "Re: Hello");
        assert_eq!(reply_subject("re: Hello"), "re: Hello");
        assert_eq!(reply_subject("RE:Hello"), "RE:Hello");
        assert_eq!(forward_subject("Hello"), "Fwd: Hello");
        assert_eq!(forward_subject("Fwd: Hello"), "Fwd: Hello");
        assert_eq!(forward_subject("FW: Hello"), "FW: Hello");
    }

    #[test]
    fn reply_all_excludes_identities_and_dedupes() {
        let parsed = parse_message(MULTIPART, None);
        let identities = vec![
            identity("Me", "ME@example.com"),
            identity("Other", "me2@example.com"),
        ];
        let draft = reply_draft(&parsed, &identities, true);
        assert_eq!(
            draft.to,
            vec!["ann@example.com", "other@example.com", "boss@example.com"]
        );
        assert_eq!(draft.subject, "Re: Hello World");
        assert_eq!(draft.in_reply_to.as_deref(), Some("<root@example.com>"));
        assert_eq!(
            draft.references,
            vec![
                "<prev@example.com>".to_string(),
                "<root@example.com>".to_string()
            ]
        );
        assert!(draft.body.contains("On 2024-01-02"));
        assert!(draft.body.contains("> Hello plain"));
    }

    #[test]
    fn reply_uses_reply_to() {
        let raw = b"From: a@example.com\r\nReply-To: support@example.com\r\nTo: me@example.com\r\nSubject: x\r\n\r\nbody\r\n";
        let parsed = parse_message(raw, None);
        let draft = reply_draft(&parsed, &[identity("me", "me@example.com")], false);
        assert_eq!(draft.to, vec!["support@example.com"]);
    }

    #[test]
    fn forward_body_shape() {
        let parsed = parse_message(MULTIPART, None);
        let draft = forward_draft(&parsed);
        assert_eq!(draft.subject, "Fwd: Hello World");
        assert!(
            draft
                .body
                .starts_with("---------- Forwarded message ----------")
        );
        assert!(draft.body.contains("Subject: Hello World"));
        assert!(draft.body.contains("Hello plain"));
    }

    #[test]
    fn normalizes_ids() {
        assert_eq!(normalize_message_id("abc@x"), "<abc@x>");
        assert_eq!(normalize_message_id("<abc@x>"), "<abc@x>");
    }

    #[test]
    fn signature_separator_follows_the_body() {
        assert_eq!(
            with_signature("Body", Some("Regards")),
            "Body\n\n-- \nRegards\n"
        );
        assert_eq!(
            with_signature("Body\n\n\n", Some("Regards\n")),
            "Body\n\n-- \nRegards\n"
        );
        assert_eq!(with_signature("", Some("Regards")), "-- \nRegards\n");
        assert_eq!(with_signature("Body", None), "Body");
        assert_eq!(with_signature("Body", Some(" \n")), "Body");
    }
}
