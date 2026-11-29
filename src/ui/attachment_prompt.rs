use std::path::{Path, PathBuf};

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};

use crate::state::TextField;
use crate::theme::Styles;

use super::modal::centered_rect;

#[derive(Clone, Debug)]
pub struct AttachmentPathState {
    pub input: TextField,
    pub suggestions: Vec<PathBuf>,
    pub selected: usize,
    pub error: Option<String>,
    cycle_base: Option<String>,
    cycle_index: usize,
}

impl AttachmentPathState {
    pub fn new() -> Self {
        let mut state = Self {
            input: TextField::new(String::new()),
            suggestions: Vec::new(),
            selected: 0,
            error: None,
            cycle_base: None,
            cycle_index: 0,
        };
        state.refresh();
        state
    }

    pub fn refresh(&mut self) {
        self.cycle_base = None;
        self.suggestions = completions(&self.input.value);
        if self.selected >= self.suggestions.len() {
            self.selected = self.suggestions.len().saturating_sub(1);
        }
        self.error = None;
    }

    pub fn move_selection(&mut self, down: bool) {
        if self.suggestions.is_empty() {
            return;
        }
        self.selected = if down {
            (self.selected + 1) % self.suggestions.len()
        } else {
            (self.selected + self.suggestions.len() - 1) % self.suggestions.len()
        };
        if self.cycle_base.is_some() {
            self.cycle_index = self.selected;
        }
    }

    pub fn selected_path(&self) -> Option<&Path> {
        self.suggestions
            .get(self.selected)
            .map(|path| path.as_path())
    }

    pub fn complete(&mut self, path: &Path) {
        let mut text = display_path(path);
        if path.is_dir() && !text.ends_with('/') {
            text.push('/');
        }
        self.input = TextField::new(text);
        self.refresh();
        self.selected = 0;
    }

    pub fn tab_complete(&mut self) {
        if self.suggestions.is_empty() {
            let path = expand_path(self.input.value.trim());
            if path.is_dir() {
                self.complete(&path);
            }
            return;
        }
        if self.suggestions.len() == 1 {
            let path = self.suggestions[0].clone();
            self.complete(&path);
            return;
        }
        let index = if self.cycle_base.is_some() {
            (self.cycle_index + 1) % self.suggestions.len()
        } else {
            self.cycle_base = Some(self.input.value.clone());
            self.selected
        };
        self.cycle_index = index;
        self.selected = index;
        let path = &self.suggestions[index];
        let mut text = display_path(path);
        if path.is_dir() && !text.ends_with('/') {
            text.push('/');
        }
        self.input = TextField::new(text);
        self.error = None;
    }

    pub fn clear(&mut self) {
        self.input = TextField::new(String::new());
        self.refresh();
        self.selected = 0;
        self.cycle_base = None;
        self.cycle_index = 0;
    }
}

impl Default for AttachmentPathState {
    fn default() -> Self {
        Self::new()
    }
}

pub fn expand_path(path: &str) -> PathBuf {
    if path == "~" {
        return dirs::home_dir().unwrap_or_else(|| PathBuf::from("~"));
    }
    if let Some(rest) = path.strip_prefix("~/")
        && let Some(home) = dirs::home_dir()
    {
        return home.join(rest);
    }
    PathBuf::from(path)
}

pub fn display_path(path: &Path) -> String {
    if let Some(home) = dirs::home_dir()
        && let Ok(rest) = path.strip_prefix(&home)
    {
        let rest = rest.to_string_lossy();
        return if rest.is_empty() {
            "~".to_string()
        } else {
            format!("~/{rest}")
        };
    }
    path.to_string_lossy().into_owned()
}

fn search_parts(input: &str) -> (PathBuf, String) {
    if input.is_empty() || input == "~" || input.ends_with('/') {
        return (expand_path(input), String::new());
    }
    let expanded = expand_path(input);
    let parent = expanded
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    let prefix = expanded
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_default();
    (parent, prefix)
}

