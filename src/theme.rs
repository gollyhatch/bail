use opaline::Theme;
use opaline::names::{styles, tokens};
use ratatui::style::{Color, Modifier, Style};

#[derive(Clone, Debug)]
pub struct AppTheme {
    pub theme: Theme,
    pub name: String,
    pub styles: Styles,
}

#[derive(Clone, Copy, Debug)]
pub struct Styles {
    pub base: Style,
    pub panel: Style,
    pub text: Style,
    pub muted: Style,
    pub accent: Style,
    pub selected: Style,
    pub active_selected: Style,
    pub selected_active: Style,
    pub border_focused: Style,
    pub border_unfocused: Style,
    pub error: Style,
    pub warning: Style,
    pub success: Style,
    pub info: Style,
    pub unread: Style,
    pub read: Style,
    pub date_bar: Style,
    pub date_bar_label: Style,
    pub key: Style,
}

impl Default for AppTheme {
    fn default() -> Self {
        Self::from_theme(Theme::default(), "default".to_string())
    }
}

impl AppTheme {
    pub fn load(name: &str) -> Self {
        match opaline::load_by_name(name) {
            Some(theme) => Self::from_theme(theme, name.to_string()),
            None => {
                let theme = Theme::default();
                let actual = if theme.meta.name.is_empty() {
                    name.to_string()
                } else {
                    theme.meta.name.clone()
                };
                let mut loaded = Self::from_theme(theme, actual);
                loaded.name = name.to_string();
                loaded
            }
        }
    }

    pub fn from_theme(theme: Theme, name: String) -> Self {
        let styles = Styles::from_theme(&theme);
        Self {
            theme,
            name,
            styles,
        }
    }
}

impl Styles {
    fn from_theme(theme: &Theme) -> Self {
        let base = Style::default()
            .fg(color_or(theme, tokens::TEXT_PRIMARY, Color::Reset))
            .bg(color_or(theme, tokens::BG_BASE, Color::Reset));
        let panel = Style::default()
            .bg(color_or(theme, tokens::BG_PANEL, Color::Reset))
            .fg(color_or(theme, tokens::TEXT_PRIMARY, Color::Reset));
        let text = Style::default().fg(color_or(theme, tokens::TEXT_PRIMARY, Color::Reset));
        let muted =
            style_or(theme, styles::MUTED).fg(color_or(theme, tokens::TEXT_MUTED, Color::Gray));
        let accent = Style::default().fg(color_or(theme, tokens::ACCENT_PRIMARY, Color::Cyan));
        // Selections use the theme's subtler highlight background rather than
        // the stronger active background, keeping highlighted mail low-contrast.
        let selection_bg = color_or(theme, tokens::BG_HIGHLIGHT, Color::DarkGray);
        let selected = style_or(theme, styles::SELECTED).bg(selection_bg);
        let active_selected = style_or(theme, styles::ACTIVE_SELECTED).bg(selection_bg);
        // A row that is both bulk-selected and under the cursor stands out.
        let selected_active = Style::default()
            .fg(color_or(theme, tokens::ACCENT_PRIMARY, Color::Cyan))
            .bg(color_or(theme, tokens::BG_ACTIVE, Color::DarkGray))
            .add_modifier(Modifier::BOLD);
        let border_focused = style_or(theme, styles::FOCUSED_BORDER).fg(color_or(
            theme,
            tokens::BORDER_FOCUSED,
            Color::Cyan,
        ));
        let border_unfocused = style_or(theme, styles::UNFOCUSED_BORDER).fg(color_or(
            theme,
            tokens::BORDER_UNFOCUSED,
            Color::DarkGray,
        ));
        let error =
            style_or(theme, styles::ERROR_STYLE).fg(color_or(theme, tokens::ERROR, Color::Red));
        let warning = style_or(theme, styles::WARNING_STYLE).fg(color_or(
            theme,
            tokens::WARNING,
            Color::Yellow,
        ));
        let success = style_or(theme, styles::SUCCESS_STYLE).fg(color_or(
            theme,
            tokens::SUCCESS,
            Color::Green,
        ));
        let info =
            style_or(theme, styles::INFO_STYLE).fg(color_or(theme, tokens::INFO, Color::Blue));
        let unread = Style::default()
            .fg(color_or(theme, tokens::TEXT_PRIMARY, Color::Reset))
            .add_modifier(Modifier::BOLD);
        let read = Style::default().fg(color_or(theme, tokens::TEXT_SECONDARY, Color::Gray));
        // Date separators use the theme's dark active surface with bright text.
        let date_bar_bg = color_or(
            theme,
            tokens::BG_ACTIVE,
            mix(
                color_or(theme, tokens::BG_BASE, Color::Reset),
                color_or(theme, tokens::ACCENT_PRIMARY, Color::Cyan),
                0.35,
            ),
        );
        let date_bar_text = contrast_text(date_bar_bg);
        let date_bar = Style::default()
            .fg(date_bar_text)
            .bg(date_bar_bg)
            .add_modifier(Modifier::BOLD);
        let date_bar_label = date_bar.add_modifier(Modifier::BOLD).fg(date_bar_text);
        let key = Style::default()
            .fg(color_or(theme, tokens::ACCENT_PRIMARY, Color::Cyan))
            .bg(selection_bg)
            .add_modifier(Modifier::BOLD);
        Self {
            base,
            panel,
            text,
            muted,
            accent,
            selected,
            active_selected,
            selected_active,
            border_focused,
            border_unfocused,
            error,
            warning,
            success,
            info,
            unread,
            read,
            date_bar,
            date_bar_label,
            key,
        }
    }

