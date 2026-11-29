use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};

use crate::config::{
    AccountConfig, Identity, IncomingConfig, IncomingProtocol, OutgoingConfig, Security,
};
use crate::keys::{Action, WizardFieldKind};
use crate::mail::discovery::{Candidate, DiscoverySource};
use crate::state::TextField;
use crate::theme::Styles;

use super::modal::centered_rect;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WizardStep {
    Credentials,
    Candidates,
    Review,
    Testing,
    Done,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CredentialField {
    Email,
    Password,
    DisplayName,
}

pub const CREDENTIAL_FIELDS: [CredentialField; 3] = [
    CredentialField::Email,
    CredentialField::Password,
    CredentialField::DisplayName,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReviewField {
    AccountName,
    Protocol,
    Host,
    Port,
    Security,
    Username,
    OutHost,
    OutPort,
    OutSecurity,
    OutUser,
    Identities,
}

pub const REVIEW_FIELDS: [ReviewField; 11] = [
    ReviewField::AccountName,
    ReviewField::Protocol,
    ReviewField::Host,
    ReviewField::Port,
    ReviewField::Security,
    ReviewField::Username,
    ReviewField::OutHost,
    ReviewField::OutPort,
    ReviewField::OutSecurity,
    ReviewField::OutUser,
    ReviewField::Identities,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IdentityEdit {
    None,
    Name,
    Email,
}

#[derive(Debug)]
pub struct WizardState {
    pub step: WizardStep,
    pub email: TextField,
    pub password: TextField,
    pub display_name: TextField,
    pub candidates: Vec<Candidate>,
    pub selected_candidate: usize,
    pub account_name: TextField,
    pub protocol: IncomingProtocol,
    pub host: TextField,
    pub port: TextField,
    pub security: Security,
    pub username: TextField,
    pub outgoing_host: TextField,
    pub outgoing_port: TextField,
    pub outgoing_security: Security,
    pub outgoing_username: TextField,
    pub identities: Vec<(TextField, TextField)>,
    pub identity_sel: usize,
    pub identity_edit: IdentityEdit,
    pub focus: usize,
    pub test_in: Option<Result<(), String>>,
    pub test_out: Option<Result<(), String>>,
    pub busy: bool,
    pub warning: Option<String>,
    pub error: Option<String>,
}

impl Default for WizardState {
    fn default() -> Self {
        Self::new()
    }
}

impl WizardState {
    pub fn new() -> Self {
        Self {
            step: WizardStep::Credentials,
            email: TextField::new(String::new()),
            password: TextField::new(String::new()),
            display_name: TextField::new(String::new()),
            candidates: Vec::new(),
            selected_candidate: 0,
            account_name: TextField::new(String::new()),
            protocol: IncomingProtocol::Imap,
            host: TextField::new(String::new()),
            port: TextField::new("993"),
            security: Security::Ssl,
            username: TextField::new(String::new()),
            outgoing_host: TextField::new(String::new()),
            outgoing_port: TextField::new("465"),
            outgoing_security: Security::Ssl,
            outgoing_username: TextField::new(String::new()),
            identities: Vec::new(),
            identity_sel: 0,
            identity_edit: IdentityEdit::None,
            focus: 0,
            test_in: None,
            test_out: None,
            busy: false,
            warning: None,
            error: None,
        }
    }

    pub fn credential(&self) -> CredentialField {
        CREDENTIAL_FIELDS[self.focus.min(CREDENTIAL_FIELDS.len() - 1)]
    }

    pub fn credential_field_mut(&mut self) -> &mut TextField {
        match self.credential() {
            CredentialField::Email => &mut self.email,
            CredentialField::Password => &mut self.password,
            CredentialField::DisplayName => &mut self.display_name,
        }
    }

    pub fn review_field(&self) -> ReviewField {
        REVIEW_FIELDS[self.focus.min(REVIEW_FIELDS.len() - 1)]
    }

    pub fn review_kind(&self) -> WizardFieldKind {
        match self.review_field() {
            ReviewField::Protocol | ReviewField::Security | ReviewField::OutSecurity => {
                WizardFieldKind::Cycle
            }
            ReviewField::Identities => WizardFieldKind::Cycle,
            _ => WizardFieldKind::Text,
        }
    }

    pub fn review_field_mut(&mut self) -> Option<&mut TextField> {
        match self.review_field() {
            ReviewField::AccountName => Some(&mut self.account_name),
            ReviewField::Host => Some(&mut self.host),
            ReviewField::Port => Some(&mut self.port),
            ReviewField::Username => Some(&mut self.username),
            ReviewField::OutHost => Some(&mut self.outgoing_host),
            ReviewField::OutPort => Some(&mut self.outgoing_port),
            ReviewField::OutUser => Some(&mut self.outgoing_username),
            _ => None,
        }
    }

    pub fn next_focus(&mut self) {
        let len = match self.step {
            WizardStep::Credentials => CREDENTIAL_FIELDS.len(),
            WizardStep::Review => REVIEW_FIELDS.len(),
            _ => 0,
        };
        if len > 0 {
            self.focus = (self.focus + 1) % len;
        }
        self.identity_edit = IdentityEdit::None;
    }

    pub fn prev_focus(&mut self) {
        let len = match self.step {
            WizardStep::Credentials => CREDENTIAL_FIELDS.len(),
            WizardStep::Review => REVIEW_FIELDS.len(),
            _ => 0,
        };
        if len > 0 {
            self.focus = (self.focus + len - 1) % len;
        }
        self.identity_edit = IdentityEdit::None;
    }

    pub fn leave_credentials(&mut self) {
        if self.display_name.is_empty() {
            let local = self.email.value.split('@').next().unwrap_or("");
            self.display_name = TextField::new(local.to_string());
        }
        if self.account_name.is_empty() {
            self.account_name = TextField::new(self.display_name.value.clone());
        }
    }

    pub fn cycle_protocol(&mut self, forward: bool) {
        self.protocol = match (self.protocol, forward) {
            (IncomingProtocol::Imap, true) | (IncomingProtocol::Pop3, false) => {
                IncomingProtocol::Pop3
            }
            _ => IncomingProtocol::Imap,
        };
        let defaults = if self.protocol == IncomingProtocol::Pop3 {
            ("995", Security::Ssl, "110", Security::Starttls)
        } else {
            ("993", Security::Ssl, "143", Security::Starttls)
        };
        if self.port.value.is_empty()
            || self.port.value == "993"
            || self.port.value == "995"
            || self.port.value == "143"
            || self.port.value == "110"
        {
            self.port = TextField::new(defaults.0);
        }
        if self.security == Security::Ssl {
            self.port = TextField::new(defaults.0);
        } else {
            self.port = TextField::new(defaults.2);
        }
        self.invalidate_tests();
    }

    pub fn cycle_security(&mut self, forward: bool) {
        self.security = if forward {
            self.security.next()
        } else {
            self.security.prev()
        };
        if matches!(self.port.value.as_str(), "993" | "995" | "143" | "110") {
            let port = match (self.protocol, self.security) {
                (IncomingProtocol::Imap, Security::Ssl) => "993",
                (IncomingProtocol::Imap, Security::Starttls) => "143",
                (IncomingProtocol::Pop3, Security::Ssl) => "995",
                (IncomingProtocol::Pop3, Security::Starttls) => "110",
                _ => "143",
            };
            self.port = TextField::new(port);
        }
        self.invalidate_tests();
    }

    pub fn cycle_out_security(&mut self, forward: bool) {
        self.outgoing_security = if forward {
            self.outgoing_security.next()
        } else {
            self.outgoing_security.prev()
        };
        if matches!(self.outgoing_port.value.as_str(), "465" | "587" | "25") {
            let port = match self.outgoing_security {
                Security::Ssl => "465",
                Security::Starttls => "587",
                Security::None => "25",
            };
            self.outgoing_port = TextField::new(port);
        }
        self.invalidate_tests();
    }

    pub fn cycle_review(&mut self, forward: bool) {
        match self.review_field() {
            ReviewField::Protocol => self.cycle_protocol(forward),
            ReviewField::Security => self.cycle_security(forward),
            ReviewField::OutSecurity => self.cycle_out_security(forward),
            _ => {}
        }
    }

    pub fn invalidate_tests(&mut self) {
        self.test_in = None;
        self.test_out = None;
    }

    pub fn identity_add(&mut self) {
        let name = if self.display_name.is_empty() {
            self.account_name.value.clone()
        } else {
            self.display_name.value.clone()
        };
        self.identities.push((
            TextField::new(name),
            TextField::new(self.email.value.clone()),
        ));
        self.identity_sel = self.identities.len().saturating_sub(1);
    }

    pub fn identity_remove(&mut self) {
        if self.identities.len() <= 1 {
            return;
        }
        let idx = self.identity_sel.min(self.identities.len() - 1);
        self.identities.remove(idx);
        self.identity_sel = self.identity_sel.min(self.identities.len() - 1);
    }

    pub fn apply_candidate(&mut self, candidate: &Candidate) {
        let email = self.email.value.trim().to_string();
        self.protocol = candidate.protocol;
        self.host = TextField::new(candidate.incoming.host.clone());
        self.port = TextField::new(candidate.incoming.port.to_string());
        self.security = candidate.incoming.security;
        self.username = TextField::new(if candidate.incoming.username.trim().is_empty() {
            email.clone()
        } else {
            candidate.incoming.username.clone()
        });
        self.outgoing_host = TextField::new(candidate.outgoing.host.clone());
        self.outgoing_port = TextField::new(candidate.outgoing.port.to_string());
        self.outgoing_security = candidate.outgoing.security;
        self.outgoing_username = TextField::new(if candidate.outgoing.username.trim().is_empty() {
            email.clone()
        } else {
            candidate.outgoing.username.clone()
        });
        if self.account_name.is_empty() {
            let name = if self.display_name.is_empty() {
                email.split('@').next().unwrap_or("Account")
            } else {
                &self.display_name.value
            };
            self.account_name = TextField::new(name.to_string());
        }
        if self.identities.is_empty() {
            let name = if self.display_name.is_empty() {
                self.account_name.value.clone()
            } else {
                self.display_name.value.clone()
            };
            self.identities
                .push((TextField::new(name), TextField::new(email.clone())));
        }
        self.invalidate_tests();
    }

    pub fn set_discovery_result(&mut self, candidates: Vec<Candidate>, warnings: Vec<String>) {
        self.busy = false;
        self.candidates = candidates;
        self.selected_candidate = 0;
        if !self.candidates.is_empty() {
            self.apply_candidate(&self.candidates[0].clone());
        }
        self.step = if self.candidates.is_empty() {
            WizardStep::Review
        } else {
            WizardStep::Candidates
        };
        if !warnings.is_empty() {
            self.warning = Some(warnings.join("; "));
        }
    }

    pub fn select_candidate(&mut self) -> Option<&Candidate> {
        self.candidates.get(self.selected_candidate)
    }

    pub fn move_selection(&mut self, down: bool) {
        match self.step {
            WizardStep::Candidates => {
                if self.candidates.is_empty() {
                    return;
                }
                self.selected_candidate = if down {
                    (self.selected_candidate + 1) % self.candidates.len()
                } else {
                    (self.selected_candidate + self.candidates.len() - 1) % self.candidates.len()
                };
            }
            WizardStep::Review if self.review_field() == ReviewField::Identities => {
                if self.identities.is_empty() {
                    return;
                }
                self.identity_sel = if down {
                    (self.identity_sel + 1) % self.identities.len()
                } else {
                    (self.identity_sel + self.identities.len() - 1) % self.identities.len()
                };
            }
            _ => {}
        }
    }

    pub fn can_save(&self) -> bool {
        matches!(self.test_in, Some(Ok(()))) && matches!(self.test_out, Some(Ok(())))
    }

    pub fn incoming_config(&self) -> Result<IncomingConfig, String> {
        let port = self
            .port
            .value
            .trim()
            .parse::<u16>()
            .map_err(|_| "incoming port is not a number".to_string())?;
        if port == 0 {
            return Err("incoming port must be greater than zero".to_string());
        }
        if self.host.value.trim().is_empty() {
            return Err("incoming host is required".to_string());
        }
        let username = if self.username.value.trim().is_empty() {
            self.email.value.trim().to_string()
        } else {
            self.username.value.trim().to_string()
        };
        if username.is_empty() {
            return Err("incoming username is required".to_string());
        }
        Ok(IncomingConfig {
            protocol: self.protocol,
            host: self.host.value.trim().to_string(),
            port,
            security: self.security,
            username,
            password: None,
            ca_file: None,
        })
    }

    pub fn outgoing_config(&self) -> Result<OutgoingConfig, String> {
        let port = self
            .outgoing_port
            .value
            .trim()
            .parse::<u16>()
            .map_err(|_| "outgoing port is not a number".to_string())?;
        if port == 0 {
            return Err("outgoing port must be greater than zero".to_string());
        }
        if self.outgoing_host.value.trim().is_empty() {
            return Err("outgoing host is required".to_string());
        }
        let username = if self.outgoing_username.value.trim().is_empty() {
            self.email.value.trim().to_string()
        } else {
            self.outgoing_username.value.trim().to_string()
        };
        if username.is_empty() {
            return Err("outgoing username is required".to_string());
        }
        Ok(OutgoingConfig {
            host: self.outgoing_host.value.trim().to_string(),
            port,
            security: self.outgoing_security,
            username,
            password: None,
            ca_file: None,
        })
    }

    pub fn build_account(&self) -> Result<AccountConfig, String> {
        let email = self.email.value.trim().to_string();
        if email.is_empty() || !email.contains('@') {
            return Err("a valid email address is required".to_string());
        }
        if self.account_name.value.trim().is_empty() {
            return Err("account name is required".to_string());
        }
        let incoming = self.incoming_config()?;
        let outgoing = self.outgoing_config()?;
        let mut identities = Vec::new();
        for (name, email) in &self.identities {
            let address = email.value.trim().to_string();
            if address.is_empty() || !address.contains('@') {
                return Err(format!("identity address {:?} is invalid", address));
            }
            identities.push(Identity {
                name: name.value.trim().to_string(),
                email: address,
                signature: None,
            });
        }
        if identities.is_empty() {
            identities.push(Identity {
                name: self.account_name.value.trim().to_string(),
                email: email.clone(),
                signature: None,
            });
        }
        Ok(AccountConfig {
            name: self.account_name.value.trim().to_string(),
            email,
            password: self.password.value.clone(),
            identities,
            default_identity: 0,
            incoming,
            outgoing,
            trash_folder: None,
            archive_folder: None,
            sent_folder: None,
            drafts_folder: None,
            password_command: None,
        })
    }
}

fn field_style(styles: &Styles, focused: bool) -> Style {
    if focused {
        styles.active_selected.add_modifier(Modifier::BOLD)
    } else {
        styles.text
    }
}

fn row(focused: bool, styles: &Styles, label: &str, value: String) -> Line<'static> {
    Line::from(vec![
        Span::styled(
            format!("{label:<14}"),
            if focused { styles.accent } else { styles.muted },
        ),
        Span::styled(value, field_style(styles, focused)),
    ])
}

fn text_with_cursor(field: &TextField, focused: bool, styles: &Styles) -> Line<'static> {
    if !focused {
        return Line::from(Span::styled(field.value.clone(), styles.text));
    }
    let clamped = field.cursor.min(field.value.len());
    let (before, after) = field.value.split_at(clamped);
    let mut spans = vec![Span::styled(before.to_string(), styles.text)];
    let mut chars = after.chars();
    if let Some(ch) = chars.next() {
        spans.push(Span::styled(
            ch.to_string(),
            Style::default().add_modifier(Modifier::REVERSED),
        ));
        spans.push(Span::styled(chars.collect::<String>(), styles.text));
    } else {
        spans.push(Span::styled(
            " ",
            Style::default().add_modifier(Modifier::REVERSED),
        ));
    }
    Line::from(spans)
}

fn source_label(source: DiscoverySource) -> &'static str {
    match source {
        DiscoverySource::Preset => "preset",
        DiscoverySource::Autoconfig => "autoconfig",
        DiscoverySource::Srv => "dns srv",
        DiscoverySource::Guess => "guess",
    }
}

