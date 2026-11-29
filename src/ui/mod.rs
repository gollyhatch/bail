pub mod account_settings;
pub mod attachment_prompt;
pub mod compose;
pub mod folder_palette;
pub mod help;
pub mod hints;
pub mod icons;
pub mod link_picker;
pub mod message_list;
pub mod modal;
pub mod reader;
pub mod search;
pub mod settings;
pub mod theme_picker;
pub mod wizard;

use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Paragraph};

use crate::app::App;
use crate::state::{Overlay, View};
use crate::theme::Styles;

pub fn render(app: &mut App, frame: &mut Frame) {
    let area = frame.area();
    app.size = area;
    if area.width < 60 || area.height < 15 {
        let message = format!(
            "terminal too small (min 60x15) — current {}x{}",
            area.width, area.height
        );
        frame.render_widget(
            Paragraph::new(message)
                .style(app.theme.styles.warning)
                .alignment(Alignment::Center),
            area,
        );
        return;
    }
    // Paint the whole screen with the theme base so no cell falls back to the
    // terminal default (modal interiors, compose footer, gaps).
    frame.render_widget(Paragraph::new("").style(app.theme.styles.base), area);
    if app.compose_only {
        // `bail compose`: only the compose screen, no mailbox views or status bar.
        if app.compose.is_some() {
            compose::render(app, frame, area);
        }
        let status = Rect {
            y: area.bottom().saturating_sub(1),
            height: 1,
            ..area
        };
        render_toasts(app, frame, area, status);
        render_overlay(app, frame, area);
        return;
    }
    let [header, body, status] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(3),
        Constraint::Length(1),
    ])
    .areas(area);
    render_header(app, frame, header);
    match app.view.clone() {
        View::List => {
            // Horizontal margin is applied inside the list so selection bars can
            // span the full width; only the vertical margin insets the list area.
            let list_area = inset(body, 0, app.config.list_margin_vertical);
            app.list_height = list_area.height;
            message_list::render(app, frame, list_area);
        }
        View::Reader(_) => {
            app.reader_height = body.height;
            reader::render(app, frame, body);
        }
    }
    render_status(app, frame, status);
    if app.compose.is_some() {
        compose::render(app, frame, area);
    }
    render_toasts(app, frame, area, status);
    render_overlay(app, frame, area);
}

/// Erase a region to the theme base canvas instead of the terminal default.
///
/// `Clear` resets cells to the terminal default style; anything drawn afterwards
/// that omits a background (list rows, modal interiors) would then show through
/// as a default-colored patch. Repainting `styles.base` keeps one canvas.
pub(crate) fn clear_to_base(frame: &mut Frame, area: Rect, styles: &Styles) {
    frame.render_widget(Clear, area);
    frame.buffer_mut().set_style(area, styles.base);
}

/// Apply the shared rounded border to a panel block.
pub(crate) fn rounded_block(
    block: ratatui::widgets::Block<'static>,
) -> ratatui::widgets::Block<'static> {
    block.border_type(ratatui::widgets::BorderType::Rounded)
}

pub(crate) fn unified_counts(app: &App) -> (u32, u32) {
    let mut unread = 0;
    let mut total = 0;
    for account in &app.accounts {
        match account
            .folders
            .iter()
            .find(|folder| folder.kind == crate::mail::FolderKind::Inbox)
        {
            Some(folder) if folder.total > 0 => {
                unread += folder.unread.min(folder.total);
                total += folder.total;
            }
            _ => {
                unread += account
                    .inbox
                    .iter()
                    .filter(|envelope| !envelope.flags.seen)
                    .count() as u32;
                total += account.inbox.len() as u32;
            }
        }
    }
    (unread, total)
}

fn inset(area: Rect, horizontal: u16, vertical: u16) -> Rect {
    let horizontal = horizontal.min(area.width / 2);
    let vertical = vertical.min(area.height / 2);
    Rect {
        x: area.x + horizontal,
        y: area.y + vertical,
        width: area.width.saturating_sub(horizontal * 2),
        height: area.height.saturating_sub(vertical * 2),
    }
}

