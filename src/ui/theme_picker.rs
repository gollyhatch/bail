use opaline::ThemeInfo;
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph, Wrap};

use crate::state::TextField;
use crate::theme::{AppTheme, Styles};

pub struct ThemePickerState {
    pub input: TextField,
    pub themes: Vec<ThemeInfo>,
    pub matches: Vec<usize>,
    pub selected: usize,
    pub previous: AppTheme,
}

impl std::fmt::Debug for ThemePickerState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ThemePickerState")
            .field("input", &self.input)
            .field("selected", &self.selected)
            .field("previous", &self.previous.name)
            .finish()
    }
}

impl ThemePickerState {
    pub fn new(previous: AppTheme) -> Self {
        let mut themes = opaline::list_available_themes();
        themes.sort_by(|a, b| {
            let order = match (&a.variant, &b.variant) {
                (opaline::schema::ThemeVariant::Dark, opaline::schema::ThemeVariant::Light) => {
                    std::cmp::Ordering::Less
                }
                (opaline::schema::ThemeVariant::Light, opaline::schema::ThemeVariant::Dark) => {
                    std::cmp::Ordering::Greater
                }
                _ => std::cmp::Ordering::Equal,
            };
            order.then_with(|| a.display_name.cmp(&b.display_name))
        });
        let matches: Vec<usize> = (0..themes.len()).collect();
        let mut state = Self {
            input: TextField::new(String::new()),
            themes,
            matches,
            selected: 0,
            previous,
        };
        if let Some(index) = state.themes.iter().position(|theme| {
            theme.name == state.previous.name
                || theme.display_name == state.previous.theme.meta.name
        }) && let Some(position) = state.matches.iter().position(|matched| *matched == index)
        {
            state.selected = position;
        }
        state
    }

    pub fn refilter(&mut self) {
        let query = self.input.value.to_lowercase();
        if query.trim().is_empty() {
            self.matches = (0..self.themes.len()).collect();
        } else {
            self.matches = self
                .themes
                .iter()
                .enumerate()
                .filter(|(_, theme)| {
                    theme.display_name.to_lowercase().contains(&query)
                        || theme.author.to_lowercase().contains(&query)
                        || theme.name.to_lowercase().contains(&query)
                })
                .map(|(index, _)| index)
                .collect();
        }
        self.selected = 0;
    }

    pub fn selected_theme(&self) -> Option<&ThemeInfo> {
        self.matches
            .get(self.selected)
            .and_then(|index| self.themes.get(*index))
    }

    pub fn move_selection(&mut self, down: bool) {
        if self.matches.is_empty() {
            return;
        }
        if down {
            if self.selected + 1 < self.matches.len() {
                self.selected += 1;
            }
        } else {
            self.selected = self.selected.saturating_sub(1);
        }
    }
}

fn dialog_rect(area: Rect) -> Rect {
    let width = 70.min(area.width * 70 / 100).min(area.width);
    let height = 18.min(area.height * 60 / 100).min(area.height);
    Rect {
        x: area.x + area.width.saturating_sub(width) / 2,
        y: area.y + area.height.saturating_sub(height) / 2,
        width,
        height,
    }
}

fn filter_line(state: &ThemePickerState, styles: &Styles) -> Line<'static> {
    let cursor = state.input.cursor.min(state.input.value.len());
    let (before, after) = state.input.value.split_at(cursor);
    let mut spans = vec![
        Span::styled(" Filter: ", styles.muted),
        Span::styled(before.to_string(), styles.accent),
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
    Line::from(spans)
}

