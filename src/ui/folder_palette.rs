use fuzzy_matcher::skim::SkimMatcherV2;
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Paragraph};

use crate::filter::fuzzy_score;
use crate::mail::{FolderKind, MessageKey};
use crate::state::TextField;
use crate::theme::Styles;

use super::modal::picker_rect;

#[derive(Clone, Debug)]
pub struct PaletteEntry {
    pub account: Option<usize>,
    pub folder: Option<String>,
    pub display: String,
    pub kind: FolderKind,
    pub unread: u32,
}

#[derive(Clone, Debug)]
pub struct FolderPaletteState {
    pub input: TextField,
    pub entries: Vec<PaletteEntry>,
    pub matches: Vec<usize>,
    pub selected: usize,
    pub move_keys: Vec<MessageKey>,
}

impl FolderPaletteState {
    pub fn new(
        entries: Vec<PaletteEntry>,
        move_keys: Vec<MessageKey>,
        active: Option<(usize, String)>,
    ) -> Self {
        let mut state = Self {
            input: TextField::new(String::new()),
            entries,
            matches: Vec::new(),
            selected: 0,
            move_keys,
        };
        state.refilter();
        if state.move_keys.is_empty() {
            if let Some((account, folder)) = active {
                if let Some(index) = state.entries.iter().position(|entry| {
                    entry.account == Some(account)
                        && entry.folder.as_deref() == Some(folder.as_str())
                }) {
                    if let Some(position) =
                        state.matches.iter().position(|matched| *matched == index)
                    {
                        state.selected = position;
                    }
                }
            }
        }
        state
    }

    pub fn refilter(&mut self) {
        let query = self.input.value.trim();
        if query.is_empty() {
            self.matches = (0..self.entries.len()).collect();
        } else {
            let matcher = SkimMatcherV2::default().ignore_case();
            let mut scored: Vec<(i64, usize)> = self
                .entries
                .iter()
                .enumerate()
                .filter_map(|(idx, entry)| {
                    fuzzy_score(&matcher, &entry.display, query).map(|score| (score, idx))
                })
                .collect();
            scored.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
            self.matches = scored.into_iter().map(|(_, idx)| idx).collect();
        }
        if self.selected >= self.matches.len() {
            self.selected = self.matches.len().saturating_sub(1);
        }
    }

    pub fn selected_entry(&self) -> Option<&PaletteEntry> {
        self.matches
            .get(self.selected)
            .and_then(|idx| self.entries.get(*idx))
    }

    pub fn move_selection(&mut self, down: bool) {
        if self.matches.is_empty() {
            return;
        }
        self.selected = if down {
            (self.selected + 1) % self.matches.len()
        } else {
            (self.selected + self.matches.len() - 1) % self.matches.len()
        };
    }
}

pub fn render(state: &FolderPaletteState, frame: &mut Frame, area: Rect, styles: &Styles) {
    let rect = picker_rect(area);
    frame.render_widget(Clear, rect);
    let title = if state.move_keys.is_empty() {
        " Folders (Ctrl+K) "
    } else {
        " Move to folder "
    };
    let block = Block::bordered()
        .border_style(styles.border_focused)
        .title(Span::styled(title, styles.accent));
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    let [input_area, list_area, footer_area] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(1),
        Constraint::Length(1),
    ])
    .areas(inner);

    let cursor = state.input.cursor.min(state.input.value.len());
    let (before, after) = state.input.value.split_at(cursor);
    let mut spans = vec![
        Span::styled("> ", styles.accent),
        Span::styled(before.to_string(), styles.text),
    ];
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
    frame.render_widget(Paragraph::new(Line::from(spans)), input_area);

    let mut lines = Vec::new();
    if state.matches.is_empty() {
        lines.push(Line::from(Span::styled(
            "no matching folders",
            styles.muted,
        )));
    }
    let height = list_area.height as usize;
    let start = state.selected.saturating_sub(height.saturating_sub(1));
    for (pos, idx) in state.matches.iter().enumerate().skip(start).take(height) {
        let Some(entry) = state.entries.get(*idx) else {
            continue;
        };
        let selected = pos == state.selected;
        let name_style = if selected {
            styles.active_selected
        } else {
            styles.text
        };
        let icon_style = if selected {
            styles.active_selected
        } else {
            super::icons::folder_style(entry.kind, styles)
        };
        let icon = super::icons::folder_icon(entry.kind);
        let count = format!("{} unread", entry.unread);
        let count_style = if selected {
            styles.active_selected
        } else if entry.unread > 0 {
            styles.unread
        } else {
            styles.muted
        };
        let icon_cell = format!(" {icon}  ");
        let width = list_area.width as usize;
        let used =
            icon_cell.chars().count() + entry.display.chars().count() + count.chars().count();
        let gap = width.saturating_sub(used);
        let gap_style = if selected {
            styles.active_selected
        } else {
            styles.text
        };
        let mut spans = vec![
            Span::styled(icon_cell, icon_style),
            Span::styled(entry.display.clone(), name_style),
            Span::styled(" ".repeat(gap), gap_style),
            Span::styled(count, count_style),
        ];
        if selected {
            spans.push(Span::styled(" ", styles.active_selected));
        }
        lines.push(Line::from(spans));
    }
    frame.render_widget(Paragraph::new(lines), list_area);
    let hint = if state.move_keys.is_empty() {
        "type filter · Up/Down select · Enter open · Esc close"
    } else {
        "type filter · Up/Down select · Enter move · Esc close"
    };
    frame.render_widget(
        Paragraph::new(super::hints::line(hint, styles)),
        footer_area,
    );
}