pub fn render(state: &WizardState, frame: &mut Frame, area: Rect, styles: &Styles) {
    let rect = centered_rect(100, 34, area);
    super::clear_to_base(frame, rect, styles);
    let title = match state.step {
        WizardStep::Credentials => " Add account · credentials ",
        WizardStep::Candidates => " Add account · choose configuration ",
        WizardStep::Review => " Add account · review ",
        WizardStep::Testing => " Add account · test connection ",
        WizardStep::Done => " Add account ",
    };
    let block = super::rounded_block(Block::bordered())
        .border_style(styles.border_focused)
        .title(Span::styled(title, styles.accent));
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    let [body, footer] = Layout::vertical([Constraint::Min(5), Constraint::Length(2)]).areas(inner);
    let lines = match state.step {
        WizardStep::Credentials => credential_lines(state, styles),
        WizardStep::Candidates => candidate_lines(state, styles, body.height),
        WizardStep::Review => review_lines(state, styles),
        WizardStep::Testing => testing_lines(state, styles),
        WizardStep::Done => vec![Line::from("Account added.")],
    };
    frame.render_widget(Paragraph::new(lines), body);
    let hint = match state.step {
        WizardStep::Credentials => "Tab next · Ctrl+D discover · Ctrl+T test · Esc cancel",
        WizardStep::Candidates => "j/k select · Enter apply · Ctrl+D rediscover · Esc cancel",
        WizardStep::Review => {
            "Tab next · ←/→ cycle · Insert identity · Del remove · Ctrl+T test · Ctrl+S save · Esc cancel"
        }
        WizardStep::Testing => {
            "Ctrl+T retest · Enter review · Ctrl+S save when both pass · Esc cancel"
        }
        WizardStep::Done => "Enter close",
    };
    let mut footer_lines = vec![super::hints::line(hint, styles)];
    if state.busy {
        footer_lines.push(Line::from(Span::styled("working…", styles.warning)));
    } else if let Some(error) = &state.error {
        footer_lines.push(Line::from(Span::styled(error.clone(), styles.error)));
    } else if let Some(warning) = &state.warning {
        footer_lines.push(Line::from(Span::styled(warning.clone(), styles.warning)));
    }
    frame.render_widget(Paragraph::new(footer_lines), footer);
}

