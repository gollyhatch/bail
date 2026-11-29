use std::path::PathBuf;

use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};

use crate::app::App;
use crate::config::Identity;
use crate::mail::{ComposeDraft, OutgoingMessage};
use crate::state::TextField;

pub struct ComposeState {
    pub account: usize,
    pub identity_idx: usize,
    /// Signature of the selected identity, appended when the message is built.
    pub signature: Option<String>,
    pub to: TextField,
    pub cc: TextField,
    pub bcc: TextField,
    pub subject: TextField,
    pub body: String,
    pub attachments: Vec<PathBuf>,
    pub attachment_sel: usize,
    pub in_reply_to: Vec<String>,
    pub references: Vec<String>,
    pub sending: bool,
    pub error: Option<String>,
    initial_body: String,
}

impl std::fmt::Debug for ComposeState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ComposeState")
            .field("account", &self.account)
            .field("identity_idx", &self.identity_idx)
            .field("to", &self.to)
            .field("cc", &self.cc)
            .field("bcc", &self.bcc)
            .field("subject", &self.subject)
            .field("attachments", &self.attachments)
            .field("sending", &self.sending)
            .field("error", &self.error)
            .finish()
    }
}

impl ComposeState {
    pub fn new(
        account: usize,
        identity_idx: usize,
        draft: ComposeDraft,
        attachments: Vec<PathBuf>,
    ) -> Self {
        let body = draft.body.clone();
        Self {
            account,
            identity_idx,
            signature: None,
            to: TextField::new(draft.to.join(", ")),
            cc: TextField::new(draft.cc.join(", ")),
            bcc: TextField::new(String::new()),
            subject: TextField::new(draft.subject),
            body: body.clone(),
            attachments,
            attachment_sel: 0,
            in_reply_to: draft.in_reply_to.into_iter().collect(),
            references: draft.references,
            sending: false,
            error: None,
            initial_body: body,
        }
    }

    pub fn body_has_changes(&self) -> bool {
        self.body != self.initial_body
    }

    pub fn body_text(&self) -> &str {
        &self.body
    }

    pub fn draft_message(&self, identity: Identity) -> OutgoingMessage {
        OutgoingMessage {
            identity,
            to: crate::state::split_recipients(&self.to.value),
            cc: crate::state::split_recipients(&self.cc.value),
            bcc: crate::state::split_recipients(&self.bcc.value),
            subject: self.subject.value.clone(),
            body: crate::mail::mime::with_signature(&self.body, self.signature.as_deref()),
            attachments: self.attachments.clone(),
            in_reply_to: self.in_reply_to.clone(),
            references: self.references.clone(),
        }
    }

    pub fn outgoing(&self, identity: Identity) -> Result<OutgoingMessage, String> {
        let message = self.draft_message(identity);
        for (kind, list) in [
            ("recipient", &message.to),
            ("Cc recipient", &message.cc),
            ("Bcc recipient", &message.bcc),
        ] {
            for address in list {
                if address.parse::<lettre::Address>().is_err() {
                    return Err(format!("invalid {kind} address: {address}"));
                }
            }
        }
        if message.to.is_empty() && message.cc.is_empty() && message.bcc.is_empty() {
            return Err("add at least one recipient with e".to_string());
        }
        if message.subject.contains('\r') || message.subject.contains('\n') {
            return Err("subject has a line break".to_string());
        }
        Ok(message)
    }
}

/// One labelled header line in the compose summary (`From`, `To`, `Subject`, …).
fn header_row(
    label: &str,
    value: &str,
    value_style: ratatui::style::Style,
    styles: &crate::theme::Styles,
) -> Line<'static> {
    Line::from(vec![
        Span::styled(format!("{label:<9}"), styles.muted),
        Span::styled(value.to_string(), value_style),
    ])
}

