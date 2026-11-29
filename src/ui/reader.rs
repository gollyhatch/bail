use html2text::render::RichAnnotation;
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect, Size};
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};

use crate::app::{App, ReaderState};
use crate::mail::ParsedMessage;
use crate::theme::Styles;
use crate::ui::link_picker::LinkEntry;
use ratatui_image::Resize;
use ratatui_image::picker::Picker;
use ratatui_image::protocol::Protocol;

const IMAGE_HEIGHT: u16 = 8;
const MAX_IMAGES: usize = 3;

pub struct ReaderImage {
    pub protocol: Protocol,
}

impl ReaderState {
    pub fn new(key: crate::mail::MessageKey) -> Self {
        Self {
            key,
            message: None,
            loading: true,
            scroll: 0,
            show_full_headers: false,
            wrap_width: 0,
            wrapped: Vec::new(),
            links: Vec::new(),
            html_rendered: false,
            images: Vec::new(),
            image_target: None,
        }
    }

    pub fn set_message(&mut self, message: ParsedMessage) {
        self.message = Some(message);
        self.loading = false;
        self.wrap_width = 0;
        self.clear_images();
    }

    pub fn clear_images(&mut self) {
        self.images.clear();
        self.image_target = None;
    }

    pub fn prepare_images(&mut self, picker: &Picker, width: u16) {
        let count = self
            .message
            .as_ref()
            .map(|message| {
                message
                    .attachments
                    .iter()
                    .filter(|attachment| {
                        attachment.mime.starts_with("image/") && !attachment.data.is_empty()
                    })
                    .count()
                    .min(MAX_IMAGES)
            })
            .unwrap_or(0);
        let target = (width, count as u16);
        if self.image_target == Some(target) {
            return;
        }
        self.image_target = Some(target);
        self.images.clear();
        if width == 0 || count == 0 {
            return;
        }
        let Some(message) = self.message.as_ref() else {
            return;
        };
        let slot_width = (width / count as u16).max(1);
        for attachment in message
            .attachments
            .iter()
            .filter(|attachment| {
                attachment.mime.starts_with("image/") && !attachment.data.is_empty()
            })
            .take(MAX_IMAGES)
        {
            let Ok(image) = image::load_from_memory(&attachment.data) else {
                continue;
            };
            let Ok(protocol) = picker.new_protocol(
                image,
                Size::new(slot_width, IMAGE_HEIGHT),
                Resize::Scale(Some(ratatui_image::FilterType::Triangle)),
            ) else {
                continue;
            };
            self.images.push(ReaderImage { protocol });
        }
    }

    pub fn image_gallery_height(&self, body_height: u16) -> u16 {
        if self.images.is_empty() {
            return 0;
        }
        let height = IMAGE_HEIGHT.min(body_height.saturating_sub(3));
        if height >= 3 { height } else { 0 }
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
        if let Some(html) = message.html.as_deref()
            && let Some((html_lines, html_links)) = rich_html_lines(html, width, styles)
        {
            lines = html_lines;
            links = html_links;
            html_rendered = true;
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
            .trim_start_matches(['<', '(', '[', '"', '\''])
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
    if app.images_enabled {
        let width = area.width.saturating_sub(6);
        app.prepare_reader_images(width);
    }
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
    let block = super::rounded_block(Block::bordered())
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
        .map(|message| {
            if reader.show_full_headers && !message.raw_headers.is_empty() {
                message.raw_headers.clone()
            } else {
                message.headers.clone()
            }
        })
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
    let newsletter = reader
        .message
        .as_ref()
        .is_some_and(|message| message.envelope.newsletter) as u16;
    let header_height =
        (headers.len() as u16 + note + newsletter + 1).min(content.height.saturating_sub(1));
    let [header_area, body_area] =
        Layout::vertical([Constraint::Length(header_height), Constraint::Min(1)]).areas(content);
    let gallery_height = if app.images_enabled {
        reader.image_gallery_height(body_area.height)
    } else {
        0
    };
    let (text_area, gallery_area) = if gallery_height > 0 {
        let [text, gallery] =
            Layout::vertical([Constraint::Min(1), Constraint::Length(gallery_height)])
                .areas(body_area);
        (text, gallery)
    } else {
        (
            body_area,
            Rect {
                x: body_area.x,
                y: body_area.bottom(),
                width: body_area.width,
                height: 0,
            },
        )
    };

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
    if let Some(message) = reader.message.as_ref()
        && message.envelope.newsletter
    {
        let label = if message.envelope.unsubscribe.is_some() {
            "Newsletter · U unsubscribe"
        } else {
            "Newsletter"
        };
        header_lines.push(Line::from(Span::styled(label, styles.warning)));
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

    let max_scroll = reader.max_scroll(text_area.height);
    if reader.scroll > max_scroll {
        reader.scroll = max_scroll;
    }
    let scroll = reader.scroll;
    frame.render_widget(
        Paragraph::new(reader.wrapped.clone()).scroll((scroll, 0)),
        text_area,
    );

    if gallery_height > 0 && !reader.images.is_empty() {
        let count = reader.images.len() as u16;
        let slot_width = gallery_area.width / count.max(1);
        let mut x = gallery_area.x;
        for (index, image) in reader.images.iter().enumerate() {
            let width = if index + 1 == count as usize {
                gallery_area.right().saturating_sub(x)
            } else {
                slot_width
            };
            let size = image.protocol.size();
            let image_area = Rect {
                x: x + width.saturating_sub(size.width) / 2,
                y: gallery_area.y,
                width: size.width.min(width),
                height: size.height.min(gallery_area.height),
            };
            frame.render_widget(
                ratatui_image::Image::new(&image.protocol).allow_clipping(true),
                image_area,
            );
            x = x.saturating_add(slot_width);
        }
    }
}
