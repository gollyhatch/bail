use std::path::PathBuf;

use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};

use crate::config::{AccountConfig, Identity, IncomingProtocol, Security};
use crate::keys;
use crate::state::TextField;
use crate::theme::Styles;

pub struct IdentityDraft {
    pub name: TextField,
    pub email: TextField,
    /// Carried verbatim; the settings dialog has no signature editor.
    pub signature: Option<String>,
}

#[derive(Clone, Debug)]
struct SettingsPrevious {
    text: Option<String>,
    protocol: IncomingProtocol,
    in_security: Security,
    out_security: Security,
    identity_sel: usize,
    default_identity: usize,
}

pub struct AccountSettingsState {
    pub account: usize,
    pub account_name: TextField,
    pub email: TextField,
    pub password: TextField,
    pub protocol: IncomingProtocol,
    pub in_host: TextField,
    pub in_port: TextField,
    pub in_security: Security,
    pub in_username: TextField,
    pub in_password: TextField,
    pub out_host: TextField,
    pub out_port: TextField,
    pub out_security: Security,
    pub out_username: TextField,
    pub out_password: TextField,
    pub trash: TextField,
    pub archive: TextField,
    pub sent: TextField,
    pub drafts: TextField,
    pub identities: Vec<IdentityDraft>,
    pub identity_sel: usize,
    pub default_identity: usize,
    pub focus: usize,
    pub editing: bool,
    scroll_offset: usize,
    previous: Option<SettingsPrevious>,
    pub error: Option<String>,
    in_ca: Option<PathBuf>,
    out_ca: Option<PathBuf>,
    password_command: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsField {
    AccountName,
    Email,
    Password,
    Protocol,
    InHost,
    InPort,
    InSecurity,
    InUsername,
    InPassword,
    OutHost,
    OutPort,
    OutSecurity,
    OutUsername,
    OutPassword,
    Trash,
    Archive,
    Sent,
    Drafts,
    Identities,
    IdentityName,
    IdentityEmail,
}

pub const FIELDS: [SettingsField; 21] = [
    SettingsField::AccountName,
    SettingsField::Email,
    SettingsField::Password,
    SettingsField::Protocol,
    SettingsField::InHost,
    SettingsField::InPort,
    SettingsField::InSecurity,
    SettingsField::InUsername,
    SettingsField::InPassword,
    SettingsField::OutHost,
    SettingsField::OutPort,
    SettingsField::OutSecurity,
    SettingsField::OutUsername,
    SettingsField::OutPassword,
    SettingsField::Trash,
    SettingsField::Archive,
    SettingsField::Sent,
    SettingsField::Drafts,
    SettingsField::Identities,
    SettingsField::IdentityName,
    SettingsField::IdentityEmail,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsAction {
    None,
    Save,
    Cancel,
}

impl std::fmt::Debug for AccountSettingsState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AccountSettingsState")
            .field("account", &self.account)
            .field("focus", &self.focus)
            .field("identities", &self.identities.len())
            .field("error", &self.error)
            .finish()
    }
}