    pub fn toast(&self, kind: crate::state::ToastKind) -> Style {
        match kind {
            crate::state::ToastKind::Info => self.info,
            crate::state::ToastKind::Success => self.success,
            crate::state::ToastKind::Warning => self.warning,
            crate::state::ToastKind::Error => self.error,
        }
    }
}

fn relative_luminance(color: Color) -> f32 {
    let Color::Rgb(r, g, b) = color else {
        return 0.0;
    };
    let linear = |channel: u8| {
        let value = channel as f32 / 255.0;
        if value <= 0.04045 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)
}

fn contrast_text(background: Color) -> Color {
    // Pick the side (black or white) with the higher WCAG contrast ratio.
    // The crossover point is luminance 0.179, so bright separator bars always
    // get dark text instead of glowing white.
    if relative_luminance(background) > 0.179 {
        Color::Black
    } else {
        Color::White
    }
}

fn mix(under: Color, over: Color, weight: f32) -> Color {
    match (under, over) {
        (Color::Rgb(br, bg, bb), Color::Rgb(or, og, ob)) => {
            let mix = |a: u8, b: u8| {
                (a as f32 + (b as f32 - a as f32) * weight)
                    .round()
                    .clamp(0.0, 255.0) as u8
            };
            Color::Rgb(mix(br, or), mix(bg, og), mix(bb, ob))
        }
        _ => over,
    }
}

fn color_or(theme: &Theme, token: &str, fallback: Color) -> Color {
    theme.try_color(token).map(Color::from).unwrap_or(fallback)
}

fn style_or(theme: &Theme, name: &str) -> Style {
    theme
        .try_style(name)
        .cloned()
        .map(Style::from)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_backgrounds_are_subtle() {
        let theme = AppTheme::load("catppuccin-mocha");
        let highlight = Color::from(theme.theme.color(tokens::BG_HIGHLIGHT));
        let active = Color::from(theme.theme.color(tokens::BG_ACTIVE));
        assert_eq!(theme.styles.selected.bg, Some(highlight));
        assert_eq!(theme.styles.active_selected.bg, Some(highlight));
        assert_ne!(theme.styles.active_selected.bg, Some(active));
        assert_eq!(theme.styles.selected_active.bg, Some(active));
        assert_ne!(
            theme.styles.selected_active.bg, theme.styles.selected.bg,
            "bulk+cursor rows are distinguishable"
        );
        let accent = Color::from(theme.theme.color(tokens::ACCENT_PRIMARY));
        assert_eq!(theme.styles.date_bar.bg, Some(active));
        assert_ne!(theme.styles.date_bar.bg, Some(accent));
        assert!(
            relative_luminance(active) < relative_luminance(accent),
            "date bar background is darker than the accent"
        );
        assert_eq!(
            theme.styles.date_bar_label.bg, theme.styles.date_bar.bg,
            "label shares the bar background"
        );
        assert!(
            theme
                .styles
                .date_bar_label
                .add_modifier
                .contains(Modifier::BOLD),
            "label is bold"
        );
        assert!(
            !theme
                .styles
                .date_bar_label
                .add_modifier
                .contains(Modifier::UNDERLINED),
            "label is not underlined"
        );
        assert_eq!(
            theme.styles.date_bar.fg,
            Some(contrast_text(active)),
            "date bar text is bright against the dark background"
        );
        assert_eq!(
            theme.styles.date_bar_label.fg,
            Some(contrast_text(theme.styles.date_bar.bg.unwrap())),
            "label uses higher-contrast text"
        );
    }

    #[test]
    fn contrast_text_uses_the_higher_contrast_side() {
        assert_eq!(contrast_text(Color::Rgb(255, 255, 255)), Color::Black);
        assert_eq!(contrast_text(Color::Rgb(200, 200, 200)), Color::Black);
        assert_eq!(contrast_text(Color::Rgb(20, 20, 20)), Color::White);
    }
}
