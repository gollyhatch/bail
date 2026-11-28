use crate::config::Identity;
use crate::ui::compose::ComposeState;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExternalDraft {
    pub from: Option<String>,
    pub to: String,
    pub cc: String,
    pub bcc: String,
    pub subject: String,
    pub attachments: Option<Vec<String>>,
    pub body: String,
}

pub fn format(identity: &Identity, compose: &ComposeState) -> String {
    let attachments = compose
        .attachments
        .iter()
        .map(|path| path.display().to_string())
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "From: {} <{}>\nTo: {}\nCc: {}\nBcc: {}\nSubject: {}\nAttachments: {}\n\n{}",
        identity.name,
        identity.email,
        compose.to.value,
        compose.cc.value,
        compose.bcc.value,
        compose.subject.value,
        attachments,
        compose.body_text(),
    )
}

pub fn parse(text: &str) -> Result<ExternalDraft, String> {
    let normalized = text.replace("\r\n", "\n");
    let (headers, body) = normalized.split_once("\n\n").unwrap_or((&normalized, ""));
    let mut draft = ExternalDraft {
        body: body.to_string(),
        ..Default::default()
    };
    let mut seen_attachments = false;
    for line in headers.lines() {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let name = name.trim().to_lowercase();
        let value = value.trim().to_string();
        match name.as_str() {
            "from" => draft.from = Some(value),
            "to" => draft.to = value,
            "cc" => draft.cc = value,
            "bcc" => draft.bcc = value,
            "subject" => draft.subject = value,
            "attachments" => {
                seen_attachments = true;
                draft.attachments = Some(
                    value
                        .split(',')
                        .map(|path| path.trim().to_string())
                        .filter(|path| !path.is_empty())
                        .collect(),
                );
            }
            _ => {}
        }
    }
    if !seen_attachments {
        draft.attachments = None;
    }
    Ok(draft)
}

pub fn address(value: &str) -> String {
    let trimmed = value.trim();
    if let (Some(start), Some(end)) = (trimmed.rfind('<'), trimmed.rfind('>')) {
        if start < end {
            return trimmed[start + 1..end].trim().to_string();
        }
    }
    trimmed.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Identity;
    use crate::keys::ComposeField;
    use crate::mail::ComposeDraft;
    use crate::state::TextField;
    use crate::ui::compose::ComposeState;

    fn compose() -> ComposeState {
        let mut compose = ComposeState::new(
            0,
            0,
            ComposeDraft {
                to: vec!["you@example.org".to_string()],
                cc: vec!["cc@example.org".to_string()],
                subject: "Subject".to_string(),
                body: "Body line".to_string(),
                ..Default::default()
            },
            vec![std::path::PathBuf::from("/tmp/note.txt")],
        );
        compose.bcc = TextField::new("secret@example.org");
        compose.focus = ComposeField::Body;
        compose
    }

    fn identity() -> Identity {
        Identity {
            name: "Me".to_string(),
            email: "me@example.com".to_string(),
        }
    }

    #[test]
    fn roundtrips_headers_body_and_attachments() {
        let text = format(&identity(), &compose());
        let draft = parse(&text).unwrap();
        assert_eq!(draft.from.as_deref(), Some("Me <me@example.com>"));
        assert_eq!(draft.to, "you@example.org");
        assert_eq!(draft.cc, "cc@example.org");
        assert_eq!(draft.bcc, "secret@example.org");
        assert_eq!(draft.subject, "Subject");
        assert_eq!(draft.attachments, Some(vec!["/tmp/note.txt".to_string()]));
        assert!(draft.body.contains("Body line"));
        assert_eq!(address(draft.from.as_deref().unwrap()), "me@example.com");
    }

    #[test]
    fn parses_crlf_and_missing_headers() {
        let draft = parse("To: a@b\r\nSubject: Hi\r\n\r\nfirst\r\nsecond\r\n").unwrap();
        assert_eq!(draft.to, "a@b");
        assert_eq!(draft.subject, "Hi");
        assert_eq!(draft.body, "first\nsecond\n");
        assert_eq!(draft.attachments, None);
        assert!(draft.from.is_none());
    }

    #[test]
    fn empty_attachment_header_removes_attachments() {
        let draft = parse("To: a@b\nAttachments: \n\nbody").unwrap();
        assert_eq!(draft.attachments, Some(Vec::new()));
    }
}
