use std::sync::Arc;

use async_trait::async_trait;
use bail::accounts::AccountRuntime;
use bail::app::App;
use bail::config::{
    AccountConfig, Config, IncomingConfig, IncomingProtocol, OutgoingConfig, Security,
};
use bail::mail::{
    AccountId, Attachment, Envelope, Flag, Flags, Folder, FolderKind, MailAccount, MailError,
    Mailbox, ParsedMessage,
};
use bail::state::View;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::style::Color;

type AppendLog = Arc<std::sync::Mutex<Vec<(String, Vec<u8>)>>>;

struct MockAccount {
    id: AccountId,
    folders: Vec<Folder>,
    inbox: Vec<Envelope>,
    bodies: Vec<(u32, ParsedMessage)>,
    appends: Option<AppendLog>,
}

#[async_trait]
impl MailAccount for MockAccount {
    fn id(&self) -> AccountId {
        self.id
    }

    async fn list_folders(&self) -> Result<Vec<Folder>, MailError> {
        Ok(self.folders.clone())
    }

    async fn fetch_envelopes(
        &self,
        _folder: &str,
        limit: usize,
    ) -> Result<Vec<Envelope>, MailError> {
        Ok(self.inbox.iter().take(limit).cloned().collect())
    }

    async fn fetch_message(&self, _folder: &str, uid: u32) -> Result<ParsedMessage, MailError> {
        self.bodies
            .iter()
            .find(|(id, _)| *id == uid)
            .map(|(_, message)| message.clone())
            .ok_or_else(|| MailError::Protocol("missing".to_string()))
    }

    async fn set_flags(
        &self,
        _folder: &str,
        _uid: u32,
        _add: &[Flag],
        _remove: &[Flag],
    ) -> Result<(), MailError> {
        Ok(())
    }

    async fn move_message(&self, _folder: &str, _uid: u32, _dest: &str) -> Result<(), MailError> {
        Ok(())
    }

    async fn delete_permanently(&self, _folder: &str, _uid: u32) -> Result<(), MailError> {
        Ok(())
    }

    async fn search(
        &self,
        _folder: &str,
        query: &str,
        limit: usize,
    ) -> Result<Vec<Envelope>, MailError> {
        Ok(self
            .inbox
            .iter()
            .filter(|envelope| envelope.subject.contains(query))
            .take(limit)
            .cloned()
            .collect())
    }

    async fn append(&self, folder: &str, raw: &[u8]) -> Result<(), MailError> {
        if let Some(appends) = &self.appends {
            appends
                .lock()
                .unwrap()
                .push((folder.to_string(), raw.to_vec()));
        }
        Ok(())
    }

    async fn append_draft(&self, folder: &str, raw: &[u8]) -> Result<(), MailError> {
        self.append(folder, raw).await
    }
}

fn account_config() -> AccountConfig {
    AccountConfig {
        name: "Personal".to_string(),
        email: "me@example.com".to_string(),
        password: "secret".to_string(),
        identities: Vec::new(),
        default_identity: 0,
        incoming: IncomingConfig {
            protocol: IncomingProtocol::Imap,
            host: "imap.example.com".to_string(),
            port: 993,
            security: Security::Ssl,
            username: "me@example.com".to_string(),
            password: None,
            ca_file: None,
        },
        outgoing: OutgoingConfig {
            host: "smtp.example.com".to_string(),
            port: 465,
            security: Security::Ssl,
            username: "me@example.com".to_string(),
            password: None,
            ca_file: None,
        },
        trash_folder: None,
        archive_folder: None,
        sent_folder: None,
        drafts_folder: None,
        password_command: None,
    }
}

fn folder(raw: &str, kind: FolderKind, unread: u32) -> Folder {
    Folder {
        raw_name: raw.to_string(),
        display_name: raw.to_string(),
        delimiter: Some('/'),
        kind,
        unread,
        total: unread,
    }
}

fn envelope(uid: u32, subject: &str, seen: bool) -> Envelope {
    Envelope {
        uid,
        uidl: None,
        subject: subject.to_string(),
        from: vec![Mailbox {
            name: Some("Ann".to_string()),
            address: "ann@example.org".to_string(),
        }],
        reply_to: Vec::new(),
        to: vec![Mailbox {
            name: None,
            address: "me@example.com".to_string(),
        }],
        cc: Vec::new(),
        date: chrono::DateTime::parse_from_rfc3339(if uid == 2 {
            "2024-01-03T03:04:05Z"
        } else {
            "2024-01-02T03:04:05Z"
        })
        .ok()
        .map(|d| d.with_timezone(&chrono::Utc)),
        flags: Flags {
            seen,
            ..Default::default()
        },
        message_id: Some("<m1@example.org>".to_string()),
        in_reply_to: None,
        references: Vec::new(),
        newsletter: false,
        unsubscribe: None,
    }
}

fn parsed(uid: u32, subject: &str) -> ParsedMessage {
    let envelope = envelope(uid, subject, true);
    ParsedMessage {
        headers: vec![
            ("From".to_string(), "Ann <ann@example.org>".to_string()),
            ("To".to_string(), "me@example.com".to_string()),
            ("Subject".to_string(), subject.to_string()),
            (
                "Date".to_string(),
                "Tue, 02 Jan 2024 03:04:05 +0000".to_string(),
            ),
        ],
        raw_headers: vec![
            ("Return-Path".to_string(), "<ann@example.org>".to_string()),
            ("From".to_string(), "Ann <ann@example.org>".to_string()),
            ("To".to_string(), "me@example.com".to_string()),
            ("Subject".to_string(), subject.to_string()),
            (
                "Date".to_string(),
                "Tue, 02 Jan 2024 03:04:05 +0000".to_string(),
            ),
            ("Message-ID".to_string(), format!("<m{uid}@example.org>")),
            ("X-Mailer".to_string(), "bail tests".to_string()),
        ],
        envelope,
        text: "Hello body\nSecond line".to_string(),
        html: None,
        html_converted: false,
        attachments: vec![Attachment {
            name: "report.pdf".to_string(),
            mime: "application/pdf".to_string(),
            data: vec![1, 2, 3],
        }],
    }
}

fn png_attachment() -> Vec<u8> {
    let image = image::RgbaImage::from_pixel(4, 4, image::Rgba([220, 30, 30, 255]));
    let mut bytes = Vec::new();
    image::DynamicImage::ImageRgba8(image)
        .write_to(
            &mut std::io::Cursor::new(&mut bytes),
            image::ImageFormat::Png,
        )
        .unwrap();
    bytes
}

fn app() -> App {
    app_with_appends(None)
}

fn app_with_appends(appends: Option<AppendLog>) -> App {
    let cfg = account_config();
    let account = AccountRuntime {
        cfg: cfg.clone(),
        password: "secret".to_string(),
        mail: Arc::new(MockAccount {
            id: 0,
            folders: vec![
                folder("INBOX", FolderKind::Inbox, 2),
                folder("Sent", FolderKind::Sent, 0),
                folder("Archive", FolderKind::Archive, 0),
                folder("Drafts", FolderKind::Drafts, 0),
                folder("Trash", FolderKind::Trash, 0),
            ],
            inbox: vec![
                envelope(2, "Second seeded subject", false),
                envelope(1, "First seeded subject", true),
            ],
            bodies: vec![(2, parsed(2, "Second seeded subject"))],
            appends,
        }),
        status: bail::accounts::AccountStatus::Ready,
        folders: vec![
            folder("INBOX", FolderKind::Inbox, 2),
            folder("Sent", FolderKind::Sent, 0),
            folder("Archive", FolderKind::Archive, 0),
            folder("Drafts", FolderKind::Drafts, 0),
            folder("Trash", FolderKind::Trash, 0),
        ],
        inbox: vec![
            envelope(2, "Second seeded subject", false),
            envelope(1, "First seeded subject", true),
        ],
        syncing: false,
        folders_loaded: true,
        idle_started: false,
        idle_epoch: std::sync::Arc::new(std::sync::atomic::AtomicU64::new(1)),
    };
    let config = Config {
        accounts: vec![cfg],
        ..Default::default()
    };
    let mut app = App::new_with_accounts(config, "/tmp/bail-test.toml".into(), vec![account]);
    app.view = View::List;
    app.size = ratatui::layout::Rect::new(0, 0, 120, 40);
    app
}

fn render_buffer(app: &mut App, width: u16, height: u16) -> ratatui::buffer::Buffer {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal.draw(|frame| bail::ui::render(app, frame)).unwrap();
    terminal.backend().buffer().clone()
}

fn buffer_text(buffer: &ratatui::buffer::Buffer) -> String {
    let mut text = String::new();
    for y in 0..buffer.area.height {
        for x in 0..buffer.area.width {
            text.push_str(buffer[(x, y)].symbol());
        }
        text.push('\n');
    }
    text
}

fn render(app: &mut App, width: u16, height: u16) -> String {
    let buffer = render_buffer(app, width, height);
    buffer_text(&buffer)
}

fn press(app: &mut App, code: KeyCode) {
    app.on_key(KeyEvent::new(code, KeyModifiers::NONE));
}

fn ctrl(app: &mut App, c: char) {
    app.on_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL));
}

/// Walk the settings screen into its account subsection (single-account fixtures).
fn open_account_settings(app: &mut App) {
    press(app, KeyCode::Char('S'));
    assert!(
        matches!(
            app.overlay.as_ref(),
            Some(bail::state::Overlay::Settings(_))
        ),
        "S opens the settings screen"
    );
    press(app, KeyCode::Char('G'));
    press(app, KeyCode::Char('k'));
    press(app, KeyCode::Enter);
    assert!(
        matches!(
            app.overlay.as_ref(),
            Some(bail::state::Overlay::AccountSettings(_))
        ),
        "the account row opens the account settings subsection"
    );
}

fn compose_config() -> Config {
    let mut cfg = account_config();
    cfg.incoming.host = "127.0.0.1".to_string();
    cfg.incoming.port = 1;
    cfg.incoming.security = Security::None;
    Config {
        accounts: vec![cfg],
        ..Default::default()
    }
}

#[tokio::test]
async fn compose_command_opens_only_the_compose_screen() {
    let mut app = App::new_compose(
        compose_config(),
        "/tmp/bail-compose-test.toml".into(),
        bail::mail::ComposeDraft::default(),
    )
    .await
    .unwrap();
    assert!(app.compose.is_some(), "compose opens without the list");
    let text = render(&mut app, 120, 40);
    assert!(text.contains("Compose"), "{text}");
    assert!(!text.contains("Unified Inbox"), "{text}");
    assert!(!text.contains("No messages"), "{text}");
    assert!(!text.contains("Second seeded subject"), "{text}");

    press(&mut app, KeyCode::Esc);
    assert!(app.compose.is_none(), "Esc leaves the compose screen");
    assert!(app.quit, "compose-only sessions end with the message");
}

#[tokio::test]
async fn compose_command_prefills_recipients_and_subject() {
    let draft = bail::mail::ComposeDraft {
        to: vec!["one@example.org".to_string(), "two@example.org".to_string()],
        subject: "Hello there".to_string(),
        ..Default::default()
    };
    let mut app = App::new_compose(
        compose_config(),
        "/tmp/bail-compose-prefill.toml".into(),
        draft,
    )
    .await
    .unwrap();
    let compose = app.compose.as_ref().expect("compose open");
    assert_eq!(compose.to.value, "one@example.org, two@example.org");
    assert_eq!(compose.subject.value, "Hello there");
    let text = render(&mut app, 120, 40);
    let recipient_row = |needle: &str| {
        text.lines()
            .find(|line| line.contains(needle))
            .unwrap_or_else(|| panic!("missing recipient row {needle}: {text}"))
    };
    let first = recipient_row("one@example.org");
    assert!(first.contains("to"), "recipient kind tag: {first}");
    assert!(
        !first.contains("Hello there") && !first.contains("two@example.org"),
        "one recipient per row: {first}"
    );
    let second = recipient_row("two@example.org");
    assert!(second.contains("to"), "recipient kind tag: {second}");
    let subject_row = recipient_row("Hello there");
    assert!(
        subject_row.contains("Subject"),
        "the subject has its own labelled row: {text}"
    );
    assert!(
        !subject_row.contains("example.org"),
        "the subject is not a recipient: {text}"
    );
}

