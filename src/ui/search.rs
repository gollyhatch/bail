use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};

use crate::state::{SearchFocus, SearchState};
use crate::theme::Styles;

pub fn render(state: &SearchState, frame: &mut Frame, area: Rect, styles: &Styles) {
    let rect = super::modal::centered_rect(80, 20, area);
    super::clear_to_base(frame, rect, styles);
    let block = super::rounded_block(Block::bordered())
        .style(styles.base)
        .border_style(styles.border_focused)
        .title(Span::styled(" Search ", styles.accent));
    let inner = block.inner(rect);
    frame.render_widget(block, rect);

    let [input_area, results_area, footer_area] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(1),
        Constraint::Length(1),
    ])
    .areas(inner);

    frame.render_widget(Paragraph::new(input_line(state, styles)), input_area);

    let mut lines: Vec<Line<'static>> = Vec::new();
    if state.running {
        lines.push(Line::from(Span::styled("searching…", styles.muted)));
    }
    if let Some(error) = &state.error {
        lines.push(Line::from(Span::styled(error.clone(), styles.error)));
    }
    for (index, hit) in state.hits.iter().enumerate() {
        let selected = state.focus == SearchFocus::Results && index == state.selected;
        let style = if selected {
            styles.active_selected
        } else {
            styles.text
        };
        let detail = if hit.date.is_empty() {
            format!("  ·  {}", hit.sender)
        } else {
            format!("  ·  {}  ·  {}", hit.sender, hit.date)
        };
        lines.push(Line::from(vec![
            Span::styled(" ", style),
            Span::styled(hit.subject.clone(), style),
            Span::styled(detail, if selected { style } else { styles.muted }),
        ]));
    }
    if lines.is_empty() {
        lines.push(Line::from(Span::styled(
            "type a query and press Enter",
            styles.muted,
        )));
    }
    let visible = results_area.height.max(1) as usize;
    let offset = state.selected.saturating_sub(visible.saturating_sub(1));
    frame.render_widget(
        Paragraph::new(lines).scroll((offset.min(u16::MAX as usize) as u16, 0)),
        results_area,
    );

    frame.render_widget(
        Paragraph::new(super::hints::line(
            "Enter search · Tab results · j/k pick · Enter open · Esc close",
            styles,
        )),
        footer_area,
    );
}

fn input_line(state: &SearchState, styles: &Styles) -> Line<'static> {
    let mut spans = vec![Span::styled(" ⌕ ", styles.accent)];
    let cursor = state.input.cursor.min(state.input.value.len());
    let (before, after) = state.input.value.split_at(cursor);
    spans.push(Span::styled(before.to_string(), styles.text));
    let mut chars = after.chars();
    if state.focus == SearchFocus::Input {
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
    } else {
        spans.push(Span::styled(after.to_string(), styles.text));
    }
    Line::from(spans)
}
