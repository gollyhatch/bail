use html2text::render::RichAnnotation;
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};

use crate::app::{App, ReaderState};
use crate::mail::ParsedMessage;
use crate::theme::Styles;
use crate::ui::link_picker::LinkEntry;

impl ReaderState {
    pub fn new(key: crate::mail::MessageKey) -> Self {
        Self {
            key,
            message: None,
            loading: true,
            scroll: 0,
            wrap_width: 0,
            wrapped: Vec::new(),
            links: Vec::new(),
            html_rendered: false,
        }
    }

    pub fn set_message(&mut self, message: ParsedMessage) {
        self.message = Some(message);
        self.loading = false;
        self.wrap_width = 0;
    }

    pub fn rewrap(&mut self, width: u16, styles: &Styles) {
        let width = width.max(20) as usize;
        self.wrap_width = width as u16;
        let Some(message) = &self.message else {
            self.wrapped.clear();
            self.links.clear();
            self.html_rendered = false;
            return;
        };

        let mut lines = Vec::new();
        let mut links = Vec::new();
        let mut html_rendered = false;
        if let Some(html) = message.html.as_deref() {
            if let Some((html_lines, html_links)) = rich_html_lines(html, width, styles) {
                lines = html_lines;
                links = html_links;
                html_rendered = true;
            }
        }
        if !html_rendered {
            lines = plain_lines(&message.text, width, styles);
        }
        for link in text_links(&message.text) {
            if !links.iter().any(|existing| existing.url == link.url) {
                links.push(link);
            }
        }

        if !links.is_empty() {
            lines.push(Line::default());
            lines.push(Line::from(Span::styled(
                "LINKS",
                styles.accent.add_modifier(Modifier::BOLD),
            )));
            for (index, link) in links.iter().enumerate() {
                let mut spans = vec![
                    Span::styled(format!("[{}] ", index + 1), styles.muted),
                    Span::styled(
                        link.label.clone(),
                        styles.info.add_modifier(Modifier::UNDERLINED),
                    ),
                ];
                if link.label != link.url {
                    spans.push(Span::styled(format!(" <{}>", link.url), styles.muted));
                }
                lines.push(Line::from(spans));
            }
        }

        if !message.attachments.is_empty() {
            lines.push(Line::default());
            lines.push(Line::from(Span::styled(
                "ATTACHMENTS",
                styles.accent.add_modifier(Modifier::BOLD),
            )));
            for (index, attachment) in message.attachments.iter().enumerate() {
                lines.push(Line::from(vec![
                    Span::styled(format!("[{}] ", index + 1), styles.accent),
                    Span::styled(attachment.name.clone(), styles.text),
                    Span::styled(
                        format!(" ({}, {})", attachment.mime, attachment.size_label()),
                        styles.muted,
                    ),
                ]));
            }
        }

        self.wrapped = lines;
        self.links = links;
        self.html_rendered = html_rendered;
    }

    pub fn max_scroll(&self, height: u16) -> u16 {
        self.wrapped
            .len()
            .saturating_sub(height as usize)
            .min(u16::MAX as usize) as u16
    }
}

fn text_links(text: &str) -> Vec<LinkEntry> {
    let mut links: Vec<LinkEntry> = Vec::new();
    for token in text.split_whitespace() {
        let candidate = token
            .trim_start_matches(|ch: char| matches!(ch, '<' | '(' | '[' | '"' | '\''))
            .trim_end_matches(|ch: char| {
                matches!(
                    ch,
                    '>' | ')' | ']' | '"' | '\'' | ',' | '.' | ';' | '!' | '?'
                )
            });
        if (candidate.starts_with("http://")
            || candidate.starts_with("https://")
            || candidate.starts_with("mailto:"))
            && !links.iter().any(|link| link.url == candidate)
        {
            links.push(LinkEntry {
                label: candidate.to_string(),
                url: candidate.to_string(),
            });
        }
    }
    links
}

fn plain_lines(text: &str, width: usize, styles: &Styles) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    for line in text.lines() {
        if line.trim().is_empty() {
            lines.push(Line::default());
            continue;
        }
        let style = if line.trim_start().starts_with('>') {
            styles.muted
        } else {
            styles.text
        };
        for wrapped in textwrap::wrap(line, width) {
            lines.push(Line::from(Span::styled(wrapped.into_owned(), style)));
        }
    }
    lines
}