fn header_title(app: &App) -> String {
    match &app.view {
        View::List => match &app.selected_folder {
            Some((account, folder)) => {
                let runtime = app.accounts.get(*account);
                let account_name = runtime.map(|a| a.cfg.name.clone()).unwrap_or_default();
                let metadata =
                    runtime.and_then(|a| a.folders.iter().find(|f| &f.raw_name == folder));
                let display = metadata
                    .map(|f| f.display_name.clone())
                    .unwrap_or_else(|| folder.clone());
                let (unread, total) = metadata
                    .map(|folder| {
                        if folder.total > 0 {
                            (folder.unread.min(folder.total), folder.total)
                        } else {
                            (
                                app.visible
                                    .iter()
                                    .filter(|item| !item.envelope.flags.seen)
                                    .count() as u32,
                                app.visible.len() as u32,
                            )
                        }
                    })
                    .unwrap_or_else(|| {
                        (
                            app.visible
                                .iter()
                                .filter(|item| !item.envelope.flags.seen)
                                .count() as u32,
                            app.visible.len() as u32,
                        )
                    });
                format!("{account_name} / {display} ({unread} unread / {total} total)")
            }
            None => {
                let (unread, total) = unified_counts(app);
                format!("Unified Inbox ({unread} unread / {total} total)")
            }
        },
        View::Reader(_) => "Reading".to_string(),
    }
}

fn header_kind(app: &App) -> Option<crate::mail::FolderKind> {
    match &app.view {
        View::List => match &app.selected_folder {
            Some((account, folder)) => app
                .accounts
                .get(*account)
                .and_then(|runtime| runtime.folders.iter().find(|f| &f.raw_name == folder))
                .map(|folder| folder.kind),
            None => Some(crate::mail::FolderKind::Inbox),
        },
        _ => None,
    }
}

fn render_header(app: &App, frame: &mut Frame, area: Rect) {
    let styles = &app.theme.styles;
    let title = header_title(app);
    let mut spans = Vec::new();
    spans.push(Span::styled(" ", styles.panel));
    spans.push(Span::styled(
        "bail",
        styles.accent.add_modifier(Modifier::BOLD),
    ));
    spans.push(Span::raw("  "));
    if let Some(kind) = header_kind(app) {
        spans.push(Span::styled(
            format!("{} ", icons::folder_icon(kind)),
            icons::folder_style(kind, styles),
        ));
    }
    spans.push(Span::styled(title, styles.text));
    if !app.filter.is_empty() {
        spans.push(Span::raw("  "));
        spans.push(Span::styled(
            format!("filter: {}", app.filter),
            styles.accent.add_modifier(Modifier::BOLD),
        ));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)).style(styles.panel), area);

    let mut right: Vec<Span> = Vec::new();
    if app.accounts.iter().any(|a| a.syncing) {
        right.push(Span::styled("syncing…", styles.info));
    }
    let errors = app
        .accounts
        .iter()
        .filter(|a| matches!(a.status, crate::accounts::AccountStatus::Error(_)))
        .count();
    if errors > 0 {
        if !right.is_empty() {
            right.push(Span::raw("  "));
        }
        right.push(Span::styled(
            format!("! {errors} errors"),
            styles.error.add_modifier(Modifier::BOLD),
        ));
    }
    if !app.pending.is_empty() {
        if !right.is_empty() {
            right.push(Span::raw("  "));
        }
        right.push(Span::styled(
            format!("{} pending", app.pending.len()),
            styles.warning,
        ));
    }
    if !right.is_empty() {
        let width = right
            .iter()
            .map(|span| span.content.chars().count())
            .sum::<usize>()
            .min(area.width as usize) as u16;
        let rect = Rect {
            x: area.right().saturating_sub(width),
            y: area.y,
            width,
            height: 1,
        };
        frame.render_widget(Paragraph::new(Line::from(right)).style(styles.panel), rect);
    }
}

