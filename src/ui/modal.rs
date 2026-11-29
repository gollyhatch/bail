use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Paragraph};

use crate::state::{AttachmentPickerState, ConfirmState, FilterPrompt, PasswordPrompt};
use crate::theme::Styles;

/// Center a modal, capping at 90% of the screen in both directions.
pub fn centered_rect(max_width: u16, max_height: u16, area: Rect) -> Rect {
    centered_percent(max_width, max_height, area, 90, 90)
}

/// Center a picker, capping at 70% of the screen in both directions.
pub fn picker_rect(area: Rect) -> Rect {
    centered_percent(80, 24, area, 70, 70)
}

fn centered_percent(max_width: u16, max_height: u16, area: Rect, pct_w: u16, pct_h: u16) -> Rect {
    let width = max_width
        .min(area.width.saturating_mul(pct_w) / 100)
        .min(area.width);
    let height = max_height
        .min(area.height.saturating_mul(pct_h) / 100)
        .min(area.height);
    Rect {
        x: area.x + area.width.saturating_sub(width) / 2,
        y: area.y + area.height.saturating_sub(height) / 2,
        width,
        height,
    }
}

fn block_for<'a>(title: &str, styles: &Styles) -> Block<'a> {
    Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(styles.border_focused)
        .title(Span::styled(format!(" {title} "), styles.accent))
}

fn input_line(value: &str, cursor: usize) -> Line<'static> {
    let cursor = cursor.min(value.len());
    let (before, after) = value.split_at(cursor);
    let mut spans = vec![Span::raw(before.to_string())];
    let mut chars = after.chars();
    if let Some(ch) = chars.next() {
        spans.push(Span::styled(
            ch.to_string(),
            Style::default().add_modifier(Modifier::REVERSED),
        ));
        spans.push(Span::raw(chars.collect::<String>()));
    } else {
        spans.push(Span::styled(
            " ",
            Style::default().add_modifier(Modifier::REVERSED),
        ));
    }
    Line::from(spans)
}

pub fn render_filter_prompt(state: &FilterPrompt, frame: &mut Frame, area: Rect, styles: &Styles) {
    let rect = Rect {
        x: area.x,
        y: area.bottom().saturating_sub(1),
        width: area.width,
        height: 1,
    };
    super::clear_to_base(frame, rect, styles);
    let mut spans = vec![Span::styled(" Filter: ", styles.accent)];
    let cursor = state.input.cursor.min(state.input.value.len());
    let (before, after) = state.input.value.split_at(cursor);
    spans.push(Span::styled(before.to_string(), styles.text));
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
    spans.push(Span::raw("   "));
    super::hints::push_spans(&mut spans, "Enter apply · Esc cancel", styles);
    frame.render_widget(Paragraph::new(Line::from(spans)).style(styles.panel), rect);
}

/// Single-line prompt at the bottom of the screen (recipient, subject, …).
fn render_line_prompt(
    label: String,
    input: &crate::state::TextField,
    error: Option<&str>,
    hint: &str,
    frame: &mut Frame,
    area: Rect,
    styles: &Styles,
) {
    let rect = Rect {
        x: area.x,
        y: area.bottom().saturating_sub(1),
        width: area.width,
        height: 1,
    };
    super::clear_to_base(frame, rect, styles);
    let mut spans = vec![Span::styled(label, styles.accent)];
    let cursor = input.cursor.min(input.value.len());
    let (before, after) = input.value.split_at(cursor);
    spans.push(Span::styled(before.to_string(), styles.text));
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
    spans.push(Span::raw("   "));
    match error {
        Some(error) => spans.push(Span::styled(error.to_string(), styles.error)),
        None => super::hints::push_spans(&mut spans, hint, styles),
    }
    frame.render_widget(Paragraph::new(Line::from(spans)).style(styles.panel), rect);
}

/// Single-line prompt for adding a To/Cc/Bcc recipient in the compose view.
pub fn render_recipient_prompt(
    state: &crate::state::RecipientPrompt,
    frame: &mut Frame,
    area: Rect,
    styles: &Styles,
) {
    render_line_prompt(
        format!(" {} recipient: ", state.kind.title()),
        &state.input,
        state.error.as_deref(),
        "Enter add · Esc cancel",
        frame,
        area,
        styles,
    );
}

/// Single-line prompt for editing the compose subject.
pub fn render_subject_prompt(
    state: &crate::state::SubjectPrompt,
    frame: &mut Frame,
    area: Rect,
    styles: &Styles,
) {
    render_line_prompt(
        " Subject: ".to_string(),
        &state.input,
        state.error.as_deref(),
        "Enter apply · Esc cancel",
        frame,
        area,
        styles,
    );
}

pub fn render_confirm(state: &ConfirmState, frame: &mut Frame, area: Rect, styles: &Styles) {
    let rect = centered_percent(60, 7, area, 80, 80);
    super::clear_to_base(frame, rect, styles);
    let block = block_for("Confirm", styles);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    let [text_area, hint_area] =
        Layout::vertical([Constraint::Min(1), Constraint::Length(1)]).areas(inner);
    frame.render_widget(
        Paragraph::new(state.prompt.clone())
            .wrap(ratatui::widgets::Wrap { trim: true })
            .style(styles.text),
        text_area,
    );
    frame.render_widget(
        Paragraph::new(super::hints::line("y/Enter confirm · n/Esc cancel", styles)),
        hint_area,
    );
}

pub fn render_password(
    prompt: &PasswordPrompt,
    account_name: &str,
    frame: &mut Frame,
    area: Rect,
    styles: &Styles,
) {
    let rect = centered_percent(60, 5, area, 80, 80);
    super::clear_to_base(frame, rect, styles);
    let block = block_for("Password required", styles);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    let [label_area, input_area] =
        Layout::vertical([Constraint::Length(1), Constraint::Min(1)]).areas(inner);
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            format!("Password for {account_name}"),
            styles.muted,
        ))),
        label_area,
    );
    let masked = prompt.input.masked();
    frame.render_widget(
        Paragraph::new(input_line(&masked, masked.len())),
        input_area,
    );
}

pub fn render_attachment_picker(
    state: &AttachmentPickerState,
    frame: &mut Frame,
    area: Rect,
    styles: &Styles,
) {
    let rect = picker_rect(area);
    super::clear_to_base(frame, rect, styles);
    let block = block_for("Save attachment", styles);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    let mut lines = Vec::new();
    for (idx, name) in state.names.iter().enumerate() {
        let selected = idx == state.selected;
        lines.push(Line::from(Span::styled(
            name.clone(),
            if selected {
                styles.active_selected
            } else {
                styles.text
            },
        )));
    }
    if lines.is_empty() {
        lines.push(Line::from(Span::styled("no attachments", styles.muted)));
    }
    frame.render_widget(Paragraph::new(lines), inner);
}