impl AccountSettingsState {
    pub fn new(account: usize, cfg: &AccountConfig) -> Self {
        let identities_len = if cfg.identities.is_empty() {
            1
        } else {
            cfg.identities.len()
        };
        let identities = if cfg.identities.is_empty() {
            crate::config::Config::effective_identities(cfg)
                .into_iter()
                .map(identity_draft)
                .collect()
        } else {
            cfg.identities.iter().cloned().map(identity_draft).collect()
        };
        Self {
            account,
            account_name: TextField::new(cfg.name.clone()),
            email: TextField::new(cfg.email.clone()),
            password: TextField::new(cfg.password.clone()),
            protocol: cfg.incoming.protocol,
            in_host: TextField::new(cfg.incoming.host.clone()),
            in_port: TextField::new(cfg.incoming.port.to_string()),
            in_security: cfg.incoming.security,
            in_username: TextField::new(cfg.incoming.username.clone()),
            in_password: TextField::new(cfg.incoming.password.clone().unwrap_or_default()),
            out_host: TextField::new(cfg.outgoing.host.clone()),
            out_port: TextField::new(cfg.outgoing.port.to_string()),
            out_security: cfg.outgoing.security,
            out_username: TextField::new(cfg.outgoing.username.clone()),
            out_password: TextField::new(cfg.outgoing.password.clone().unwrap_or_default()),
            trash: TextField::new(cfg.trash_folder.clone().unwrap_or_default()),
            archive: TextField::new(cfg.archive_folder.clone().unwrap_or_default()),
            sent: TextField::new(cfg.sent_folder.clone().unwrap_or_default()),
            drafts: TextField::new(cfg.drafts_folder.clone().unwrap_or_default()),
            identities,
            identity_sel: 0,
            default_identity: cfg.default_identity.min(identities_len.saturating_sub(1)),
            focus: 0,
            editing: false,
            scroll_offset: 0,
            previous: None,
            error: None,
            in_ca: cfg.incoming.ca_file.clone(),
            out_ca: cfg.outgoing.ca_file.clone(),
            password_command: cfg.password_command.clone(),
        }
    }

    pub fn field(&self) -> SettingsField {
        FIELDS[self.focus.min(FIELDS.len() - 1)]
    }

    pub fn next_field(&mut self) {
        self.focus = (self.focus + 1).min(FIELDS.len() - 1);
    }

    pub fn prev_field(&mut self) {
        self.focus = self.focus.saturating_sub(1);
    }

    pub fn add_identity(&mut self) {
        self.identities.push(IdentityDraft {
            name: TextField::new(String::new()),
            email: TextField::new(String::new()),
            signature: None,
        });
        self.identity_sel = self.identities.len() - 1;
        self.focus = FIELDS
            .iter()
            .position(|field| *field == SettingsField::Identities)
            .unwrap();
    }

    pub fn remove_identity(&mut self) {
        if self.identities.len() <= 1 {
            return;
        }
        let removed = self.identity_sel;
        self.identities.remove(removed);
        self.identity_sel = self.identity_sel.min(self.identities.len() - 1);
        if self.default_identity == removed {
            self.default_identity = 0;
        } else if self.default_identity > removed {
            self.default_identity -= 1;
        }
        self.default_identity = self.default_identity.min(self.identities.len() - 1);
    }

    fn begin_edit(&mut self) {
        let field = self.field();
        let text = self.text_field_mut(field).map(|text| text.value.clone());
        self.previous = Some(SettingsPrevious {
            text,
            protocol: self.protocol,
            in_security: self.in_security,
            out_security: self.out_security,
            identity_sel: self.identity_sel,
            default_identity: self.default_identity,
        });
        self.editing = true;
    }

    fn commit_edit(&mut self) {
        self.editing = false;
        self.previous = None;
    }

    fn cancel_edit(&mut self) {
        self.editing = false;
        let Some(previous) = self.previous.take() else {
            return;
        };
        self.protocol = previous.protocol;
        self.in_security = previous.in_security;
        self.out_security = previous.out_security;
        self.identity_sel = previous
            .identity_sel
            .min(self.identities.len().saturating_sub(1));
        self.default_identity = previous
            .default_identity
            .min(self.identities.len().saturating_sub(1));
        if let Some(value) = previous.text {
            let field = self.field();
            if let Some(text) = self.text_field_mut(field) {
                text.value = value;
                text.cursor = text.value.len();
            }
        }
    }

