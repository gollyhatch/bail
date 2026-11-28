use fuzzy_matcher::skim::SkimMatcherV2;
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Paragraph};

use crate::filter::fuzzy_score;
use crate::state::TextField;
use crate::theme::Styles;

use super::modal::picker_rect;

#[derive(Clone, Debug)]
pub struct LinkPickerState {
    pub urls: Vec<String>,
    pub input: TextField,
    pub matches: Vec<usize>,
    pub selected: usize,
}

impl LinkPickerState {
    pub fn new(urls: Vec<String>) -> Self {
        let mut state = Self {
            urls,
            input: TextField::new(String::new()),
            matches: Vec::new(),
            selected: 0,
        };
        state.refilter();
        state
    }

    pub fn refilter(&mut self) {
        let query = self.input.value.trim();
        if query.is_empty() {
            self.matches = (0..self.urls.len()).collect();
        } else {
            let matcher = SkimMatcherV2::default().ignore_case();
            let mut scored: Vec<(i64, usize)> = self
                .urls
                .iter()
                .enumerate()
                .filter_map(|(index, url)| {
                    fuzzy_score(&matcher, url, query).map(|score| (score, index))
                })
                .collect();
            scored.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
            self.matches = scored.into_iter().map(|(_, index)| index).collect();
        }
        if self.selected >= self.matches.len() {
            self.selected = self.matches.len().saturating_sub(1);
        }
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

    pub fn selected_url(&self) -> Option<String> {
        self.matches
            .get(self.selected)
            .and_then(|index| self.urls.get(*index))
            .cloned()
    }
}

pub fn render(state: &LinkPickerState, frame: &mut Frame, area: Rect, styles: &Styles) {
    let rect = picker_rect(area);
    frame.render_widget(Clear, rect);
    let block = Block::bordered()
        .border_style(styles.border_focused)
        .title(Span::styled(" Links (L) ", styles.accent));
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
    let mut input_spans = vec![
        Span::styled("> ", styles.accent),
        Span::styled(before.to_string(), styles.text),
    ];
    let mut chars = after.chars();
    if let Some(ch) = chars.next() {
        input_spans.push(Span::styled(
            ch.to_string(),
            Style::default().add_modifier(ratatui::style::Modifier::REVERSED),
        ));
        input_spans.push(Span::styled(chars.collect::<String>(), styles.text));
    } else {
        input_spans.push(Span::styled(
            " ",
            Style::default().add_modifier(ratatui::style::Modifier::REVERSED),
        ));
    }
    if state.input.value.is_empty() {
        input_spans.push(Span::styled("  type to filter links", styles.muted));
    }
    frame.render_widget(Paragraph::new(Line::from(input_spans)), input_area);

    let height = list_area.height as usize;
    let start = state.selected.saturating_sub(height.saturating_sub(1));
    let mut lines = Vec::new();
    if state.matches.is_empty() {
        lines.push(Line::from(Span::styled(
            if state.urls.is_empty() {
                "No links in this message"
            } else {
                "No matching links"
            },
            styles.muted,
        )));
    }
    for (position, index) in state.matches.iter().enumerate().skip(start).take(height) {
        let Some(url) = state.urls.get(*index) else {
            continue;
        };
        let selected = position == state.selected;
        let url_style = if selected {
            styles.active_selected
        } else {
            styles
                .info
                .add_modifier(ratatui::style::Modifier::UNDERLINED)
        };
        let mut spans = vec![
            Span::styled("  ", if selected { url_style } else { styles.muted }),
            Span::styled(url.clone(), url_style),
        ];
        if selected {
            let used = 2 + url.chars().count();
            let padding = (list_area.width as usize).saturating_sub(used);
            spans.push(Span::styled(" ".repeat(padding), styles.active_selected));
        }
        lines.push(Line::from(spans));
    }
    frame.render_widget(Paragraph::new(lines), list_area);
    frame.render_widget(
        Paragraph::new(super::hints::line(
            "type filter · Up/Down select · Enter open · Esc close",
            styles,
        )),
        footer_area,
    );
}
