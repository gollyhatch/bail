use crate::mail::MessageKey;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum View {
    List,
    Reader(MessageKey),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastKind {
    Info,
    Success,
    Warning,
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DeletePlan {
    Permanent,
    Trash(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConfirmIntent {
    DeletePermanently(MessageKey),
    BulkDelete(Vec<(MessageKey, DeletePlan)>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HelpContext {
    List,
    Reader,
    Compose,
}

impl HelpContext {
    pub fn label(self) -> &'static str {
        match self {
            Self::List => "message list",
            Self::Reader => "reader",
            Self::Compose => "compose",
        }
    }
}

#[derive(Clone, Debug)]
pub struct HelpState {
    pub scroll: u16,
    pub filter: TextField,
    pub searching: bool,
    pub context: HelpContext,
}

impl Default for HelpState {
    fn default() -> Self {
        Self::new(HelpContext::List)
    }
}

impl HelpState {
    pub fn new(context: HelpContext) -> Self {
        Self {
            scroll: 0,
            filter: TextField::default(),
            searching: false,
            context,
        }
    }
}

#[derive(Clone, Debug)]
pub struct FilterPrompt {
    pub input: TextField,
    pub previous: String,
}

#[derive(Clone, Debug)]
pub struct ConfirmState {
    pub prompt: String,
    pub intent: ConfirmIntent,
}

#[derive(Clone, Debug)]
pub struct PasswordPrompt {
    pub account: usize,
    pub input: TextField,
    pub error: Option<String>,
}

#[derive(Clone, Debug)]
pub struct AttachmentPickerState {
    pub key: MessageKey,
    pub names: Vec<String>,
    pub selected: usize,
}

/// One server-side search result row.
#[derive(Clone, Debug)]
pub struct SearchHit {
    pub key: MessageKey,
    pub subject: String,
    pub sender: String,
    pub date: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchFocus {
    Input,
    Results,
}

#[derive(Clone, Debug)]
pub struct SearchState {
    pub input: TextField,
    pub hits: Vec<SearchHit>,
    pub selected: usize,
    pub focus: SearchFocus,
    pub running: bool,
    pub error: Option<String>,
    pub account: usize,
    pub folder: String,
}

#[derive(Debug)]
pub enum Overlay {
    FolderPalette(crate::ui::folder_palette::FolderPaletteState),
    LinkPicker(crate::ui::link_picker::LinkPickerState),
    ThemePicker(crate::ui::theme_picker::ThemePickerState),
    Wizard(crate::ui::wizard::WizardState),
    Help(HelpState),
    Filter(FilterPrompt),
    Search(SearchState),
    Settings(crate::ui::settings::SettingsState),
    AccountSettings(crate::ui::account_settings::AccountSettingsState),
    Confirm(ConfirmState),
    Password(PasswordPrompt),
    AttachmentPicker(AttachmentPickerState),
    AttachmentPath(crate::ui::attachment_prompt::AttachmentPathState),
}

fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TextField {
    pub value: String,
    pub cursor: usize,
}

impl TextField {
    pub fn new(value: impl Into<String>) -> Self {
        let value = value.into();
        let cursor = value.len();
        Self { value, cursor }
    }

    pub fn is_empty(&self) -> bool {
        self.value.is_empty()
    }

    pub fn insert(&mut self, ch: char) {
        if ch == '\r' || ch == '\n' {
            return;
        }
        self.cursor = self.cursor.min(self.value.len());
        while !self.value.is_char_boundary(self.cursor) {
            self.cursor -= 1;
        }
        self.value.insert(self.cursor, ch);
        self.cursor += ch.len_utf8();
    }

    pub fn backspace(&mut self) {
        if self.cursor == 0 {
            return;
        }
        let prev = self.prev_boundary();
        self.value.replace_range(prev..self.cursor, "");
        self.cursor = prev;
    }

    pub fn delete(&mut self) {
        if self.cursor >= self.value.len() {
            return;
        }
        let next = self.next_boundary();
        self.value.replace_range(self.cursor..next, "");
    }

    pub fn left(&mut self) {
        self.cursor = self.prev_boundary();
    }

    pub fn right(&mut self) {
        self.cursor = self.next_boundary();
    }

    pub fn home(&mut self) {
        self.cursor = 0;
    }

    pub fn end(&mut self) {
        self.cursor = self.value.len();
    }

    pub fn clear(&mut self) {
        self.value.clear();
        self.cursor = 0;
    }

    pub fn word_left(&mut self) {
        self.cursor = self.word_start_before(self.cursor);
    }

    pub fn word_right(&mut self) {
        let mut idx = self.cursor;
        while idx < self.value.len() {
            let (next, ch) = self.char_at(idx);
            if !is_word_char(ch) {
                idx = next;
            } else {
                break;
            }
        }
        while idx < self.value.len() {
            let (next, ch) = self.char_at(idx);
            if !is_word_char(ch) {
                break;
            }
            idx = next;
        }
        self.cursor = idx;
    }

    pub fn delete_word_back(&mut self) {
        let end = self.cursor;
        let mut idx = end;
        // Shell-like behavior: trailing whitespace belongs to the word, but
        // punctuation is a hard boundary and is removed on its own pass.
        while idx > 0 {
            let (prev, ch) = self.char_before(idx);
            if ch.is_whitespace() {
                idx = prev;
            } else {
                break;
            }
        }
        let mut start = idx;
        if idx > 0 {
            let (_, ch) = self.char_before(idx);
            if is_word_char(ch) {
                while start > 0 {
                    let (prev, ch) = self.char_before(start);
                    if !is_word_char(ch) {
                        break;
                    }
                    start = prev;
                }
            } else {
                while start > 0 {
                    let (prev, ch) = self.char_before(start);
                    if ch.is_whitespace() || is_word_char(ch) {
                        break;
                    }
                    start = prev;
                }
            }
        }
        self.value.replace_range(start..end, "");
        self.cursor = start;
    }

    pub fn kill_to_start(&mut self) {
        self.value.replace_range(..self.cursor, "");
        self.cursor = 0;
    }

    pub fn kill_to_end(&mut self) {
        self.value.truncate(self.cursor);
    }

    fn word_start_before(&self, from: usize) -> usize {
        let mut idx = from.min(self.value.len());
        while idx > 0 {
            let (prev, ch) = self.char_before(idx);
            if !is_word_char(ch) {
                idx = prev;
            } else {
                break;
            }
        }
        while idx > 0 {
            let (prev, ch) = self.char_before(idx);
            if !is_word_char(ch) {
                break;
            }
            idx = prev;
        }
        idx
    }

    fn char_before(&self, idx: usize) -> (usize, char) {
        self.value[..idx]
            .char_indices()
            .next_back()
            .unwrap_or((0, '\0'))
    }

    fn char_at(&self, idx: usize) -> (usize, char) {
        self.value[idx..]
            .char_indices()
            .next()
            .map(|(offset, ch)| (idx + offset + ch.len_utf8(), ch))
            .unwrap_or((idx, '\0'))
    }

    fn prev_boundary(&self) -> usize {
        if self.cursor == 0 {
            return 0;
        }
        let mut idx = self.cursor - 1;
        while idx > 0 && !self.value.is_char_boundary(idx) {
            idx -= 1;
        }
        idx
    }

    fn next_boundary(&self) -> usize {
        if self.cursor >= self.value.len() {
            return self.value.len();
        }
        let mut idx = self.cursor + 1;
        while idx < self.value.len() && !self.value.is_char_boundary(idx) {
            idx += 1;
        }
        idx
    }

    pub fn masked(&self) -> String {
        "•".repeat(self.value.chars().count())
    }
}

/// Split a header recipient string on commas and semicolons.
pub fn split_recipients(value: &str) -> Vec<String> {
    value
        .split([',', ';'])
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_field_edits_at_char_boundaries() {
        let mut field = TextField::new("héllo");
        field.end();
        field.insert('!');
        assert_eq!(field.value, "héllo!");
        field.home();
        field.right();
        field.insert('X');
        assert_eq!(field.value, "hXéllo!");
        field.backspace();
        assert_eq!(field.value, "héllo!");
        field.delete();
        assert_eq!(field.value, "hllo!");
        assert!(field.value.is_char_boundary(field.cursor));
    }

    #[test]
    fn rejects_line_breaks() {
        let mut field = TextField::new("a");
        field.insert('\n');
        assert_eq!(field.value, "a");
    }

    #[test]
    fn splits_recipients() {
        assert_eq!(
            split_recipients("a@x, b@y; c@z , "),
            vec!["a@x", "b@y", "c@z"]
        );
    }

    #[test]
    fn masks_password() {
        assert_eq!(TextField::new("abc").masked(), "•••");
    }

    #[test]
    fn word_movement_and_kills() {
        let mut field = TextField::new("one two three");
        field.end();
        field.word_left();
        assert_eq!(field.cursor, 8);
        field.word_left();
        assert_eq!(field.cursor, 4);
        field.word_right();
        assert_eq!(field.cursor, 7);
        field.delete_word_back();
        assert_eq!(field.value, "one  three");
        assert_eq!(field.cursor, 4);

        let mut field = TextField::new("hello world");
        field.end();
        field.kill_to_start();
        assert_eq!(field.value, "");
        assert_eq!(field.cursor, 0);

        let mut field = TextField::new("hello world");
        field.home();
        field.word_right();
        field.kill_to_end();
        assert_eq!(field.value, "hello");
        assert_eq!(field.cursor, 5);
    }

    #[test]
    fn word_deletion_stops_at_punctuation() {
        let mut field = TextField::new("path/to-file.txt");
        field.end();
        field.delete_word_back();
        assert_eq!(field.value, "path/to-file.");
        field.delete_word_back();
        assert_eq!(field.value, "path/to-file");
        field.delete_word_back();
        assert_eq!(field.value, "path/to-");
        field.delete_word_back();
        assert_eq!(field.value, "path/to");
        field.delete_word_back();
        assert_eq!(field.value, "path/");
        field.delete_word_back();
        assert_eq!(field.value, "path");
        field.delete_word_back();
        assert_eq!(field.value, "");
    }

    #[test]
    fn word_movement_handles_unicode() {
        let mut field = TextField::new("héllo wörld");
        field.end();
        field.word_left();
        assert_eq!(field.cursor, "héllo ".len());
        field.word_left();
        assert_eq!(field.cursor, 0);
        field.word_right();
        assert_eq!(field.cursor, "héllo".len());
    }
}
