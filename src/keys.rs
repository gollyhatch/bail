use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    None,
    Quit,
    Back,
    Help,
    Refresh,
    FolderPalette,
    ThemePicker,
    AccountWizard,
    MoveDown,
    MoveUp,
    First,
    Last,
    HalfPageDown,
    HalfPageUp,
    PageDown,
    PageUp,
    Open,
    UnifiedInbox,
    GoArchive,
    GoDrafts,
    GoSent,
    GoTrash,
    ToggleSelect,
    SelectAll,
    FilterMessages,
    ExternalEdit,
    AccountSettings,
    Reply,
    ReplyAll,
    Forward,
    ComposeNew,
    Delete,
    Archive,
    ToggleFlag,
    ToggleRead,
    MoveTo,
    Attachments,
    OpenLinks,
    ToggleImages,
    NextField,
    PrevField,
    Send,
    CancelCompose,
    AddAttachment,
    RemoveAttachment,
    NextIdentity,
    PrevIdentity,
    AddIdentity,
    RemoveIdentity,
    Discover,
    TestConnection,
    SaveWizard,
    Input(char),
    Backspace,
    DeleteForward,
    CursorLeft,
    CursorRight,
    CursorHome,
    CursorEnd,
    CursorWordLeft,
    CursorWordRight,
    DeleteWordBack,
    KillToStart,
    KillToEnd,
    Unfocus,
    CycleNext,
    CyclePrev,
    Confirm,
    CancelOverlay,
    EditorKey(KeyEvent),
}

pub fn is_ctrl(key: &KeyEvent) -> bool {
    key.modifiers.contains(KeyModifiers::CONTROL)
}

fn plain(key: &KeyEvent) -> bool {
    !key.modifiers
        .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
}

fn ch(key: &KeyEvent) -> Option<char> {
    match key.code {
        KeyCode::Char(c) if plain(key) => Some(c),
        _ => None,
    }
}

fn ctrl(key: &KeyEvent, expected: char) -> bool {
    is_ctrl(key) && matches!(key.code, KeyCode::Char(c) if c.eq_ignore_ascii_case(&expected))
}

/// Shortcuts available in every non-overlay view.
pub fn global_action(key: &KeyEvent) -> Option<Action> {
    if ctrl(key, 'k') {
        return Some(Action::FolderPalette);
    }
    if ctrl(key, 't') {
        return Some(Action::ThemePicker);
    }
    if ctrl(key, 'r') {
        return Some(Action::Refresh);
    }
    if ctrl(key, 'c') {
        return Some(Action::Quit);
    }
    // Many terminals drop the Control modifier for Ctrl+, and deliver a plain
    // comma. Accept both, plus Ctrl+< for layouts where Shift is involved.
    if ctrl(key, ',') || ctrl(key, '<') || matches!(key.code, KeyCode::Char(',') if plain(key)) {
        return Some(Action::AccountSettings);
    }
    match key.code {
        KeyCode::Char('?') => Some(Action::Help),
        KeyCode::Char('A') if plain(key) => Some(Action::AccountWizard),
        KeyCode::Char('S') if plain(key) => Some(Action::AccountSettings),
        _ => None,
    }
}

/// Resolve the second key after a `g` prefix.
pub fn prefix_action(key: &KeyEvent) -> Option<Action> {
    match ch(key) {
        Some('g') => Some(Action::First),
        Some('i') => Some(Action::UnifiedInbox),
        Some('a') => Some(Action::GoArchive),
        Some('d') => Some(Action::GoDrafts),
        Some('s') => Some(Action::GoSent),
        Some('t') => Some(Action::GoTrash),
        _ => None,
    }
}

pub fn is_g_prefix(key: &KeyEvent) -> bool {
    matches!(ch(key), Some('g'))
}