#[tokio::test]
async fn compose_command_without_accounts_quits_after_the_wizard() {
    let mut app = App::new_compose(
        Config::default(),
        "/tmp/bail-compose-no-accounts.toml".into(),
        bail::mail::ComposeDraft::default(),
    )
    .await
    .unwrap();
    assert!(app.compose.is_none(), "no account, no compose screen");
    assert!(matches!(
        app.overlay.as_ref(),
        Some(bail::state::Overlay::Wizard(_))
    ));
    press(&mut app, KeyCode::Esc);
    assert!(app.overlay.is_none());
    assert!(app.compose.is_none());
    assert!(app.quit, "an empty compose session does not linger");
}

#[tokio::test]
async fn renders_unified_inbox() {
    let mut app = app();
    let text = render(&mut app, 120, 40);
    let header = text.lines().next().expect("header line");
    assert!(header.contains("bail"), "brand in header: {header:?}");
    assert!(
        text.contains("Unified Inbox (2 unread / 2 total)"),
        "{text}"
    );
    assert!(text.contains("Personal"), "{text}");
    assert!(text.contains("Second seeded subject"), "{text}");
    assert!(text.contains("First seeded subject"), "{text}");
    assert!(text.contains('●'), "unread marker missing: {text}");
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[1].trim(), "", "default vertical margin is one line");
    assert!(
        lines[2].starts_with("  ●"),
        "default horizontal margin is two columns: {:?}",
        lines[2]
    );
    let second = lines
        .iter()
        .position(|line| line.contains("Second seeded subject"))
        .expect("second message visible");
    let first = lines
        .iter()
        .position(|line| line.contains("First seeded subject"))
        .expect("first message visible");
    assert_eq!(first, second + 3, "one blank line between messages");
    assert!(lines[second + 1].contains("Ann"));
    assert!(lines[second + 2].trim().is_empty());
    assert!(
        !text.contains("TODAY") && !text.contains("OLDER"),
        "single-bucket lists do not get date headers: {text}"
    );
}

#[tokio::test]
async fn empty_state_has_icon_and_hint() {
    let mut app = app();
    app.visible.clear();
    let text = render(&mut app, 120, 40);
    assert!(text.contains('✉'), "empty state icon: {text}");
    assert!(text.contains("Ctrl+R refresh"), "empty state hint: {text}");
}

#[tokio::test]
async fn canvas_uses_base_background() {
    let mut app = app();
    let buffer = render_buffer(&mut app, 120, 40);
    assert_eq!(
        buffer[(119, 1)].bg,
        app.theme.styles.base.bg.unwrap(),
        "uncovered body margin uses the base canvas"
    );
    assert_eq!(
        buffer[(119, 0)].bg,
        app.theme.styles.panel.bg.unwrap(),
        "header chrome uses the panel background"
    );
}

#[tokio::test]
async fn selection_highlight_excludes_spacer_line() {
    let mut app = app();
    press(&mut app, KeyCode::Char(' '));
    press(&mut app, KeyCode::Char(' '));
    assert_eq!(app.bulk.len(), 2);
    let buffer = render_buffer(&mut app, 120, 40);
    let selected_bg = app.theme.styles.selected.bg.unwrap();
    let cursor_bg = app.theme.styles.selected_active.bg.unwrap();
    // Header row 0, body starts at 1, default vertical margin 1.
    assert_eq!(
        buffer[(4, 3)].bg,
        selected_bg,
        "first details row highlighted"
    );
    assert_eq!(
        buffer[(4, 4)].bg,
        app.theme.styles.base.bg.unwrap(),
        "first spacer not highlighted, base canvas shows through"
    );
    assert_eq!(
        buffer[(4, 6)].bg,
        cursor_bg,
        "cursor details row highlighted"
    );
    assert_eq!(
        buffer[(4, 7)].bg,
        app.theme.styles.base.bg.unwrap(),
        "cursor spacer not highlighted, base canvas shows through"
    );
}

#[tokio::test]
async fn list_margins_are_configurable() {
    let mut app = app();
    app.config.list_margin_horizontal = 4;
    app.config.list_margin_vertical = 2;
    let text = render(&mut app, 120, 40);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[1].trim(), "");
    assert_eq!(lines[2].trim(), "");
    assert!(lines[3].starts_with("    ●"), "{:?}", lines[3]);
    assert!(lines[3].contains("Second seeded subject"));
}

#[tokio::test]
async fn date_range_headers_group_messages() {
    let mut app = app();
    let now = chrono::Utc::now();
    app.accounts[0].inbox[0].date = Some(now);
    app.accounts[0].inbox[1].date = Some(now - chrono::Duration::days(1));
    app.rebuild_unified();
    let text = render(&mut app, 120, 40);
    let lines: Vec<&str> = text.lines().collect();
    let today = lines
        .iter()
        .position(|line| line.contains("TODAY"))
        .unwrap();
    let subject = lines
        .iter()
        .position(|line| line.contains("Second seeded subject"))
        .unwrap();
    let yesterday = lines
        .iter()
        .position(|line| line.contains("YESTERDAY"))
        .unwrap();
    assert!(today < subject && subject < yesterday, "{text}");
    assert_eq!(yesterday, subject + 3, "header follows the spacer");
}

#[tokio::test]
async fn unified_header_count_refreshes_from_folder_totals() {
    let mut app = app();
    let mut folders = app.accounts[0].folders.clone();
    folders[0].total = 77;
    app.on_event(bail::app::AppEvent::Folders {
        account: 0,
        result: Ok(folders),
    });
    let text = render(&mut app, 120, 40);
    assert!(
        text.contains("Unified Inbox (2 unread / 77 total)"),
        "{text}"
    );
}

#[tokio::test]
async fn reader_toggles_full_headers() {
    let mut app = app();
    app.bodies.insert(
        bail::mail::MessageKey {
            account: 0,
            folder: "INBOX".to_string(),
            uid: 2,
        },
        parsed(2, "Second seeded subject"),
    );
    press(&mut app, KeyCode::Enter);
    let text = render(&mut app, 120, 40);
    assert!(text.contains("From"), "{text}");
    assert!(
        !text.contains("Message-ID"),
        "only curated headers by default: {text}"
    );

    press(&mut app, KeyCode::Char('H'));
    let text = render(&mut app, 120, 40);
    assert!(text.contains("Message-ID"), "{text}");
    assert!(text.contains("<m2@example.org>"), "{text}");
    assert!(text.contains("Return-Path"), "{text}");
    assert!(text.contains("full headers on"), "{text}");

    press(&mut app, KeyCode::Char('H'));
    let text = render(&mut app, 120, 40);
    assert!(!text.contains("Message-ID"), "{text}");
    assert!(text.contains("From"), "{text}");
}

#[tokio::test]
async fn opens_reader_with_headers_and_attachments() {
    let mut app = app();
    app.bodies.insert(
        bail::mail::MessageKey {
            account: 0,
            folder: "INBOX".to_string(),
            uid: 2,
        },
        parsed(2, "Second seeded subject"),
    );
    press(&mut app, KeyCode::Enter);
    let text = render(&mut app, 120, 40);
    assert!(text.contains("Reading: Second seeded subject"), "{text}");
    assert!(text.contains("From"), "{text}");
    assert!(text.contains("ann@example.org"), "{text}");
    assert!(text.contains("Hello body"), "{text}");
    assert!(text.contains("report.pdf"), "{text}");
    press(&mut app, KeyCode::Char('h'));
    assert_eq!(app.view, View::List, "h returns to the list");
}

#[tokio::test]
async fn compose_edit_subject_with_s() {
    use bail::ui::compose::EditTarget;

    let mut app = app();
    press(&mut app, KeyCode::Char('c'));
    press(&mut app, KeyCode::Char('s'));
    match app
        .compose
        .as_ref()
        .and_then(|compose| compose.edit.as_ref())
    {
        Some(edit) => assert_eq!(edit.target, EditTarget::Subject),
        None => panic!("s opens the inline subject editor"),
    }
    assert!(app.overlay.is_none(), "no bottom prompt overlay");
    for c in "Hello there".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    let text = render(&mut app, 120, 40);
    let subject_row = text
        .lines()
        .find(|line| line.contains("Subject"))
        .expect("subject row");
    assert!(
        subject_row.contains("Hello there"),
        "typed in place: {text}"
    );
    assert!(
        !text.lines().last().unwrap_or("").contains("Hello there"),
        "not at the bottom of the screen: {text}"
    );
    assert!(text.contains("Enter apply"), "{text}");

    press(&mut app, KeyCode::Enter);
    assert!(
        app.compose.as_ref().unwrap().edit.is_none(),
        "Enter applies and closes the editor"
    );
    assert_eq!(app.compose.as_ref().unwrap().subject.value, "Hello there");

    press(&mut app, KeyCode::Char('s'));
    match app
        .compose
        .as_ref()
        .and_then(|compose| compose.edit.as_ref())
    {
        Some(edit) => assert_eq!(edit.input.value, "Hello there", "editor is prefilled"),
        None => panic!("subject editor reopened"),
    }
    ctrl(&mut app, 'u');
    for c in "discarded".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    press(&mut app, KeyCode::Esc);
    assert!(app.compose.as_ref().unwrap().edit.is_none());
    assert_eq!(
        app.compose.as_ref().unwrap().subject.value,
        "Hello there",
        "Esc keeps the previous subject"
    );
}

#[tokio::test]
async fn compose_recipient_editor_adds_to_cc_and_bcc() {
    use bail::ui::compose::{EditTarget, RecipientKind};

    let mut app = app();
    press(&mut app, KeyCode::Char('c'));
    for (key, kind, label, address) in [
        ('t', RecipientKind::To, "to", "to@example.org"),
        ('c', RecipientKind::Cc, "cc", "cc@example.org"),
        ('b', RecipientKind::Bcc, "bcc", "bcc@example.org"),
    ] {
        press(&mut app, KeyCode::Char(key));
        match app
            .compose
            .as_ref()
            .and_then(|compose| compose.edit.as_ref())
        {
            Some(edit) => assert_eq!(edit.target, EditTarget::NewRecipient(kind)),
            None => panic!("{key} opens the inline recipient editor"),
        }
        assert!(app.overlay.is_none(), "no bottom prompt overlay");
        for c in address.chars() {
            press(&mut app, KeyCode::Char(c));
        }
        let text = render(&mut app, 120, 40);
        let row = text
            .lines()
            .find(|line| line.contains(address))
            .unwrap_or_else(|| panic!("typed address not shown in the dialog: {text}"));
        assert!(row.contains(label), "row tags its list: {row:?}");
        press(&mut app, KeyCode::Enter);
        assert!(
            app.compose.as_ref().unwrap().edit.is_none(),
            "Enter adds and closes the editor"
        );
    }
    let compose = app.compose.as_ref().expect("compose open");
    assert_eq!(compose.to.value, "to@example.org");
    assert_eq!(compose.cc.value, "cc@example.org");
    assert_eq!(compose.bcc.value, "bcc@example.org");

    let text = render(&mut app, 120, 40);
    for (address, tag) in [
        ("to@example.org", "to"),
        ("cc@example.org", "cc"),
        ("bcc@example.org", "bcc"),
    ] {
        let row = text
            .lines()
            .find(|line| line.contains(address))
            .unwrap_or_else(|| panic!("missing {address}: {text}"));
        assert!(row.contains(tag), "recipient row {row:?}");
    }

    // The last added recipient is selected; x removes only that one.
    assert_eq!(app.compose.as_ref().unwrap().selection, 2);
    press(&mut app, KeyCode::Char('x'));
    let compose = app.compose.as_ref().unwrap();
    assert_eq!(compose.bcc.value, "");
    assert_eq!(compose.cc.value, "cc@example.org");
    assert_eq!(compose.to.value, "to@example.org");
}

#[tokio::test]
async fn compose_recipient_editor_draws_inside_its_group() {
    let mut app = app();
    press(&mut app, KeyCode::Char('c'));
    press(&mut app, KeyCode::Char('t'));
    for c in "first@example.org".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Char('c'));
    for c in "second@example.org".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    let text = render(&mut app, 120, 40);
    let to_row = text
        .lines()
        .position(|line| line.contains("first@example.org"))
        .expect("existing To row");
    let edit_row = text
        .lines()
        .position(|line| line.contains("second@example.org"))
        .expect("Cc editor row");
    let hint_row = text
        .lines()
        .position(|line| line.contains("t add to"))
        .expect("recipient hint");
    assert!(
        to_row < edit_row && edit_row < hint_row,
        "the Cc editor sits inside the recipient list, not at the bottom: {text}"
    );
}