    pub fn handle_key(&mut self, key: KeyEvent) -> SettingsAction {
        if key.modifiers.contains(KeyModifiers::CONTROL) && matches!(key.code, KeyCode::Char('s')) {
            return SettingsAction::Save;
        }
        if !self.editing {
            match key.code {
                KeyCode::Esc | KeyCode::Char('q') => return SettingsAction::Cancel,
                KeyCode::Char('j') | KeyCode::Down if self.field() == SettingsField::Identities => {
                    if self.identity_sel + 1 < self.identities.len() {
                        self.identity_sel += 1;
                    } else {
                        // Past the last identity, continue to the next field.
                        self.next_field();
                    }
                    return SettingsAction::None;
                }
                KeyCode::Char('k') | KeyCode::Up if self.field() == SettingsField::Identities => {
                    if self.identity_sel > 0 {
                        self.identity_sel -= 1;
                    } else {
                        // Before the first identity, continue to the previous field.
                        self.prev_field();
                    }
                    return SettingsAction::None;
                }
                KeyCode::Char('d') if self.field() == SettingsField::Identities => {
                    if !self.identities.is_empty() {
                        self.default_identity = self.identity_sel;
                    }
                    return SettingsAction::None;
                }
                KeyCode::Char('h') | KeyCode::Left => {
                    self.prev_field();
                    return SettingsAction::None;
                }
                KeyCode::Char('l') | KeyCode::Right => {
                    self.next_field();
                    return SettingsAction::None;
                }
                KeyCode::Char('j') | KeyCode::Down => {
                    self.next_field();
                    return SettingsAction::None;
                }
                KeyCode::Char('k') | KeyCode::Up => {
                    self.prev_field();
                    return SettingsAction::None;
                }
                KeyCode::Char('g') => {
                    self.focus = 0;
                    return SettingsAction::None;
                }
                KeyCode::Char('G') => {
                    self.focus = FIELDS.len() - 1;
                    return SettingsAction::None;
                }
                KeyCode::Enter => {
                    if self.field() == SettingsField::Identities {
                        self.focus = FIELDS
                            .iter()
                            .position(|field| *field == SettingsField::IdentityName)
                            .unwrap();
                    }
                    self.begin_edit();
                    return SettingsAction::None;
                }
                KeyCode::Insert => {
                    self.add_identity();
                    return SettingsAction::None;
                }
                KeyCode::Delete if self.field() == SettingsField::Identities => {
                    self.remove_identity();
                    return SettingsAction::None;
                }
                _ => {}
            }
            if key.modifiers.contains(KeyModifiers::CONTROL) {
                match key.code {
                    KeyCode::Char('i') | KeyCode::Char('n') => {
                        self.add_identity();
                    }
                    _ => {}
                }
            }
            return SettingsAction::None;
        }

        match key.code {
            KeyCode::Enter => {
                self.commit_edit();
                return SettingsAction::None;
            }
            KeyCode::Esc => {
                self.cancel_edit();
                return SettingsAction::None;
            }
            _ => {}
        }
        match self.field() {
            SettingsField::Protocol => {
                if matches!(key.code, KeyCode::Left | KeyCode::Char(' ')) {
                    self.protocol = IncomingProtocol::Imap;
                } else if matches!(key.code, KeyCode::Right) {
                    self.protocol = IncomingProtocol::Pop3;
                }
            }
            SettingsField::InSecurity => {
                if key.code == KeyCode::Left {
                    self.in_security = self.in_security.prev();
                } else if matches!(key.code, KeyCode::Right | KeyCode::Char(' ')) {
                    self.in_security = self.in_security.next();
                }
            }
            SettingsField::OutSecurity => {
                if key.code == KeyCode::Left {
                    self.out_security = self.out_security.prev();
                } else if matches!(key.code, KeyCode::Right | KeyCode::Char(' ')) {
                    self.out_security = self.out_security.next();
                }
            }
            field => {
                if let Some(text) = self.text_field_mut(field) {
                    let action = keys::text_prompt_action(&key);
                    crate::ui::compose::edit_field(text, action);
                }
            }
        }
        SettingsAction::None
    }