pub fn list_action(key: &KeyEvent) -> Option<Action> {
    if let Some(action) = global_action(key) {
        return Some(action);
    }
    if ctrl(key, 'a') {
        return Some(Action::SelectAll);
    }
    match key.code {
        KeyCode::Char('j') | KeyCode::Down if plain(key) => Some(Action::MoveDown),
        KeyCode::Char('k') | KeyCode::Up if plain(key) => Some(Action::MoveUp),
        KeyCode::Char('g') if plain(key) => Some(Action::First),
        KeyCode::Char('G') if plain(key) => Some(Action::Last),
        KeyCode::Char('d') if is_ctrl(key) => Some(Action::HalfPageDown),
        KeyCode::Char('u') if is_ctrl(key) => Some(Action::HalfPageUp),
        KeyCode::Char(' ') if plain(key) => Some(Action::ToggleSelect),
        KeyCode::Char('/') if plain(key) => Some(Action::FilterMessages),
        KeyCode::PageDown => Some(Action::PageDown),
        KeyCode::PageUp => Some(Action::PageUp),
        KeyCode::Enter | KeyCode::Char('l') if plain(key) => Some(Action::Open),
        KeyCode::Char('q') if plain(key) => Some(Action::Quit),
        KeyCode::Char('r') if plain(key) => Some(Action::Reply),
        KeyCode::Char('R') => Some(Action::ReplyAll),
        KeyCode::Char('f') if plain(key) => Some(Action::Forward),
        KeyCode::Char('c') if plain(key) => Some(Action::ComposeNew),
        KeyCode::Char('D') if plain(key) => Some(Action::Delete),
        KeyCode::Char('e') if plain(key) => Some(Action::Archive),
        KeyCode::Char('s') if plain(key) => Some(Action::ToggleFlag),
        KeyCode::Char('u') if plain(key) => Some(Action::ToggleRead),
        KeyCode::Char('M') if plain(key) => Some(Action::MoveTo),
        KeyCode::Esc => Some(Action::Back),
        _ => None,
    }
}