#[tokio::test]
async fn compose_enter_edits_the_selected_recipient() {
    use bail::ui::compose::{EditTarget, RecipientKind};

    let mut app = app();
    press(&mut app, KeyCode::Char('c'));
    for address in ["first@example.org", "second@example.org"] {
        press(&mut app, KeyCode::Char('t'));
        for c in address.chars() {
            press(&mut app, KeyCode::Char(c));
        }
        press(&mut app, KeyCode::Enter);
    }
    press(&mut app, KeyCode::Char('k'));
    assert_eq!(app.compose.as_ref().unwrap().selection, 0);

    press(&mut app, KeyCode::Enter);
    match app
        .compose
        .as_ref()
        .and_then(|compose| compose.edit.as_ref())
    {
        Some(edit) => {
            assert_eq!(edit.target, EditTarget::Recipient(RecipientKind::To, 0));
            assert_eq!(edit.input.value, "first@example.org");
        }
        None => panic!("Enter edits the selected recipient"),
    }
    let text = render(&mut app, 120, 40);
    assert_eq!(
        text.matches("first@example.org").count(),
        1,
        "the edited row replaces the static one: {text}"
    );

    ctrl(&mut app, 'u');
    for c in "renamed@example.org".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    press(&mut app, KeyCode::Enter);
    let compose = app.compose.as_ref().unwrap();
    assert!(compose.edit.is_none());
    assert_eq!(compose.to.value, "renamed@example.org, second@example.org");
    assert_eq!(compose.selection, 0, "cursor stays on the edited row");

    let text = render(&mut app, 120, 40);
    assert!(!text.contains("first@example.org"), "{text}");
    let row = text
        .lines()
        .find(|line| line.contains("renamed@example.org"))
        .expect("edited recipient row");
    assert!(row.contains("to"), "{row:?}");
}

#[tokio::test]
async fn compose_recipient_edit_cancel_and_duplicates() {
    use bail::ui::compose::{EditTarget, RecipientKind};

    let mut app = app();
    press(&mut app, KeyCode::Char('c'));
    for address in ["first@example.org", "second@example.org"] {
        press(&mut app, KeyCode::Char('t'));
        for c in address.chars() {
            press(&mut app, KeyCode::Char(c));
        }
        press(&mut app, KeyCode::Enter);
    }
    press(&mut app, KeyCode::Char('k'));

    // Esc keeps the original address.
    press(&mut app, KeyCode::Enter);
    ctrl(&mut app, 'u');
    for c in "discarded@example.org".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    press(&mut app, KeyCode::Esc);
    assert!(app.compose.as_ref().unwrap().edit.is_none());
    assert_eq!(
        app.compose.as_ref().unwrap().to.value,
        "first@example.org, second@example.org"
    );

    // Editing into an address already in the list is rejected in place.
    press(&mut app, KeyCode::Enter);
    ctrl(&mut app, 'u');
    for c in "second@example.org".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    press(&mut app, KeyCode::Enter);
    match app
        .compose
        .as_ref()
        .and_then(|compose| compose.edit.as_ref())
    {
        Some(edit) => {
            assert_eq!(edit.target, EditTarget::Recipient(RecipientKind::To, 0));
            assert!(
                edit.error.as_deref() == Some("already in this list"),
                "{:?}",
                edit.error
            );
        }
        None => panic!("duplicate edit keeps the editor open"),
    }
    let text = render(&mut app, 120, 40);
    assert!(text.contains("already in this list"), "{text}");
    assert_eq!(
        app.compose.as_ref().unwrap().to.value,
        "first@example.org, second@example.org"
    );
}

#[tokio::test]
async fn compose_recipient_prompt_rejects_invalid_addresses() {
    let mut app = app();
    press(&mut app, KeyCode::Char('c'));
    press(&mut app, KeyCode::Char('t'));
    for c in "not-an-address".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    press(&mut app, KeyCode::Enter);
    match app
        .compose
        .as_ref()
        .and_then(|compose| compose.edit.as_ref())
    {
        Some(edit) => assert!(edit.error.is_some(), "the editor stays open with an error"),
        None => panic!("invalid address closed the editor"),
    }
    let text = render(&mut app, 120, 40);
    assert!(text.contains("not a valid email address"), "{text}");
    assert_eq!(app.compose.as_ref().unwrap().to.value, "");
    press(&mut app, KeyCode::Esc);
    assert!(app.compose.as_ref().unwrap().edit.is_none());
    assert_eq!(app.compose.as_ref().unwrap().to.value, "");
}

#[tokio::test]
async fn compose_selection_walks_recipients_and_attachments() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("note.txt");
    std::fs::write(&file, b"attached").unwrap();

    let mut app = app();
    press(&mut app, KeyCode::Char('c'));
    press(&mut app, KeyCode::Char('t'));
    for c in "you@example.org".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Char('a'));
    for c in file.to_string_lossy().chars() {
        press(&mut app, KeyCode::Char(c));
    }
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Esc);
    assert!(app.overlay.is_none());
    let compose = app.compose.as_ref().unwrap();
    assert_eq!(compose.item_count(), 2);
    assert_eq!(
        compose.selection, 1,
        "a new attachment is selected after the recipient"
    );

    press(&mut app, KeyCode::Char('j'));
    assert_eq!(
        app.compose.as_ref().unwrap().selection,
        1,
        "j stops at the last row instead of wrapping"
    );
    press(&mut app, KeyCode::Char('k'));
    assert_eq!(
        app.compose.as_ref().unwrap().selection,
        0,
        "k moves up to the recipient"
    );
    press(&mut app, KeyCode::Char('k'));
    assert_eq!(
        app.compose.as_ref().unwrap().selection,
        0,
        "k stops at the first row instead of wrapping"
    );
    press(&mut app, KeyCode::Char('x'));
    let compose = app.compose.as_ref().unwrap();
    assert_eq!(compose.to.value, "", "x removed the recipient");
    assert_eq!(compose.attachments.len(), 1, "the attachment is untouched");
    press(&mut app, KeyCode::Char('x'));
    assert_eq!(
        app.compose.as_ref().unwrap().attachments.len(),
        0,
        "the attachment is now selected and removed"
    );
}

#[tokio::test]
async fn renders_compose_fields() {
    let mut app = app();
    press(&mut app, KeyCode::Char('c'));
    let buffer = render_buffer(&mut app, 120, 40);
    let text = buffer_text(&buffer);
    assert!(text.contains("Compose"), "{text}");
    let compose_line = text
        .lines()
        .find(|line| line.contains("╭ Compose"))
        .expect("compose border");
    assert!(
        compose_line.find('╭').unwrap() > 0,
        "compose dialog is centered and smaller than the screen: {compose_line:?}"
    );
    assert!(text.contains("From"), "{text}");
    assert!(text.contains("Attachments"), "{text}");
    let recipients = text
        .lines()
        .find(|line| line.contains("Recipients"))
        .expect("recipients heading");
    assert!(recipients.contains("Recipients"), "{text}");
    assert!(text.contains("t add to"), "recipient hints: {text}");
    let subject_row = text
        .lines()
        .find(|line| line.contains("Subject"))
        .expect("subject row");
    assert!(subject_row.contains("(no subject)"), "{text}");
    assert!(
        !text.contains("edit message in external editor"),
        "the editor hint lives in the footer only: {text}"
    );
    let footer = text
        .lines()
        .position(|line| line.contains("i identity"))
        .expect("compose footer");
    let footer_line = text.lines().nth(footer).expect("compose footer");
    assert!(footer_line.contains("t add to"), "{text}");
    let footer_line2 = text.lines().nth(footer + 1).expect("second footer line");
    assert!(footer_line2.contains("e edit"), "{text}");
    assert!(text.contains("Ctrl+S send"), "{text}");
    let col = footer_line.find("identity").unwrap() as u16;
    assert_eq!(
        buffer[(col, footer as u16)].bg,
        app.theme.styles.base.bg.unwrap(),
        "compose footer uses the base background"
    );
}

#[tokio::test]
async fn compose_shows_identity_signature() {
    let mut app = app();
    app.accounts[0].cfg.identities = vec![bail::config::Identity {
        name: "Personal".to_string(),
        email: "me@example.com".to_string(),
        signature: Some("Regards, Ann".to_string()),
    }];
    press(&mut app, KeyCode::Char('c'));
    let text = render(&mut app, 120, 40);
    assert!(text.contains("Signature"), "{text}");
    assert!(text.contains("Regards, Ann"), "{text}");
}

#[tokio::test]
async fn compose_i_cycles_sender_identity() {
    let mut app = app();
    app.accounts[0].cfg.identities = vec![
        bail::config::Identity {
            name: "First".to_string(),
            email: "first@example.com".to_string(),
            signature: None,
        },
        bail::config::Identity {
            name: "Second".to_string(),
            email: "second@example.com".to_string(),
            signature: None,
        },
    ];
    app.accounts[0].cfg.default_identity = 0;
    press(&mut app, KeyCode::Char('c'));
    assert_eq!(app.compose.as_ref().unwrap().identity_idx, 0);
    press(&mut app, KeyCode::Char('i'));
    assert_eq!(app.compose.as_ref().unwrap().identity_idx, 1);
    press(&mut app, KeyCode::Char('i'));
    assert_eq!(app.compose.as_ref().unwrap().identity_idx, 0);
}

#[tokio::test]
async fn ga_opens_archive_folder() {
    let mut app = app();
    press(&mut app, KeyCode::Char('g'));
    press(&mut app, KeyCode::Char('a'));
    assert_eq!(
        app.selected_folder,
        Some((0, "Archive".to_string())),
        "ga should open the archive folder"
    );
    let text = render(&mut app, 120, 40);
    assert!(
        text.contains("Personal / Archive (0 unread / 0 total)"),
        "{text}"
    );
}

#[tokio::test]
async fn gd_and_gt_open_drafts_and_trash() {
    let mut app = app();
    press(&mut app, KeyCode::Char('g'));
    press(&mut app, KeyCode::Char('d'));
    assert_eq!(app.selected_folder, Some((0, "Drafts".to_string())));
    let text = render(&mut app, 120, 40);
    assert!(text.contains("Personal / Drafts"), "{text}");

    press(&mut app, KeyCode::Char('g'));
    press(&mut app, KeyCode::Char('s'));
    assert_eq!(app.selected_folder, Some((0, "Sent".to_string())));
    let text = render(&mut app, 120, 40);
    assert!(text.contains("Personal / Sent"), "{text}");

    press(&mut app, KeyCode::Char('g'));
    press(&mut app, KeyCode::Char('t'));
    assert_eq!(app.selected_folder, Some((0, "Trash".to_string())));
    let text = render(&mut app, 120, 40);
    assert!(text.contains("Personal / Trash"), "{text}");
}

#[tokio::test]
async fn space_selects_and_bulk_actions_apply_to_selection() {
    let mut app = app();
    // Two messages: uid 2 (unread) then uid 1 (read).
    press(&mut app, KeyCode::Char(' '));
    press(&mut app, KeyCode::Char(' '));
    assert_eq!(app.bulk.len(), 2, "space should select both rows");
    let text = render(&mut app, 120, 40);
    assert!(text.contains('✓'), "selected rows should be marked: {text}");
    assert!(text.contains("2 selected"), "{text}");

    ctrl(&mut app, 'a');
    assert_eq!(app.bulk.len(), 2, "Ctrl+A selects the whole folder");
    let text = render(&mut app, 120, 40);
    assert!(text.contains("2 selected"), "{text}");

    press(&mut app, KeyCode::Char('u'));
    assert!(app.bulk.is_empty(), "bulk selection clears after action");
    assert!(app.visible.iter().all(|item| item.envelope.flags.seen));
    let text = render(&mut app, 120, 40);
    assert!(!text.contains("2 selected"), "{text}");

    press(&mut app, KeyCode::Char(' '));
    press(&mut app, KeyCode::Char('k'));
    press(&mut app, KeyCode::Char(' '));
    assert_eq!(app.bulk.len(), 2);
    press(&mut app, KeyCode::Char('s'));
    assert!(app.visible.iter().all(|item| item.envelope.flags.flagged));
    assert!(app.bulk.is_empty());

    press(&mut app, KeyCode::Char(' '));
    press(&mut app, KeyCode::Char('k'));
    press(&mut app, KeyCode::Char(' '));
    assert_eq!(app.bulk.len(), 2);
    press(&mut app, KeyCode::Char('M'));
    match app.overlay.as_ref() {
        Some(bail::state::Overlay::FolderPalette(palette)) => {
            assert_eq!(palette.move_keys.len(), 2);
        }
        other => panic!("expected move palette, got {other:?}"),
    }
    press(&mut app, KeyCode::Esc);
    assert!(
        !app.bulk.is_empty(),
        "cancelling a move keeps the selection"
    );
    press(&mut app, KeyCode::Esc);
    assert!(app.bulk.is_empty(), "Esc clears the bulk selection");

    press(&mut app, KeyCode::Char(' '));
    press(&mut app, KeyCode::Char('k'));
    press(&mut app, KeyCode::Char(' '));
    assert_eq!(app.bulk.len(), 2);
    press(&mut app, KeyCode::Char('D'));
    assert!(app.bulk.is_empty(), "bulk delete clears the selection");
    assert_eq!(app.pending.len(), 2, "both messages should be dispatched");
}