    fn text_field_mut(&mut self, field: SettingsField) -> Option<&mut TextField> {
        match field {
            SettingsField::AccountName => Some(&mut self.account_name),
            SettingsField::Email => Some(&mut self.email),
            SettingsField::Password => Some(&mut self.password),
            SettingsField::InHost => Some(&mut self.in_host),
            SettingsField::InPort => Some(&mut self.in_port),
            SettingsField::InUsername => Some(&mut self.in_username),
            SettingsField::InPassword => Some(&mut self.in_password),
            SettingsField::OutHost => Some(&mut self.out_host),
            SettingsField::OutPort => Some(&mut self.out_port),
            SettingsField::OutUsername => Some(&mut self.out_username),
            SettingsField::OutPassword => Some(&mut self.out_password),
            SettingsField::Trash => Some(&mut self.trash),
            SettingsField::Archive => Some(&mut self.archive),
            SettingsField::Sent => Some(&mut self.sent),
            SettingsField::Drafts => Some(&mut self.drafts),
            SettingsField::IdentityName => self
                .identities
                .get_mut(self.identity_sel)
                .map(|i| &mut i.name),
            SettingsField::IdentityEmail => self
                .identities
                .get_mut(self.identity_sel)
                .map(|i| &mut i.email),
            _ => None,
        }
    }

    pub fn build_account(&self) -> Result<AccountConfig, String> {
        let name = self.account_name.value.trim().to_string();
        let email = self.email.value.trim().to_string();
        if name.is_empty() {
            return Err("account name is required".to_string());
        }
        if email.is_empty() || !email.contains('@') {
            return Err("a valid account email is required".to_string());
        }
        let in_port = parse_port("incoming", &self.in_port.value)?;
        let out_port = parse_port("outgoing", &self.out_port.value)?;
        if self.in_host.value.trim().is_empty() {
            return Err("incoming host is required".to_string());
        }
        if self.out_host.value.trim().is_empty() {
            return Err("outgoing host is required".to_string());
        }
        if self.in_username.value.trim().is_empty() {
            return Err("incoming username is required".to_string());
        }
        if self.out_username.value.trim().is_empty() {
            return Err("outgoing username is required".to_string());
        }
        let mut identities = Vec::new();
        for identity in &self.identities {
            let identity_email = identity.email.value.trim().to_string();
            if identity_email.is_empty() || !identity_email.contains('@') {
                return Err(format!("identity address {:?} is invalid", identity_email));
            }
            identities.push(Identity {
                name: identity.name.value.trim().to_string(),
                email: identity_email,
                signature: identity.signature.clone(),
            });
        }
        if identities.is_empty() {
            return Err("at least one identity is required".to_string());
        }
        let optional = |field: &TextField| {
            let value = field.value.trim().to_string();
            if value.is_empty() { None } else { Some(value) }
        };
        Ok(AccountConfig {
            name,
            email,
            password: self.password.value.clone(),
            identities,
            default_identity: self
                .default_identity
                .min(self.identities.len().saturating_sub(1)),
            incoming: crate::config::IncomingConfig {
                protocol: self.protocol,
                host: self.in_host.value.trim().to_string(),
                port: in_port,
                security: self.in_security,
                username: self.in_username.value.trim().to_string(),
                password: optional(&self.in_password),
                ca_file: self.in_ca.clone(),
            },
            outgoing: crate::config::OutgoingConfig {
                host: self.out_host.value.trim().to_string(),
                port: out_port,
                security: self.out_security,
                username: self.out_username.value.trim().to_string(),
                password: optional(&self.out_password),
                ca_file: self.out_ca.clone(),
            },
            trash_folder: optional(&self.trash),
            archive_folder: optional(&self.archive),
            sent_folder: optional(&self.sent),
            drafts_folder: optional(&self.drafts),
            password_command: self.password_command.clone(),
        })
    }
}

