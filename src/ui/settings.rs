use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};

use crate::config::Config;
use crate::keys;
use crate::state::TextField;
use crate::theme::Styles;

use super::account_settings::{field_line, section, simple_line};

/// Rows of the settings screen, in display order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsRow {
    Theme,
    PageSize,
    MarginHorizontal,
    MarginVertical,
    Images,
    Threads,
    Browser,
    Account(usize),
    AddAccount,
}

/// Rows before the per-account entries start.
const FIXED_ROWS: usize = 7;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsAction {
    None,
    Save,
    Cancel,
    OpenThemePicker,
    OpenAccount(usize),
    AddAccount,
}

pub struct SettingsState {
    pub theme: String,
    pub page_size: TextField,
    pub margin_horizontal: TextField,
    pub margin_vertical: TextField,
    pub browser: TextField,
    pub images: bool,
    pub threads: bool,
    /// Name and address of each configured account, shown as subsection rows.
    pub accounts: Vec<(String, String)>,
    pub focus: usize,
    pub editing: bool,
    pub error: Option<String>,
    previous: Option<String>,
    scroll_offset: usize,
}

impl std::fmt::Debug for SettingsState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SettingsState")
            .field("theme", &self.theme)
            .field("focus", &self.focus)
            .field("editing", &self.editing)
            .field("accounts", &self.accounts.len())
            .field("error", &self.error)
            .finish()
    }
}

impl SettingsState {
    pub fn new(config: &Config) -> Self {
        Self {
            theme: config.theme.clone(),
            page_size: TextField::new(config.page_size.to_string()),
            margin_horizontal: TextField::new(config.list_margin_horizontal.to_string()),
            margin_vertical: TextField::new(config.list_margin_vertical.to_string()),
            browser: TextField::new(config.browser.clone().unwrap_or_default()),
            images: config.images,
            threads: config.threads,
            accounts: config
                .accounts
                .iter()
                .map(|account| (account.name.clone(), account.email.clone()))
                .collect(),
            focus: 0,
            editing: false,
            error: None,
            previous: None,
            scroll_offset: 0,
        }
    }

    pub fn row_count(&self) -> usize {
        // Fixed rows, one row per account, then the "add account" row.
        FIXED_ROWS + self.accounts.len() + 1
    }

    pub fn row(&self) -> SettingsRow {
        // Keep this in the same order the rows are rendered.
        match self.focus {
            0 => SettingsRow::Theme,
            1 => SettingsRow::PageSize,
            2 => SettingsRow::MarginHorizontal,
            3 => SettingsRow::MarginVertical,
            4 => SettingsRow::Images,
            5 => SettingsRow::Threads,
            6 => SettingsRow::Browser,
            other if other < FIXED_ROWS + self.accounts.len() => {
                SettingsRow::Account(other - FIXED_ROWS)
            }
            _ => SettingsRow::AddAccount,
        }
    }

    fn text_field_mut(&mut self) -> Option<&mut TextField> {
        match self.row() {
            SettingsRow::PageSize => Some(&mut self.page_size),
            SettingsRow::MarginHorizontal => Some(&mut self.margin_horizontal),
            SettingsRow::MarginVertical => Some(&mut self.margin_vertical),
            SettingsRow::Browser => Some(&mut self.browser),
            _ => None,
        }
    }

    fn begin_edit(&mut self) {
        let Some(field) = self.text_field_mut() else {
            return;
        };
        self.previous = Some(field.value.clone());
        self.editing = true;
        self.error = None;
    }

    fn commit_edit(&mut self) {
        let error = match self.row() {
            SettingsRow::PageSize => match self.page_size.value.trim().parse::<usize>() {
                Ok(0) | Err(_) => Some("page size must be a number greater than zero".to_string()),
                Ok(_) => None,
            },
            SettingsRow::MarginHorizontal => {
                match self.margin_horizontal.value.trim().parse::<u16>() {
                    Ok(_) => None,
                    Err(_) => Some("list margin must be a number".to_string()),
                }
            }
            SettingsRow::MarginVertical => match self.margin_vertical.value.trim().parse::<u16>() {
                Ok(_) => None,
                Err(_) => Some("list margin must be a number".to_string()),
            },
            _ => None,
        };
        if let Some(error) = error {
            self.error = Some(error);
            return;
        }
        self.editing = false;
        self.previous = None;
        self.error = None;
        if let Some(field) = self.text_field_mut() {
            field.cursor = field.value.len();
        }
    }

    fn cancel_edit(&mut self) {
        self.editing = false;
        if let Some(value) = self.previous.take()
            && let Some(field) = self.text_field_mut()
        {
            field.value = value;
            field.cursor = field.value.len();
        }
        self.error = None;
    }