#[tokio::test]
async fn archive_records_undo_batch() {
    let mut app = app();
    let key = app.selected_key().expect("selected message");
    press(&mut app, KeyCode::Char('e'));
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(2);
    while app.undo.is_empty() {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        let event = tokio::time::timeout(remaining, app.events_rx.recv())
            .await
            .expect("archive event timed out")
            .expect("event channel closed");
        app.on_event(event);
    }
    assert_eq!(app.undo.len(), 1, "one batch per user operation");
    assert_eq!(app.undo[0].entries.len(), 1);
    assert_eq!(app.undo[0].entries[0].key, key);
    assert_eq!(app.undo[0].entries[0].dest, "Archive");
    press(&mut app, KeyCode::Char('z'));
    let text = render(&mut app, 120, 40);
    assert!(text.contains("undoing…"), "{text}");
}

#[tokio::test]
async fn folder_palette_preselects_active_folder() {
    let mut app = app();
    ctrl(&mut app, 'k');
    match app.overlay.as_ref() {
        Some(bail::state::Overlay::FolderPalette(palette)) => {
            assert_eq!(
                palette.selected_entry().map(|entry| entry.display.as_str()),
                Some("Unified Inbox")
            );
        }
        other => panic!("expected folder palette, got {other:?}"),
    }
    press(&mut app, KeyCode::Esc);

    app.selected_folder = Some((0, "Archive".to_string()));
    app.refresh_visible();
    ctrl(&mut app, 'k');
    match app.overlay.as_ref() {
        Some(bail::state::Overlay::FolderPalette(palette)) => {
            assert!(
                palette
                    .selected_entry()
                    .map(|entry| entry.display.contains("Archive"))
                    .unwrap_or(false),
                "active folder should be preselected"
            );
        }
        other => panic!("expected folder palette, got {other:?}"),
    }
}

#[tokio::test]
async fn server_search_overlay_opens_result() {
    let mut app = app();
    press(&mut app, KeyCode::Char('F'));
    assert!(matches!(
        app.overlay.as_ref(),
        Some(bail::state::Overlay::Search(_))
    ));
    for c in "seeded".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    press(&mut app, KeyCode::Enter);
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(2);
    loop {
        let ready = matches!(
            app.overlay.as_ref(),
            Some(bail::state::Overlay::Search(state)) if !state.hits.is_empty() || state.error.is_some()
        );
        if ready {
            break;
        }
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        let event = tokio::time::timeout(remaining, app.events_rx.recv())
            .await
            .expect("search timed out")
            .expect("event channel closed");
        app.on_event(event);
    }
    let text = render(&mut app, 120, 40);
    assert!(text.contains("Search"), "{text}");
    assert!(text.contains("Second seeded subject"), "{text}");
    press(&mut app, KeyCode::Tab);
    press(&mut app, KeyCode::Enter);
    assert_eq!(
        app.view,
        View::Reader(bail::mail::MessageKey {
            account: 0,
            folder: "INBOX".to_string(),
            uid: 2,
        })
    );
}

#[tokio::test]
async fn local_filter_still_works() {
    let mut app = app();
    press(&mut app, KeyCode::Char('/'));
    for c in "first".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.filter, "first");
    let text = render(&mut app, 120, 40);
    assert!(text.contains("First seeded subject"), "{text}");
    assert!(!text.contains("Second seeded subject"), "{text}");
}

#[tokio::test]
async fn threads_collapse_and_expand() {
    let mut app = app();
    let date = |raw: &str| {
        chrono::DateTime::parse_from_rfc3339(raw)
            .unwrap()
            .with_timezone(&chrono::Utc)
    };
    let mut root = envelope(3, "Thread root", false);
    root.message_id = Some("<root@example.org>".to_string());
    root.references = Vec::new();
    root.date = Some(date("2024-01-04T03:04:05Z"));
    let mut second = envelope(2, "Second reply", true);
    second.message_id = Some("<second@example.org>".to_string());
    second.references = vec!["<root@example.org>".to_string()];
    second.date = Some(date("2024-01-03T03:04:05Z"));
    let mut first = envelope(1, "First reply", true);
    first.message_id = Some("<first@example.org>".to_string());
    first.references = vec!["<root@example.org>".to_string()];
    first.date = Some(date("2024-01-02T03:04:05Z"));
    app.accounts[0].inbox = vec![root, second, first];
    app.threads = true;
    app.rebuild_unified();

    let text = render(&mut app, 120, 40);
    assert!(text.contains("Thread root"), "{text}");
    assert!(text.contains("(3)"), "thread count shown: {text}");
    assert!(!text.contains("Second reply"), "{text}");
    assert!(!text.contains("First reply"), "{text}");

    press(&mut app, KeyCode::Enter);
    let text = render(&mut app, 120, 40);
    assert!(text.contains("Thread root"), "{text}");
    assert!(text.contains("Second reply"), "{text}");
    assert!(text.contains("First reply"), "{text}");
}

#[tokio::test]
async fn folder_view_sorts_newest_first() {
    let mut app = app();
    let older = envelope(1, "First seeded subject", true);
    let newer = envelope(2, "Second seeded subject", false);
    app.folder_cache
        .insert((0, "INBOX".to_string()), vec![older, newer]);
    app.selected_folder = Some((0, "INBOX".to_string()));
    app.refresh_visible();
    let uids: Vec<u32> = app.visible.iter().map(|item| item.key.uid).collect();
    assert_eq!(uids, vec![2, 1], "folder rows are date-descending");
    let text = render(&mut app, 120, 40);
    let second = text.find("Second seeded subject").unwrap();
    let first = text.find("First seeded subject").unwrap();
    assert!(second < first, "{text}");
}

#[tokio::test]
async fn folder_palette_search_is_fuzzy() {
    let mut app = app();
    ctrl(&mut app, 'k');
    for c in "ARCH".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    let text = render(&mut app, 120, 40);
    assert!(text.contains("Personal / Archive"), "{text}");
    assert!(!text.contains("Personal / INBOX"), "{text}");
    press(&mut app, KeyCode::Esc);

    ctrl(&mut app, 'k');
    for c in "per arc".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    let text = render(&mut app, 120, 40);
    assert!(text.contains("Personal / Archive"), "{text}");
    assert!(!text.contains("Personal / INBOX"), "{text}");
    press(&mut app, KeyCode::Esc);

    ctrl(&mut app, 'k');
    for c in "personal/archive".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    let text = render(&mut app, 120, 40);
    assert!(text.contains("Personal / Archive"), "{text}");
}

#[tokio::test]
async fn folder_palette_filters() {
    let mut app = app();
    ctrl(&mut app, 'k');
    let text = render(&mut app, 120, 40);
    assert!(text.contains("Folders (Ctrl+K)"), "{text}");
    assert!(
        text.contains("Unified Inbox (2 unread / 2 total)"),
        "{text}"
    );
    assert!(text.contains("Personal / INBOX"), "{text}");
    for c in "trash".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    let text = render(&mut app, 120, 40);
    assert!(text.contains("Personal / Trash"), "{text}");
    assert!(!text.contains("Personal / INBOX"), "{text}");
}

#[tokio::test]
async fn too_small_terminal_message() {
    let mut app = app();
    app.size = ratatui::layout::Rect::new(0, 0, 50, 10);
    let text = render(&mut app, 50, 10);
    assert!(text.contains("terminal too small (min 60x15)"), "{text}");
}

#[tokio::test]
async fn move_palette_excludes_current_folder() {
    let mut app = app();
    let inbox: Vec<bail::mail::Envelope> = app.accounts[0].inbox.clone();
    app.folder_cache.insert((0, "INBOX".to_string()), inbox);
    app.selected_folder = Some((0, "INBOX".to_string()));
    app.refresh_visible();
    app.list.select(Some(0));
    press(&mut app, KeyCode::Char('M'));
    match app.overlay.as_ref() {
        Some(bail::state::Overlay::FolderPalette(palette)) => {
            let displays: Vec<&str> = palette.entries.iter().map(|e| e.display.as_str()).collect();
            assert!(
                !displays.iter().any(|d| d.contains("INBOX")),
                "{displays:?}"
            );
            assert!(displays.iter().any(|d| d.contains("Trash")), "{displays:?}");
            assert_eq!(palette.move_keys.len(), 1);
        }
        other => panic!("expected move palette, got {other:?}"),
    }
}

#[tokio::test]
async fn reply_prefills_compose() {
    let mut app = app();
    app.bodies.insert(
        bail::mail::MessageKey {
            account: 0,
            folder: "INBOX".to_string(),
            uid: 2,
        },
        parsed(2, "Second seeded subject"),
    );
    press(&mut app, KeyCode::Char('r'));
    let compose = app.compose.as_ref().expect("compose opened");
    assert_eq!(compose.subject.value, "Re: Second seeded subject");
    assert_eq!(compose.to.value, "ann@example.org");
    assert!(compose.body_text().contains("> Hello body"));
    let text = render(&mut app, 120, 40);
    assert!(text.contains("Re: Second seeded subject"), "{text}");
}

#[tokio::test]
async fn compose_attachment_tab_cycles_multiple_matches() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("alpha.txt"), b"a").unwrap();
    std::fs::write(dir.path().join("beta.txt"), b"b").unwrap();
    let mut app = app();
    press(&mut app, KeyCode::Char('c'));
    press(&mut app, KeyCode::Char('a'));
    for c in format!("{}/", dir.path().display()).chars() {
        press(&mut app, KeyCode::Char(c));
    }
    press(&mut app, KeyCode::Tab);
    let first = match app.overlay.as_ref() {
        Some(bail::state::Overlay::AttachmentPath(state)) => state.input.value.clone(),
        other => panic!("expected attachment prompt, got {other:?}"),
    };
    assert!(first.ends_with("alpha.txt"), "{first}");
    press(&mut app, KeyCode::Tab);
    let second = match app.overlay.as_ref() {
        Some(bail::state::Overlay::AttachmentPath(state)) => state.input.value.clone(),
        other => panic!("expected attachment prompt, got {other:?}"),
    };
    assert!(second.ends_with("beta.txt"), "{second}");
    press(&mut app, KeyCode::Tab);
    let first_again = match app.overlay.as_ref() {
        Some(bail::state::Overlay::AttachmentPath(state)) => state.input.value.clone(),
        other => panic!("expected attachment prompt, got {other:?}"),
    };
    assert_eq!(first_again, first);
}

#[tokio::test]
async fn compose_attachments_add_multiple_with_completion() {
    let dir = tempfile::tempdir().unwrap();
    let first = dir.path().join("note.txt");
    let second = dir.path().join("second.txt");
    std::fs::write(&first, b"attached").unwrap();
    std::fs::write(&second, b"also attached").unwrap();
    let mut app = app();
    press(&mut app, KeyCode::Char('c'));
    press(&mut app, KeyCode::Char('a'));
    assert!(matches!(
        app.overlay.as_ref(),
        Some(bail::state::Overlay::AttachmentPath(_))
    ));
    let prefix = format!("{}/note", dir.path().display());
    for c in prefix.chars() {
        press(&mut app, KeyCode::Char(c));
    }
    press(&mut app, KeyCode::Tab);
    press(&mut app, KeyCode::Enter);
    let compose = app.compose.as_ref().expect("compose still open");
    assert_eq!(compose.attachments, vec![first.clone()]);
    assert!(matches!(
        app.overlay.as_ref(),
        Some(bail::state::Overlay::AttachmentPath(_))
    ));
    for c in second.to_string_lossy().chars() {
        press(&mut app, KeyCode::Char(c));
    }
    press(&mut app, KeyCode::Enter);
    assert_eq!(
        app.compose.as_ref().unwrap().attachments,
        vec![first, second]
    );
    press(&mut app, KeyCode::Esc);
    assert!(app.overlay.is_none());

    assert_eq!(
        app.compose.as_ref().unwrap().selection,
        1,
        "the new attachment is selected"
    );
    press(&mut app, KeyCode::Char('k'));
    assert_eq!(app.compose.as_ref().unwrap().selection, 0);
    press(&mut app, KeyCode::Char('x'));
    let attachments = &app.compose.as_ref().unwrap().attachments;
    assert_eq!(attachments.len(), 1);
    assert_eq!(
        attachments[0].file_name().unwrap().to_string_lossy(),
        "second.txt"
    );

    ctrl(&mut app, 'x');
    assert_eq!(
        app.compose.as_ref().unwrap().attachments.len(),
        1,
        "Ctrl+X no longer removes a random attachment"
    );
}