fn render_status(app: &App, frame: &mut Frame, area: Rect) {
    let styles = &app.theme.styles;
    let hints = match &app.view {
        View::List => {
            "j/k · Space select · Enter read · c compose · D/e/s/u/M act · / filter · z undo · T threads · F search · Ctrl+K folders · ? help"
        }
        View::Reader(_) => {
            "j/k scroll · Space/b page · i images · H headers · a attach · L links · U unsubscribe · r/R/f reply · D/e/s/u/M act · c compose · z undo · F search · q/h back · ? help"
        }
    };
    let mut spans = Vec::new();
    spans.push(Span::styled(" ", styles.panel));
    if !app.filter.is_empty() {
        spans.push(Span::styled(
            format!("filter: {} · ", app.filter),
            styles.accent,
        ));
    }
    if !app.bulk.is_empty() {
        spans.push(Span::styled(
            format!("{} selected · ", app.bulk.len()),
            styles.accent,
        ));
    }
    hints::push_spans(&mut spans, hints, styles);
    if !app.pending.is_empty() {
        spans.push(Span::raw("  "));
        spans.push(Span::styled(
            format!("{} pending", app.pending.len()),
            styles.warning,
        ));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)).style(styles.panel), area);
}

fn render_toasts(app: &App, frame: &mut Frame, area: Rect, status: Rect) {
    let active: Vec<&crate::app::Toast> = app
        .toasts
        .iter()
        .rev()
        .take(3)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    if active.is_empty() {
        return;
    }
    let width = active
        .iter()
        .map(|toast| toast.text.chars().count())
        .max()
        .unwrap_or(0)
        .min(area.width.saturating_sub(6) as usize) as u16
        + 4;
    let height = active.len() as u16;
    let rect = Rect {
        x: area.right().saturating_sub(width + 1),
        y: status.y.saturating_sub(height),
        width,
        height,
    };
    clear_to_base(frame, rect, &app.theme.styles);
    let lines: Vec<Line> = active
        .iter()
        .map(|toast| {
            let style = app.theme.styles.toast(toast.kind);
            Line::from(vec![
                Span::styled("▎ ", style),
                Span::styled(toast.text.clone(), style),
            ])
        })
        .collect();
    frame.render_widget(Paragraph::new(lines).style(app.theme.styles.panel), rect);
}

fn render_overlay(app: &mut App, frame: &mut Frame, area: Rect) {
    let styles = app.theme.styles;
    if let Some(Overlay::ThemePicker(state)) = app.overlay.as_ref() {
        theme_picker::render(state, frame, area, &styles);
        return;
    }
    if let Some(Overlay::Help(state)) = app.overlay.as_mut() {
        help::render(state, frame, area, &styles);
        return;
    }
    if let Some(Overlay::Settings(state)) = app.overlay.as_mut() {
        settings::render(state, frame, area, &styles);
        return;
    }
    if let Some(Overlay::AccountSettings(state)) = app.overlay.as_mut() {
        account_settings::render(state, frame, area, &styles);
        return;
    }
    match &app.overlay {
        Some(Overlay::Help(_)) => {}
        Some(Overlay::Filter(state)) => modal::render_filter_prompt(state, frame, area, &styles),
        Some(Overlay::Search(state)) => search::render(state, frame, area, &styles),
        Some(Overlay::Settings(_)) => {}
        Some(Overlay::AccountSettings(_)) => {}
        Some(Overlay::Confirm(state)) => modal::render_confirm(state, frame, area, &styles),
        Some(Overlay::Password(state)) => {
            let name = app
                .accounts
                .get(state.account)
                .map(|a| a.cfg.name.clone())
                .unwrap_or_default();
            modal::render_password(state, &name, frame, area, &styles);
        }
        Some(Overlay::Recipient(state)) => {
            modal::render_recipient_prompt(state, frame, area, &styles)
        }
        Some(Overlay::Subject(state)) => modal::render_subject_prompt(state, frame, area, &styles),
        Some(Overlay::AttachmentPicker(state)) => {
            modal::render_attachment_picker(state, frame, area, &styles)
        }
        Some(Overlay::AttachmentPath(state)) => {
            let attached = app
                .compose
                .as_ref()
                .map_or(0, |compose| compose.attachments.len());
            attachment_prompt::render(state, attached, frame, area, &styles);
        }
        Some(Overlay::FolderPalette(state)) => folder_palette::render(state, frame, area, &styles),
        Some(Overlay::LinkPicker(state)) => link_picker::render(state, frame, area, &styles),
        Some(Overlay::ThemePicker(_)) => {}
        Some(Overlay::Wizard(state)) => wizard::render(state, frame, area, &styles),
        None => {}
    }
}
