use ratatui::style::Style;

use crate::mail::FolderKind;
use crate::theme::Styles;

pub fn folder_icon(kind: FolderKind) -> &'static str {
    match kind {
        // Nerd Font Font Awesome glyphs share one em-box, so the folder
        // icons line up consistently across terminal fallback fonts.
        FolderKind::Inbox => "\u{f01c}",
        FolderKind::Drafts => "\u{f040}",
        FolderKind::Sent => "\u{f1d8}",
        FolderKind::Archive => "\u{f187}",
        FolderKind::Junk => "\u{f071}",
        FolderKind::Trash => "\u{f014}",
        FolderKind::Flagged => "\u{f024}",
        FolderKind::All => "\u{f03a}",
        FolderKind::Custom => "\u{f114}",
    }
}

pub fn folder_style(kind: FolderKind, styles: &Styles) -> Style {
    match kind {
        FolderKind::Inbox => styles.accent,
        FolderKind::Drafts | FolderKind::All => styles.info,
        FolderKind::Sent => styles.success,
        FolderKind::Archive => styles.accent,
        FolderKind::Junk | FolderKind::Flagged => styles.warning,
        FolderKind::Trash => styles.error,
        FolderKind::Custom => styles.muted,
    }
}