#[tokio::test]
async fn first_run_opens_wizard() {
    let config = Config::default();
    let mut app = App::new(config, "/tmp/bail-nonexistent-test.toml".into())
        .await
        .unwrap();
    assert!(matches!(
        app.overlay.as_ref(),
        Some(bail::state::Overlay::Wizard(_))
    ));
    let text = render(&mut app, 120, 40);
    assert!(text.contains("Add account"), "{text}");
    assert!(text.contains("Email"), "{text}");
    assert!(text.contains("Password"), "{text}");
    for c in "me@example.com".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    press(&mut app, KeyCode::Tab);
    press(&mut app, KeyCode::Tab);
    press(&mut app, KeyCode::Tab);
    let text = render(&mut app, 120, 40);
    assert!(text.contains("Account name"), "{text}");
    assert!(text.contains("Incoming host"), "{text}");
}

#[tokio::test]
async fn slash_filters_mail_fuzzily() {
    let mut app = app();
    press(&mut app, KeyCode::Char('/'));
    assert!(matches!(
        app.overlay.as_ref(),
        Some(bail::state::Overlay::Filter(_))
    ));
    let text = render(&mut app, 120, 40);
    assert!(text.contains("Filter:"), "{text}");
    assert!(text.contains("Enter apply"), "{text}");
    for c in "ann second".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.filter, "ann second");
    let text = render(&mut app, 120, 40);
    assert!(text.contains("Second seeded subject"), "{text}");
    assert!(!text.contains("First seeded subject"), "{text}");
    let header = text.lines().next().unwrap_or("");
    assert!(
        header.contains("filter: ann second"),
        "active filter is shown in the header: {header}"
    );

    press(&mut app, KeyCode::Char('/'));
    ctrl(&mut app, 'u');
    press(&mut app, KeyCode::Enter);
    let text = render(&mut app, 120, 40);
    assert!(text.contains("First seeded subject"), "{text}");
    assert!(text.contains("Second seeded subject"), "{text}");
    assert!(!text.contains("filter:"), "{text}");

    // Esc on the list clears an applied filter without touching the messages.
    press(&mut app, KeyCode::Char('/'));
    for c in "zzz".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Esc);
    assert!(app.filter.is_empty());
    let text = render(&mut app, 120, 40);
    assert!(text.contains("First seeded subject"), "{text}");
}

#[tokio::test]
async fn filter_prompt_cancel_restores_messages() {
    let mut app = app();
    press(&mut app, KeyCode::Char('/'));
    for c in "zzzz".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    let text = render(&mut app, 120, 40);
    assert!(text.contains("No matching messages"), "{text}");
    press(&mut app, KeyCode::Esc);
    assert!(app.filter.is_empty());
    let text = render(&mut app, 120, 40);
    assert!(text.contains("First seeded subject"), "{text}");
    assert!(text.contains("Second seeded subject"), "{text}");
}

#[tokio::test]
async fn removing_a_message_keeps_the_cursor_nearby() {
    let mut app = app();
    let mut oldest = envelope(3, "Third seeded subject", true);
    oldest.date = Some(
        chrono::DateTime::parse_from_rfc3339("2024-01-01T00:00:00Z")
            .unwrap()
            .with_timezone(&chrono::Utc),
    );
    app.accounts[0].inbox.push(oldest);
    app.accounts[0].folders[0].total = 3;
    app.rebuild_unified();
    assert_eq!(app.visible.len(), 3);

    // Select the middle row and delete it.
    press(&mut app, KeyCode::Char('j'));
    let middle = app.visible[1].key.clone();
    press(&mut app, KeyCode::Char('D'));
    app.on_event(bail::app::AppEvent::ActionDone {
        key: middle,
        action: bail::app::ActionKind::Archive,
        dest: Some("Archive".to_string()),
        op: 0,
        result: Ok(()),
    });
    assert_eq!(app.visible.len(), 2);
    assert_eq!(app.list.selected(), Some(1), "cursor stays on the next row");
    let totals: Vec<(&str, u32)> = app.accounts[0]
        .folders
        .iter()
        .map(|folder| (folder.raw_name.as_str(), folder.total))
        .collect();
    assert!(totals.contains(&("INBOX", 2)), "{totals:?}");
    assert!(totals.contains(&("Archive", 1)), "{totals:?}");
    let text = render(&mut app, 120, 40);
    assert!(
        text.contains("Unified Inbox (2 unread / 2 total)"),
        "{text}"
    );

    // Removing the last row falls back to the previous row.
    press(&mut app, KeyCode::Char('G'));
    let last = app.visible[1].key.clone();
    press(&mut app, KeyCode::Char('D'));
    app.on_event(bail::app::AppEvent::ActionDone {
        key: last,
        action: bail::app::ActionKind::Archive,
        dest: Some("Archive".to_string()),
        op: 0,
        result: Ok(()),
    });
    assert_eq!(app.visible.len(), 1);
    assert_eq!(app.list.selected(), Some(0));
    let totals: Vec<(&str, u32)> = app.accounts[0]
        .folders
        .iter()
        .map(|folder| (folder.raw_name.as_str(), folder.total))
        .collect();
    assert!(totals.contains(&("INBOX", 1)), "{totals:?}");
    assert!(totals.contains(&("Archive", 2)), "{totals:?}");
    let text = render(&mut app, 120, 40);
    assert!(
        text.contains("Unified Inbox (1 unread / 1 total)"),
        "{text}"
    );
}

#[tokio::test]
async fn date_separator_sticks_while_scrolling() {
    let mut app = app();
    use chrono::TimeZone;
    let local_today = chrono::Local::now().date_naive();
    let today_noon = chrono::Local
        .from_local_datetime(&local_today.and_hms_opt(12, 0, 0).expect("valid local noon"))
        .single()
        .expect("unambiguous local noon")
        .with_timezone(&chrono::Utc);
    let yesterday_noon = today_noon - chrono::Duration::days(1);
    let today = |uid: u32, age_minutes: i64| {
        let mut env = envelope(uid, &format!("Today message {uid}"), true);
        env.date = Some(today_noon - chrono::Duration::minutes(age_minutes));
        env
    };
    let yesterday = |uid: u32| {
        let mut env = envelope(uid, &format!("Yesterday message {uid}"), true);
        env.date = Some(yesterday_noon - chrono::Duration::minutes(i64::from(uid)));
        env
    };
    app.accounts[0].inbox = vec![
        today(10, 0),
        today(11, 1),
        today(12, 2),
        today(13, 3),
        today(14, 4),
        today(15, 5),
        yesterday(16),
        yesterday(17),
    ];
    app.rebuild_unified();
    let buffer = render_buffer(&mut app, 100, 15);
    let bar_bg = app.theme.styles.date_bar.bg.unwrap();
    assert_eq!(buffer[(0, 2)].bg, bar_bg, "header visible before scrolling");

    press(&mut app, KeyCode::Char('G'));
    let buffer = render_buffer(&mut app, 100, 15);
    let text = buffer_text(&buffer);
    assert!(
        text.lines().nth(2).unwrap_or("").contains("TODAY"),
        "sticky header is pinned at the top: {text}"
    );
    assert_eq!(
        text.lines().nth(2).unwrap_or("").trim(),
        "TODAY",
        "sticky bar contains only the date label: {text}"
    );
    assert_eq!(buffer[(0, 2)].bg, bar_bg, "sticky bar spans the left edge");
    assert_eq!(
        buffer[(99, 2)].bg,
        bar_bg,
        "sticky bar spans the right edge"
    );
}

#[tokio::test]
async fn html_mail_renders_rich_text_and_links() {
    let mut app = app();
    let key = bail::mail::MessageKey {
        account: 0,
        folder: "INBOX".to_string(),
        uid: 2,
    };
    let mut message = parsed(2, "Second seeded subject");
    message.text = "PLAIN FALLBACK".to_string();
    message.html = Some(
        r#"<p>Hello <strong>bold</strong> and <a href="https://example.com/page">link</a></p>"#
            .to_string(),
    );
    app.bodies.insert(key, message);
    press(&mut app, KeyCode::Enter);

    let buffer = render_buffer(&mut app, 120, 40);
    let text = buffer_text(&buffer);
    assert!(!text.contains("PLAIN FALLBACK"), "{text}");
    assert!(text.contains("Hello bold"), "{text}");
    assert!(text.contains("https://example.com/page"), "{text}");
    assert!(text.contains("LINKS"), "{text}");
    assert!(text.contains("ATTACHMENTS"), "{text}");
    assert!(text.contains("HTML mail rendered as text"), "{text}");

    let lines: Vec<&str> = text.lines().collect();
    let bold_row = lines
        .iter()
        .position(|line| line.contains("Hello bold"))
        .unwrap();
    let bold_col = lines[bold_row].find("bold").unwrap() as u16;
    assert!(
        buffer[(bold_col, bold_row as u16)]
            .modifier
            .contains(ratatui::style::Modifier::BOLD),
        "strong text is bold"
    );
    let link_row = lines
        .iter()
        .position(|line| line.contains("and link"))
        .unwrap();
    let link_col = lines[link_row].find("link").unwrap() as u16;
    assert!(
        buffer[(link_col, link_row as u16)]
            .modifier
            .contains(ratatui::style::Modifier::UNDERLINED),
        "links are underlined"
    );
}

#[tokio::test]
async fn reader_link_picker_fuzzy_filters_and_closes() {
    use bail::state::Overlay;
    let mut app = app();
    let key = bail::mail::MessageKey {
        account: 0,
        folder: "INBOX".to_string(),
        uid: 2,
    };
    let mut message = parsed(2, "Second seeded subject");
    message.html = Some(
        r#"<p><a href="https://example.com/alpha">Alpha</a> and <a href="https://rust-lang.org">Rust homepage</a></p>"#
            .to_string(),
    );
    app.bodies.insert(key, message);
    press(&mut app, KeyCode::Enter);
    render(&mut app, 120, 40);
    press(&mut app, KeyCode::Char('L'));
    assert!(matches!(app.overlay.as_ref(), Some(Overlay::LinkPicker(_))));
    let text = render(&mut app, 120, 40);
    assert!(text.contains("Links (L)"), "{text}");
    let border = text
        .lines()
        .find(|line| line.contains("Links (L)"))
        .expect("link picker border");
    let left = border.find('╭').unwrap();
    let right = border.rfind('╮').unwrap();
    assert!(
        right - left >= 110,
        "link picker uses nearly the full terminal width: {border:?}"
    );
    let alpha = text
        .lines()
        .find(|line| line.contains("https://example.com/alpha"))
        .expect("alpha link row");
    assert!(
        alpha.find("Alpha") < alpha.find("https://example.com/alpha"),
        "link text is shown before its URL: {alpha:?}"
    );
    assert!(text.contains("https://rust-lang.org"), "{text}");

    for c in "homepage".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    let text = render(&mut app, 120, 40);
    assert!(text.contains("https://rust-lang.org"), "{text}");
    assert!(!text.contains("https://example.com/alpha"), "{text}");

    press(&mut app, KeyCode::Esc);
    assert!(app.overlay.is_none());
}