pub fn completions(input: &str) -> Vec<PathBuf> {
    let (directory, prefix) = search_parts(input);
    let prefix = prefix.to_lowercase();
    let Ok(entries) = std::fs::read_dir(&directory) else {
        return Vec::new();
    };
    // Snapshot each entry's kind once: the directory can change while sorting,
    // and a comparator that stats the filesystem is not a total order.
    let mut entries: Vec<(bool, PathBuf)> = entries
        .filter_map(Result::ok)
        .filter(|entry| {
            let name = entry.file_name().to_string_lossy().to_lowercase();
            prefix.is_empty() || name.starts_with(&prefix)
        })
        .map(|entry| {
            let is_dir = entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false);
            (is_dir, entry.path())
        })
        .collect();
    entries.sort_by(|(a_dir, a), (b_dir, b)| {
        b_dir.cmp(a_dir).then_with(|| {
            a.file_name()
                .map(|name| name.to_string_lossy().to_lowercase())
                .cmp(
                    &b.file_name()
                        .map(|name| name.to_string_lossy().to_lowercase()),
                )
        })
    });
    entries
        .into_iter()
        .take(100)
        .map(|(_, path)| path)
        .collect()
}

pub fn render(
    state: &AttachmentPathState,
    attached: usize,
    frame: &mut Frame,
    area: Rect,
    styles: &Styles,
) {
    let rect = centered_rect(100, 24, area);
    super::clear_to_base(frame, rect, styles);
    let block = super::rounded_block(Block::bordered())
        .border_style(styles.border_focused)
        .title(Span::styled(" Attach files ", styles.accent));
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
            Style::default().add_modifier(ratatui::style::Modifier::REVERSED),
        ));
        spans.push(Span::styled(chars.collect::<String>(), styles.text));
    } else {
        spans.push(Span::styled(
            " ",
            Style::default().add_modifier(ratatui::style::Modifier::REVERSED),
        ));
    }
    if state.input.value.is_empty() {
        spans.push(Span::styled("  type a path", styles.muted));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), input_area);

    let mut lines = Vec::new();
    if state.suggestions.is_empty() {
        lines.push(Line::from(Span::styled(
            if let Some(error) = &state.error {
                error.clone()
            } else if state.input.value.is_empty() {
                "no files here".to_string()
            } else {
                "no matches; Enter attaches the typed path".to_string()
            },
            if state.error.is_some() {
                styles.error
            } else {
                styles.muted
            },
        )));
    }
    let height = list_area.height as usize;
    let start = state.selected.saturating_sub(height.saturating_sub(1));
    for (position, path) in state
        .suggestions
        .iter()
        .enumerate()
        .skip(start)
        .take(height)
    {
        let selected = position == state.selected;
        let text = if path.is_dir() {
            format!("{}/", display_path(path))
        } else {
            display_path(path)
        };
        let style = if selected {
            styles.active_selected
        } else if path.is_dir() {
            styles.accent
        } else {
            styles.text
        };
        let mut spans = vec![Span::styled(text.clone(), style)];
        if selected {
            let padding = (list_area.width as usize).saturating_sub(text.chars().count());
            spans.push(Span::styled(" ".repeat(padding), styles.active_selected));
        }
        lines.push(Line::from(spans));
    }
    frame.render_widget(Paragraph::new(lines), list_area);

    let hint = if attached > 0 {
        format!("Tab complete · Enter attach/open · Esc done · {attached} attached")
    } else {
        "Tab complete · Enter attach/open · Esc done".to_string()
    };
    frame.render_widget(
        Paragraph::new(super::hints::line(&hint, styles)),
        footer_area,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tab_cycles_multiple_matches() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("alpha.txt"), b"a").unwrap();
        std::fs::write(dir.path().join("beta.txt"), b"b").unwrap();
        let mut state = AttachmentPathState::new();
        state.input = TextField::new(format!("{}/", dir.path().display()));
        state.refresh();
        let suggestions = state.suggestions.clone();
        assert_eq!(suggestions.len(), 2);

        state.tab_complete();
        assert_eq!(state.input.value, display_path(&suggestions[0]));
        state.tab_complete();
        assert_eq!(state.input.value, display_path(&suggestions[1]));
        state.tab_complete();
        assert_eq!(state.input.value, display_path(&suggestions[0]));
    }

    #[test]
    fn tab_completes_a_unique_prefix() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("report.pdf"), b"x").unwrap();
        let mut state = AttachmentPathState::new();
        state.input = TextField::new(format!("{}/rep", dir.path().display()));
        state.refresh();
        state.tab_complete();
        assert_eq!(
            state.input.value,
            display_path(&dir.path().join("report.pdf"))
        );
    }
}