fn parse_port(label: &str, value: &str) -> Result<u16, String> {
    let port = value
        .trim()
        .parse::<u16>()
        .map_err(|_| format!("{label} port is not a number"))?;
    if port == 0 {
        return Err(format!("{label} port must be greater than zero"));
    }
    Ok(port)
}

fn identity_draft(identity: Identity) -> IdentityDraft {
    IdentityDraft {
        name: TextField::new(identity.name),
        email: TextField::new(identity.email),
        signature: identity.signature,
    }
}

fn dialog_rect(area: Rect) -> Rect {
    let width = 84.min(area.width * 90 / 100).min(area.width);
    let height = 34.min(area.height * 90 / 100).min(area.height);
    Rect {
        x: area.x + area.width.saturating_sub(width) / 2,
        y: area.y + area.height.saturating_sub(height) / 2,
        width,
        height,
    }
}

pub(crate) fn section(lines: &mut Vec<Line<'static>>, title: &'static str, styles: &Styles) {
    if !lines.is_empty() {
        lines.push(Line::default());
    }
    lines.push(Line::from(Span::styled(
        title,
        styles.accent.add_modifier(Modifier::BOLD),
    )));
}

pub(crate) fn field_line(
    lines: &mut Vec<Line<'static>>,
    label: &str,
    value: &TextField,
    focused: bool,
    editing: bool,
    masked: bool,
    styles: &Styles,
) -> usize {
    let index = lines.len();
    let text = if masked {
        value.masked()
    } else {
        value.value.clone()
    };
    let cursor = if masked {
        let char_cursor = value.value[..value.cursor.min(value.value.len())]
            .chars()
            .count();
        text.char_indices()
            .nth(char_cursor)
            .map(|(index, _)| index)
            .unwrap_or(text.len())
    } else {
        value.cursor.min(text.len())
    };
    let (before, after) = text.split_at(cursor);
    let value_style = if editing {
        styles.active_selected
    } else if focused {
        styles.selected
    } else {
        styles.text
    };
    let mut spans = vec![Span::styled(
        format!("{label:<16}"),
        if focused { styles.accent } else { styles.muted },
    )];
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
    } else if !after.is_empty() {
        spans.push(Span::styled(after.to_string(), value_style));
    } else if focused && before.is_empty() {
        spans.push(Span::styled(" ", value_style));
    }
    if focused {
        spans.push(Span::styled(" ".repeat(120), value_style));
    }
    lines.push(Line::from(spans));
    index
}

pub(crate) fn simple_line(
    lines: &mut Vec<Line<'static>>,
    label: &str,
    value: &str,
    focused: bool,
    editing: bool,
    styles: &Styles,
) -> usize {
    let index = lines.len();
    lines.push(Line::from(vec![
        Span::styled(
            format!("{label:<16}"),
            if focused { styles.accent } else { styles.muted },
        ),
        Span::styled(
            value.to_string(),
            if editing {
                styles.active_selected
            } else if focused {
                styles.selected
            } else {
                styles.text
            },
        ),
    ]));
    if focused && let Some(line) = lines.last_mut() {
        line.spans.push(Span::styled(
            " ".repeat(120),
            if editing {
                styles.active_selected
            } else {
                styles.selected
            },
        ));
    }
    index
}

