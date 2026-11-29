use fuzzy_matcher::skim::SkimMatcherV2;
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};

use crate::filter::fuzzy_score;
use crate::state::HelpState;
use crate::theme::Styles;

struct Section {
    title: &'static str,
    entries: &'static [(&'static str, &'static str)],
}

const SECTIONS: &[Section] = &[
    Section {
        title: "GLOBAL",
        entries: &[
            ("Ctrl+K", "folder palette"),
            ("Ctrl+T", "theme picker"),
            ("Ctrl+R", "refresh accounts"),
            ("Ctrl+C", "quit"),
            ("?", "show help"),
            ("S", "settings"),
            ("Ctrl+,", "settings"),
            ("gi", "unified inbox"),
            ("ga", "archive folder"),
            ("gd", "drafts folder"),
            ("gs", "sent folder"),
            ("gt", "trash folder"),
        ],
    },
    Section {
        title: "MESSAGE LIST",
        entries: &[
            ("j", "move down"),
            ("k", "move up"),
            ("gg", "first message"),
            ("G", "last message"),
            ("Ctrl+D", "half page down"),
            ("Ctrl+U", "half page up"),
            ("PgDn", "page down"),
            ("PgUp", "page up"),
            ("Space", "select message"),
            ("/", "filter messages"),
            ("F", "search the mailbox on the server"),
            ("T", "toggle threaded conversations"),
            ("z", "undo the last move"),
            ("Ctrl+A", "select all messages"),
            ("Esc", "clear selection or filter"),
            ("Enter", "open message"),
            ("l", "open message"),
            ("D", "delete message"),
            ("e", "archive message"),
            ("s", "toggle flag"),
            ("u", "toggle read/unread"),
            ("M", "move message"),
            ("r", "reply"),
            ("R", "reply all"),
            ("f", "forward"),
            ("c", "compose"),
            ("q", "quit"),
        ],
    },
    Section {
        title: "READER",
        entries: &[
            ("j", "scroll down"),
            ("k", "scroll up"),
            ("Ctrl+D", "half page down"),
            ("Ctrl+U", "half page up"),
            ("Space", "page down"),
            ("b", "page up"),
            ("gg", "top"),
            ("G", "bottom"),
            ("a", "save attachment"),
            ("i", "toggle images"),
            ("H", "toggle full message headers"),
            ("L", "open link list"),
            ("U", "unsubscribe from newsletter"),
            ("F", "search the mailbox on the server"),
            ("z", "undo the last move"),
            ("q", "back to list"),
            ("h", "back to list"),
            ("Esc", "back to list"),
            ("r", "reply"),
            ("R", "reply all"),
            ("f", "forward"),
            ("D", "delete message"),
            ("e", "archive message"),
            ("s", "toggle flag"),
            ("u", "toggle read/unread"),
            ("M", "move message"),
            ("c", "compose"),
        ],
    },
    Section {
        title: "COMPOSE",
        entries: &[
            ("i", "change sender identity"),
            ("s", "edit subject"),
            ("t", "add a To recipient"),
            ("c", "add a Cc recipient"),
            ("b", "add a Bcc recipient"),
            ("a", "attach file"),
            ("j / k", "select a recipient or attachment"),
            ("Enter", "edit the selected recipient"),
            ("x", "remove the selected recipient or attachment"),
            ("e", "edit message in external editor"),
            ("Ctrl+S", "send message"),
            ("Esc / q", "leave compose; body edits are saved as a draft"),
            ("Ctrl+Q", "leave compose; body edits are saved as a draft"),
            ("Ctrl+C", "leave compose; body edits are saved as a draft"),
        ],
    },
    Section {
        title: "TEXT EDITING",
        entries: &[
            ("Ctrl+A", "start of line"),
            ("Ctrl+E", "end of line (except compose)"),
            ("Ctrl+U", "delete to start"),
            ("Ctrl+K", "delete to end"),
            ("Ctrl+W", "delete previous word"),
            ("Ctrl+Left", "previous word"),
            ("Alt+Left", "previous word"),
            ("Ctrl+Right", "next word"),
            ("Alt+Right", "next word"),
        ],
    },
    Section {
        title: "FOLDER PALETTE",
        entries: &[
            ("type", "filter folders"),
            ("Up", "select previous folder"),
            ("Down", "select next folder"),
            ("Enter", "open folder"),
            ("Esc", "close palette"),
        ],
    },
    Section {
        title: "ACCOUNT WIZARD",
        entries: &[
            ("Tab", "next field"),
            ("Shift+Tab", "previous field"),
            ("Ctrl+D", "discover settings"),
            ("Ctrl+T", "test connection"),
            ("Insert", "add identity"),
            ("Ctrl+N", "add identity"),
            ("h / l", "choose identity on the Identities row"),
            ("Delete", "remove identity"),
            ("Ctrl+S", "save account"),
            ("Esc", "cancel wizard"),
        ],
    },
    Section {
        title: "SETTINGS",
        entries: &[
            ("j / k", "next / previous setting"),
            ("g / G", "first / last setting"),
            ("h / l", "change theme, toggle, or pick a value"),
            (
                "Enter",
                "edit a value, toggle, open the theme picker or an account",
            ),
            ("+ Add account", "add a new account"),
            ("Ctrl+S", "save settings"),
            ("Esc / q", "close without saving"),
        ],
    },
    Section {
        title: "ACCOUNT SETTINGS",
        entries: &[
            (
                "j / k",
                "next / previous field; on the Identities row it selects identities and moves on at the ends",
            ),
            ("h / l", "previous / next field"),
            ("g / G", "first / last field"),
            ("Enter", "edit field or selected identity / commit"),
            ("Esc / q", "cancel edit / close"),
            ("Left / Right", "change protocol or security"),
            ("d", "make selected identity the default"),
            ("Insert", "add identity"),
            ("Ctrl+N", "add identity"),
            ("Delete", "remove identity"),
            ("Ctrl+S", "save account"),
        ],
    },
    Section {
        title: "NOTES",
        entries: &[
            ("POP3", "read state is session-only"),
            ("images", "config option shows images at startup"),
            (
                "BAIL_NO_NOTIFY=1",
                "skip desktop notifications from check and watch",
            ),
        ],
    },
];