fn credential_lines(state: &WizardState, styles: &Styles) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    lines.push(Line::from(Span::styled(
        "Enter your email credentials to discover server settings.",
        styles.muted,
    )));
    lines.push(Line::from(""));
    let fields = [
        ("Email", &state.email, CredentialField::Email, false),
        ("Password", &state.password, CredentialField::Password, true),
        (
            "Display name",
            &state.display_name,
            CredentialField::DisplayName,
            false,
        ),
    ];
    for (label, field, kind, masked) in fields {
        let focused = state.credential() == kind;
        let value = if masked {
            text_with_cursor(
                &TextField {
                    value: field.masked(),
                    cursor: field.masked().len(),
                },
                focused,
                styles,
            )
        } else {
            text_with_cursor(field, focused, styles)
        };
        lines.push(Line::from(vec![
            Span::styled(
                format!("{label:<14}"),
                if focused { styles.accent } else { styles.muted },
            ),
            Span::styled(value.to_string(), field_style(styles, focused)),
        ]));
    }
    lines.push(Line::from(""));
    if let Some(hint) = state
        .email
        .value
        .contains('@')
        .then(|| crate::mail::discovery::preset_hint(&state.email.value))
        .flatten()
    {
        lines.push(Line::from(Span::styled(hint, styles.warning)));
    }
    lines.push(Line::from(Span::styled(
        "Passwords are stored in plain text in the config file (mode 0600).",
        styles.muted,
    )));
    lines
}

