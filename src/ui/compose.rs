use std::path::PathBuf;

use edtui::{EditorEventHandler, EditorState, EditorTheme, EditorView, Lines};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};

use crate::app::App;
use crate::config::Identity;
use crate::keys::{Action, ComposeField};
use crate::mail::{ComposeDraft, OutgoingMessage};
use crate::state::TextField;
use crate::theme::Styles;

pub struct ComposeState {
    pub account: usize,
    pub identity_idx: usize,
    pub to: TextField,
    pub cc: TextField,
    pub bcc: TextField,
    pub subject: TextField,
    pub body: EditorState,
    pub handler: EditorEventHandler,
    pub attachments: Vec<PathBuf>,
    pub focus: ComposeField,
    pub in_reply_to: Vec<String>,
    pub references: Vec<String>,
    pub sending: bool,
    pub error: Option<String>,
    pub attachment_sel: usize,
    pub editing: bool,
    initial_body: String,
    previous_text: Option<String>,
    previous_identity: usize,
    previous_attachments: Vec<PathBuf>,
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
            .field("focus", &self.focus)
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
        let initial_body = draft.body.clone();
        let body = EditorState::new(Lines::from(draft.body));
        Self {
            account,
            identity_idx,
            to: TextField::new(draft.to.join(", ")),
            cc: TextField::new(draft.cc.join(", ")),
            bcc: TextField::new(String::new()),
            subject: TextField::new(draft.subject),
            body,
            handler: EditorEventHandler::default(),
            attachments,
            focus: ComposeField::To,
            in_reply_to: draft.in_reply_to.into_iter().collect(),
            references: draft.references,
            sending: false,
            error: None,
            attachment_sel: 0,
            editing: false,
            initial_body,
            previous_text: None,
            previous_identity: 0,
            previous_attachments: Vec::new(),
        }
    }

    pub fn body_has_changes(&self) -> bool {
        self.body_text() != self.initial_body
    }

    pub fn body_text(&self) -> String {
        self.body
            .lines
            .iter_row()
            .map(|row| row.iter().collect::<String>())
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub fn begin_edit(&mut self) {
        if self.editing {
            return;
        }
        self.editing = true;
        self.previous_text = None;
        self.previous_identity = self.identity_idx;
        self.previous_attachments = self.attachments.clone();
        match self.focus {
            ComposeField::Body => {
                self.previous_text = Some(self.body_text());
                self.body.mode = edtui::EditorMode::Insert;
            }
            ComposeField::From | ComposeField::Attachments => {}
            field => {
                let value = self.field_mut(field).map(|text| text.value.clone());
                if let Some(value) = value {
                    self.previous_text = Some(value);
                    if let Some(text) = self.field_mut(field) {
                        text.cursor = text.value.len();
                    }
                }
            }
        }
    }

    pub fn commit_edit(&mut self) {
        self.editing = false;
        if self.focus == ComposeField::Body {
            self.body.mode = edtui::EditorMode::Normal;
        }
        self.previous_text = None;
        self.previous_attachments.clear();
    }

    pub fn cancel_edit(&mut self) {
        let focus = self.focus;
        match focus {
            ComposeField::Body => {
                if let Some(text) = self.previous_text.take() {
                    let mut body = EditorState::new(Lines::from(text));
                    body.mode = edtui::EditorMode::Normal;
                    self.body = body;
                }
            }
            ComposeField::From => {
                self.identity_idx = self.previous_identity;
            }
            ComposeField::Attachments => {
                self.attachments = std::mem::take(&mut self.previous_attachments);
                self.attachment_sel = self
                    .attachment_sel
                    .min(self.attachments.len().saturating_sub(1));
            }
            field => {
                if let Some(value) = self.previous_text.take() {
                    if let Some(text) = self.field_mut(field) {
                        text.value = value;
                        text.cursor = text.value.len();
                    }
                }
            }
        }
        self.editing = false;
        self.previous_attachments.clear();
    }

    /// Tab order follows the visual layout: From, To, Cc, Bcc, Subject, Body.
    /// Attachments joins the cycle only when a file is attached.
    pub fn next_field(&self) -> ComposeField {
        match self.focus {
            ComposeField::From => ComposeField::To,
            ComposeField::To => ComposeField::Cc,
            ComposeField::Cc => ComposeField::Bcc,
            ComposeField::Bcc => ComposeField::Subject,
            ComposeField::Subject => {
                if self.attachments.is_empty() {
                    ComposeField::Body
                } else {
                    ComposeField::Attachments
                }
            }
            ComposeField::Attachments => ComposeField::Body,
            ComposeField::Body => ComposeField::From,
        }
    }

    pub fn prev_field(&self) -> ComposeField {
        match self.focus {
            ComposeField::From => ComposeField::Body,
            ComposeField::To => ComposeField::From,
            ComposeField::Cc => ComposeField::To,
            ComposeField::Bcc => ComposeField::Cc,
            ComposeField::Subject => ComposeField::Bcc,
            ComposeField::Attachments => ComposeField::Subject,
            ComposeField::Body => {
                if self.attachments.is_empty() {
                    ComposeField::Subject
                } else {
                    ComposeField::Attachments
                }
            }
        }
    }

    pub fn field_mut(&mut self, field: ComposeField) -> Option<&mut TextField> {
        match field {
            ComposeField::To => Some(&mut self.to),
            ComposeField::Cc => Some(&mut self.cc),
            ComposeField::Bcc => Some(&mut self.bcc),
            ComposeField::Subject => Some(&mut self.subject),
            _ => None,
        }
    }

    pub fn focused_field_mut(&mut self) -> Option<&mut TextField> {
        self.field_mut(self.focus)
    }

    pub fn draft_message(&self, identity: Identity) -> OutgoingMessage {
        OutgoingMessage {
            identity,
            to: crate::state::split_recipients(&self.to.value),
            cc: crate::state::split_recipients(&self.cc.value),
            bcc: crate::state::split_recipients(&self.bcc.value),
            subject: self.subject.value.clone(),
            body: self.body_text(),
            attachments: self.attachments.clone(),
            in_reply_to: self.in_reply_to.clone(),
            references: self.references.clone(),
        }
    }

    pub fn outgoing(&self, identity: Identity) -> Result<OutgoingMessage, (ComposeField, String)> {
        let to = crate::state::split_recipients(&self.to.value);
        let cc = crate::state::split_recipients(&self.cc.value);
        let bcc = crate::state::split_recipients(&self.bcc.value);
        for (field, list) in [
            (ComposeField::To, &to),
            (ComposeField::Cc, &cc),
            (ComposeField::Bcc, &bcc),
        ] {
            for address in list {
                if address.parse::<lettre::Address>().is_err() {
                    return Err((field, format!("invalid address: {address}")));
                }
            }
        }
        if to.is_empty() && cc.is_empty() && bcc.is_empty() {
            return Err((ComposeField::To, "add at least one recipient".to_string()));
        }
        if self.subject.value.contains('\r') || self.subject.value.contains('\n') {
            return Err((
                ComposeField::Subject,
                "subject has a line break".to_string(),
            ));
        }
        Ok(OutgoingMessage {
            identity,
            to,
            cc,
            bcc,
            subject: self.subject.value.clone(),
            body: self.body_text(),
            attachments: self.attachments.clone(),
            in_reply_to: self.in_reply_to.clone(),
            references: self.references.clone(),
        })
    }
}