pub fn reader_action(key: &KeyEvent) -> Option<Action> {
    if let Some(action) = global_action(key) {
        return Some(action);
    }
    match key.code {
        KeyCode::Char('j') | KeyCode::Down if plain(key) => Some(Action::MoveDown),
        KeyCode::Char('k') | KeyCode::Up if plain(key) => Some(Action::MoveUp),
        KeyCode::Char('d') if is_ctrl(key) => Some(Action::HalfPageDown),
        KeyCode::Char('u') if is_ctrl(key) => Some(Action::HalfPageUp),
        KeyCode::Char(' ') | KeyCode::PageDown if plain(key) => Some(Action::PageDown),
        KeyCode::Char('b') | KeyCode::PageUp if plain(key) => Some(Action::PageUp),
        KeyCode::Char('g') if plain(key) => Some(Action::First),
        KeyCode::Char('G') if plain(key) => Some(Action::Last),
        KeyCode::Char('q') | KeyCode::Char('h') if plain(key) => Some(Action::Back),
        KeyCode::Esc => Some(Action::Back),
        KeyCode::Char('a') if plain(key) => Some(Action::Attachments),
        KeyCode::Char('L') if plain(key) => Some(Action::OpenLinks),
        KeyCode::Char('i') if plain(key) => Some(Action::ToggleImages),
        KeyCode::Char('r') if plain(key) => Some(Action::Reply),
        KeyCode::Char('R') => Some(Action::ReplyAll),
        KeyCode::Char('f') if plain(key) => Some(Action::Forward),
        KeyCode::Char('c') if plain(key) => Some(Action::ComposeNew),
        KeyCode::Char('D') if plain(key) => Some(Action::Delete),
        KeyCode::Char('e') if plain(key) => Some(Action::Archive),
        KeyCode::Char('s') if plain(key) => Some(Action::ToggleFlag),
        KeyCode::Char('u') if plain(key) => Some(Action::ToggleRead),
        KeyCode::Char('M') if plain(key) => Some(Action::MoveTo),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ComposeField {
    To,
    Cc,
    Bcc,
    Subject,
    From,
    Body,
    Attachments,
}

pub fn compose_action(key: &KeyEvent, field: ComposeField) -> Action {
    if ctrl(key, 'e')
        || (key.modifiers.contains(KeyModifiers::ALT) && ch(key) == Some('e'))
        || key.code == KeyCode::F(4)
    {
        return Action::ExternalEdit;
    }
    if ctrl(key, 's') {
        return Action::Send;
    }
    if ctrl(key, 'q') || ctrl(key, 'c') {
        return Action::CancelCompose;
    }
    if ctrl(key, 'n') {
        return Action::NextField;
    }
    if ctrl(key, 'p') {
        return Action::PrevField;
    }
    if ctrl(key, 'o') {
        return Action::AddAttachment;
    }
    if ctrl(key, 'x') {
        return Action::RemoveAttachment;
    }
    if key.code == KeyCode::Tab {
        return Action::NextField;
    }
    if key.code == KeyCode::BackTab {
        return Action::PrevField;
    }
    match field {
        ComposeField::Body => return Action::EditorKey(*key),
        ComposeField::Attachments => {
            return match key.code {
                KeyCode::Char('j') | KeyCode::Down if plain(key) => Action::MoveDown,
                KeyCode::Char('k') | KeyCode::Up if plain(key) => Action::MoveUp,
                KeyCode::Enter if plain(key) => Action::NextField,
                KeyCode::Esc => Action::Unfocus,
                _ => Action::None,
            };
        }
        ComposeField::From => {
            if key.code == KeyCode::Char(' ') && plain(key) {
                return if key.modifiers.contains(KeyModifiers::SHIFT) {
                    Action::PrevIdentity
                } else {
                    Action::NextIdentity
                };
            }
        }
        _ => {}
    }
    if let Some(action) = line_edit_action(key) {
        return action;
    }
    match key.code {
        KeyCode::Char(c) if plain(key) => Action::Input(c),
        KeyCode::Backspace => Action::Backspace,
        KeyCode::Delete => Action::DeleteForward,
        KeyCode::Left => Action::CursorLeft,
        KeyCode::Right => Action::CursorRight,
        KeyCode::Home => Action::CursorHome,
        KeyCode::End => Action::CursorEnd,
        KeyCode::Enter => Action::NextField,
        KeyCode::Tab => Action::NextField,
        KeyCode::BackTab => Action::PrevField,
        KeyCode::Esc => Action::Unfocus,
        _ => Action::None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WizardFieldKind {
    Text,
    Cycle,
}

pub fn wizard_action(key: &KeyEvent, kind: WizardFieldKind) -> Action {
    if ctrl(key, 'd') {
        return Action::Discover;
    }
    if ctrl(key, 't') {
        return Action::TestConnection;
    }
    if ctrl(key, 'i') {
        return Action::AddIdentity;
    }
    if ctrl(key, 's') {
        return Action::SaveWizard;
    }
    match key.code {
        KeyCode::Tab | KeyCode::Enter => return Action::NextField,
        KeyCode::BackTab => return Action::PrevField,
        KeyCode::Delete if kind == WizardFieldKind::Cycle => return Action::RemoveIdentity,
        KeyCode::Insert => return Action::AddIdentity,
        KeyCode::Esc => return Action::CancelOverlay,
        _ => {}
    }
    match kind {
        WizardFieldKind::Cycle => match key.code {
            KeyCode::Char(' ') | KeyCode::Char('j') | KeyCode::Right => Action::CycleNext,
            KeyCode::Char('k') | KeyCode::Left => Action::CyclePrev,
            _ => Action::None,
        },
        WizardFieldKind::Text => text_action(key),
    }
}

/// Readline-style editing shared by every single-line text input.
fn line_edit_action(key: &KeyEvent) -> Option<Action> {
    if ctrl(key, 'a') {
        return Some(Action::CursorHome);
    }
    if ctrl(key, 'e') {
        return Some(Action::CursorEnd);
    }
    if ctrl(key, 'u') {
        return Some(Action::KillToStart);
    }
    if ctrl(key, 'k') {
        return Some(Action::KillToEnd);
    }
    if ctrl(key, 'w') {
        return Some(Action::DeleteWordBack);
    }
    let word_modifier = key
        .modifiers
        .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
    if word_modifier {
        match key.code {
            KeyCode::Left => return Some(Action::CursorWordLeft),
            KeyCode::Right => return Some(Action::CursorWordRight),
            KeyCode::Backspace => return Some(Action::DeleteWordBack),
            _ => {}
        }
    }
    None
}

fn text_action(key: &KeyEvent) -> Action {
    if let Some(action) = line_edit_action(key) {
        return action;
    }
    match key.code {
        KeyCode::Char(c) if plain(key) => Action::Input(c),
        KeyCode::Backspace => Action::Backspace,
        KeyCode::Delete => Action::DeleteForward,
        KeyCode::Left => Action::CursorLeft,
        KeyCode::Right => Action::CursorRight,
        KeyCode::Home => Action::CursorHome,
        KeyCode::End => Action::CursorEnd,
        KeyCode::Esc => Action::CancelOverlay,
        _ => Action::None,
    }
}

pub fn palette_action(key: &KeyEvent) -> Action {
    if ctrl(key, 'n') {
        return Action::MoveDown;
    }
    if ctrl(key, 'p') {
        return Action::MoveUp;
    }
    if let Some(action) = line_edit_action(key) {
        return action;
    }
    match key.code {
        KeyCode::Up => Action::MoveUp,
        KeyCode::Down => Action::MoveDown,
        KeyCode::Enter => Action::Confirm,
        KeyCode::Esc => Action::CancelOverlay,
        KeyCode::Backspace => Action::Backspace,
        KeyCode::Char(c) if plain(key) => Action::Input(c),
        _ => Action::None,
    }
}

pub fn theme_action(key: &KeyEvent) -> Action {
    match key.code {
        KeyCode::Up => Action::MoveUp,
        KeyCode::Down => Action::MoveDown,
        _ => text_prompt_action(key),
    }
}

pub fn confirm_action(key: &KeyEvent) -> Action {
    match key.code {
        KeyCode::Char('y') | KeyCode::Char('Y') | KeyCode::Enter => Action::Confirm,
        KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Esc => Action::CancelOverlay,
        _ => Action::None,
    }
}

pub fn password_action(key: &KeyEvent) -> Action {
    match key.code {
        KeyCode::Enter => Action::Confirm,
        KeyCode::Esc => Action::CancelOverlay,
        _ => text_action(key),
    }
}

pub fn text_prompt_action(key: &KeyEvent) -> Action {
    match key.code {
        KeyCode::Enter => Action::Confirm,
        KeyCode::Esc => Action::CancelOverlay,
        _ => text_action(key),
    }
}

pub fn attachment_action(key: &KeyEvent) -> Action {
    match key.code {
        KeyCode::Char('j') | KeyCode::Down => Action::MoveDown,
        KeyCode::Char('k') | KeyCode::Up => Action::MoveUp,
        KeyCode::Enter => Action::Confirm,
        KeyCode::Esc => Action::CancelOverlay,
        _ => Action::None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn ctrl_key(c: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL)
    }

    #[test]
    fn global_shortcuts() {
        assert_eq!(global_action(&ctrl_key('k')), Some(Action::FolderPalette));
        assert_eq!(global_action(&ctrl_key('t')), Some(Action::ThemePicker));
        assert_eq!(global_action(&ctrl_key('r')), Some(Action::Refresh));
        assert_eq!(global_action(&ctrl_key('c')), Some(Action::Quit));
        assert_eq!(global_action(&ctrl_key(',')), Some(Action::AccountSettings));
        assert_eq!(
            global_action(&key(KeyCode::Char(','))),
            Some(Action::AccountSettings),
            "terminals that drop Ctrl for Ctrl+, still open settings"
        );
        assert_eq!(global_action(&key(KeyCode::Char('?'))), Some(Action::Help));
        assert_eq!(
            global_action(&key(KeyCode::Char('A'))),
            Some(Action::AccountWizard)
        );
        assert_eq!(global_action(&key(KeyCode::Char('z'))), None);
    }

    #[test]
    fn g_prefix() {
        assert!(is_g_prefix(&key(KeyCode::Char('g'))));
        assert_eq!(prefix_action(&key(KeyCode::Char('g'))), Some(Action::First));
        assert_eq!(
            prefix_action(&key(KeyCode::Char('i'))),
            Some(Action::UnifiedInbox)
        );
        assert_eq!(
            prefix_action(&key(KeyCode::Char('a'))),
            Some(Action::GoArchive)
        );
        assert_eq!(
            prefix_action(&key(KeyCode::Char('d'))),
            Some(Action::GoDrafts)
        );
        assert_eq!(
            prefix_action(&key(KeyCode::Char('s'))),
            Some(Action::GoSent)
        );
        assert_eq!(
            prefix_action(&key(KeyCode::Char('t'))),
            Some(Action::GoTrash)
        );
        assert_eq!(prefix_action(&key(KeyCode::Char('x'))), None);
    }

    #[test]
    fn list_keys() {
        let ctx = Action::None;
        assert_eq!(
            list_action(&key(KeyCode::Char('j'))),
            Some(Action::MoveDown)
        );
        assert_eq!(list_action(&key(KeyCode::Char('k'))), Some(Action::MoveUp));
        assert_eq!(list_action(&key(KeyCode::Char('G'))), Some(Action::Last));
        assert_eq!(list_action(&ctrl_key('d')), Some(Action::HalfPageDown));
        assert_eq!(list_action(&ctrl_key('u')), Some(Action::HalfPageUp));
        assert_eq!(
            list_action(&key(KeyCode::Char(' '))),
            Some(Action::ToggleSelect)
        );
        assert_eq!(
            list_action(&key(KeyCode::Char('/'))),
            Some(Action::FilterMessages)
        );
        assert_eq!(list_action(&key(KeyCode::Enter)), Some(Action::Open));
        assert_eq!(list_action(&key(KeyCode::Char('l'))), Some(Action::Open));
        assert_eq!(list_action(&ctrl_key('a')), Some(Action::SelectAll));
        assert_eq!(reader_action(&ctrl_key('a')), None);
        assert_eq!(list_action(&key(KeyCode::Char('h'))), None);
        assert_eq!(list_action(&key(KeyCode::Tab)), None);
        assert_eq!(list_action(&key(KeyCode::Char('q'))), Some(Action::Quit));
        assert_eq!(list_action(&key(KeyCode::Char('r'))), Some(Action::Reply));
        assert_eq!(
            list_action(&key(KeyCode::Char('R'))),
            Some(Action::ReplyAll)
        );
        assert_eq!(list_action(&key(KeyCode::Char('f'))), Some(Action::Forward));
        assert_eq!(
            list_action(&key(KeyCode::Char('c'))),
            Some(Action::ComposeNew)
        );
        assert_eq!(list_action(&key(KeyCode::Char('D'))), Some(Action::Delete));
        assert_eq!(list_action(&key(KeyCode::Char('d'))), None);
        assert_eq!(list_action(&key(KeyCode::Char('e'))), Some(Action::Archive));
        assert_eq!(
            list_action(&key(KeyCode::Char('s'))),
            Some(Action::ToggleFlag)
        );
        assert_eq!(
            list_action(&key(KeyCode::Char('u'))),
            Some(Action::ToggleRead)
        );
        assert_eq!(list_action(&key(KeyCode::Char('M'))), Some(Action::MoveTo));
        assert_eq!(list_action(&key(KeyCode::Char('m'))), None);
        assert_eq!(list_action(&ctrl_key('k')), Some(Action::FolderPalette));
        assert_eq!(list_action(&key(KeyCode::Char('g'))), Some(Action::First));
        assert_eq!(ctx, Action::None);
    }

    #[test]
    fn reader_keys() {
        assert_eq!(reader_action(&key(KeyCode::Char('q'))), Some(Action::Back));
        assert_eq!(reader_action(&key(KeyCode::Char('h'))), Some(Action::Back));
        assert_eq!(reader_action(&key(KeyCode::Esc)), Some(Action::Back));
        assert_eq!(
            reader_action(&key(KeyCode::Char('a'))),
            Some(Action::Attachments)
        );
        assert_eq!(
            reader_action(&key(KeyCode::Char('b'))),
            Some(Action::PageUp)
        );
        assert_eq!(
            reader_action(&key(KeyCode::Char(' '))),
            Some(Action::PageDown)
        );
        assert_eq!(reader_action(&ctrl_key('d')), Some(Action::HalfPageDown));
        assert_eq!(reader_action(&ctrl_key('u')), Some(Action::HalfPageUp));
        assert_eq!(
            reader_action(&key(KeyCode::Char('D'))),
            Some(Action::Delete)
        );
        assert_eq!(
            reader_action(&key(KeyCode::Char('e'))),
            Some(Action::Archive)
        );
        assert_eq!(
            reader_action(&key(KeyCode::Char('M'))),
            Some(Action::MoveTo)
        );
        assert_eq!(reader_action(&key(KeyCode::Char('g'))), Some(Action::First));
        assert_eq!(reader_action(&key(KeyCode::Char('G'))), Some(Action::Last));
    }

    #[test]
    fn compose_keys() {
        use ComposeField::*;
        assert_eq!(compose_action(&ctrl_key('s'), Body), Action::Send);
        assert_eq!(compose_action(&ctrl_key('e'), Body), Action::ExternalEdit);
        assert_eq!(compose_action(&ctrl_key('q'), Body), Action::CancelCompose);
        assert_eq!(compose_action(&ctrl_key('c'), To), Action::CancelCompose);
        assert_eq!(compose_action(&ctrl_key('n'), To), Action::NextField);
        assert_eq!(compose_action(&ctrl_key('p'), To), Action::PrevField);
        assert_eq!(compose_action(&ctrl_key('o'), Body), Action::AddAttachment);
        assert_eq!(
            compose_action(&ctrl_key('x'), Attachments),
            Action::RemoveAttachment
        );
        assert_eq!(
            compose_action(&key(KeyCode::Char('x')), To),
            Action::Input('x')
        );
        assert_eq!(
            compose_action(&key(KeyCode::Enter), Subject),
            Action::NextField
        );
        assert_eq!(compose_action(&key(KeyCode::Tab), Body), Action::NextField);
        assert_eq!(
            compose_action(&key(KeyCode::BackTab), Body),
            Action::PrevField
        );
        assert_eq!(
            compose_action(&key(KeyCode::Tab), Attachments),
            Action::NextField
        );
        assert_eq!(compose_action(&key(KeyCode::Esc), To), Action::Unfocus);
        assert_eq!(
            compose_action(&key(KeyCode::Char(' ')), From),
            Action::NextIdentity
        );
        let shift_space = KeyEvent::new(KeyCode::Char(' '), KeyModifiers::SHIFT);
        assert_eq!(compose_action(&shift_space, From), Action::PrevIdentity);
        assert_eq!(
            compose_action(&key(KeyCode::Char('j')), Attachments),
            Action::MoveDown
        );
        assert_eq!(
            compose_action(&key(KeyCode::Char('k')), Attachments),
            Action::MoveUp
        );
        assert_eq!(
            compose_action(&key(KeyCode::Char('q')), To),
            Action::Input('q')
        );
        assert!(matches!(
            compose_action(&key(KeyCode::Char('q')), Body),
            Action::EditorKey(_)
        ));
        for (event, expected) in [
            (ctrl_key('a'), Action::CursorHome),
            (ctrl_key('u'), Action::KillToStart),
            (ctrl_key('k'), Action::KillToEnd),
            (ctrl_key('w'), Action::DeleteWordBack),
            (
                KeyEvent::new(KeyCode::Left, KeyModifiers::ALT),
                Action::CursorWordLeft,
            ),
            (
                KeyEvent::new(KeyCode::Right, KeyModifiers::CONTROL),
                Action::CursorWordRight,
            ),
        ] {
            assert_eq!(compose_action(&event, Subject), expected);
        }
    }

    #[test]
    fn wizard_keys() {
        use WizardFieldKind::*;
        assert_eq!(wizard_action(&ctrl_key('d'), Text), Action::Discover);
        assert_eq!(wizard_action(&ctrl_key('t'), Text), Action::TestConnection);
        assert_eq!(wizard_action(&ctrl_key('e'), Text), Action::CursorEnd);
        assert_eq!(wizard_action(&ctrl_key('w'), Text), Action::DeleteWordBack);
        assert_eq!(wizard_action(&ctrl_key('k'), Text), Action::KillToEnd);
        assert_eq!(wizard_action(&ctrl_key('i'), Text), Action::AddIdentity);
        assert_eq!(wizard_action(&ctrl_key('s'), Text), Action::SaveWizard);
        assert_eq!(wizard_action(&key(KeyCode::Tab), Text), Action::NextField);
        assert_eq!(
            wizard_action(&key(KeyCode::BackTab), Text),
            Action::PrevField
        );
        assert_eq!(
            wizard_action(&key(KeyCode::Esc), Text),
            Action::CancelOverlay
        );
        assert_eq!(wizard_action(&key(KeyCode::Left), Text), Action::CursorLeft);
        assert_eq!(
            wizard_action(&key(KeyCode::Right), Text),
            Action::CursorRight
        );
        assert_eq!(wizard_action(&key(KeyCode::Left), Cycle), Action::CyclePrev);
        assert_eq!(
            wizard_action(&key(KeyCode::Right), Cycle),
            Action::CycleNext
        );
        assert_eq!(
            wizard_action(&key(KeyCode::Char(' ')), Cycle),
            Action::CycleNext
        );
        assert_eq!(
            wizard_action(&key(KeyCode::Char(' ')), Text),
            Action::Input(' ')
        );
        assert_eq!(
            wizard_action(&key(KeyCode::Delete), Cycle),
            Action::RemoveIdentity
        );
        assert_eq!(
            wizard_action(&key(KeyCode::Insert), Text),
            Action::AddIdentity
        );
    }

    #[test]
    fn overlay_keys_do_not_leak() {
        assert_eq!(palette_action(&key(KeyCode::Char('j'))), Action::Input('j'));
        assert_eq!(palette_action(&ctrl_key('n')), Action::MoveDown);
        assert_eq!(palette_action(&key(KeyCode::Enter)), Action::Confirm);
        assert_eq!(confirm_action(&key(KeyCode::Char('y'))), Action::Confirm);
        assert_eq!(confirm_action(&key(KeyCode::Char('z'))), Action::None);
        assert_eq!(
            password_action(&key(KeyCode::Char('a'))),
            Action::Input('a')
        );
        assert_eq!(text_prompt_action(&key(KeyCode::Enter)), Action::Confirm);
        assert_eq!(
            attachment_action(&key(KeyCode::Char('j'))),
            Action::MoveDown
        );
        assert_eq!(palette_action(&ctrl_key('k')), Action::KillToEnd);
        assert_eq!(theme_action(&key(KeyCode::Up)), Action::MoveUp);
        assert_eq!(theme_action(&ctrl_key('a')), Action::CursorHome);
        assert_eq!(theme_action(&ctrl_key('w')), Action::DeleteWordBack);
        assert_eq!(palette_action(&ctrl_key('a')), Action::CursorHome);
        let alt_left = KeyEvent::new(KeyCode::Left, KeyModifiers::ALT);
        assert_eq!(palette_action(&alt_left), Action::CursorWordLeft);
    }
}