fn render_list(state: &ThemePickerState, frame: &mut Frame, area: Rect, styles: &Styles) {
    let [filter_area, body_area, footer_area] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(1),
        Constraint::Length(1),
    ])
    .areas(area);
    frame.render_widget(Paragraph::new(filter_line(state, styles)), filter_area);

    let mut rows: Vec<Line<'static>> = Vec::new();
    let mut selected_row = 0usize;
    let mut last_variant: Option<opaline::schema::ThemeVariant> = None;
    for (position, index) in state.matches.iter().enumerate() {
        let Some(theme) = state.themes.get(*index) else {
            continue;
        };
        if last_variant != Some(theme.variant) {
            let label = match theme.variant {
                opaline::schema::ThemeVariant::Dark => " Dark themes",
                opaline::schema::ThemeVariant::Light => " Light themes",
            };
            rows.push(Line::from(Span::styled(
                label,
                styles.muted.add_modifier(Modifier::ITALIC),
            )));
            last_variant = Some(theme.variant);
        }
        let selected = position == state.selected;
        if selected {
            selected_row = rows.len();
        }
        let marker = if selected { "  > " } else { "    " };
        rows.push(Line::from(vec![
            Span::styled(
                marker,
                if selected {
                    styles.accent
                } else {
                    styles.muted
                },
            ),
            Span::styled(
                theme.display_name.clone(),
                if selected {
                    styles.active_selected
                } else {
                    styles.text
                },
            ),
        ]));
    }
    if rows.is_empty() {
        rows.push(Line::from(Span::styled(
            " no matching themes",
            styles.muted,
        )));
    }

    let height = body_area.height as usize;
    let offset = selected_row.saturating_sub(height.saturating_sub(1));
    let visible: Vec<Line<'static>> = rows.into_iter().skip(offset).take(height).collect();
    frame.render_widget(Paragraph::new(visible), body_area);

    let mut footer = vec![Span::styled(
        format!(
            " {}/{}  ",
            if state.matches.is_empty() {
                0
            } else {
                state.selected + 1
            },
            state.matches.len()
        ),
        styles.muted,
    )];
    super::hints::push_spans(&mut footer, "↑↓ preview · Enter apply · Esc cancel", styles);
    frame.render_widget(Paragraph::new(Line::from(footer)), footer_area);
}

fn render_preview(state: &ThemePickerState, frame: &mut Frame, area: Rect, styles: &Styles) {
    let Some(info) = state.selected_theme() else {
        frame.render_widget(
            Paragraph::new("No theme selected").style(styles.muted),
            area,
        );
        return;
    };
    let mut lines = vec![
        Line::from(Span::styled(
            info.display_name.clone(),
            styles.accent.add_modifier(Modifier::BOLD),
        )),
        Line::from(Span::styled(
            if info.author.is_empty() {
                " ".to_string()
            } else {
                format!("by {}", info.author)
            },
            styles.muted,
        )),
        Line::default(),
        Line::from(Span::styled(info.description.clone(), styles.text)),
        Line::from(Span::styled(format!("{}", info.variant), styles.muted)),
        Line::default(),
    ];
    if let Some(theme) = info.load() {
        let mut swatches = Vec::new();
        let mut names = theme.palette_names();
        names.sort_unstable();
        for name in names.into_iter().take(10) {
            swatches.push(Span::styled(
                "██",
                Style::default().fg(ratatui::style::Color::from(theme.color(name))),
            ));
            swatches.push(Span::raw(" "));
        }
        if !swatches.is_empty() {
            lines.push(Line::from(swatches));
        }
    }
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: true }), area);
}

pub fn render(state: &ThemePickerState, frame: &mut Frame, area: Rect, styles: &Styles) {
    let rect = dialog_rect(area);
    super::clear_to_base(frame, rect, styles);
    let block = super::rounded_block(Block::bordered())
        .border_style(styles.border_focused)
        .title(Span::styled(" themes ", styles.accent));
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    if inner.width < 20 || inner.height < 6 {
        return;
    }
    let [list_area, preview_area] =
        Layout::horizontal([Constraint::Percentage(55), Constraint::Percentage(45)]).areas(inner);
    render_list(state, frame, list_area, styles);
    render_preview(state, frame, preview_area, styles);
}