    fn cycle_theme(&mut self, forward: bool) {
        let names = theme_names();
        if names.is_empty() {
            return;
        }
        let index = names
            .iter()
            .position(|name| *name == self.theme)
            .unwrap_or(0);
        let next = if forward {
            (index + 1) % names.len()
        } else {
            (index + names.len() - 1) % names.len()
        };
        self.theme = names[next].clone();
    }

    fn set_toggle(&mut self, value: bool) {
        match self.row() {
            SettingsRow::Images => self.images = value,
            SettingsRow::Threads => self.threads = value,
            _ => {}
        }
    }

    pub fn handle_key(&mut self, key: KeyEvent) -> SettingsAction {
        if key.modifiers.contains(KeyModifiers::CONTROL) && matches!(key.code, KeyCode::Char('s')) {
            return SettingsAction::Save;
        }
        if self.editing {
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
            if let Some(field) = self.text_field_mut() {
                let action = keys::text_prompt_action(&key);
                crate::ui::compose::edit_field(field, action);
            }
            return SettingsAction::None;
        }
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => return SettingsAction::Cancel,
            KeyCode::Char('j') | KeyCode::Down => {
                self.focus = (self.focus + 1).min(self.row_count().saturating_sub(1));
            }
            KeyCode::Char('k') | KeyCode::Up => self.focus = self.focus.saturating_sub(1),
            KeyCode::Char('g') => self.focus = 0,
            KeyCode::Char('G') => self.focus = self.row_count().saturating_sub(1),
            KeyCode::Char('h') | KeyCode::Left => match self.row() {
                SettingsRow::Theme => self.cycle_theme(false),
                _ => self.set_toggle(false),
            },
            KeyCode::Char('l') | KeyCode::Right => match self.row() {
                SettingsRow::Theme => self.cycle_theme(true),
                _ => self.set_toggle(true),
            },
            KeyCode::Char(' ') => match self.row() {
                SettingsRow::Theme => self.cycle_theme(true),
                SettingsRow::Images => self.images = !self.images,
                SettingsRow::Threads => self.threads = !self.threads,
                _ => {}
            },
            KeyCode::Enter => match self.row() {
                SettingsRow::Account(index) => return SettingsAction::OpenAccount(index),
                SettingsRow::AddAccount => return SettingsAction::AddAccount,
                SettingsRow::Theme => return SettingsAction::OpenThemePicker,
                SettingsRow::Images => self.images = !self.images,
                SettingsRow::Threads => self.threads = !self.threads,
                _ => self.begin_edit(),
            },
            _ => {}
        }
        SettingsAction::None
    }

    /// Re-read values a subsection may have changed, keeping unsaved edits.
    pub fn sync_from_config(&mut self, config: &Config) {
        self.theme = config.theme.clone();
        self.accounts = config
            .accounts
            .iter()
            .map(|account| (account.name.clone(), account.email.clone()))
            .collect();
        self.focus = self.focus.min(self.row_count().saturating_sub(1));
    }

    /// Merge the edited values into `base`, leaving account details untouched.
    pub fn build_config(&self, base: &Config) -> Result<Config, String> {
        let page_size = self
            .page_size
            .value
            .trim()
            .parse::<usize>()
            .map_err(|_| "page size must be a number".to_string())?;
        if page_size == 0 {
            return Err("page size must be greater than zero".to_string());
        }
        let margin_horizontal = self
            .margin_horizontal
            .value
            .trim()
            .parse::<u16>()
            .map_err(|_| "list margin must be a number".to_string())?;
        let margin_vertical = self
            .margin_vertical
            .value
            .trim()
            .parse::<u16>()
            .map_err(|_| "list margin must be a number".to_string())?;
        let mut config = base.clone();
        config.theme = self.theme.clone();
        config.page_size = page_size;
        config.list_margin_horizontal = margin_horizontal;
        config.list_margin_vertical = margin_vertical;
        config.browser =
            Some(self.browser.value.trim().to_string()).filter(|value| !value.is_empty());
        config.images = self.images;
        config.threads = self.threads;
        Ok(config)
    }
}

fn theme_names() -> Vec<String> {
    let mut themes = opaline::list_available_themes();
    themes.sort_by(|a, b| a.display_name.cmp(&b.display_name));
    themes.into_iter().map(|theme| theme.name).collect()
}

fn dialog_rect(area: Rect) -> Rect {
    let width = 84.min(area.width * 90 / 100).min(area.width);
    let height = 28.min(area.height * 90 / 100).min(area.height);
    Rect {
        x: area.x + area.width.saturating_sub(width) / 2,
        y: area.y + area.height.saturating_sub(height) / 2,
        width,
        height,
    }
}

