use chrono::{Datelike, Local};
use ratatui::Frame;
use ratatui::layout::{Alignment, Rect};
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, List, ListItem, Paragraph};

use crate::app::App;
use crate::mail::Envelope;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum DateBucket {
    Today,
    Yesterday,
    ThisWeek,
    ThisMonth,
    Older,
}

impl DateBucket {
    fn label(self) -> &'static str {
        match self {
            DateBucket::Today => "TODAY",
            DateBucket::Yesterday => "YESTERDAY",
            DateBucket::ThisWeek => "THIS WEEK",
            DateBucket::ThisMonth => "THIS MONTH",
            DateBucket::Older => "OLDER",
        }
    }
}

fn date_bucket(envelope: &Envelope) -> DateBucket {
    let Some(date) = envelope.date else {
        return DateBucket::Older;
    };
    let message_date = date.with_timezone(&Local).date_naive();
    let today = Local::now().date_naive();
    let age = (today - message_date).num_days();
    if age <= 0 {
        DateBucket::Today
    } else if age == 1 {
        DateBucket::Yesterday
    } else if age < 7 {
        DateBucket::ThisWeek
    } else if message_date.year() == today.year() && message_date.month() == today.month() {
        DateBucket::ThisMonth
    } else {
        DateBucket::Older
    }
}