pub fn edit_field(field: &mut TextField, action: Action) -> bool {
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

fn label_style(styles: &Styles, focused: bool) -> Style {
    if focused {
        styles.accent.add_modifier(Modifier::BOLD)
    } else {
        styles.muted
    }
}

fn render_field(
    frame: &mut Frame,
    area: Rect,
    label: &str,
    field: &TextField,
    focused: bool,
    editing: bool,
    styles: &Styles,
) {
    let [label_area, input_area] =
        Layout::horizontal([Constraint::Length(11), Constraint::Min(1)]).areas(area);
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            label,
            label_style(styles, focused),
        ))),
        label_area,
    );
    let value_style = if editing {
        styles.active_selected
    } else {
        styles.text
    };
    let mut spans = Vec::new();
    let clamped = field.cursor.min(field.value.len());
    let (before, after) = field.value.split_at(clamped);
    spans.push(Span::styled(before.to_string(), value_style));
    if editing {
        let mut chars = after.chars();
        if let Some(ch) = chars.next() {
            spans.push(Span::styled(
                ch.to_string(),
                Style::default().add_modifier(Modifier::REVERSED),
            ));
            spans.push(Span::styled(chars.collect::<String>(), value_style));
        } else {
            spans.push(Span::styled(
                " ",
                Style::default().add_modifier(Modifier::REVERSED),
            ));
        }
    } else {
        spans.push(Span::styled(after.to_string(), value_style));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), input_area);
}