#[tokio::test]
async fn mailto_link_opens_compose_with_prefilled_fields() {
    let mut app = app();
    app.config.browser = Some("/bin/true".to_string());
    let key = bail::mail::MessageKey {
        account: 0,
        folder: "INBOX".to_string(),
        uid: 2,
    };
    let mut message = parsed(2, "Second seeded subject");
    message.html = Some(
        r#"<p><a href="mailto:alice@example.com?subject=Hello%20There&amp;body=Body%20text">write to Alice</a></p>"#
            .to_string(),
    );
    app.bodies.insert(key, message);
    press(&mut app, KeyCode::Enter);
    render(&mut app, 120, 40);
    press(&mut app, KeyCode::Char('L'));
    let text = render(&mut app, 120, 40);
    assert!(text.contains("write to Alice"), "{text}");
    press(&mut app, KeyCode::Enter);

    assert!(app.compose.is_some());
    assert!(matches!(app.view, View::Reader(_)));
    let compose = app.compose.as_ref().expect("compose opened");
    assert_eq!(compose.to.value, "alice@example.com");
    assert_eq!(compose.subject.value, "Hello There");
    assert_eq!(compose.body_text(), "Body text");
}

#[tokio::test]
async fn newsletter_reader_shows_unsubscribe_hint() {
    let mut app = app();
    let key = bail::mail::MessageKey {
        account: 0,
        folder: "INBOX".to_string(),
        uid: 2,
    };
    let mut message = parsed(2, "Second seeded subject");
    message.envelope.newsletter = true;
    message.envelope.unsubscribe = Some(bail::mail::Unsubscribe {
        http: vec!["https://example.com/unsubscribe".to_string()],
        mailto: Vec::new(),
        one_click: false,
    });
    app.bodies.insert(key, message);
    press(&mut app, KeyCode::Enter);
    let text = render(&mut app, 120, 40);
    assert!(text.contains("Newsletter"), "{text}");
    assert!(text.contains("U unsubscribe"), "{text}");
}

#[tokio::test]
async fn reader_images_toggle_includes_image_attachments() {
    let mut app = app();
    let key = bail::mail::MessageKey {
        account: 0,
        folder: "INBOX".to_string(),
        uid: 2,
    };
    let mut message = parsed(2, "Second seeded subject");
    message.attachments.push(Attachment {
        name: "photo.png".to_string(),
        mime: "image/png".to_string(),
        data: png_attachment(),
    });
    app.bodies.insert(key, message);
    press(&mut app, KeyCode::Enter);
    render(&mut app, 120, 40);
    assert!(!app.images_enabled, "images are off by default");
    assert!(app.reader.as_ref().unwrap().images.is_empty());

    press(&mut app, KeyCode::Char('i'));
    render(&mut app, 120, 40);
    assert!(app.images_enabled);
    assert!(
        !app.reader.as_ref().unwrap().images.is_empty(),
        "image attachment becomes a renderable image"
    );

    press(&mut app, KeyCode::Char('i'));
    render(&mut app, 120, 40);
    assert!(!app.images_enabled);
    assert!(app.reader.as_ref().unwrap().images.is_empty());
}

#[tokio::test]
async fn reader_link_picker_extracts_plain_text_urls() {
    let mut app = app();
    let key = bail::mail::MessageKey {
        account: 0,
        folder: "INBOX".to_string(),
        uid: 2,
    };
    let mut message = parsed(2, "Second seeded subject");
    message.html = None;
    message.text = "See (https://example.com/docs).".to_string();
    app.bodies.insert(key, message);
    press(&mut app, KeyCode::Enter);
    render(&mut app, 120, 40);
    press(&mut app, KeyCode::Char('L'));
    let text = render(&mut app, 120, 40);
    assert!(text.contains("https://example.com/docs"), "{text}");
}

#[tokio::test]
async fn theme_search_supports_readline_editing() {
    use bail::state::Overlay;
    fn input(app: &App) -> (String, usize) {
        match app.overlay.as_ref() {
            Some(Overlay::ThemePicker(state)) => (state.input.value.clone(), state.input.cursor),
            other => panic!("expected theme picker, got {other:?}"),
        }
    }

    let mut app = app();
    let original = app.theme.name.clone();
    ctrl(&mut app, 't');
    for c in "one two three".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    ctrl(&mut app, 'w');
    assert_eq!(input(&app).0, "one two ");
    ctrl(&mut app, 'u');
    assert_eq!(input(&app).0, "");
    for c in "one two".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    app.on_key(KeyEvent::new(KeyCode::Left, KeyModifiers::CONTROL));
    assert_eq!(input(&app).1, 4);
    app.on_key(KeyEvent::new(KeyCode::Left, KeyModifiers::ALT));
    assert_eq!(input(&app).1, 0);
    app.on_key(KeyEvent::new(KeyCode::Right, KeyModifiers::ALT));
    assert_eq!(input(&app).1, 3);
    app.on_key(KeyEvent::new(KeyCode::Right, KeyModifiers::CONTROL));
    assert_eq!(input(&app).1, 7);
    ctrl(&mut app, 'a');
    assert_eq!(input(&app).1, 0);
    ctrl(&mut app, 'e');
    assert_eq!(input(&app).1, 7);
    ctrl(&mut app, 'a');
    ctrl(&mut app, 'k');
    assert_eq!(input(&app).0, "");
    press(&mut app, KeyCode::Esc);
    assert_eq!(app.theme.name, original);
}

#[tokio::test]
async fn settings_screen_lists_general_options_and_accounts() {
    use bail::state::Overlay;
    let mut app = app();
    press(&mut app, KeyCode::Char('S'));
    assert!(matches!(app.overlay.as_ref(), Some(Overlay::Settings(_))));
    let text = render(&mut app, 120, 40);
    for needle in [
        "Settings",
        "APPEARANCE",
        "Theme",
        "Page size",
        "List margin",
        "Threads",
        "COMPOSER",
        "Browser",
        "ACCOUNTS",
        "Personal <me@example.com>",
    ] {
        assert!(text.contains(needle), "missing {needle:?}: {text}");
    }
}

#[tokio::test]
async fn settings_row_order_matches_the_screen() {
    use bail::state::Overlay;
    use bail::ui::settings::SettingsRow;

    let mut app = app();
    press(&mut app, KeyCode::Char('S'));
    let text = render(&mut app, 120, 40);
    let margin = text.find("List margin (v)").expect("margin row");
    let images = text.find("Images").expect("images row");
    let threads = text.find("Threads").expect("threads row");
    let browser = text.find("Browser").expect("browser row");
    assert!(
        margin < images && images < threads && threads < browser,
        "rendered order: {text}"
    );

    for _ in 0..3 {
        press(&mut app, KeyCode::Char('j'));
    }
    let mut rows = Vec::new();
    for _ in 0..3 {
        press(&mut app, KeyCode::Char('j'));
        if let Some(Overlay::Settings(state)) = app.overlay.as_ref() {
            rows.push(state.row());
        }
    }
    assert_eq!(
        rows,
        [
            SettingsRow::Images,
            SettingsRow::Threads,
            SettingsRow::Browser
        ],
        "j follows the rendered order"
    );
}

#[tokio::test]
async fn settings_enter_opens_the_theme_picker_and_returns() {
    use bail::state::Overlay;
    let dir = tempfile::tempdir().unwrap();
    let mut app = app();
    app.config_path = dir.path().join("config.toml");

    press(&mut app, KeyCode::Char('S'));
    // Stage an edit that must survive the subsection round trip.
    press(&mut app, KeyCode::Char('j'));
    press(&mut app, KeyCode::Enter);
    ctrl(&mut app, 'u');
    for c in "42".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    press(&mut app, KeyCode::Enter);

    press(&mut app, KeyCode::Char('g'));
    press(&mut app, KeyCode::Enter);
    assert!(
        matches!(app.overlay.as_ref(), Some(Overlay::ThemePicker(_))),
        "Enter on the theme row opens the theme selector"
    );
    let text = render(&mut app, 120, 40);
    assert!(text.contains("Dark themes"), "{text}");

    press(&mut app, KeyCode::Esc);
    match app.overlay.as_ref() {
        Some(Overlay::Settings(state)) => {
            assert_eq!(state.page_size.value, "42", "staged edits are kept");
            assert_eq!(state.theme, app.config.theme);
        }
        other => panic!("expected the settings screen, got {other:?}"),
    }

    press(&mut app, KeyCode::Char('g'));
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Enter);
    assert!(
        matches!(app.overlay.as_ref(), Some(Overlay::Settings(_))),
        "confirming the theme returns to settings"
    );
    press(&mut app, KeyCode::Esc);
    assert!(app.overlay.is_none());
}

#[tokio::test]
async fn settings_save_writes_general_options() {
    use bail::state::Overlay;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let mut app = app();
    app.config_path = path.clone();
    press(&mut app, KeyCode::Char('S'));
    press(&mut app, KeyCode::Char('j'));
    press(&mut app, KeyCode::Enter);
    ctrl(&mut app, 'u');
    for c in "50".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    press(&mut app, KeyCode::Enter);
    for _ in 0..3 {
        press(&mut app, KeyCode::Char('j'));
    }
    press(&mut app, KeyCode::Enter);
    ctrl(&mut app, 's');
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
    while matches!(app.overlay, Some(Overlay::Settings(_))) {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        let event = tokio::time::timeout(remaining, app.events_rx.recv())
            .await
            .expect("settings save timed out")
            .expect("event channel closed");
        app.on_event(event);
    }
    assert!(app.overlay.is_none(), "saving closes the settings screen");
    assert_eq!(app.config.page_size, 50);
    assert!(app.config.images, "Enter toggles a switch");
    let saved = std::fs::read_to_string(&path).unwrap();
    assert!(saved.contains("page_size = 50"), "{saved}");
    assert!(saved.contains("images = true"), "{saved}");
}

#[tokio::test]
async fn settings_reject_invalid_numbers() {
    let mut app = app();
    press(&mut app, KeyCode::Char('S'));
    press(&mut app, KeyCode::Char('j'));
    press(&mut app, KeyCode::Enter);
    ctrl(&mut app, 'u');
    press(&mut app, KeyCode::Char('0'));
    press(&mut app, KeyCode::Enter);
    let text = render(&mut app, 120, 40);
    assert!(
        text.contains("page size must be a number greater than zero"),
        "{text}"
    );
}

#[tokio::test]
async fn settings_account_row_opens_the_subsection_and_returns() {
    use bail::state::Overlay;
    let mut app = app();
    press(&mut app, KeyCode::Char('S'));
    press(&mut app, KeyCode::Char('j'));
    press(&mut app, KeyCode::Enter);
    ctrl(&mut app, 'u');
    for c in "33".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Char('G'));
    press(&mut app, KeyCode::Char('k'));
    press(&mut app, KeyCode::Enter);
    assert!(matches!(
        app.overlay.as_ref(),
        Some(Overlay::AccountSettings(_))
    ));
    let text = render(&mut app, 120, 40);
    assert!(text.contains("Account settings"), "{text}");
    press(&mut app, KeyCode::Esc);
    match app.overlay.as_ref() {
        Some(Overlay::Settings(state)) => {
            assert_eq!(state.page_size.value, "33", "staged edits are kept");
        }
        other => panic!("expected the settings screen, got {other:?}"),
    }
}

#[tokio::test]
async fn settings_add_account_row_opens_the_wizard() {
    use bail::state::Overlay;
    use bail::ui::settings::SettingsRow;

    let mut app = app();
    press(&mut app, KeyCode::Char('S'));
    let text = render(&mut app, 120, 40);
    assert!(text.contains("+ Add account"), "{text}");

    press(&mut app, KeyCode::Char('G'));
    match app.overlay.as_ref() {
        Some(Overlay::Settings(state)) => assert_eq!(state.row(), SettingsRow::AddAccount),
        other => panic!("expected the settings screen, got {other:?}"),
    }
    press(&mut app, KeyCode::Enter);
    assert!(
        matches!(app.overlay.as_ref(), Some(Overlay::Wizard(_))),
        "the add row opens the account wizard"
    );
    press(&mut app, KeyCode::Esc);
    assert!(
        matches!(app.overlay.as_ref(), Some(Overlay::Settings(_))),
        "cancelling the wizard returns to settings"
    );
}

#[tokio::test]
async fn settings_without_accounts_still_offers_add_account() {
    use bail::state::Overlay;
    let mut app = App::new(Config::default(), "/tmp/bail-no-accounts-test.toml".into())
        .await
        .unwrap();
    press(&mut app, KeyCode::Esc);
    assert!(app.overlay.is_none(), "the first-run wizard is dismissed");
    press(&mut app, KeyCode::Char('S'));
    let text = render(&mut app, 120, 40);
    assert!(text.contains("+ Add account"), "{text}");
    assert!(text.contains("(no accounts yet)"), "{text}");
    press(&mut app, KeyCode::Char('G'));
    press(&mut app, KeyCode::Enter);
    assert!(matches!(app.overlay.as_ref(), Some(Overlay::Wizard(_))));
}