fn truncate(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

pub fn render(app: &mut App, frame: &mut Frame, area: Rect) {
    let styles = app.theme.styles;
    let visible = app.visible.clone();
    let unified = app.selected_folder.is_none();
    let h_margin = app
        .config
        .list_margin_horizontal
        .min(area.width.saturating_sub(1) / 2);
    let content_width = area.width.saturating_sub(h_margin * 2);

    if visible.is_empty() {
        let (icon, text, hint) = if let Some((account, _)) = &app.selected_folder {
            match &app.accounts.get(*account).map(|a| &a.status) {
                Some(crate::app::AccountStatus::Error(err)) => ("!", err.clone(), "Ctrl+R retry"),
                Some(crate::app::AccountStatus::Connecting) => {
                    ("◌", "Loading…".to_string(), "Please wait")
                }
                _ => ("✉", "No messages".to_string(), "Ctrl+R refresh"),
            }
        } else if app.accounts.is_empty() {
            (
                "✉",
                "No accounts configured".to_string(),
                "Press S, then Enter on + Add account",
            )
        } else if !app.filter.is_empty() {
            (
                "⌕",
                "No matching messages".to_string(),
                "Press Esc to clear the filter",
            )
        } else {
            ("✉", "No messages".to_string(), "Ctrl+R refresh")
        };
        let lines = vec![
            Line::from(Span::styled(
                icon,
                styles.accent.add_modifier(Modifier::BOLD),
            )),
            Line::from(Span::styled(text, styles.muted)),
            Line::from(Span::styled(hint, styles.muted)),
        ];
        let height = 3.min(area.height);
        let centered = Rect {
            y: area.y + area.height.saturating_sub(height) / 2,
            height,
            ..area
        };
        frame.render_widget(Paragraph::new(lines).alignment(Alignment::Center), centered);
        return;
    }

    let buckets: Vec<DateBucket> = visible
        .iter()
        .map(|item| date_bucket(&item.envelope))
        .collect();
    let show_headers = !app.threads && {
        let mut distinct: Vec<DateBucket> = buckets.clone();
        distinct.sort_by_key(|bucket| *bucket as u8);
        distinct.dedup();
        distinct.len() > 1
    };

    let mut items: Vec<ListItem<'static>> = Vec::with_capacity(visible.len());
    let mut header_labels: Vec<Option<&'static str>> = Vec::with_capacity(visible.len());
    let mut heights: Vec<u16> = Vec::with_capacity(visible.len());
    let mut group_starts: Vec<usize> = Vec::with_capacity(visible.len());
    let mut current_group = 0usize;
    let mut previous_bucket: Option<DateBucket> = None;
    for (index, item) in visible.iter().enumerate() {
        let envelope = &item.envelope;
        let selected = app.list.selected() == Some(items.len());
        let bulk_selected = app.bulk.contains(&item.key);
        let both = selected && bulk_selected;
        let subject_style = if both {
            styles.selected_active
        } else if selected {
            styles.active_selected
        } else if bulk_selected {
            styles.selected
        } else if envelope.flags.seen {
            styles.read
        } else {
            styles.unread
        };
        let secondary_style = if both {
            styles.selected_active
        } else if selected {
            styles.active_selected
        } else if bulk_selected {
            styles.selected
        } else {
            styles.muted
        };
        let marker = if bulk_selected {
            let check_style = if both {
                styles.selected_active
            } else if selected {
                styles.active_selected
            } else {
                match styles.selected.bg {
                    Some(background) => styles.success.bg(background),
                    None => styles.success,
                }
            };
            Span::styled("✓", check_style)
        } else if envelope.flags.flagged {
            Span::styled(
                "★",
                if selected {
                    styles.active_selected
                } else {
                    styles.warning
                },
            )
        } else if envelope.flags.answered {
            Span::styled(
                "↩",
                if selected {
                    styles.active_selected
                } else {
                    styles.info
                },
            )
        } else if !envelope.flags.seen {
            Span::styled(
                "●",
                if selected {
                    styles.active_selected
                } else {
                    styles.accent
                },
            )
        } else {
            Span::styled(" ", secondary_style)
        };
        let subject_text = truncate(&envelope.subject, content_width.saturating_sub(2) as usize);
        let info = app.thread.get(&item.key);
        let mut subject_spans = vec![Span::styled(" ".repeat(h_margin as usize), subject_style)];
        if let Some(info) = info {
            if info.depth > 0 {
                subject_spans.push(Span::styled("└ ", styles.muted));
            } else if info.count > 1 {
                subject_spans.push(Span::styled(
                    if info.expanded { "▾ " } else { "▸ " },
                    styles.accent,
                ));
            }
        }
        subject_spans.push(marker);
        subject_spans.push(Span::styled(" ", subject_style));
        subject_spans.push(Span::styled(subject_text, subject_style));
        if let Some(info) = info
            && info.count > 1
        {
            subject_spans.push(Span::styled(
                format!(" ({})", info.count),
                if info.depth > 0 {
                    secondary_style
                } else {
                    styles.muted
                },
            ));
        }
        let row_highlight = if both {
            Some(styles.selected_active)
        } else if selected {
            Some(styles.active_selected)
        } else if bulk_selected {
            Some(styles.selected)
        } else {
            None
        };
        if row_highlight.is_some() {
            subject_spans.push(Span::styled(" ".repeat(area.width as usize), subject_style));
        }
        let subject_line = Line::from(subject_spans);

        let mut details_text = format!("  {}", envelope.sender());
        let date = envelope.display_date();
        if !date.is_empty() {
            details_text.push_str("  ·  ");
            details_text.push_str(&date);
        }
        if unified {
            details_text.push_str("  ·  ");
            details_text.push_str(&item.account_name);
        }
        details_text = truncate(&details_text, content_width as usize);
        let mut details = vec![
            Span::styled(" ".repeat(h_margin as usize), secondary_style),
            Span::styled(details_text, secondary_style),
        ];
        if row_highlight.is_some() {
            details.push(Span::styled(
                " ".repeat(area.width as usize),
                secondary_style,
            ));
        }
        let detail_line = Line::from(details);
        let spacer = Line::default();

        let mut lines = Vec::with_capacity(4);
        let bucket = buckets[index];
        let header = if show_headers && previous_bucket != Some(bucket) {
            lines.push(Line::default());
            current_group = index;
            Some(bucket.label())
        } else {
            None
        };
        previous_bucket = Some(bucket);
        header_labels.push(header);
        group_starts.push(current_group);
        heights.push(if header.is_some() { 4 } else { 3 });
        lines.push(subject_line);
        lines.push(detail_line);
        lines.push(spacer);
        items.push(ListItem::new(lines));
    }

    if app.list.selected().is_none() {
        app.list.select(Some(0));
    }

    let mut list_area = area;
    let mut offset = 0usize;
    let mut sticky_label: Option<&'static str> = None;
    for attempt in 0..2 {
        if attempt > 0 {
            super::clear_to_base(frame, area, &styles);
        }
        let list = List::new(items.clone());
        frame.render_stateful_widget(list, list_area, &mut app.list);
        offset = app.list.offset();
        let sticky = show_headers
            && group_starts
                .get(offset)
                .map(|start| *start < offset)
                .unwrap_or(false);
        if !sticky {
            sticky_label = None;
            break;
        }
        sticky_label = Some(buckets[group_starts[offset]].label());
        if list_area == area && area.height > 1 {
            // Reserve the pinned row so no message is partially covered.
            list_area = Rect {
                x: area.x,
                y: area.y + 1,
                width: area.width,
                height: area.height - 1,
            };
        } else {
            break;
        }
    }

    if show_headers {
        let screen = frame.area();
        let mut y = list_area.y;
        for index in offset..header_labels.len() {
            if y >= list_area.bottom() {
                break;
            }
            if let Some(label) = header_labels[index] {
                render_bar(frame, screen, y, h_margin, label, styles);
            }
            y += heights[index];
        }
        if let Some(label) = sticky_label {
            render_bar(frame, screen, area.y, h_margin, label, styles);
        }
    }
}

fn render_bar(
    frame: &mut Frame,
    screen: Rect,
    y: u16,
    indent: u16,
    label: &str,
    styles: crate::theme::Styles,
) {
    let bar_area = Rect {
        x: screen.x,
        y,
        width: screen.width,
        height: 1,
    };
    super::clear_to_base(frame, bar_area, &styles);
    frame.render_widget(Block::default().style(styles.date_bar), bar_area);
    let line = Line::from(vec![
        Span::styled(" ".repeat(indent as usize), styles.date_bar),
        Span::styled(
            format!(" {label} "),
            styles.date_bar_label.add_modifier(Modifier::BOLD),
        ),
    ]);
    frame.render_widget(Paragraph::new(line), bar_area);
}