pub fn render(app: &mut App, frame: &mut Frame, area: Rect) {
    let App {
        compose,
        theme,
        accounts,
        ..
    } = app;
    let Some(compose) = compose.as_mut() else {
        return;
    };
    let styles = &theme.styles;
    let outer = Block::bordered()
        .border_style(styles.border_focused)
        .title(Span::styled(" Compose ", styles.accent));
    let inner = outer.inner(area);
    frame.render_widget(outer, area);

    let [
        from_area,
        to_area,
        cc_area,
        bcc_area,
        subject_area,
        attach_area,
        body_area,
    ] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(3),
    ])
    .areas(inner);

    let identities = crate::config::Config::effective_identities(&accounts[compose.account].cfg);
    let identity = identities
        .get(compose.identity_idx)
        .cloned()
        .unwrap_or(Identity {
            name: String::new(),
            email: String::new(),
        });
    let [from_label_area, from_value_area] =
        Layout::horizontal([Constraint::Length(11), Constraint::Min(1)]).areas(from_area);
    let focused = compose.focus == ComposeField::From;
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            "From",
            label_style(styles, focused),
        ))),
        from_label_area,
    );
    let identity_text = format!("{} <{}>", identity.name, identity.email);
    let editing_from = focused && compose.editing;
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            format!(
                "{identity_text}{}",
                if editing_from {
                    "  (space to change)"
                } else {
                    ""
                }
            ),
            if editing_from {
                styles.active_selected
            } else {
                styles.text
            },
        ))),
        from_value_area,
    );

    render_field(
        frame,
        to_area,
        "To",
        &compose.to,
        compose.focus == ComposeField::To,
        compose.editing && compose.focus == ComposeField::To,
        styles,
    );
    render_field(
        frame,
        cc_area,
        "Cc",
        &compose.cc,
        compose.focus == ComposeField::Cc,
        compose.editing && compose.focus == ComposeField::Cc,
        styles,
    );
    render_field(
        frame,
        bcc_area,
        "Bcc",
        &compose.bcc,
        compose.focus == ComposeField::Bcc,
        compose.editing && compose.focus == ComposeField::Bcc,
        styles,
    );
    render_field(
        frame,
        subject_area,
        "Subject",
        &compose.subject,
        compose.focus == ComposeField::Subject,
        compose.editing && compose.focus == ComposeField::Subject,
        styles,
    );

    let attach_focused = compose.focus == ComposeField::Attachments;
    let [attach_label_area, attach_value_area] =
        Layout::horizontal([Constraint::Length(11), Constraint::Min(1)]).areas(attach_area);
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            "Attach",
            label_style(styles, attach_focused),
        ))),
        attach_label_area,
    );
    let mut attach_spans = Vec::new();
    if compose.attachments.is_empty() {
        attach_spans.push(Span::styled("(none)", styles.muted));
    } else {
        for (index, path) in compose.attachments.iter().enumerate() {
            if index > 0 {
                attach_spans.push(Span::styled(", ", styles.muted));
            }
            let selected = attach_focused && index == compose.attachment_sel;
            if selected {
                attach_spans.push(Span::styled("> ", styles.active_selected));
            }
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().to_string())
                .unwrap_or_else(|| path.display().to_string());
            attach_spans.push(Span::styled(
                name,
                if selected {
                    styles.active_selected
                } else if attach_focused {
                    styles.selected
                } else {
                    styles.text
                },
            ));
        }
    }
    attach_spans.push(Span::styled("  (A add, x remove)", styles.muted));
    frame.render_widget(Paragraph::new(Line::from(attach_spans)), attach_value_area);

    let body_focused = compose.focus == ComposeField::Body;
    let body_editing = body_focused && compose.editing;
    let block = Block::bordered()
        .border_style(if body_focused {
            styles.border_focused
        } else {
            styles.border_unfocused
        })
        .title(Span::styled(
            if body_editing {
                " Body (editing) "
            } else {
                " Body "
            },
            styles.muted,
        ));
    let mut editor_theme = EditorTheme::default()
        .base(styles.text)
        .block(block)
        .selection_style(styles.selected)
        .cursor_style(styles.active_selected);
    if !body_editing {
        editor_theme = editor_theme.hide_cursor();
    }
    let editor_theme = editor_theme.hide_status_line();
    let view = EditorView::new(&mut compose.body)
        .theme(editor_theme)
        .wrap(true);
    frame.render_widget(view, body_area);

    if let Some(error) = &compose.error {
        let line = Line::from(Span::styled(error.clone(), styles.error));
        let error_area = Rect {
            x: inner.x,
            y: inner.bottom().saturating_sub(2),
            width: inner.width,
            height: 1,
        };
        frame.render_widget(Paragraph::new(line), error_area);
    }
    if compose.sending {
        let width = inner.width.min(20);
        let area = Rect {
            x: inner.right().saturating_sub(width),
            y: inner.y,
            width,
            height: 1,
        };
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled("sending…", styles.warning))),
            area,
        );
    }
}
