use ratatui::text::{Line, Span};

use crate::theme::Styles;

/// Render compact `key description · key description` hints, highlighting the
/// key part of every segment with the theme's key style.
pub fn push_spans(spans: &mut Vec<Span<'static>>, text: &str, styles: &Styles) {
    for (index, segment) in text.split(" · ").enumerate() {
        if index > 0 {
            spans.push(Span::styled(" · ", styles.muted));
        }
        match segment.split_once(' ') {
            Some((key, description)) if !description.is_empty() => {
                spans.push(Span::styled(key.to_string(), styles.key));
                spans.push(Span::raw(" "));
                spans.push(Span::styled(description.to_string(), styles.muted));
            }
            _ => spans.push(Span::styled(segment.to_string(), styles.key)),
        }
    }
}

pub fn line(text: &str, styles: &Styles) -> Line<'static> {
    let mut spans = Vec::new();
    push_spans(&mut spans, text, styles);
    Line::from(spans)
}

pub fn push_key(spans: &mut Vec<Span<'static>>, key: &str, description: &str, styles: &Styles) {
    spans.push(Span::styled(key.to_string(), styles.key));
    spans.push(Span::raw(" "));
    spans.push(Span::styled(description.to_string(), styles.muted));
}