fn candidate_lines(state: &WizardState, styles: &Styles, height: u16) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    if state.candidates.is_empty() {
        lines.push(Line::from(
            "No configuration found; review the guessed settings.",
        ));
        return lines;
    }
    let visible = height.saturating_sub(2) as usize;
    let start = state
        .selected_candidate
        .saturating_sub(visible.saturating_sub(1));
    for (idx, candidate) in state
        .candidates
        .iter()
        .enumerate()
        .skip(start)
        .take(visible)
    {
        let selected = idx == state.selected_candidate;
        let prefix = if selected { "> " } else { "  " };
        let label = format!(
            "{prefix}{:<11} {:<5} {}:{} {}  smtp {}:{} {}",
            source_label(candidate.source),
            candidate.protocol.to_string(),
            candidate.incoming.host,
            candidate.incoming.port,
            candidate.incoming.security,
            candidate.outgoing.host,
            candidate.outgoing.port,
            candidate.outgoing.security
        );
        lines.push(Line::from(Span::styled(
            label,
            if selected {
                styles.active_selected
            } else {
                styles.text
            },
        )));
    }
    lines
}

fn review_lines(state: &WizardState, styles: &Styles) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    let f = state.review_field();
    let focused = |field: ReviewField| f == field;
    lines.push(row(
        focused(ReviewField::AccountName),
        styles,
        "Account name",
        state.account_name.value.clone(),
    ));
    lines.push(row(
        focused(ReviewField::Protocol),
        styles,
        "Protocol",
        format!("◀ {} ▶", state.protocol),
    ));
    lines.push(row(
        focused(ReviewField::Host),
        styles,
        "Incoming host",
        state.host.value.clone(),
    ));
    lines.push(row(
        focused(ReviewField::Port),
        styles,
        "Incoming port",
        state.port.value.clone(),
    ));
    lines.push(row(
        focused(ReviewField::Security),
        styles,
        "Incoming TLS",
        format!("◀ {} ▶", state.security),
    ));
    lines.push(row(
        focused(ReviewField::Username),
        styles,
        "Incoming user",
        state.username.value.clone(),
    ));
    lines.push(row(
        focused(ReviewField::OutHost),
        styles,
        "SMTP host",
        state.outgoing_host.value.clone(),
    ));
    lines.push(row(
        focused(ReviewField::OutPort),
        styles,
        "SMTP port",
        state.outgoing_port.value.clone(),
    ));
    lines.push(row(
        focused(ReviewField::OutSecurity),
        styles,
        "SMTP TLS",
        format!("◀ {} ▶", state.outgoing_security),
    ));
    lines.push(row(
        focused(ReviewField::OutUser),
        styles,
        "SMTP user",
        state.outgoing_username.value.clone(),
    ));
    let mut identity_line = String::new();
    for (idx, (name, email)) in state.identities.iter().enumerate() {
        if idx > 0 {
            identity_line.push_str("; ");
        }
        let marker = if idx == state.identity_sel && f == ReviewField::Identities {
            "*"
        } else {
            ""
        };
        identity_line.push_str(&format!("{marker}{} <{}>", name.value, email.value));
    }
    if identity_line.is_empty() {
        identity_line.push_str("(none)");
    }
    lines.push(row(
        focused(ReviewField::Identities),
        styles,
        "Identities",
        identity_line,
    ));
    if let Some(edit) = match state.identity_edit {
        IdentityEdit::None => None,
        IdentityEdit::Name => Some((
            "Editing identity name:",
            state
                .identities
                .get(state.identity_sel)
                .map(|(n, _)| n.value.clone())
                .unwrap_or_default(),
        )),
        IdentityEdit::Email => Some((
            "Editing identity email:",
            state
                .identities
                .get(state.identity_sel)
                .map(|(_, e)| e.value.clone())
                .unwrap_or_default(),
        )),
    } {
        lines.push(Line::from(vec![
            Span::styled(format!("{} ", edit.0), styles.muted),
            Span::styled(edit.1, styles.active_selected),
        ]));
    }
    lines.push(Line::from(""));
    lines.push(Line::from(vec![
        Span::styled("Incoming test: ", styles.muted),
        test_span(&state.test_in, styles),
    ]));
    lines.push(Line::from(vec![
        Span::styled("SMTP test:     ", styles.muted),
        test_span(&state.test_out, styles),
    ]));
    lines
}