fn rich_html_lines(
    html: &str,
    width: usize,
    styles: &Styles,
) -> Option<(Vec<Line<'static>>, Vec<LinkEntry>)> {
    let rendered = html2text::from_read_rich(html.as_bytes(), width).ok()?;
    if rendered.is_empty() {
        return None;
    }
    let mut lines = Vec::with_capacity(rendered.len());
    let mut links: Vec<LinkEntry> = Vec::new();
    for tagged in rendered {
        let mut spans = Vec::new();
        for part in tagged.tagged_strings() {
            if part.s.is_empty() {
                continue;
            }
            let mut style = styles.text;
            for annotation in &part.tag {
                match annotation {
                    RichAnnotation::Strong => style = style.add_modifier(Modifier::BOLD),
                    RichAnnotation::Emphasis => style = style.add_modifier(Modifier::ITALIC),
                    RichAnnotation::Strikeout => {
                        style = style.add_modifier(Modifier::CROSSED_OUT);
                    }
                    RichAnnotation::Code | RichAnnotation::Preformat(_) => {
                        style = styles.accent;
                    }
                    RichAnnotation::Link(url) => {
                        style = styles.accent.add_modifier(Modifier::UNDERLINED);
                        let label = part.s.trim();
                        if let Some(link) = links.iter_mut().find(|link| link.url == *url) {
                            if link.label == link.url && !label.is_empty() {
                                link.label = label.to_string();
                            }
                        } else {
                            links.push(LinkEntry {
                                label: if label.is_empty() {
                                    url.clone()
                                } else {
                                    label.to_string()
                                },
                                url: url.clone(),
                            });
                        }
                    }
                    RichAnnotation::Image(_) => {
                        style = styles.muted.add_modifier(Modifier::ITALIC);
                    }
                    _ => {}
                }
            }
            spans.push(Span::styled(part.s.clone(), style));
        }
        lines.push(Line::from(spans));
    }
    Some((lines, links))
}

pub fn render(app: &mut App, frame: &mut Frame, area: Rect) {
    let styles = app.theme.styles;
    let Some(reader) = app.reader.as_mut() else {
        return;
    };
    let title = match reader
        .message
        .as_ref()
        .map(|message| message.envelope.subject.clone())
        .or_else(|| {
            app.visible
                .iter()
                .find(|item| item.key == reader.key)
                .map(|item| item.envelope.subject.clone())
        }) {
        Some(subject) => format!(" Reading: {subject} "),
        None => " Reading ".to_string(),
    };
    let block = Block::bordered()
        .border_style(styles.border_focused)
        .title(Span::styled(title, styles.accent));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.height == 0 || inner.width == 0 {
        return;
    }

    if reader.message.is_none() {
        frame.render_widget(
            Paragraph::new(if reader.loading {
                "Loading message…"
            } else {
                "Message unavailable"
            })
            .style(styles.muted),
            inner,
        );
        return;
    }
    let headers = reader
        .message
        .as_ref()
        .map(|message| message.headers.clone())
        .unwrap_or_default();

    let horizontal = if inner.width > 12 { 2 } else { 0 };
    let content = Rect {
        x: inner.x + horizontal,
        y: inner.y,
        width: inner.width.saturating_sub(horizontal * 2),
        height: inner.height,
    };
    let body_width = content.width;
    if reader.wrap_width != body_width {
        reader.rewrap(body_width, &styles);
    }

    let note = u16::from(reader.html_rendered);
    let header_height = (headers.len() as u16 + note + 1).min(content.height.saturating_sub(1));
    let [header_area, body_area] =
        Layout::vertical([Constraint::Length(header_height), Constraint::Min(1)]).areas(content);

    let mut header_lines: Vec<Line<'static>> = Vec::new();
    for (name, value) in &headers {
        let value_style = if name == "Subject" {
            styles.text.add_modifier(Modifier::BOLD)
        } else {
            styles.text
        };
        header_lines.push(Line::from(vec![
            Span::styled(format!("{name:<9}"), styles.muted),
            Span::styled(value.clone(), value_style),
        ]));
    }
    if reader.html_rendered {
        header_lines.push(Line::from(Span::styled(
            "HTML mail rendered as text",
            styles.info,
        )));
    }
    header_lines.push(Line::from(Span::styled(
        "─".repeat(content.width as usize),
        styles.muted,
    )));
    let visible_headers: Vec<Line<'static>> = header_lines
        .into_iter()
        .take(header_area.height as usize)
        .collect();
    frame.render_widget(Paragraph::new(visible_headers), header_area);

    let max_scroll = reader.max_scroll(body_area.height);
    if reader.scroll > max_scroll {
        reader.scroll = max_scroll;
    }
    let scroll = reader.scroll;
    frame.render_widget(
        Paragraph::new(reader.wrapped.clone()).scroll((scroll, 0)),
        body_area,
    );
}