pub fn render(app: &mut App, frame: &mut Frame, area: Rect) {
    let styles = app.theme.styles;
    let Some(compose) = app.compose.as_ref() else {
        return;
    };
    let rect = crate::ui::modal::centered_rect(76, 18, area);
    let identities = app
        .accounts
        .get(compose.account)
        .map(|account| crate::config::Config::effective_identities(&account.cfg))
        .unwrap_or_default();
    let identity =
        identities
            .get(compose.identity_idx)
            .cloned()
            .unwrap_or(crate::config::Identity {
                name: "(no identity)".to_string(),
                email: String::new(),
                signature: None,
            });
    let block = super::rounded_block(Block::bordered())
        .style(styles.base)
        .border_style(styles.border_focused)
        .title(Span::styled(" Compose ", styles.accent));
    let inner = block.inner(rect);
    super::clear_to_base(frame, rect, &styles);
    frame.render_widget(block, rect);

    let [body_area, footer_area] =
        Layout::vertical([Constraint::Min(1), Constraint::Length(1)]).areas(inner);
    let recipients = compose.to.value.trim();
    let (recipients, recipients_style) = if recipients.is_empty() {
        ("(no recipient)".to_string(), styles.muted)
    } else {
        (recipients.to_string(), styles.text)
    };
    let subject = compose.subject.value.trim();
    let (subject, subject_style) = if subject.is_empty() {
        ("(no subject)".to_string(), styles.muted)
    } else {
        (subject.to_string(), styles.text)
    };
    let mut lines = vec![
        Line::default(),
        header_row(
            "From",
            &format!("{} <{}>", identity.name, identity.email),
            styles.text.add_modifier(Modifier::BOLD),
            &styles,
        ),
        header_row("To", &recipients, recipients_style, &styles),
    ];
    if !compose.cc.value.trim().is_empty() {
        lines.push(header_row(
            "Cc",
            compose.cc.value.trim(),
            styles.text,
            &styles,
        ));
    }
    if !compose.bcc.value.trim().is_empty() {
        lines.push(header_row(
            "Bcc",
            compose.bcc.value.trim(),
            styles.text,
            &styles,
        ));
    }
    lines.push(header_row("Subject", &subject, subject_style, &styles));
    lines.push(Line::default());
    lines.push(Line::from(Span::styled(
        "Attachments",
        styles.accent.add_modifier(Modifier::BOLD),
    )));
    if compose.attachments.is_empty() {
        lines.push(Line::from(Span::styled("  (none)   a add", styles.muted)));
    } else {
        for (index, path) in compose.attachments.iter().enumerate() {
            let selected = index == compose.attachment_sel;
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().to_string())
                .unwrap_or_else(|| path.display().to_string());
            lines.push(Line::from(vec![
                Span::styled(
                    if selected { "  > " } else { "    " },
                    if selected {
                        styles.active_selected
                    } else {
                        styles.muted
                    },
                ),
                Span::styled(
                    name,
                    if selected {
                        styles.active_selected
                    } else {
                        styles.text
                    },
                ),
                Span::styled(
                    format!("  ({})", path.display()),
                    if selected {
                        styles.active_selected
                    } else {
                        styles.muted
                    },
                ),
            ]));
        }
        lines.push(Line::from(Span::styled(
            "    j/k select · x remove · a add more",
            styles.muted,
        )));
    }
    lines.push(Line::default());
    lines.push(Line::from(vec![
        Span::styled("e", styles.key),
        Span::styled(" edit message in external editor", styles.text),
    ]));
    if let Some(signature) = compose
        .signature
        .as_deref()
        .map(str::trim_end)
        .filter(|signature| !signature.trim().is_empty())
    {
        lines.push(Line::default());
        lines.push(Line::from(Span::styled(
            "Signature",
            styles.accent.add_modifier(Modifier::BOLD),
        )));
        for line in signature.lines() {
            lines.push(Line::from(Span::styled(format!("  {line}"), styles.muted)));
        }
    }
    if let Some(error) = &compose.error {
        lines.push(Line::default());
        lines.push(Line::from(Span::styled(error.clone(), styles.error)));
    }
    frame.render_widget(
        Paragraph::new(lines)
            .style(styles.base)
            .alignment(Alignment::Left),
        body_area,
    );
    frame.render_widget(
        Paragraph::new(super::hints::line(
            "i identity · a add · x remove · j/k pick · e edit · Ctrl+S send · Esc leave",
            &styles,
        ))
        .style(styles.base),
        footer_area,
    );
}

pub fn edit_field(field: &mut TextField, action: crate::keys::Action) -> bool {
    use crate::keys::Action;
    match action {
        Action::Input(c) => {
            field.insert(c);
            true
        }
        Action::Backspace => {
            field.backspace();
            true
        }
        Action::DeleteForward => {
            field.delete();
            true
        }
        Action::CursorLeft => {
            field.left();
            true
        }
        Action::CursorRight => {
            field.right();
            true
        }
        Action::CursorHome => {
            field.home();
            true
        }
        Action::CursorEnd => {
            field.end();
            true
        }
        Action::CursorWordLeft => {
            field.word_left();
            true
        }
        Action::CursorWordRight => {
            field.word_right();
            true
        }
        Action::DeleteWordBack => {
            field.delete_word_back();
            true
        }
        Action::KillToStart => {
            field.kill_to_start();
            true
        }
        Action::KillToEnd => {
            field.kill_to_end();
            true
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Identity;

    #[test]
    fn signature_is_appended_to_the_outgoing_body() {
        let mut compose = ComposeState::new(
            0,
            0,
            ComposeDraft {
                body: "Body".to_string(),
                ..Default::default()
            },
            Vec::new(),
        );
        compose.signature = Some("Regards".to_string());
        let message = compose.draft_message(Identity {
            name: "Me".to_string(),
            email: "me@example.com".to_string(),
            signature: None,
        });
        assert_eq!(message.body, "Body\n\n-- \nRegards\n");
        assert_eq!(compose.body_text(), "Body", "raw edits stay signature-free");
        assert!(!compose.body_has_changes());
    }
}