fn filtered_sections(query: &str) -> Vec<(&'static Section, Vec<(&'static str, &'static str)>)> {
    if query.trim().is_empty() {
        return SECTIONS
            .iter()
            .map(|section| (section, section.entries.to_vec()))
            .collect();
    }
    let matcher = SkimMatcherV2::default().ignore_case();
    let mut out = Vec::new();
    for section in SECTIONS {
        let title_matches = fuzzy_score(&matcher, section.title, query).is_some();
        let entries: Vec<(&'static str, &'static str)> = if title_matches {
            section.entries.to_vec()
        } else {
            section
                .entries
                .iter()
                .copied()
                .filter(|(key, description)| {
                    fuzzy_score(&matcher, &format!("{key} {description}"), query).is_some()
                })
                .collect()
        };
        if !entries.is_empty() {
            out.push((section, entries));
        }
    }
    out
}

fn build_lines(query: &str, styles: &Styles) -> Vec<Line<'static>> {
    let sections = filtered_sections(query);
    if sections.is_empty() {
        return vec![Line::from(Span::styled(
            "No matching help entries",
            styles.muted,
        ))];
    }
    let mut lines = Vec::new();
    for (index, (section, entries)) in sections.iter().enumerate() {
        if index > 0 {
            lines.push(Line::default());
        }
        lines.push(Line::from(Span::styled(
            section.title,
            styles.accent.add_modifier(Modifier::BOLD),
        )));
        for (key, description) in entries {
            let padding = 14usize.saturating_sub(key.chars().count());
            lines.push(Line::from(vec![
                Span::raw("  "),
                Span::styled(key.to_string(), styles.key),
                Span::styled(" ".repeat(padding), styles.muted),
                Span::styled(description.to_string(), styles.text),
            ]));
        }
    }
    lines
}

fn search_line(state: &HelpState, styles: &Styles) -> Line<'static> {
    let mut spans = vec![Span::styled(" Search: ", styles.accent)];
    let cursor = state.filter.cursor.min(state.filter.value.len());
    let (before, after) = state.filter.value.split_at(cursor);
    spans.push(Span::styled(before.to_string(), styles.text));
    if state.searching {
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
    } else {
        spans.push(Span::styled(after.to_string(), styles.text));
        spans.push(Span::styled("   (/ edit · Esc clear)", styles.muted));
    }
    Line::from(spans)
}

pub fn render(state: &mut HelpState, frame: &mut Frame, area: Rect, styles: &Styles) {
    let width = area.width.min(84);
    let height = area.height.min(32).min(area.height * 90 / 100);
    let rect = Rect {
        x: area.x + area.width.saturating_sub(width) / 2,
        y: area.y + area.height.saturating_sub(height) / 2,
        width,
        height,
    };
    super::clear_to_base(frame, rect, styles);
    let block = super::rounded_block(Block::bordered())
        .border_style(styles.border_focused)
        .title(Span::styled(" Help ", styles.accent));
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    let query = state.filter.value.trim().to_string();
    let show_search = state.searching || !state.filter.value.is_empty();
    let search_height = u16::from(show_search);
    let [search_area, content_area, footer_area] = Layout::vertical([
        Constraint::Length(search_height),
        Constraint::Min(1),
        Constraint::Length(1),
    ])
    .areas(inner);
    if show_search {
        frame.render_widget(Paragraph::new(search_line(state, styles)), search_area);
    }

    let lines = build_lines(&query, styles);
    let max_scroll = lines
        .len()
        .saturating_sub(content_area.height as usize)
        .min(u16::MAX as usize) as u16;
    if state.scroll > max_scroll {
        state.scroll = max_scroll;
    }
    frame.render_widget(
        Paragraph::new(lines).scroll((state.scroll, 0)),
        content_area,
    );
    let hint = if state.searching {
        "type to filter · Enter apply · Esc cancel"
    } else if !state.filter.value.is_empty() {
        "j/k scroll · / edit filter · Esc clear filter · ? close"
    } else {
        "j/k scroll · PgUp/PgDn page · / search · Esc close"
    };
    frame.render_widget(
        Paragraph::new(super::hints::line(hint, styles)),
        footer_area,
    );
}