#[tokio::test]
async fn a_no_longer_opens_the_account_wizard() {
    let mut app = app();
    press(&mut app, KeyCode::Char('A'));
    assert!(app.overlay.is_none(), "the A shortcut is gone");
}

#[tokio::test]
async fn account_settings_navigates_identities_and_sets_default() {
    use bail::state::Overlay;
    use bail::ui::account_settings::SettingsField;

    let mut app = app();
    press(&mut app, KeyCode::Char('S'));
    assert!(
        matches!(app.overlay.as_ref(), Some(Overlay::Settings(_))),
        "S opens settings"
    );
    press(&mut app, KeyCode::Esc);
    // Fallback for terminals that deliver Ctrl+, as a plain comma.
    press(&mut app, KeyCode::Char(','));
    assert!(matches!(app.overlay.as_ref(), Some(Overlay::Settings(_))));
    press(&mut app, KeyCode::Esc);
    open_account_settings(&mut app);
    assert!(matches!(
        app.overlay.as_ref(),
        Some(Overlay::AccountSettings(_))
    ));
    let text = render(&mut app, 120, 40);
    assert!(text.contains("Account settings"), "{text}");
    assert!(text.contains("IDENTITIES"), "{text}");
    assert!(!text.contains("Signature"), "{text}");

    press(&mut app, KeyCode::Insert);
    if let Some(Overlay::AccountSettings(state)) = app.overlay.as_ref() {
        assert_eq!(state.identities.len(), 2);
        assert_eq!(state.identity_sel, 1);
        assert_eq!(state.field(), SettingsField::Identities);
    } else {
        panic!("settings closed");
    }

    press(&mut app, KeyCode::Char('k'));
    if let Some(Overlay::AccountSettings(state)) = app.overlay.as_ref() {
        assert_eq!(state.identity_sel, 0, "k selects the previous identity");
        assert_eq!(state.field(), SettingsField::Identities);
    }
    press(&mut app, KeyCode::Char('j'));
    if let Some(Overlay::AccountSettings(state)) = app.overlay.as_ref() {
        assert_eq!(state.identity_sel, 1, "j selects the next identity");
    }

    press(&mut app, KeyCode::Char('d'));
    if let Some(Overlay::AccountSettings(state)) = app.overlay.as_ref() {
        assert_eq!(state.default_identity, 1, "d makes the selection default");
    }

    press(&mut app, KeyCode::Enter);
    if let Some(Overlay::AccountSettings(state)) = app.overlay.as_ref() {
        assert!(state.editing);
        assert_eq!(state.field(), SettingsField::IdentityName);
        assert_eq!(state.identity_sel, 1);
    }
    ctrl(&mut app, 'u');
    for c in "Second Person".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    press(&mut app, KeyCode::Enter);
    if let Some(Overlay::AccountSettings(state)) = app.overlay.as_ref() {
        assert_eq!(state.identities[1].name.value, "Second Person");
    }

    press(&mut app, KeyCode::Char('j'));
    if let Some(Overlay::AccountSettings(state)) = app.overlay.as_ref() {
        assert_eq!(state.field(), SettingsField::IdentityEmail);
    }
    press(&mut app, KeyCode::Enter);
    ctrl(&mut app, 'u');
    for c in "second@example.com".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    press(&mut app, KeyCode::Enter);
    if let Some(Overlay::AccountSettings(state)) = app.overlay.as_ref() {
        assert_eq!(state.identities[1].email.value, "second@example.com");
    }

    press(&mut app, KeyCode::Char('k'));
    press(&mut app, KeyCode::Char('k'));
    if let Some(Overlay::AccountSettings(state)) = app.overlay.as_ref() {
        assert_eq!(state.field(), SettingsField::Identities);
    }
    press(&mut app, KeyCode::Char('k'));
    press(&mut app, KeyCode::Enter);
    ctrl(&mut app, 'u');
    for c in "First Person".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    press(&mut app, KeyCode::Enter);
    if let Some(Overlay::AccountSettings(state)) = app.overlay.as_ref() {
        assert_eq!(state.identities[0].name.value, "First Person");
        assert_eq!(state.identities[1].name.value, "Second Person");
    }

    let text = render(&mut app, 120, 40);
    assert!(text.contains("First Person"), "{text}");
    assert!(text.contains("Second Person"), "{text}");
    assert!(text.contains("* Second Person"), "default marker: {text}");
}

#[tokio::test]
async fn account_settings_identity_fields_are_editable() {
    use bail::state::Overlay;
    use bail::ui::account_settings::{FIELDS, SettingsField};
    let mut app = app();
    open_account_settings(&mut app);
    if let Some(Overlay::AccountSettings(state)) = app.overlay.as_mut() {
        state.focus = FIELDS
            .iter()
            .position(|field| *field == SettingsField::IdentityName)
            .unwrap();
    }
    press(&mut app, KeyCode::Enter);
    if let Some(Overlay::AccountSettings(state)) = app.overlay.as_ref() {
        assert!(state.editing);
    }
    ctrl(&mut app, 'u');
    for c in "Renamed Person".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    press(&mut app, KeyCode::Enter);
    if let Some(Overlay::AccountSettings(state)) = app.overlay.as_ref() {
        assert_eq!(state.identities[0].name.value, "Renamed Person");
        assert!(!state.editing);
    }

    if let Some(Overlay::AccountSettings(state)) = app.overlay.as_mut() {
        state.focus = FIELDS
            .iter()
            .position(|field| *field == SettingsField::IdentityEmail)
            .unwrap();
    }
    press(&mut app, KeyCode::Enter);
    ctrl(&mut app, 'u');
    for c in "renamed@example.com".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    press(&mut app, KeyCode::Enter);
    if let Some(Overlay::AccountSettings(state)) = app.overlay.as_ref() {
        assert_eq!(state.identities[0].email.value, "renamed@example.com");
    }

    // Esc in edit mode restores the previous value.
    if let Some(Overlay::AccountSettings(state)) = app.overlay.as_mut() {
        state.focus = FIELDS
            .iter()
            .position(|field| *field == SettingsField::IdentityName)
            .unwrap();
    }
    press(&mut app, KeyCode::Enter);
    ctrl(&mut app, 'u');
    press(&mut app, KeyCode::Char('Z'));
    press(&mut app, KeyCode::Esc);
    if let Some(Overlay::AccountSettings(state)) = app.overlay.as_ref() {
        assert_eq!(state.identities[0].name.value, "Renamed Person");
        assert!(!state.editing);
    }
}

#[tokio::test]
async fn account_settings_identity_list_moves_on_at_the_ends() {
    use bail::state::Overlay;
    use bail::ui::account_settings::SettingsField;

    let mut app = app();
    open_account_settings(&mut app);
    press(&mut app, KeyCode::Insert);
    if let Some(Overlay::AccountSettings(state)) = app.overlay.as_ref() {
        assert_eq!(state.field(), SettingsField::Identities);
        assert_eq!(state.identity_sel, 1, "Insert selects the new identity");
    }
    // j on the last identity leaves the list for the fields below.
    press(&mut app, KeyCode::Char('j'));
    if let Some(Overlay::AccountSettings(state)) = app.overlay.as_ref() {
        assert_eq!(state.field(), SettingsField::IdentityName);
    }
    // k from the field below returns to the list, keeping the selection.
    press(&mut app, KeyCode::Char('k'));
    if let Some(Overlay::AccountSettings(state)) = app.overlay.as_ref() {
        assert_eq!(state.field(), SettingsField::Identities);
        assert_eq!(state.identity_sel, 1);
    }
    let text = render(&mut app, 120, 40);
    assert!(
        text.contains("moves on at the ends"),
        "identity row hint: {text}"
    );
    // k on the first identity leaves the list for the fields above.
    press(&mut app, KeyCode::Char('k'));
    if let Some(Overlay::AccountSettings(state)) = app.overlay.as_ref() {
        assert_eq!(state.identity_sel, 0);
        assert_eq!(state.field(), SettingsField::Identities);
    }
    press(&mut app, KeyCode::Char('k'));
    if let Some(Overlay::AccountSettings(state)) = app.overlay.as_ref() {
        assert_eq!(state.field(), SettingsField::Drafts);
    }
}

#[tokio::test]
async fn account_settings_field_navigation_does_not_wrap() {
    use bail::state::Overlay;
    use bail::ui::account_settings::{FIELDS, SettingsField};
    let mut app = app();
    open_account_settings(&mut app);
    press(&mut app, KeyCode::Char('G'));
    if let Some(Overlay::AccountSettings(state)) = app.overlay.as_ref() {
        assert_eq!(state.field(), SettingsField::IdentityEmail);
    }
    press(&mut app, KeyCode::Char('j'));
    if let Some(Overlay::AccountSettings(state)) = app.overlay.as_ref() {
        assert_eq!(
            state.field(),
            SettingsField::IdentityEmail,
            "last field stays selected"
        );
        assert_eq!(state.focus, FIELDS.len() - 1);
    }
    press(&mut app, KeyCode::Char('g'));
    if let Some(Overlay::AccountSettings(state)) = app.overlay.as_ref() {
        assert_eq!(state.field(), SettingsField::AccountName);
    }
    press(&mut app, KeyCode::Char('k'));
    if let Some(Overlay::AccountSettings(state)) = app.overlay.as_ref() {
        assert_eq!(
            state.field(),
            SettingsField::AccountName,
            "first field stays selected"
        );
        assert_eq!(state.focus, 0);
    }
}

#[tokio::test]
async fn account_settings_scroll_keeps_lower_fields_visible() {
    let mut app = app();
    open_account_settings(&mut app);
    press(&mut app, KeyCode::Char('G'));
    let text = render(&mut app, 120, 20);
    assert!(text.contains("Identity email"), "{text}");

    press(&mut app, KeyCode::Char('k'));
    let text = render(&mut app, 120, 20);
    assert!(
        text.contains("Identity email"),
        "identity email field stays visible while moving one field up: {text}"
    );
}

#[tokio::test]
async fn account_settings_q_closes_only_when_not_editing() {
    use bail::state::Overlay;
    let mut app = app();
    open_account_settings(&mut app);
    press(&mut app, KeyCode::Char('q'));
    assert!(
        matches!(app.overlay.as_ref(), Some(Overlay::Settings(_))),
        "q returns from the account subsection to settings"
    );
    press(&mut app, KeyCode::Char('q'));
    assert!(
        app.overlay.is_none(),
        "q closes the settings screen in navigation mode"
    );

    open_account_settings(&mut app);
    press(&mut app, KeyCode::Enter);
    assert!(matches!(
        app.overlay.as_ref(),
        Some(Overlay::AccountSettings(state)) if state.editing
    ));
    press(&mut app, KeyCode::Char('q'));
    assert!(
        matches!(
            app.overlay.as_ref(),
            Some(Overlay::AccountSettings(state)) if state.editing
        ),
        "q is typed while editing a field"
    );
    if let Some(Overlay::AccountSettings(state)) = app.overlay.as_ref() {
        assert!(state.account_name.value.ends_with('q'));
    }
}

#[tokio::test]
async fn compose_uses_account_default_identity() {
    let mut app = app();
    app.accounts[0].cfg.identities = vec![
        bail::config::Identity {
            name: "First".to_string(),
            email: "first@example.com".to_string(),
            signature: None,
        },
        bail::config::Identity {
            name: "Second".to_string(),
            email: "second@example.com".to_string(),
            signature: None,
        },
    ];
    app.accounts[0].cfg.default_identity = 1;
    press(&mut app, KeyCode::Char('c'));
    assert_eq!(app.compose.as_ref().unwrap().identity_idx, 1);
}

#[tokio::test]
async fn account_settings_save_writes_config() {
    use bail::state::Overlay;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let mut app = app();
    app.config_path = path.clone();
    open_account_settings(&mut app);
    press(&mut app, KeyCode::Enter);
    ctrl(&mut app, 'u');
    for c in "Renamed account".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    press(&mut app, KeyCode::Enter);
    ctrl(&mut app, 's');
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
    while matches!(app.overlay, Some(Overlay::AccountSettings(_))) {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        let event = tokio::time::timeout(remaining, app.events_rx.recv())
            .await
            .expect("settings save timed out")
            .expect("event channel closed");
        app.on_event(event);
    }
    assert!(
        matches!(app.overlay.as_ref(), Some(Overlay::Settings(_))),
        "saving the account subsection returns to settings"
    );
    assert_eq!(app.config.accounts[0].name, "Renamed account");
    assert_eq!(app.accounts[0].cfg.name, "Renamed account");
    let saved = std::fs::read_to_string(&path).unwrap();
    assert!(saved.contains("name = \"Renamed account\""), "{saved}");
}