fn account_line(
    lines: &mut Vec<Line<'static>>,
    name: &str,
    email: &str,
    focused: bool,
    styles: &Styles,
) -> usize {
    let index = lines.len();
    let style = if focused {
        styles.selected
    } else {
        styles.text
    };
    lines.push(Line::from(vec![
        Span::styled(
            if focused { "  > " } else { "    " },
            if focused { styles.accent } else { styles.muted },
        ),
        Span::styled(format!("{name} <{email}>"), style),
        Span::styled("  edit", if focused { style } else { styles.muted }),
    ]));
    if focused && let Some(line) = lines.last_mut() {
        line.spans.push(Span::styled(" ".repeat(120), style));
    }
    index
}

pub fn render(state: &mut SettingsState, frame: &mut Frame, area: Rect, styles: &Styles) {
    let rect = dialog_rect(area);
    super::clear_to_base(frame, rect, styles);
    let block = super::rounded_block(Block::bordered())
        .border_style(styles.border_focused)
        .title(Span::styled(" Settings ", styles.accent));
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    let [body_area, footer_area] =
        Layout::vertical([Constraint::Min(1), Constraint::Length(2)]).areas(inner);

    let row = state.row();
    let mut lines: Vec<Line<'static>> = Vec::new();
    let mut focus_line = 0usize;

    section(&mut lines, "APPEARANCE", styles);
    if row == SettingsRow::Theme {
        focus_line = simple_line(
            &mut lines,
            "Theme",
            &format!("< {} >", state.theme),
            true,
            false,
            styles,
        );
    } else {
        simple_line(
            &mut lines,
            "Theme",
            &format!("< {} >", state.theme),
            false,
            false,
            styles,
        );
    }
    for (target, label) in [
        (SettingsRow::PageSize, "Page size"),
        (SettingsRow::MarginHorizontal, "List margin (h)"),
        (SettingsRow::MarginVertical, "List margin (v)"),
    ] {
        let focused = row == target;
        let field = match target {
            SettingsRow::PageSize => &state.page_size,
            SettingsRow::MarginHorizontal => &state.margin_horizontal,
            _ => &state.margin_vertical,
        };
        if focused {
            focus_line = field_line(&mut lines, label, field, true, state.editing, false, styles);
        } else {
            field_line(&mut lines, label, field, false, false, false, styles);
        }
    }
    for (target, label, value) in [
        (SettingsRow::Images, "Images", state.images),
        (SettingsRow::Threads, "Threads", state.threads),
    ] {
        let focused = row == target;
        let text = if value { "on" } else { "off" };
        if focused {
            focus_line = simple_line(
                &mut lines,
                label,
                &format!("< {text} >"),
                true,
                false,
                styles,
            );
        } else {
            simple_line(
                &mut lines,
                label,
                &format!("< {text} >"),
                false,
                false,
                styles,
            );
        }
    }

    section(&mut lines, "COMPOSER", styles);
    if row == SettingsRow::Browser {
        focus_line = field_line(
            &mut lines,
            "Browser",
            &state.browser,
            true,
            state.editing,
            false,
            styles,
        );
    } else {
        field_line(
            &mut lines,
            "Browser",
            &state.browser,
            false,
            false,
            false,
            styles,
        );
    }

    section(&mut lines, "ACCOUNTS", styles);
    if state.accounts.is_empty() {
        lines.push(Line::from(Span::styled(
            "    (no accounts yet)",
            styles.muted,
        )));
    }
    for (index, (name, email)) in state.accounts.iter().enumerate() {
        let focused = row == SettingsRow::Account(index);
        if focused {
            focus_line = lines.len();
        }
        account_line(&mut lines, name, email, focused, styles);
    }
    let add_focused = row == SettingsRow::AddAccount;
    if add_focused {
        focus_line = lines.len();
    }
    let add_style = if add_focused {
        styles.selected
    } else {
        styles.text
    };
    let mut add_spans = vec![
        Span::styled(
            if add_focused { "  > " } else { "    " },
            if add_focused {
                styles.accent
            } else {
                styles.muted
            },
        ),
        Span::styled("+ Add account", add_style),
        Span::styled("  new", if add_focused { add_style } else { styles.muted }),
    ];
    if add_focused {
        add_spans.push(Span::styled(" ".repeat(120), add_style));
    }
    lines.push(Line::from(add_spans));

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
        "Enter commit · Esc revert"
    } else if row == SettingsRow::AddAccount {
        "Enter add account · j/k row · Ctrl+S save · Esc/q close"
    } else if matches!(row, SettingsRow::Account(_)) {
        "Enter account settings · j/k row · Ctrl+S save · Esc/q close"
    } else if row == SettingsRow::Theme {
        "Enter theme picker · h/l next theme · j/k row · Ctrl+S save · Esc/q close"
    } else {
        "j/k row · h/l change · Enter edit · Ctrl+S save · Esc/q close"
    };
    let mut footer = vec![super::hints::line(footer_text, styles)];
    footer.push(Line::from(Span::styled(
        match &state.error {
            Some(error) => error.clone(),
            None => "Account rows edit, the last row adds a new account".to_string(),
        },
        match &state.error {
            Some(_) => styles.error,
            None => styles.muted.add_modifier(Modifier::DIM),
        },
    )));
    frame.render_widget(Paragraph::new(footer), footer_area);
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::crossterm::event::KeyModifiers;

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    #[test]
    fn builds_config_from_edited_fields() {
        let base = Config::default();
        let mut state = SettingsState::new(&base);
        state.page_size = TextField::new("40");
        state.margin_horizontal = TextField::new("3");
        state.margin_vertical = TextField::new("0");
        state.browser = TextField::new("  firefox --new-tab  ");
        state.images = true;
        state.threads = true;
        let config = state.build_config(&base).unwrap();
        assert_eq!(config.page_size, 40);
        assert_eq!(config.list_margin_horizontal, 3);
        assert_eq!(config.list_margin_vertical, 0);
        assert_eq!(config.browser.as_deref(), Some("firefox --new-tab"));
        assert!(config.images && config.threads);
    }

    #[test]
    fn blank_browser_clears_the_setting() {
        let base = Config {
            browser: Some("firefox".to_string()),
            ..Config::default()
        };
        let mut state = SettingsState::new(&base);
        state.browser = TextField::new("   ");
        assert_eq!(state.build_config(&base).unwrap().browser, None);
    }

    #[test]
    fn rejects_invalid_numbers() {
        let base = Config::default();
        let mut state = SettingsState::new(&base);
        state.page_size = TextField::new("0");
        assert!(state.build_config(&base).is_err());
        state.page_size = TextField::new("nope");
        assert!(state.build_config(&base).is_err());
        state.page_size = TextField::new("10");
        state.margin_horizontal = TextField::new("-1");
        assert!(state.build_config(&base).is_err());
    }

    #[test]
    fn cycles_the_theme_and_flips_switches() {
        let mut state = SettingsState::new(&Config::default());
        state.handle_key(key(KeyCode::Char('l')));
        let second = state.theme.clone();
        state.handle_key(key(KeyCode::Char('l')));
        assert_ne!(state.theme, second);
        state.handle_key(key(KeyCode::Char('h')));
        assert_eq!(state.theme, second);

        for _ in 0..4 {
            state.handle_key(key(KeyCode::Char('j')));
        }
        assert_eq!(state.row(), SettingsRow::Images);
        assert!(!state.images);
        state.handle_key(key(KeyCode::Char(' ')));
        assert!(state.images);
        state.handle_key(key(KeyCode::Char('h')));
        assert!(!state.images);
        state.handle_key(key(KeyCode::Char('l')));
        assert!(state.images);
    }

    #[test]
    fn enter_on_theme_opens_the_picker_without_cycling() {
        let mut state = SettingsState::new(&Config::default());
        let theme = state.theme.clone();
        assert_eq!(
            state.handle_key(key(KeyCode::Enter)),
            SettingsAction::OpenThemePicker
        );
        assert_eq!(state.theme, theme, "Enter no longer walks the theme list");
    }

    #[test]
    fn navigation_follows_the_rendered_row_order() {
        let mut state = SettingsState::new(&Config::default());
        let mut order = vec![state.row()];
        for _ in 0..FIXED_ROWS - 1 {
            state.handle_key(key(KeyCode::Char('j')));
            order.push(state.row());
        }
        assert_eq!(
            order,
            [
                SettingsRow::Theme,
                SettingsRow::PageSize,
                SettingsRow::MarginHorizontal,
                SettingsRow::MarginVertical,
                SettingsRow::Images,
                SettingsRow::Threads,
                SettingsRow::Browser,
            ]
        );
    }

    #[test]
    fn editing_a_field_stages_the_value_until_commit() {
        let mut state = SettingsState::new(&Config::default());
        state.handle_key(key(KeyCode::Char('j')));
        assert_eq!(state.row(), SettingsRow::PageSize);
        state.handle_key(key(KeyCode::Enter));
        assert!(state.editing);
        state.handle_key(key(KeyCode::Char('X')));
        state.handle_key(key(KeyCode::Esc));
        assert!(!state.editing);
        assert_eq!(
            state.page_size.value,
            Config::default().page_size.to_string()
        );
    }
}