fn test_span(test: &Option<Result<(), String>>, styles: &Styles) -> Span<'static> {
    match test {
        None => Span::styled("not run", styles.muted),
        Some(Ok(())) => Span::styled("ok", styles.success),
        Some(Err(err)) => Span::styled(err.clone(), styles.error),
    }
}

fn testing_lines(state: &WizardState, styles: &Styles) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    lines.push(Line::from(Span::styled(
        format!("Testing {}:{} …", state.host.value, state.port.value),
        styles.text,
    )));
    lines.push(Line::from(vec![
        Span::styled("Incoming: ", styles.muted),
        test_span(&state.test_in, styles),
    ]));
    lines.push(Line::from(vec![
        Span::styled("SMTP:     ", styles.muted),
        test_span(&state.test_out, styles),
    ]));
    if state.busy {
        lines.push(Line::from(Span::styled("testing…", styles.warning)));
    }
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        "Save (Ctrl+S) unlocks when both tests pass.",
        styles.muted,
    )));
    lines
}

pub fn handle_identity_text(state: &mut WizardState, action: Action) -> bool {
    match state.identity_edit {
        IdentityEdit::None => false,
        IdentityEdit::Name => {
            if let Some((name, _)) = state.identities.get_mut(state.identity_sel) {
                super::compose::edit_field(name, action)
            } else {
                false
            }
        }
        IdentityEdit::Email => {
            if let Some((_, email)) = state.identities.get_mut(state.identity_sel) {
                super::compose::edit_field(email, action)
            } else {
                false
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{IncomingProtocol, Security};

    fn candidate() -> Candidate {
        Candidate {
            source: DiscoverySource::Preset,
            protocol: IncomingProtocol::Imap,
            incoming: IncomingConfig {
                protocol: IncomingProtocol::Imap,
                host: "imap.example.com".into(),
                port: 993,
                security: Security::Ssl,
                username: "me@example.com".into(),
                password: None,
                ca_file: None,
            },
            outgoing: OutgoingConfig {
                host: "smtp.example.com".into(),
                port: 465,
                security: Security::Ssl,
                username: "me@example.com".into(),
                password: None,
                ca_file: None,
            },
        }
    }

    #[test]
    fn applies_candidate_and_builds_account() {
        let mut wizard = WizardState::new();
        wizard.email = TextField::new("me@example.com");
        wizard.password = TextField::new("secret");
        wizard.display_name = TextField::new("Me");
        wizard.apply_candidate(&candidate());
        assert_eq!(wizard.host.value, "imap.example.com");
        assert_eq!(wizard.port.value, "993");
        assert_eq!(wizard.identities.len(), 1);
        let account = wizard.build_account().unwrap();
        assert_eq!(account.name, "Me");
        assert_eq!(account.incoming.protocol, IncomingProtocol::Imap);
        assert_eq!(account.password, "secret");
        assert_eq!(account.identities[0].email, "me@example.com");
    }

    #[test]
    fn cycles_protocol_and_security() {
        let mut wizard = WizardState::new();
        wizard.email = TextField::new("me@example.com");
        wizard.cycle_protocol(true);
        assert_eq!(wizard.protocol, IncomingProtocol::Pop3);
        assert_eq!(wizard.port.value, "995");
        wizard.cycle_security(true);
        assert_eq!(wizard.security, Security::Starttls);
        assert_eq!(wizard.port.value, "110");
        wizard.cycle_security(false);
        assert_eq!(wizard.security, Security::Ssl);
    }

    #[test]
    fn validation_rejects_bad_ports_and_emails() {
        let mut wizard = WizardState::new();
        wizard.email = TextField::new("nope");
        assert!(wizard.build_account().is_err());
        wizard.email = TextField::new("me@example.com");
        wizard.account_name = TextField::new("Me");
        wizard.apply_candidate(&candidate());
        wizard.port = TextField::new("0");
        assert!(wizard.build_account().is_err());
        wizard.port = TextField::new("abc");
        assert!(wizard.build_account().is_err());
    }

    #[test]
    fn save_requires_both_tests() {
        let mut wizard = WizardState::new();
        assert!(!wizard.can_save());
        wizard.test_in = Some(Ok(()));
        assert!(!wizard.can_save());
        wizard.test_out = Some(Ok(()));
        assert!(wizard.can_save());
        wizard.invalidate_tests();
        assert!(!wizard.can_save());
    }

    #[test]
    fn identity_add_remove_keeps_one() {
        let mut wizard = WizardState::new();
        wizard.email = TextField::new("me@example.com");
        wizard.apply_candidate(&candidate());
        wizard.identity_add();
        assert_eq!(wizard.identities.len(), 2);
        wizard.identity_remove();
        assert_eq!(wizard.identities.len(), 1);
        wizard.identity_remove();
        assert_eq!(wizard.identities.len(), 1);
    }
}