pub fn render(state: &mut AccountSettingsState, frame: &mut Frame, area: Rect, styles: &Styles) {
    let rect = dialog_rect(area);
    super::clear_to_base(frame, rect, styles);
    let block = super::rounded_block(Block::bordered())
        .border_style(styles.border_focused)
        .title(Span::styled(" Account settings ", styles.accent));
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    let [body_area, footer_area] =
        Layout::vertical([Constraint::Min(1), Constraint::Length(2)]).areas(inner);

    let mut lines: Vec<Line<'static>> = Vec::new();
    let mut focus_line = 0usize;
    let focused = state.field();

    section(&mut lines, "ACCOUNT", styles);
    if focused == SettingsField::AccountName {
        focus_line = field_line(
            &mut lines,
            "Account name",
            &state.account_name,
            true,
            state.editing,
            false,
            styles,
        );
    } else {
        field_line(
            &mut lines,
            "Account name",
            &state.account_name,
            false,
            false,
            false,
            styles,
        );
    }
    if focused == SettingsField::Email {
        focus_line = field_line(
            &mut lines,
            "Email address",
            &state.email,
            true,
            state.editing,
            false,
            styles,
        );
    } else {
        field_line(
            &mut lines,
            "Email address",
            &state.email,
            false,
            false,
            false,
            styles,
        );
    }
    if focused == SettingsField::Password {
        focus_line = field_line(
            &mut lines,
            "Password",
            &state.password,
            true,
            state.editing,
            true,
            styles,
        );
    } else {
        field_line(
            &mut lines,
            "Password",
            &state.password,
            false,
            false,
            true,
            styles,
        );
    }

    section(&mut lines, "INCOMING MAIL", styles);
    if focused == SettingsField::Protocol {
        focus_line = simple_line(
            &mut lines,
            "Protocol",
            &format!("< {} >", state.protocol),
            true,
            state.editing,
            styles,
        );
    } else {
        simple_line(
            &mut lines,
            "Protocol",
            &format!("< {} >", state.protocol),
            false,
            false,
            styles,
        );
    }
    for (field, label, text, masked) in [
        (SettingsField::InHost, "Host", &state.in_host, false),
        (SettingsField::InPort, "Port", &state.in_port, false),
    ] {
        if focused == field {
            focus_line = field_line(&mut lines, label, text, true, state.editing, masked, styles);
        } else {
            field_line(&mut lines, label, text, false, false, masked, styles);
        }
    }
    if focused == SettingsField::InSecurity {
        focus_line = simple_line(
            &mut lines,
            "Security",
            &format!("< {} >", state.in_security),
            true,
            state.editing,
            styles,
        );
    } else {
        simple_line(
            &mut lines,
            "Security",
            &format!("< {} >", state.in_security),
            false,
            false,
            styles,
        );
    }
    for (field, label, text, masked) in [
        (
            SettingsField::InUsername,
            "Username",
            &state.in_username,
            false,
        ),
        (
            SettingsField::InPassword,
            "Password override",
            &state.in_password,
            true,
        ),
    ] {
        if focused == field {
            focus_line = field_line(&mut lines, label, text, true, state.editing, masked, styles);
        } else {
            field_line(&mut lines, label, text, false, false, masked, styles);
        }
    }

    section(&mut lines, "OUTGOING MAIL", styles);
    for (field, label, text, masked) in [
        (SettingsField::OutHost, "Host", &state.out_host, false),
        (SettingsField::OutPort, "Port", &state.out_port, false),
    ] {
        if focused == field {
            focus_line = field_line(&mut lines, label, text, true, state.editing, masked, styles);
        } else {
            field_line(&mut lines, label, text, false, false, masked, styles);
        }
    }
    if focused == SettingsField::OutSecurity {
        focus_line = simple_line(
            &mut lines,
            "Security",
            &format!("< {} >", state.out_security),
            true,
            state.editing,
            styles,
        );
    } else {
        simple_line(
            &mut lines,
            "Security",
            &format!("< {} >", state.out_security),
            false,
            false,
            styles,
        );
    }
    for (field, label, text, masked) in [
        (
            SettingsField::OutUsername,
            "Username",
            &state.out_username,
            false,
        ),
        (
            SettingsField::OutPassword,
            "Password override",
            &state.out_password,
            true,
        ),
    ] {
        if focused == field {
            focus_line = field_line(&mut lines, label, text, true, state.editing, masked, styles);
        } else {
            field_line(&mut lines, label, text, false, false, masked, styles);
        }
    }

    section(&mut lines, "FOLDERS", styles);
    for (field, label, text) in [
        (SettingsField::Trash, "Trash", &state.trash),
        (SettingsField::Archive, "Archive", &state.archive),
        (SettingsField::Sent, "Sent", &state.sent),
        (SettingsField::Drafts, "Drafts", &state.drafts),
    ] {
        if focused == field {
            focus_line = field_line(&mut lines, label, text, true, state.editing, false, styles);
        } else {
            field_line(&mut lines, label, text, false, false, false, styles);
        }
    }

    section(&mut lines, "IDENTITIES", styles);
    for (index, identity) in state.identities.iter().enumerate() {
        let selected = index == state.identity_sel;
        if focused == SettingsField::Identities && selected {
            focus_line = lines.len();
        }
        lines.push(Line::from(vec![
            Span::styled(
                if selected { "  > " } else { "    " },
                if selected {
                    styles.accent
                } else {
                    styles.muted
                },
            ),
            Span::styled(
                format!(
                    "{}{} <{}>",
                    if index == state.default_identity {
                        "* "
                    } else {
                        ""
                    },
                    if identity.name.value.is_empty() {
                        "(no name)"
                    } else {
                        &identity.name.value
                    },
                    identity.email.value
                ),
                if focused == SettingsField::Identities && selected {
                    if state.editing {
                        styles.active_selected
                    } else {
                        styles.selected
                    }
                } else {
                    styles.text
                },
            ),
        ]));
    }
    if focused == SettingsField::IdentityName {
        focus_line = field_line(
            &mut lines,
            "Identity name",
            &state.identities[state.identity_sel].name,
            true,
            state.editing,
            false,
            styles,
        );
    } else {
        field_line(
            &mut lines,
            "Identity name",
            &state.identities[state.identity_sel].name,
            false,
            false,
            false,
            styles,
        );
    }
    if focused == SettingsField::IdentityEmail {
        focus_line = field_line(
            &mut lines,
            "Identity email",
            &state.identities[state.identity_sel].email,
            true,
            state.editing,
            false,
            styles,
        );
    } else {
        field_line(
            &mut lines,
            "Identity email",
            &state.identities[state.identity_sel].email,
            false,
            false,
            false,
            styles,
        );
    }
    let height = body_area.height as usize;
    if height > 0 {
        if focus_line < state.scroll_offset {
            state.scroll_offset = focus_line;
        } else if focus_line >= state.scroll_offset + height {
            state.scroll_offset = focus_line + 1 - height;
        }
        let max_offset = lines.len().saturating_sub(height);
        state.scroll_offset = state.scroll_offset.min(max_offset);
    }
    let visible: Vec<Line<'static>> = lines
        .into_iter()
        .skip(state.scroll_offset)
        .take(height)
        .collect();
    frame.render_widget(Paragraph::new(visible), body_area);

    let footer_text = if state.editing {
        match state.field() {
            SettingsField::Protocol | SettingsField::InSecurity | SettingsField::OutSecurity => {
                "←/→ change · Enter commit · Esc revert"
            }
            _ => "Enter commit · Esc revert",
        }
    } else if state.field() == SettingsField::Identities {
        "j/k identity, moves on at the ends · d default · h/l field · Enter edit · Insert add · Del remove · Esc/q close"
    } else {
        "j/k field · g/G first/last · Enter edit · Ctrl+S save · Esc/q close · Insert identity"
    };
    let mut footer = vec![super::hints::line(footer_text, styles)];
    if let Some(error) = &state.error {
        footer.push(Line::from(Span::styled(error.clone(), styles.error)));
    } else {
        footer.push(Line::from(Span::styled(
            if state.protocol == IncomingProtocol::Pop3 {
                "POP3: no folders, flags, or server-side read state"
            } else {
                "Changes reconnect the account after saving"
            },
            styles.muted,
        )));
    }
    frame.render_widget(Paragraph::new(footer), footer_area);
}