#[tokio::test]
async fn missing_password_opens_prompt() {
    let mut cfg = account_config();
    cfg.password.clear();
    let config = Config {
        accounts: vec![cfg],
        ..Default::default()
    };
    let mut app = App::new(config, "/tmp/bail-no-password-test.toml".into())
        .await
        .unwrap();
    assert!(matches!(
        app.overlay.as_ref(),
        Some(bail::state::Overlay::Password(_))
    ));
    let text = render(&mut app, 120, 40);
    assert!(text.contains("Password required"), "{text}");
    assert!(text.contains("Personal"), "{text}");
}

#[tokio::test]
async fn compose_ctrl_q_discards_immediately() {
    let mut app = app();
    press(&mut app, KeyCode::Char('c'));
    assert!(app.compose.is_some());
    ctrl(&mut app, 'q');
    assert!(
        app.compose.is_none(),
        "Ctrl+Q discards without confirmation"
    );
    assert!(app.overlay.is_none());
    assert_eq!(app.view, View::List);
}

#[tokio::test]
async fn compose_ctrl_c_saves_body_changes_as_draft() {
    let mut app = app();
    press(&mut app, KeyCode::Char('c'));
    app.compose.as_mut().unwrap().body = "changed body".to_string();
    ctrl(&mut app, 'c');
    assert!(app.compose.is_none(), "compose closes after saving");
    assert!(app.overlay.is_none(), "no discard confirmation");
    let event = tokio::time::timeout(std::time::Duration::from_secs(1), app.events_rx.recv())
        .await
        .expect("draft append event")
        .expect("event channel");
    assert!(matches!(
        event,
        bail::app::AppEvent::DraftSaved { result: Ok(()), .. }
    ));
}

#[tokio::test]
async fn compose_esc_and_q_abort_when_body_is_unchanged() {
    for key in [KeyCode::Esc, KeyCode::Char('q')] {
        let mut app = app();
        press(&mut app, KeyCode::Char('c'));
        press(&mut app, key);
        assert!(app.compose.is_none(), "{key:?} aborts compose");
        assert!(app.overlay.is_none(), "no confirmation for unchanged body");
        assert_eq!(app.view, View::List);
    }
}

#[tokio::test]
async fn compose_esc_saves_body_changes_as_draft() {
    let mut app = app();
    press(&mut app, KeyCode::Char('c'));
    app.compose.as_mut().unwrap().body = "body edit".to_string();
    press(&mut app, KeyCode::Esc);
    assert!(app.compose.is_none(), "compose closes after saving");
    assert!(app.overlay.is_none(), "no discard confirmation");
    let event = tokio::time::timeout(std::time::Duration::from_secs(1), app.events_rx.recv())
        .await
        .expect("draft append event")
        .expect("event channel");
    assert!(matches!(
        event,
        bail::app::AppEvent::DraftSaved { result: Ok(()), .. }
    ));
}

#[tokio::test]
async fn compose_body_edits_are_appended_to_drafts() {
    let appends = Arc::new(std::sync::Mutex::new(Vec::<(String, Vec<u8>)>::new()));
    let mut app = app_with_appends(Some(appends.clone()));
    press(&mut app, KeyCode::Char('c'));
    app.compose.as_mut().unwrap().body = "draft body".to_string();
    press(&mut app, KeyCode::Esc);
    assert!(app.compose.is_none());
    let event = tokio::time::timeout(std::time::Duration::from_secs(1), app.events_rx.recv())
        .await
        .expect("draft append event")
        .expect("event channel");
    assert!(matches!(
        event,
        bail::app::AppEvent::DraftSaved { result: Ok(()), .. }
    ));
    let appends = appends.lock().unwrap();
    assert_eq!(appends.len(), 1);
    assert_eq!(appends[0].0, "Drafts");
    let raw = String::from_utf8_lossy(&appends[0].1);
    assert!(raw.contains("draft body"), "{raw}");
}

#[tokio::test]
async fn compose_e_requests_external_editor() {
    let mut app = app();
    press(&mut app, KeyCode::Char('c'));
    press(&mut app, KeyCode::Char('e'));
    assert!(app.pending_external_edit);
}

#[tokio::test]
async fn help_search_filters_entries() {
    let mut app = app();
    press(&mut app, KeyCode::Char('?'));
    press(&mut app, KeyCode::Char('/'));
    assert!(matches!(
        app.overlay.as_ref(),
        Some(bail::state::Overlay::Help(state)) if state.searching
    ));
    for c in "select all".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    press(&mut app, KeyCode::Enter);
    let text = render(&mut app, 120, 40);
    assert!(text.contains("Search: select all"), "{text}");
    assert!(text.contains("MESSAGE LIST"), "{text}");
    assert!(text.contains("select all messages"), "{text}");
    assert!(!text.contains("GLOBAL"), "{text}");

    press(&mut app, KeyCode::Char('/'));
    ctrl(&mut app, 'u');
    for c in "zzzz".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    press(&mut app, KeyCode::Enter);
    let text = render(&mut app, 120, 40);
    assert!(text.contains("No matching help entries"), "{text}");
    press(&mut app, KeyCode::Esc);
    let text = render(&mut app, 120, 40);
    assert!(text.contains("GLOBAL"), "{text}");
    assert!(!text.contains("Search:"), "{text}");
    press(&mut app, KeyCode::Esc);
    assert!(app.overlay.is_none());
}

#[tokio::test]
async fn status_bar_and_help_highlight_keys() {
    let mut app = app();
    let buffer = render_buffer(&mut app, 120, 40);
    let text = buffer_text(&buffer);
    let (x, y) = find_text(&buffer, "Ctrl+K").expect("status hint contains Ctrl+K");
    assert_eq!(
        buffer[(x, y)].fg,
        app.theme.styles.key.fg.unwrap(),
        "status bar key uses the key foreground: {text}"
    );
    assert_eq!(
        buffer[(x, y)].bg,
        app.theme.styles.key.bg.unwrap(),
        "status bar key uses the key background: {text}"
    );

    press(&mut app, KeyCode::Char('?'));
    let buffer = render_buffer(&mut app, 120, 40);
    let (x, y) = find_text(&buffer, "Ctrl+K").expect("help contains Ctrl+K");
    assert_eq!(
        buffer[(x, y)].fg,
        app.theme.styles.key.fg.unwrap(),
        "help keys use the key foreground"
    );
    assert_eq!(
        buffer[(x, y)].bg,
        app.theme.styles.key.bg.unwrap(),
        "help keys use the key background"
    );
}

fn find_text(buffer: &ratatui::buffer::Buffer, needle: &str) -> Option<(u16, u16)> {
    for y in 0..buffer.area.height {
        let mut line = String::new();
        for x in 0..buffer.area.width {
            line.push_str(buffer[(x, y)].symbol());
        }
        if let Some(byte) = line.find(needle) {
            let x = line[..byte].chars().count() as u16;
            return Some((x, y));
        }
    }
    None
}

#[tokio::test]
async fn folder_palette_shows_unread_counts_without_searching_them() {
    let mut app = app();
    ctrl(&mut app, 'k');
    let text = render(&mut app, 120, 40);
    let inbox = text
        .lines()
        .find(|line| line.contains("Personal / INBOX"))
        .expect("inbox row");
    assert!(inbox.contains("2 unread"), "{text}");
    let archive = text
        .lines()
        .find(|line| line.contains("Personal / Archive"))
        .expect("archive row");
    assert!(archive.contains("0 unread"), "{text}");

    press(&mut app, KeyCode::Esc);
    ctrl(&mut app, 'k');
    for c in "unread".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    let text = render(&mut app, 120, 40);
    assert!(text.contains("no matching folders"), "{text}");
    assert!(!text.contains("Personal / INBOX"), "{text}");
}

#[tokio::test]
async fn folder_palette_shows_folder_icons_and_hints() {
    use bail::ui::icons::folder_icon;
    let mut app = app();
    let text = render(&mut app, 120, 40);
    let inbox = format!("{} Unified Inbox", folder_icon(FolderKind::Inbox));
    assert!(text.contains(&inbox), "header folder icon: {text}");

    ctrl(&mut app, 'k');
    let text = render(&mut app, 120, 40);
    for (kind, name) in [
        (FolderKind::Inbox, "Unified Inbox"),
        (FolderKind::Inbox, "Personal / INBOX"),
        (FolderKind::Sent, "Personal / Sent"),
        (FolderKind::Archive, "Personal / Archive"),
        (FolderKind::Drafts, "Personal / Drafts"),
        (FolderKind::Trash, "Personal / Trash"),
    ] {
        let expected = format!("{}  {name}", folder_icon(kind));
        assert!(text.contains(&expected), "missing {expected}: {text}");
    }
    assert!(text.contains("type filter"), "{text}");
}

#[tokio::test]
async fn reader_help_only_shows_reader_keys() {
    let mut app = app();
    app.bodies.insert(
        bail::mail::MessageKey {
            account: 0,
            folder: "INBOX".to_string(),
            uid: 2,
        },
        parsed(2, "Second seeded subject"),
    );
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Char('?'));
    let text = render(&mut app, 120, 40);
    assert!(text.contains("Help · reader"), "{text}");
    assert!(text.contains("READER"), "{text}");
    assert!(text.contains("save attachment"), "{text}");
    assert!(!text.contains("MESSAGE LIST"), "{text}");
    assert!(!text.contains("COMPOSE"), "{text}");
    press(&mut app, KeyCode::Esc);
    assert!(app.overlay.is_none());
    assert!(matches!(app.view, View::Reader(_)));
}

#[tokio::test]
async fn compose_help_only_shows_compose_keys() {
    let mut app = app();
    press(&mut app, KeyCode::Char('c'));
    press(&mut app, KeyCode::Char('?'));
    let text = render(&mut app, 120, 40);
    assert!(text.contains("Help · compose"), "{text}");
    assert!(text.contains("COMPOSE"), "{text}");
    assert!(text.contains("send message"), "{text}");
    assert!(!text.contains("MESSAGE LIST"), "{text}");
    assert!(!text.contains("READER"), "{text}");
    press(&mut app, KeyCode::Esc);
    assert!(app.overlay.is_none());
    assert!(app.compose.is_some());
}

#[tokio::test]
async fn help_and_theme_picker_render() {
    let mut app = app();
    press(&mut app, KeyCode::Char('?'));
    let text = render(&mut app, 120, 40);
    assert!(text.contains("Help · message list"), "{text}");
    assert!(text.contains("Ctrl+K"), "{text}");
    assert!(text.contains("GLOBAL"), "{text}");
    assert!(text.contains("MESSAGE LIST"), "{text}");
    assert!(!text.contains("READER"), "{text}");
    assert!(!text.contains("COMPOSE"), "{text}");
    press(&mut app, KeyCode::Char('G'));
    let text = render(&mut app, 120, 40);
    assert!(!text.contains("ACCOUNT SETTINGS"), "{text}");
    press(&mut app, KeyCode::Esc);
    let original = app.theme.name.clone();
    ctrl(&mut app, 't');
    assert_eq!(app.theme.name, original, "Esc restores the previous theme");
}

#[tokio::test]
async fn scrolling_keeps_theme_background() {
    let mut app = app();
    let now = chrono::Utc::now();
    let mut inbox = Vec::new();
    for uid in 1..=40u32 {
        let mut env = envelope(uid, &format!("subject {uid}"), true);
        env.date = Some(if uid % 2 == 0 {
            now - chrono::Duration::days(10)
        } else {
            now
        });
        inbox.push(env);
    }
    app.accounts[0].inbox = inbox;
    app.accounts[0].folders[0].total = 40;
    app.rebuild_unified();
    for step in 0..12 {
        let buffer = render_buffer(&mut app, 120, 18);
        for y in 0..18u16 {
            for x in [0u16, 60, 119] {
                assert_ne!(
                    buffer[(x, y)].bg,
                    Color::Reset,
                    "step {step}: cell ({x},{y}) fell back to the terminal background"
                );
            }
        }
        press(&mut app, KeyCode::Char('j'));
    }
}
