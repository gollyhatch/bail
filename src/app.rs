use std::collections::{HashMap, HashSet};
use std::io::IsTerminal;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use fuzzy_matcher::skim::SkimMatcherV2;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::layout::Rect;
use ratatui::widgets::ListState;
use ratatui_image::picker::Picker;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

use crate::accounts::{self};
pub use crate::accounts::{AccountRuntime, AccountStatus};
use crate::config::{AccountConfig, Config, permissions_are_wide};
use crate::keys::{self, Action};
use crate::mail::discovery::{self, Candidate};
use crate::mail::{
    AccountId, ComposeDraft, Envelope, Flag, Folder, FolderKind, MessageKey, ParsedMessage,
};
pub use crate::state::ToastKind;
use crate::state::{
    AttachmentPickerState, ConfirmIntent, ConfirmState, DeletePlan, FilterPrompt, HelpState,
    Overlay, PasswordPrompt, SearchFocus, SearchHit, SearchState, TextField, View,
};
use crate::theme::AppTheme;
use crate::ui;
use crate::ui::account_settings::AccountSettingsState;
use crate::ui::compose::{ComposeItem, RecipientKind};
use crate::ui::settings::SettingsState;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActionKind {
    Delete,
    Archive,
    Flag,
    Read,
    Move,
}

#[derive(Clone, Debug)]
pub struct EnvelopeRef {
    pub key: MessageKey,
    pub account_name: String,
    pub envelope: Envelope,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PendingComposeKind {
    Reply,
    ReplyAll,
    Forward,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveIntent {
    Theme,
    Wizard,
    Settings,
    Preferences,
}

#[derive(Debug)]
pub enum AppEvent {
    Key(KeyEvent),
    Tick,
    Folders {
        account: AccountId,
        result: Result<Vec<Folder>, String>,
    },
    Inbox {
        account: AccountId,
        result: Result<Vec<Envelope>, String>,
    },
    FolderEnvelopes {
        account: AccountId,
        folder: String,
        result: Result<Vec<Envelope>, String>,
    },
    Body {
        key: MessageKey,
        result: Box<Result<ParsedMessage, String>>,
    },
    ActionDone {
        key: MessageKey,
        action: ActionKind,
        dest: Option<String>,
        /// Groups the actions of one user operation for undo.
        op: u64,
        result: Result<(), String>,
    },
    UndoDone {
        restored: Vec<MessageKey>,
        errors: Vec<String>,
    },
    SearchDone {
        account: AccountId,
        folder: String,
        result: Result<Vec<Envelope>, String>,
    },
    SendDone {
        account: AccountId,
        raw: Option<Vec<u8>>,
        result: Result<(), String>,
    },
    AppendDone {
        account: AccountId,
        result: Result<(), String>,
    },
    DraftSaved {
        account: AccountId,
        result: Result<(), String>,
    },
    IdleActivity {
        account: AccountId,
    },
    IdleRefresh {
        account: AccountId,
    },
    DiscoveryDone {
        wizard_id: u64,
        candidates: Vec<Candidate>,
        warnings: Vec<String>,
        error: Option<String>,
    },
    TestIncoming {
        wizard_id: u64,
        result: Result<(), String>,
    },
    TestOutgoing {
        wizard_id: u64,
        result: Result<(), String>,
    },
    ConfigSaved {
        result: Result<(), String>,
    },
    ShowToast {
        kind: ToastKind,
        text: String,
    },
}

pub struct ReaderState {
    pub key: MessageKey,
    pub message: Option<ParsedMessage>,
    pub loading: bool,
    pub scroll: u16,
    /// Show every header of the message instead of the curated set.
    pub show_full_headers: bool,
    pub wrap_width: u16,
    pub wrapped: Vec<ratatui::text::Line<'static>>,
    pub links: Vec<crate::ui::link_picker::LinkEntry>,
    pub html_rendered: bool,
    pub images: Vec<crate::ui::reader::ReaderImage>,
    pub image_target: Option<(u16, u16)>,
}

pub struct Toast {
    pub kind: ToastKind,
    pub text: String,
    pub created: Instant,
}

#[derive(Debug)]
pub struct UndoBatch {
    pub id: u64,
    pub entries: Vec<crate::mail::UndoEntry>,
}

/// Conversation placement of a row in the message list.
#[derive(Clone, Debug)]
pub struct ThreadInfo {
    pub id: String,
    pub count: usize,
    /// 0 for the thread root, 1 for the replies shown under it.
    pub depth: u8,
    pub expanded: bool,
}

pub struct App {
    pub config: Config,
    pub config_path: PathBuf,
    pub theme: AppTheme,
    pub image_picker: Picker,
    pub images_enabled: bool,
    pub accounts: Vec<AccountRuntime>,
    pub view: View,
    pub list: ListState,
    pub reader: Option<ReaderState>,
    pub compose: Option<ui::compose::ComposeState>,
    pub overlay: Option<Overlay>,
    pub pending: HashSet<MessageKey>,
    /// Completed move batches, oldest first; `z` reverses the last one.
    pub undo: Vec<UndoBatch>,
    next_op: u64,
    pub bodies: HashMap<MessageKey, ParsedMessage>,
    pub folder_cache: HashMap<(AccountId, String), Vec<Envelope>>,
    pub selected_folder: Option<(AccountId, String)>,
    pub unified: Vec<EnvelopeRef>,
    pub visible: Vec<EnvelopeRef>,
    /// Conversation grouping, toggled at runtime with `T`.
    pub threads: bool,
    pub expanded: HashSet<String>,
    /// Thread membership of every row in `visible` when threads are on.
    pub thread: HashMap<MessageKey, ThreadInfo>,
    pub seen_pop3: HashSet<(AccountId, String)>,
    pub filter: String,
    pub bulk: HashSet<MessageKey>,
    pub toasts: Vec<Toast>,
    pub events_tx: UnboundedSender<AppEvent>,
    pub events_rx: UnboundedReceiver<AppEvent>,
    pub quit: bool,
    pub tick: u64,
    pub g_pending: bool,
    pub wizard_id: u64,
    pub save_intent: Option<SaveIntent>,
    pub wizard_pending_account: Option<AccountConfig>,
    pub settings_pending: Option<(usize, AccountConfig)>,
    /// Config written by the settings screen, applied when the save completes.
    pub preferences_pending: Option<Config>,
    /// Settings screen parked while a subsection (theme picker, account) is open.
    pub settings_suspended: Option<SettingsState>,
    /// `bail compose`: no mailbox views, quit once the message is done.
    pub compose_only: bool,
    /// Draft handed to the first compose screen (CLI prefill).
    initial_draft: Option<ComposeDraft>,
    compose_started: bool,
    pub pending_compose: Option<(MessageKey, PendingComposeKind)>,
    pub password_queue: Vec<usize>,
    pub idle_pending: HashSet<AccountId>,
    pub loading_folder: Option<(AccountId, String)>,
    pub list_height: u16,
    pub reader_height: u16,
    pub size: Rect,
    pub pending_external_edit: bool,
    input_stop: Arc<AtomicBool>,
    input_handle: Option<std::thread::JoinHandle<()>>,
}

impl App {
    pub async fn new(config: Config, config_path: PathBuf) -> anyhow::Result<Self> {
        let account_cfgs = config.accounts.clone();
        let mut app = Self::build(config, config_path, false);
        for (idx, cfg) in account_cfgs.into_iter().enumerate() {
            let mut runtime = AccountRuntime::new(idx, cfg.clone());
            if runtime.password.is_empty() && cfg.password_command.is_some() {
                match crate::config::resolve_password(&cfg).await {
                    Ok(secret) if !secret.is_empty() => runtime.set_password(idx, secret),
                    Ok(_) => {}
                    Err(error) => app.toast(ToastKind::Error, format!("{}: {error}", cfg.name)),
                }
            }
            app.accounts.push(runtime);
        }
        app.startup();
        Ok(app)
    }

    /// Session for `bail compose`: no mailbox views, straight to the editor.
    pub async fn new_compose(
        config: Config,
        config_path: PathBuf,
        draft: ComposeDraft,
    ) -> anyhow::Result<Self> {
        let mut app = Self::new(config, config_path).await?;
        app.compose_only = true;
        app.initial_draft = Some(draft);
        app.try_open_compose();
        if !app.compose_started && app.overlay.is_none() && app.accounts.is_empty() {
            // No account to compose from, and no wizard to add one.
            app.quit = true;
        }
        Ok(app)
    }

    /// Open the compose screen once an account is available (compose-only mode).
    fn try_open_compose(&mut self) {
        if !self.compose_only || self.compose_started || self.accounts.is_empty() {
            return;
        }
        self.compose_started = true;
        self.compose_new();
    }

    /// A compose-only session ends when its message is gone.
    fn exit_compose_only(&mut self) {
        if self.compose_only && self.compose_started && self.compose.is_none() {
            self.quit = true;
        }
    }

    /// Construct an app with pre-built account runtimes (used by tests).
    pub fn new_with_accounts(
        config: Config,
        config_path: PathBuf,
        accounts: Vec<AccountRuntime>,
    ) -> Self {
        let mut app = Self::build(config, config_path, true);
        app.accounts = accounts;
        app.rebuild_unified();
        app
    }

    fn build(config: Config, config_path: PathBuf, quiet: bool) -> Self {
        let (events_tx, events_rx) = unbounded_channel();
        let known_theme = opaline::load_by_name(&config.theme).is_some();
        let theme = AppTheme::load(&config.theme);
        let image_picker = if config.images && std::io::stdout().is_terminal() {
            Picker::from_query_stdio().unwrap_or_else(|_| Picker::halfblocks())
        } else {
            Picker::halfblocks()
        };
        let images_enabled = config.images;
        let threads = config.threads;
        let mut app = Self {
            config,
            config_path,
            theme,
            image_picker,
            images_enabled,
            accounts: Vec::new(),
            view: View::List,
            list: ListState::default(),
            reader: None,
            compose: None,
            overlay: None,
            pending: HashSet::new(),
            undo: Vec::new(),
            next_op: 0,
            bodies: HashMap::new(),
            folder_cache: HashMap::new(),
            selected_folder: None,
            unified: Vec::new(),
            visible: Vec::new(),
            threads,
            expanded: HashSet::new(),
            thread: HashMap::new(),
            seen_pop3: HashSet::new(),
            filter: String::new(),
            bulk: HashSet::new(),
            toasts: Vec::new(),
            events_tx,
            events_rx,
            quit: false,
            tick: 0,
            g_pending: false,
            wizard_id: 0,
            save_intent: None,
            wizard_pending_account: None,
            settings_pending: None,
            preferences_pending: None,
            settings_suspended: None,
            compose_only: false,
            initial_draft: None,
            compose_started: false,
            pending_compose: None,
            password_queue: Vec::new(),
            idle_pending: HashSet::new(),
            loading_folder: None,
            list_height: 10,
            reader_height: 10,
            size: Rect::new(0, 0, 120, 40),
            pending_external_edit: false,
            input_stop: Arc::new(AtomicBool::new(false)),
            input_handle: None,
        };
        if !quiet {
            if !known_theme {
                app.toast(
                    ToastKind::Warning,
                    format!(
                        "unknown theme {:?}; using the default theme",
                        app.config.theme
                    ),
                );
            }
            if permissions_are_wide(&app.config_path) {
                app.toast(
                    ToastKind::Warning,
                    format!(
                        "config contains passwords and is readable by others: chmod 600 {}",
                        app.config_path.display()
                    ),
                );
            }
        }
        app
    }

    fn startup(&mut self) {
        if self.config.accounts.is_empty() {
            self.open_wizard();
            return;
        }
        let mut needs_password = Vec::new();
        for idx in 0..self.accounts.len() {
            if self.accounts[idx].password.is_empty() {
                self.accounts[idx].status = AccountStatus::NeedsPassword;
                needs_password.push(idx);
                continue;
            }
            self.spawn_account_sync(idx);
        }
        self.rebuild_unified();
        self.password_queue = needs_password;
        self.next_password_prompt();
    }

    fn spawn_account_sync(&mut self, idx: usize) {
        let Some(account) = self.accounts.get_mut(idx) else {
            return;
        };
        account.syncing = true;
        if account.status != AccountStatus::NeedsPassword {
            account.status = AccountStatus::Connecting;
        }
        let mail = account.mail.clone();
        accounts::spawn_initial_sync(&self.events_tx, idx, mail, self.config.page_size);
    }

    fn ensure_idle(&mut self, idx: usize) {
        let Some(account) = self.accounts.get_mut(idx) else {
            return;
        };
        if account.cfg.is_pop3() || account.idle_started || account.password.is_empty() {
            return;
        }
        account.idle_started = true;
        let cfg = account.cfg.incoming.clone();
        let password = account.password.clone();
        let epoch = account.idle_epoch.clone();
        let generation = epoch.load(std::sync::atomic::Ordering::SeqCst);
        accounts::spawn_idle(&self.events_tx, idx, cfg, password, epoch, generation);
    }

    fn poll_imap_accounts(&mut self) {
        let accounts: Vec<AccountId> = self
            .accounts
            .iter()
            .enumerate()
            .filter(|(_, runtime)| {
                !runtime.cfg.is_pop3()
                    && !runtime.syncing
                    && !runtime.password.is_empty()
                    && runtime.status != AccountStatus::NeedsPassword
            })
            .map(|(index, _)| index)
            .collect();
        for account in accounts {
            self.refresh_account(account);
        }
    }

    fn refresh_account(&mut self, account: AccountId) {
        let Some(runtime) = self.accounts.get_mut(account) else {
            return;
        };
        runtime.syncing = true;
        let mail = runtime.mail.clone();
        accounts::spawn_initial_sync(&self.events_tx, account, mail, self.config.page_size);
        if let Some((open_account, folder)) = self.selected_folder.clone()
            && open_account == account
        {
            self.folder_cache.remove(&(account, folder.clone()));
            self.loading_folder = Some((account, folder.clone()));
            if let Some(runtime) = self.accounts.get(account) {
                accounts::spawn_folder_envelopes(
                    &self.events_tx,
                    account,
                    folder,
                    runtime.mail.clone(),
                    self.config.page_size,
                );
            }
        }
    }

    pub async fn run(&mut self, terminal: &mut ratatui::DefaultTerminal) -> anyhow::Result<()> {
        self.start_input_thread();
        let tick_tx = self.events_tx.clone();
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_millis(250));
            loop {
                interval.tick().await;
                if tick_tx.send(AppEvent::Tick).is_err() {
                    break;
                }
            }
        });

        while !self.quit {
            terminal.draw(|frame| ui::render(self, frame))?;
            let Some(event) = self.events_rx.recv().await else {
                break;
            };
            match event {
                AppEvent::Key(key) => self.on_key(key),
                other => self.on_event(other),
            }
            if self.pending_external_edit {
                self.pending_external_edit = false;
                self.external_edit_compose(terminal)?;
            }
        }
        self.stop_input_thread();
        for account in &self.accounts {
            let _ = tokio::time::timeout(Duration::from_secs(2), account.mail.logout()).await;
        }
        Ok(())
    }

    fn start_input_thread(&mut self) {
        self.stop_input_thread();
        let stop = Arc::new(AtomicBool::new(false));
        self.input_stop = stop.clone();
        let input_tx = self.events_tx.clone();
        self.input_handle = Some(std::thread::spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                match ratatui::crossterm::event::poll(Duration::from_millis(100)) {
                    Ok(true) => {
                        if let Ok(ratatui::crossterm::event::Event::Key(key)) =
                            ratatui::crossterm::event::read()
                        {
                            if stop.load(Ordering::Relaxed) {
                                break;
                            }
                            if key.kind == KeyEventKind::Press
                                && input_tx.send(AppEvent::Key(key)).is_err()
                            {
                                break;
                            }
                        }
                    }
                    Ok(false) => {}
                    Err(_) => break,
                }
            }
        }));
    }

    fn stop_input_thread(&mut self) {
        self.input_stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.input_handle.take() {
            let _ = handle.join();
        }
    }

    fn external_edit_compose(
        &mut self,
        terminal: &mut ratatui::DefaultTerminal,
    ) -> anyhow::Result<()> {
        let Some(compose) = self.compose.as_ref() else {
            return Ok(());
        };
        let identities = self
            .accounts
            .get(compose.account)
            .map(|runtime| Config::effective_identities(&runtime.cfg))
            .unwrap_or_default();
        let identity =
            identities
                .get(compose.identity_idx)
                .cloned()
                .unwrap_or(crate::config::Identity {
                    name: String::new(),
                    email: String::new(),
                    signature: None,
                });
        let text = crate::external::format(&identity, compose);
        let path = std::env::temp_dir().join(format!("bail-compose-{}.eml", uuid::Uuid::new_v4()));
        if let Err(error) = write_private(&path, text.as_bytes()) {
            self.toast(ToastKind::Error, format!("cannot write draft: {error}"));
            return Ok(());
        }

        self.stop_input_thread();
        ratatui::restore();
        let (program, args) = editor_command();
        let status = std::process::Command::new(&program)
            .args(&args)
            .arg(&path)
            .status();

        let reentered = (|| -> anyhow::Result<()> {
            use ratatui::crossterm::execute;
            use ratatui::crossterm::terminal::{
                Clear, ClearType, EnterAlternateScreen, enable_raw_mode,
            };
            let mut stdout = std::io::stdout();
            execute!(stdout, EnterAlternateScreen, Clear(ClearType::All))?;
            enable_raw_mode()?;
            terminal.clear()?;
            terminal.hide_cursor()?;
            Ok(())
        })();
        self.start_input_thread();
        reentered?;

        let outcome = match status {
            Ok(status) if status.success() => std::fs::read_to_string(&path)
                .map_err(|error| format!("cannot read edited draft: {error}"))
                .and_then(|edited| crate::external::parse(&edited))
                .and_then(|draft| self.apply_external_draft(draft)),
            Ok(status) => Err(format!(
                "external editor exited with {}; changes discarded",
                status
            )),
            Err(error) => Err(format!("cannot run external editor: {error}")),
        };
        let _ = std::fs::remove_file(&path);
        match outcome {
            Ok(()) => self.toast(ToastKind::Success, "Message updated from external editor"),
            Err(error) => self.toast(ToastKind::Error, error),
        }
        Ok(())
    }

    fn apply_external_draft(
        &mut self,
        draft: crate::external::ExternalDraft,
    ) -> Result<(), String> {
        let Some(compose) = self.compose.as_ref() else {
            return Err("no message being composed".to_string());
        };
        let identities = self
            .accounts
            .get(compose.account)
            .map(|runtime| Config::effective_identities(&runtime.cfg))
            .unwrap_or_default();
        let mut identity_idx = compose.identity_idx;
        if let Some(from) = draft.from.as_deref() {
            let email = crate::external::address(from);
            if !email.is_empty() {
                identity_idx = identities
                    .iter()
                    .position(|identity| identity.email.eq_ignore_ascii_case(&email))
                    .ok_or_else(|| format!("no identity matches From address {email}"))?;
            }
        }
        let attachments = match draft.attachments {
            None => compose.attachments.clone(),
            Some(paths) => {
                let mut attachments = Vec::new();
                let mut total = 0u64;
                for raw in paths {
                    let (path, size) = resolve_attachment(&raw)?;
                    total += size;
                    if total > crate::mail::smtp::MAX_ATTACHMENT_BYTES {
                        return Err("attachments exceed 25 MiB in total".to_string());
                    }
                    attachments.push(path);
                }
                attachments
            }
        };

        let compose = self.compose.as_mut().expect("compose present");
        compose.identity_idx = identity_idx;
        compose.signature = identities
            .get(identity_idx)
            .and_then(|identity| identity.signature.clone());
        compose.to = TextField::new(draft.to);
        compose.cc = TextField::new(draft.cc);
        compose.bcc = TextField::new(draft.bcc);
        compose.subject = TextField::new(draft.subject);
        compose.body = draft.body;
        compose.attachments = attachments;
        compose.selection = 0;
        compose.error = None;
        Ok(())
    }

    pub fn on_key(&mut self, key: KeyEvent) {
        if key.kind == KeyEventKind::Release {
            return;
        }
        if self.overlay.is_some() {
            self.handle_overlay_key(key);
            return;
        }
        if self.size.width < 60 || self.size.height < 15 {
            if keys::is_ctrl(&key) {
                match key.code {
                    ratatui::crossterm::event::KeyCode::Char('c') => self.quit = true,
                    ratatui::crossterm::event::KeyCode::Char('t') => self.open_theme_picker(),
                    _ => {}
                }
            } else if matches!(key.code, ratatui::crossterm::event::KeyCode::Char('q')) {
                self.quit = true;
            }
            return;
        }
        if self.compose.is_some() {
            self.handle_compose_key(key);
            self.exit_compose_only();
            return;
        }
        if self.g_pending {
            self.g_pending = false;
            if let Some(action) = keys::prefix_action(&key) {
                self.handle_action(action);
                return;
            }
        }
        if keys::is_g_prefix(&key) {
            self.g_pending = true;
            return;
        }
        let action = match self.view {
            View::Reader(_) => keys::reader_action(&key),
            _ => keys::list_action(&key),
        };
        if let Some(action) = action {
            self.handle_action(action);
        }
    }

    fn handle_action(&mut self, action: Action) {
        match action {
            Action::None => {}
            Action::Quit => self.quit = true,
            Action::Back => {
                if matches!(self.view, View::Reader(_)) {
                    self.back_to_list();
                } else if !self.bulk.is_empty() {
                    self.bulk.clear();
                } else if !self.filter.is_empty() {
                    self.filter.clear();
                    self.refresh_visible();
                }
            }
            Action::Help => {
                self.overlay = Some(Overlay::Help(HelpState::default()));
            }
            Action::Refresh => self.refresh_all(),
            Action::FolderPalette => self.open_folder_palette(Vec::new()),
            Action::ThemePicker => self.open_theme_picker(),
            Action::Settings => self.open_settings(),
            Action::MoveDown => self.nav(1, false),
            Action::MoveUp => self.nav(-1, false),
            Action::First => self.nav(0, true),
            Action::Last => self.nav(0, false),
            Action::HalfPageDown => self.nav((self.list_page_items() / 2).max(1), false),
            Action::HalfPageUp => self.nav(-(self.list_page_items() / 2).max(1), false),
            Action::PageDown => self.nav(self.list_page_items(), false),
            Action::PageUp => self.nav(-self.list_page_items(), false),
            Action::Open => self.activate_selection(),
            Action::ToggleSelect => self.toggle_select(),
            Action::SelectAll => self.select_all(),
            Action::FilterMessages => self.open_filter_prompt(),
            Action::ServerSearch => self.open_search(),
            Action::UnifiedInbox => {
                self.selected_folder = None;
                self.filter.clear();
                self.view = View::List;
                self.refresh_visible();
            }
            Action::GoArchive => self.go_special_folder(
                FolderKind::Archive,
                Some(FolderKind::All),
                "No Archive folder found; set archive_folder in config",
            ),
            Action::GoDrafts => self.go_special_folder(
                FolderKind::Drafts,
                None,
                "No Drafts folder found; set drafts_folder in config",
            ),
            Action::GoSent => self.go_special_folder(
                FolderKind::Sent,
                None,
                "No Sent folder found; set sent_folder in config",
            ),
            Action::GoTrash => self.go_special_folder(
                FolderKind::Trash,
                None,
                "No Trash folder found; set trash_folder in config",
            ),
            Action::Reply => self.start_compose_from_current(PendingComposeKind::Reply),
            Action::ReplyAll => self.start_compose_from_current(PendingComposeKind::ReplyAll),
            Action::Forward => self.start_compose_from_current(PendingComposeKind::Forward),
            Action::ComposeNew => self.compose_new(),
            Action::Delete => self.delete_current(),
            Action::Archive => self.archive_current(),
            Action::ToggleFlag => self.toggle_flag_current(),
            Action::ToggleRead => self.toggle_read_current(),
            Action::MoveTo => self.move_current(),
            Action::Undo => self.undo_last(),
            Action::ToggleThreads => self.toggle_threads(),
            Action::ToggleHeaders => self.toggle_full_headers(),
            Action::Attachments => self.open_attachments(),
            Action::OpenLinks => self.open_link_picker(),
            Action::ToggleImages => self.toggle_images(),
            Action::Unsubscribe => self.unsubscribe_current(),
            _ => {}
        }
    }

    /// Rows per message in the list: subject, details, spacer.
    fn list_page_items(&self) -> i32 {
        (self.list_height / 3).max(1) as i32
    }

    fn nav(&mut self, delta: i32, first: bool) {
        if matches!(self.view, View::Reader(_)) {
            let Some(reader) = self.reader.as_mut() else {
                return;
            };
            if first {
                reader.scroll = 0;
            } else if delta == 0 {
                // Last: clamp handled during render from wrapped length.
                reader.scroll = u16::MAX;
            } else if delta < 0 {
                reader.scroll = reader.scroll.saturating_sub((-delta) as u16);
            } else {
                reader.scroll = reader.scroll.saturating_add(delta as u16);
            }
            return;
        }
        let len = self.visible.len();
        if len == 0 {
            self.list.select(None);
            return;
        }
        let current = self.list.selected().unwrap_or(0);
        let next = if first {
            0
        } else if delta == 0 {
            len - 1
        } else if delta < 0 {
            current.saturating_sub((-delta) as usize)
        } else {
            (current + delta as usize).min(len - 1)
        };
        self.list.select(Some(next));
    }

    fn activate_selection(&mut self) {
        let Some(key) = self.selected_key() else {
            return;
        };
        if self.threads
            && let Some(info) = self.thread.get(&key).cloned()
            && info.count > 1
            && info.depth == 0
        {
            if !self.expanded.remove(&info.id) {
                self.expanded.insert(info.id.clone());
            }
            self.refresh_visible();
            if let Some(index) = self.visible.iter().position(|item| item.key == key) {
                self.list.select(Some(index));
            }
            return;
        }
        self.open_message(key);
    }

    pub fn selected_key(&self) -> Option<MessageKey> {
        if let View::Reader(ref key) = self.view {
            return Some(key.clone());
        }
        self.list
            .selected()
            .and_then(|idx| self.visible.get(idx))
            .map(|item| item.key.clone())
    }

    fn restore_selection(&mut self, key: Option<MessageKey>) {
        if self.visible.is_empty() {
            self.list.select(None);
            return;
        }
        let idx = key
            .and_then(|key| self.visible.iter().position(|item| item.key == key))
            .unwrap_or(0)
            .min(self.visible.len() - 1);
        self.list.select(Some(idx));
    }

    fn effective_envelope(
        &self,
        account: AccountId,
        folder: &str,
        envelope: &Envelope,
    ) -> Envelope {
        let mut envelope = envelope.clone();
        if self
            .accounts
            .get(account)
            .map(|a| a.cfg.is_pop3())
            .unwrap_or(false)
        {
            let id = envelope
                .uidl
                .clone()
                .unwrap_or_else(|| envelope.uid.to_string());
            if self.seen_pop3.contains(&(account, id)) {
                envelope.flags.seen = true;
            }
        }
        let _ = folder;
        envelope
    }

    fn envelope_ref(&self, account: AccountId, folder: &str, envelope: &Envelope) -> EnvelopeRef {
        EnvelopeRef {
            key: MessageKey {
                account,
                folder: folder.to_string(),
                uid: envelope.uid,
            },
            account_name: self
                .accounts
                .get(account)
                .map(|a| a.cfg.name.clone())
                .unwrap_or_default(),
            envelope: self.effective_envelope(account, folder, envelope),
        }
    }

    pub fn rebuild_unified(&mut self) {
        let mut refs = Vec::new();
        for (idx, account) in self.accounts.iter().enumerate() {
            for envelope in &account.inbox {
                refs.push(self.envelope_ref(idx, "INBOX", envelope));
            }
        }
        sort_unified(&mut refs);
        self.unified = refs;
        if self.selected_folder.is_none() {
            self.refresh_visible();
        }
    }

    pub fn refresh_visible(&mut self) {
        let previous = self.selected_key();
        let base = if let Some((account, folder)) = &self.selected_folder {
            let mut refs: Vec<EnvelopeRef> = self
                .folder_cache
                .get(&(*account, folder.clone()))
                .map(|list| {
                    list.iter()
                        .map(|envelope| self.envelope_ref(*account, folder, envelope))
                        .collect()
                })
                .unwrap_or_default();
            // Folder fetches arrive in UID order; present newest first like the unified view.
            refs.sort_by(|a, b| {
                b.envelope
                    .sort_date()
                    .cmp(&a.envelope.sort_date())
                    .then_with(|| b.key.uid.cmp(&a.key.uid))
            });
            refs
        } else {
            self.unified.clone()
        };
        let filtered = self.filter_items(base);
        if self.threads {
            let (rows, info) = project_threads(&filtered, &self.expanded);
            self.visible = rows;
            self.thread = info;
        } else {
            self.visible = filtered;
            self.thread.clear();
        }
        self.restore_selection(previous);
        let visible_keys: HashSet<MessageKey> =
            self.visible.iter().map(|item| item.key.clone()).collect();
        self.bulk.retain(|key| visible_keys.contains(key));
    }

    fn filter_items(&self, items: Vec<EnvelopeRef>) -> Vec<EnvelopeRef> {
        if self.filter.is_empty() {
            return items;
        }
        let matcher = SkimMatcherV2::default().ignore_case();
        let query = self.filter.clone();
        items
            .into_iter()
            .filter(|item| {
                let mut haystack = item.envelope.subject.clone();
                haystack.push(' ');
                haystack.push_str(&item.envelope.sender());
                for mailbox in &item.envelope.from {
                    haystack.push(' ');
                    haystack.push_str(&mailbox.address);
                }
                haystack.push(' ');
                haystack.push_str(&item.account_name);
                haystack.push(' ');
                haystack.push_str(&item.key.folder);
                crate::filter::fuzzy_score(&matcher, &haystack, &query).is_some()
            })
            .collect()
    }

    /// Switch conversation grouping on or off for this session.
    fn toggle_threads(&mut self) {
        self.threads = !self.threads;
        self.expanded.clear();
        self.refresh_visible();
        self.toast(
            ToastKind::Info,
            if self.threads {
                "threads on"
            } else {
                "threads off"
            },
        );
    }

    fn open_filter_prompt(&mut self) {
        self.overlay = Some(Overlay::Filter(FilterPrompt {
            input: TextField::new(self.filter.clone()),
            previous: self.filter.clone(),
        }));
    }

    /// Open the server-side search overlay for the folder in view.
    fn open_search(&mut self) {
        let (account, folder) = if let Some((account, folder)) = &self.selected_folder {
            (*account, folder.clone())
        } else if let Some(key) = self.selected_key() {
            (key.account, key.folder)
        } else {
            (0, "INBOX".to_string())
        };
        self.overlay = Some(Overlay::Search(SearchState {
            input: TextField::default(),
            hits: Vec::new(),
            selected: 0,
            focus: SearchFocus::Input,
            running: false,
            error: None,
            account,
            folder,
        }));
    }

    fn open_folder(&mut self, account: AccountId, folder: String) {
        if self.accounts.get(account).is_none() {
            return;
        }
        self.selected_folder = Some((account, folder.clone()));
        self.filter.clear();
        self.view = View::List;
        let cached = self.folder_cache.contains_key(&(account, folder.clone()));
        self.refresh_visible();
        if !cached {
            self.loading_folder = Some((account, folder.clone()));
            let mail = self.accounts[account].mail.clone();
            accounts::spawn_folder_envelopes(
                &self.events_tx,
                account,
                folder,
                mail,
                self.config.page_size,
            );
        }
    }

    fn back_to_list(&mut self) {
        self.reader = None;
        self.view = View::List;
    }

    fn refresh_all(&mut self) {
        let already = self.accounts.iter().any(|a| a.syncing);
        if already {
            self.toast(ToastKind::Info, "already syncing");
            return;
        }
        let limit = self.config.page_size;
        for idx in 0..self.accounts.len() {
            if self.accounts[idx].status == AccountStatus::NeedsPassword {
                continue;
            }
            self.accounts[idx].syncing = true;
            let mail = self.accounts[idx].mail.clone();
            accounts::spawn_initial_sync(&self.events_tx, idx, mail, limit);
        }
        if let Some((account, folder)) = self.selected_folder.clone() {
            self.folder_cache.remove(&(account, folder.clone()));
            self.loading_folder = Some((account, folder.clone()));
            if let Some(runtime) = self.accounts.get(account) {
                let mail = runtime.mail.clone();
                accounts::spawn_folder_envelopes(
                    &self.events_tx,
                    account,
                    folder,
                    mail,
                    self.config.page_size,
                );
            }
        }
    }

    pub fn on_event(&mut self, event: AppEvent) {
        match event {
            AppEvent::Key(key) => self.on_key(key),
            AppEvent::Tick => {
                self.tick = self.tick.wrapping_add(1);
                self.toasts
                    .retain(|toast| toast.created.elapsed() < Duration::from_secs(5));
                // Safety net for servers whose IDLE connection is unavailable or stale.
                if self.tick.is_multiple_of(240) {
                    self.poll_imap_accounts();
                }
            }
            AppEvent::Folders { account, result } => match result {
                Ok(folders) => {
                    self.ensure_idle(account);
                    let keep_previous = self
                        .accounts
                        .get(account)
                        .map(|runtime| {
                            folders.is_empty()
                                && runtime.folders_loaded
                                && !runtime.folders.is_empty()
                        })
                        .unwrap_or(false);
                    if keep_previous {
                        self.toast(
                            ToastKind::Warning,
                            "server returned no folders; keeping the previous list",
                        );
                    }
                    if let Some(runtime) = self.accounts.get_mut(account) {
                        runtime.syncing = false;
                        if !keep_previous {
                            runtime.folders = folders;
                            runtime.folders_loaded = true;
                        }
                        if runtime.status != AccountStatus::NeedsPassword {
                            runtime.status = AccountStatus::Ready;
                        }
                    }
                }
                Err(error) => {
                    if let Some(runtime) = self.accounts.get_mut(account) {
                        runtime.status = AccountStatus::Error(error.clone());
                        runtime.syncing = false;
                    }
                    self.toast(ToastKind::Error, format!("folders: {error}"));
                }
            },
            AppEvent::Inbox { account, result } => match result {
                Ok(envelopes) => {
                    self.ensure_idle(account);
                    if let Some(runtime) = self.accounts.get_mut(account) {
                        runtime.inbox = envelopes;
                        runtime.syncing = false;
                        if runtime.status != AccountStatus::NeedsPassword {
                            runtime.status = AccountStatus::Ready;
                        }
                    }
                    self.recompute_pop3_unread(account);
                    self.rebuild_unified();
                    if self.idle_pending.remove(&account) {
                        self.refresh_account(account);
                    }
                }
                Err(error) => {
                    if let Some(runtime) = self.accounts.get_mut(account) {
                        runtime.status = AccountStatus::Error(error.clone());
                        runtime.syncing = false;
                    }
                    self.toast(ToastKind::Error, format!("inbox: {error}"));
                }
            },
            AppEvent::FolderEnvelopes {
                account,
                folder,
                result,
            } => {
                self.loading_folder = None;
                match result {
                    Ok(envelopes) => {
                        self.folder_cache
                            .insert((account, folder.clone()), envelopes);
                        if self.selected_folder.as_ref() == Some(&(account, folder.clone())) {
                            self.refresh_visible();
                        }
                    }
                    Err(error) => {
                        if let Some(runtime) = self.accounts.get_mut(account) {
                            runtime.status = AccountStatus::Error(error.clone());
                        }
                        self.toast(ToastKind::Error, format!("{folder}: {error}"));
                        if self.selected_folder.as_ref() == Some(&(account, folder)) {
                            self.visible.clear();
                            self.list.select(None);
                        }
                    }
                }
            }
            AppEvent::Body { key, result } => match *result {
                Ok(message) => {
                    self.bodies.insert(key.clone(), message.clone());
                    let mut opened = false;
                    if let Some(reader) = &mut self.reader
                        && reader.key == key
                    {
                        reader.set_message(message.clone());
                        opened = true;
                    }
                    if opened {
                        self.mark_seen(key.clone(), true, true);
                    }
                    if let Some((pending_key, kind)) = self.pending_compose.clone()
                        && pending_key == key
                    {
                        self.pending_compose = None;
                        self.build_compose_from_message(&key, kind);
                    }
                }
                Err(error) => {
                    if let Some(reader) = &mut self.reader
                        && reader.key == key
                    {
                        reader.loading = false;
                    }
                    self.toast(ToastKind::Error, format!("message: {error}"));
                }
            },
            AppEvent::ActionDone {
                key,
                action,
                dest,
                op,
                result,
            } => {
                self.pending.remove(&key);
                match result {
                    Ok(()) => self.action_succeeded(&key, action, dest.as_deref(), op),
                    Err(error) => {
                        self.action_failed(&key, action, error);
                    }
                }
            }
            AppEvent::UndoDone { restored, errors } => {
                if !errors.is_empty() {
                    self.toast(ToastKind::Error, errors.join("; "));
                }
                if !restored.is_empty() {
                    self.toast(
                        ToastKind::Success,
                        format!("restored {} message(s)", restored.len()),
                    );
                }
                self.refresh_all();
            }
            AppEvent::SearchDone {
                account,
                folder,
                result,
            } => {
                if let Some(Overlay::Search(state)) = self.overlay.as_mut()
                    && state.account == account
                    && state.folder == folder
                {
                    state.running = false;
                    match result {
                        Ok(envelopes) => {
                            state.hits = envelopes
                                .into_iter()
                                .map(|envelope| SearchHit {
                                    key: MessageKey {
                                        account,
                                        folder: folder.clone(),
                                        uid: envelope.uid,
                                    },
                                    subject: envelope.subject.clone(),
                                    sender: envelope.sender(),
                                    date: envelope.display_date(),
                                })
                                .collect();
                            state.selected = 0;
                            state.error = None;
                        }
                        Err(error) => {
                            state.hits.clear();
                            state.selected = 0;
                            state.error = Some(error);
                        }
                    }
                }
            }
            AppEvent::SendDone {
                account,
                raw,
                result,
            } => match result {
                Ok(()) => {
                    self.compose = None;
                    self.toast(ToastKind::Success, "Message sent");
                    let is_pop3 = self
                        .accounts
                        .get(account)
                        .map(|a| a.cfg.is_pop3())
                        .unwrap_or(false);
                    if is_pop3 {
                        self.toast(
                            ToastKind::Info,
                            "message sent; POP3 account has no Sent folder",
                        );
                    } else if let Some(folder) = self
                        .accounts
                        .get(account)
                        .and_then(|a| crate::mail::find_kind(&a.folders, FolderKind::Sent))
                        .map(|f| f.raw_name.clone())
                    {
                        if let (Some(raw), Some(runtime)) = (raw, self.accounts.get(account)) {
                            accounts::spawn_append(
                                &self.events_tx,
                                account,
                                runtime.mail.clone(),
                                folder,
                                raw,
                            );
                        }
                    } else {
                        self.toast(ToastKind::Warning, "message sent, but no Sent folder found");
                    }
                    self.exit_compose_only();
                }
                Err(error) => {
                    if let Some(compose) = self.compose.as_mut() {
                        compose.sending = false;
                        compose.error = Some(error.clone());
                    }
                    self.toast(ToastKind::Error, format!("send failed: {error}"));
                }
            },
            AppEvent::IdleActivity { account } | AppEvent::IdleRefresh { account } => {
                if self
                    .accounts
                    .get(account)
                    .map(|runtime| runtime.cfg.is_pop3())
                    .unwrap_or(true)
                {
                    return;
                }
                if self
                    .accounts
                    .get(account)
                    .map(|runtime| runtime.syncing)
                    .unwrap_or(false)
                {
                    self.idle_pending.insert(account);
                } else {
                    self.refresh_account(account);
                }
            }
            AppEvent::AppendDone { account, result } => {
                if let Err(error) = result {
                    let _ = account;
                    self.toast(
                        ToastKind::Warning,
                        format!("message sent, but could not append to Sent: {error}"),
                    );
                }
            }
            AppEvent::DraftSaved { account, result } => {
                let _ = account;
                match result {
                    Ok(()) => self.toast(ToastKind::Success, "Draft saved"),
                    Err(error) => {
                        self.toast(ToastKind::Error, format!("could not save draft: {error}"))
                    }
                }
            }
            AppEvent::DiscoveryDone {
                wizard_id,
                candidates,
                warnings,
                error,
            } => {
                if wizard_id != self.wizard_id {
                    return;
                }
                if let Some(Overlay::Wizard(wizard)) = self.overlay.as_mut() {
                    wizard.busy = false;
                    if let Some(error) = error {
                        wizard.error = Some(error);
                    }
                    wizard.set_discovery_result(candidates, warnings);
                }
            }
            AppEvent::TestIncoming { wizard_id, result } => {
                if wizard_id != self.wizard_id {
                    return;
                }
                if let Some(Overlay::Wizard(wizard)) = self.overlay.as_mut() {
                    wizard.test_in = Some(result);
                    if wizard.test_in.is_some() && wizard.test_out.is_some() {
                        wizard.busy = false;
                    }
                }
            }
            AppEvent::TestOutgoing { wizard_id, result } => {
                if wizard_id != self.wizard_id {
                    return;
                }
                if let Some(Overlay::Wizard(wizard)) = self.overlay.as_mut() {
                    wizard.test_out = Some(result);
                    if wizard.test_in.is_some() && wizard.test_out.is_some() {
                        wizard.busy = false;
                    }
                }
            }
            AppEvent::ConfigSaved { result } => self.config_saved(result),
            AppEvent::ShowToast { kind, text } => self.toast(kind, text),
        }
    }

    fn config_saved(&mut self, result: Result<(), String>) {
        let intent = self.save_intent.take();
        match (result, intent) {
            (Ok(()), Some(SaveIntent::Wizard)) => {
                if let Some(account) = self.wizard_pending_account.take() {
                    let idx = self.accounts.len();
                    self.config.accounts.push(account.clone());
                    let runtime = AccountRuntime::new(idx, account);
                    self.accounts.push(runtime);
                    self.spawn_account_sync(idx);
                    self.rebuild_unified();
                    self.toast(ToastKind::Success, "Account added");
                    if self.settings_suspended.is_some() {
                        self.resume_settings();
                    } else {
                        self.overlay = None;
                    }
                    self.try_open_compose();
                }
            }
            (Ok(()), Some(SaveIntent::Settings)) => {
                if let Some((idx, account)) = self.settings_pending.take() {
                    if let Some(existing) = self.config.accounts.get_mut(idx) {
                        *existing = account.clone();
                    }
                    let epoch = self.accounts.get(idx).map(|runtime| {
                        runtime
                            .idle_epoch
                            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                        runtime.idle_epoch.clone()
                    });
                    let mut runtime = AccountRuntime::new(idx, account);
                    if let Some(epoch) = epoch {
                        runtime.idle_epoch = epoch;
                    }
                    if let Some(slot) = self.accounts.get_mut(idx) {
                        *slot = runtime;
                    }
                    self.folder_cache.retain(|(account, _), _| *account != idx);
                    self.bodies.retain(|key, _| key.account != idx);
                    if self
                        .selected_folder
                        .as_ref()
                        .map(|(account, _)| *account == idx)
                        .unwrap_or(false)
                    {
                        self.selected_folder = None;
                    }
                    self.spawn_account_sync(idx);
                    self.rebuild_unified();
                    self.toast(ToastKind::Success, "Account settings saved");
                    if self.settings_suspended.is_some() {
                        self.resume_settings();
                    } else {
                        self.overlay = None;
                    }
                }
            }
            (Ok(()), Some(SaveIntent::Preferences)) => {
                if let Some(config) = self.preferences_pending.take() {
                    self.config = config;
                    self.theme = AppTheme::load(&self.config.theme);
                    self.images_enabled = self.config.images;
                    self.threads = self.config.threads;
                    self.expanded.clear();
                    self.refresh_visible();
                }
                self.overlay = None;
                self.toast(ToastKind::Success, "Settings saved");
            }
            (Err(error), Some(SaveIntent::Preferences)) => {
                self.preferences_pending = None;
                if let Some(Overlay::Settings(state)) = self.overlay.as_mut() {
                    state.error = Some(format!("cannot save config: {error}"));
                }
                self.toast(ToastKind::Error, format!("config: {error}"));
            }
            (Err(error), Some(SaveIntent::Settings)) => {
                self.settings_pending = None;
                if let Some(Overlay::AccountSettings(state)) = self.overlay.as_mut() {
                    state.error = Some(format!("cannot save config: {error}"));
                }
                self.toast(ToastKind::Error, format!("config: {error}"));
            }
            (Err(error), Some(SaveIntent::Wizard)) => {
                if let Some(Overlay::Wizard(wizard)) = self.overlay.as_mut() {
                    wizard.error = Some(format!("cannot save config: {error}"));
                }
                self.toast(ToastKind::Error, format!("config: {error}"));
            }
            (Err(error), Some(SaveIntent::Theme)) => {
                self.toast(ToastKind::Error, format!("config: {error}"));
            }
            (Err(error), None) => self.toast(ToastKind::Error, format!("config: {error}")),
            _ => {}
        }
    }

    fn toast(&mut self, kind: ToastKind, text: impl Into<String>) {
        self.toasts.push(Toast {
            kind,
            text: text.into(),
            created: Instant::now(),
        });
        if self.toasts.len() > 8 {
            self.toasts.remove(0);
        }
    }

    fn open_confirm(&mut self, intent: ConfirmIntent) {
        let prompt = match &intent {
            ConfirmIntent::DeletePermanently(_) => {
                "Permanently delete this message? This cannot be undone."
            }
            ConfirmIntent::BulkDelete(plans) => {
                if plans.len() == 1 {
                    "Permanently delete this message? This cannot be undone."
                } else {
                    "Permanently delete the selected messages? This cannot be undone."
                }
            }
        };
        self.overlay = Some(Overlay::Confirm(ConfirmState {
            prompt: prompt.to_string(),
            intent,
        }));
    }

    fn open_password_prompt(&mut self, account: usize) {
        self.overlay = Some(Overlay::Password(PasswordPrompt {
            account,
            input: TextField::new(String::new()),
            error: None,
        }));
    }

    fn next_password_prompt(&mut self) {
        if let Some(account) = self.password_queue.first().copied() {
            self.password_queue.remove(0);
            self.open_password_prompt(account);
        }
    }

    fn open_wizard(&mut self) {
        self.overlay = Some(Overlay::Wizard(ui::wizard::WizardState::new()));
    }

    fn open_folder_palette(&mut self, move_keys: Vec<MessageKey>) {
        let active = if move_keys.is_empty() {
            self.selected_folder.clone()
        } else {
            None
        };
        let entries = match move_keys.first() {
            None => {
                let (unread, _) = ui::unified_counts(self);
                let mut entries = vec![ui::folder_palette::PaletteEntry {
                    account: None,
                    folder: None,
                    display: "Unified Inbox".to_string(),
                    kind: FolderKind::Inbox,
                    unread,
                }];
                for (idx, account) in self.accounts.iter().enumerate() {
                    for folder in &account.folders {
                        entries.push(ui::folder_palette::PaletteEntry {
                            account: Some(idx),
                            folder: Some(folder.raw_name.clone()),
                            display: format!("{} / {}", account.cfg.name, folder.display_name),
                            kind: folder.kind,
                            unread: folder.unread.min(folder.total),
                        });
                    }
                }
                entries
            }
            Some(key) => {
                let mut entries = Vec::new();
                if let Some(account) = self.accounts.get(key.account) {
                    for folder in &account.folders {
                        if folder.raw_name == key.folder {
                            continue;
                        }
                        entries.push(ui::folder_palette::PaletteEntry {
                            account: Some(key.account),
                            folder: Some(folder.raw_name.clone()),
                            display: format!("{} / {}", account.cfg.name, folder.display_name),
                            kind: folder.kind,
                            unread: folder.unread.min(folder.total),
                        });
                    }
                }
                entries
            }
        };
        self.overlay = Some(Overlay::FolderPalette(
            ui::folder_palette::FolderPaletteState::new(entries, move_keys, active),
        ));
    }

    /// Open the settings screen with the general options and account subsections.
    fn open_settings(&mut self) {
        self.settings_suspended = None;
        self.overlay = Some(Overlay::Settings(SettingsState::new(&self.config)));
    }

    /// Return from a subsection to the settings screen, keeping its unsaved edits.
    fn resume_settings(&mut self) {
        let Some(mut state) = self.settings_suspended.take() else {
            self.overlay = None;
            return;
        };
        state.sync_from_config(&self.config);
        self.overlay = Some(Overlay::Settings(state));
    }

    fn open_account_settings(&mut self, account: usize) {
        let Some(runtime) = self.accounts.get(account) else {
            self.toast(ToastKind::Warning, "No account to configure");
            return;
        };
        let state = AccountSettingsState::new(account, &runtime.cfg);
        self.overlay = Some(Overlay::AccountSettings(state));
    }

    fn save_account_settings(&mut self, state: AccountSettingsState) {
        let account = match state.build_account() {
            Ok(account) => account,
            Err(error) => {
                let mut state = state;
                state.error = Some(error);
                self.overlay = Some(Overlay::AccountSettings(state));
                return;
            }
        };
        if self
            .config
            .accounts
            .iter()
            .enumerate()
            .any(|(index, existing)| {
                index != state.account && existing.name.eq_ignore_ascii_case(&account.name)
            })
        {
            let mut state = state;
            state.error = Some("another account already uses that name".to_string());
            self.overlay = Some(Overlay::AccountSettings(state));
            return;
        }
        let mut config = self.config.clone();
        if let Some(existing) = config.accounts.get_mut(state.account) {
            *existing = account.clone();
        }
        if let Err(error) = config.validate() {
            let mut state = state;
            state.error = Some(error.to_string());
            self.overlay = Some(Overlay::AccountSettings(state));
            return;
        }
        self.settings_pending = Some((state.account, account));
        self.overlay = Some(Overlay::AccountSettings(state));
        self.save_config_with(config, SaveIntent::Settings);
    }

    fn open_theme_picker(&mut self) {
        self.overlay = Some(Overlay::ThemePicker(
            ui::theme_picker::ThemePickerState::new(self.theme.clone()),
        ));
    }

    fn save_settings(&mut self, state: SettingsState) {
        let config = match state.build_config(&self.config) {
            Ok(config) => config,
            Err(error) => {
                let mut state = state;
                state.error = Some(error);
                self.overlay = Some(Overlay::Settings(state));
                return;
            }
        };
        if let Err(error) = config.validate() {
            let mut state = state;
            state.error = Some(error.to_string());
            self.overlay = Some(Overlay::Settings(state));
            return;
        }
        self.preferences_pending = Some(config.clone());
        self.overlay = Some(Overlay::Settings(state));
        self.save_config_with(config, SaveIntent::Preferences);
    }

    fn handle_overlay_key(&mut self, key: KeyEvent) {
        let Some(overlay) = self.overlay.take() else {
            return;
        };
        match overlay {
            Overlay::Help(mut state) => {
                use ratatui::crossterm::event::KeyCode;
                if state.searching {
                    match keys::text_prompt_action(&key) {
                        Action::Confirm => {
                            state.searching = false;
                            self.overlay = Some(Overlay::Help(state));
                        }
                        Action::CancelOverlay => {
                            state.searching = false;
                            state.filter.clear();
                            state.scroll = 0;
                            self.overlay = Some(Overlay::Help(state));
                        }
                        action => {
                            if ui::compose::edit_field(&mut state.filter, action) {
                                state.scroll = 0;
                            }
                            self.overlay = Some(Overlay::Help(state));
                        }
                    }
                    return;
                }
                match key.code {
                    KeyCode::Char('/') => {
                        state.searching = true;
                        state.scroll = 0;
                        self.overlay = Some(Overlay::Help(state));
                    }
                    KeyCode::Esc if !state.filter.is_empty() => {
                        state.filter.clear();
                        state.scroll = 0;
                        self.overlay = Some(Overlay::Help(state));
                    }
                    KeyCode::Esc | KeyCode::Char('?') | KeyCode::Char('q') => {}
                    KeyCode::Char('j') | KeyCode::Down => {
                        state.scroll = state.scroll.saturating_add(1);
                        self.overlay = Some(Overlay::Help(state));
                    }
                    KeyCode::Char('k') | KeyCode::Up => {
                        state.scroll = state.scroll.saturating_sub(1);
                        self.overlay = Some(Overlay::Help(state));
                    }
                    KeyCode::PageDown | KeyCode::Char(' ') => {
                        state.scroll = state.scroll.saturating_add(8);
                        self.overlay = Some(Overlay::Help(state));
                    }
                    KeyCode::PageUp | KeyCode::Char('b') => {
                        state.scroll = state.scroll.saturating_sub(8);
                        self.overlay = Some(Overlay::Help(state));
                    }
                    KeyCode::Char('g') => {
                        state.scroll = 0;
                        self.overlay = Some(Overlay::Help(state));
                    }
                    KeyCode::Char('G') => {
                        state.scroll = u16::MAX;
                        self.overlay = Some(Overlay::Help(state));
                    }
                    _ => self.overlay = Some(Overlay::Help(state)),
                }
            }
            Overlay::Settings(mut state) => match state.handle_key(key) {
                ui::settings::SettingsAction::Save => {
                    self.save_settings(state);
                }
                ui::settings::SettingsAction::Cancel => {}
                ui::settings::SettingsAction::OpenThemePicker => {
                    // Carry the theme chosen with h/l into the picker and preview it,
                    // so cancelling returns to that choice rather than the saved one.
                    if state.theme != self.config.theme {
                        self.config.theme = state.theme.clone();
                        self.theme = AppTheme::load(&self.config.theme);
                    }
                    self.settings_suspended = Some(state);
                    self.open_theme_picker();
                }
                ui::settings::SettingsAction::OpenAccount(account) => {
                    if self.accounts.get(account).is_some() {
                        self.settings_suspended = Some(state);
                        self.open_account_settings(account);
                    } else {
                        state.error = Some("account unavailable".to_string());
                        self.overlay = Some(Overlay::Settings(state));
                    }
                }
                ui::settings::SettingsAction::AddAccount => {
                    self.settings_suspended = Some(state);
                    self.open_wizard();
                }
                ui::settings::SettingsAction::None => {
                    self.overlay = Some(Overlay::Settings(state));
                }
            },
            Overlay::AccountSettings(mut state) => match state.handle_key(key) {
                ui::account_settings::SettingsAction::Save => {
                    self.save_account_settings(state);
                }
                ui::account_settings::SettingsAction::Cancel => self.resume_settings(),
                ui::account_settings::SettingsAction::None => {
                    self.overlay = Some(Overlay::AccountSettings(state));
                }
            },
            Overlay::Filter(mut state) => match keys::text_prompt_action(&key) {
                Action::Confirm => {}
                Action::CancelOverlay => {
                    self.filter = state.previous;
                    self.refresh_visible();
                }
                action => {
                    let edited = ui::compose::edit_field(&mut state.input, action);
                    if edited {
                        self.filter = state.input.value.clone();
                        self.refresh_visible();
                    }
                    self.overlay = Some(Overlay::Filter(state));
                }
            },
            Overlay::Search(mut state) => {
                if state.focus == SearchFocus::Input {
                    if matches!(key.code, KeyCode::Tab | KeyCode::Down) && !state.hits.is_empty() {
                        state.focus = SearchFocus::Results;
                        self.overlay = Some(Overlay::Search(state));
                        return;
                    }
                    match keys::text_prompt_action(&key) {
                        Action::Confirm => {
                            let query = state.input.value.trim().to_string();
                            if !query.is_empty() {
                                match self.accounts.get(state.account) {
                                    Some(runtime) => {
                                        let mail = runtime.mail.clone();
                                        state.running = true;
                                        state.error = None;
                                        accounts::spawn_search(
                                            &self.events_tx,
                                            state.account,
                                            state.folder.clone(),
                                            mail,
                                            query,
                                            self.config.page_size,
                                        );
                                    }
                                    None => {
                                        state.running = false;
                                        state.error = Some("account unavailable".to_string());
                                    }
                                }
                            }
                            self.overlay = Some(Overlay::Search(state));
                        }
                        Action::CancelOverlay => {}
                        action => {
                            ui::compose::edit_field(&mut state.input, action);
                            self.overlay = Some(Overlay::Search(state));
                        }
                    }
                    return;
                }
                match key.code {
                    KeyCode::Esc => {}
                    KeyCode::Tab => {
                        state.focus = SearchFocus::Input;
                        self.overlay = Some(Overlay::Search(state));
                    }
                    KeyCode::Char('j') | KeyCode::Down => {
                        if !state.hits.is_empty() {
                            state.selected = (state.selected + 1).min(state.hits.len() - 1);
                        }
                        self.overlay = Some(Overlay::Search(state));
                    }
                    KeyCode::Char('k') | KeyCode::Up => {
                        state.selected = state.selected.saturating_sub(1);
                        self.overlay = Some(Overlay::Search(state));
                    }
                    KeyCode::Enter => {
                        if let Some(hit) = state.hits.get(state.selected).cloned() {
                            self.open_message(hit.key);
                        } else {
                            self.overlay = Some(Overlay::Search(state));
                        }
                    }
                    _ => {
                        if let Action::Input(c) = keys::text_prompt_action(&key) {
                            state.focus = SearchFocus::Input;
                            state.input.insert(c);
                        }
                        self.overlay = Some(Overlay::Search(state));
                    }
                }
            }
            Overlay::Confirm(state) => match keys::confirm_action(&key) {
                Action::Confirm => self.execute_confirm(state.intent),
                Action::CancelOverlay => {}
                _ => self.overlay = Some(Overlay::Confirm(state)),
            },
            Overlay::Password(mut state) => match keys::password_action(&key) {
                Action::Confirm => {
                    let password = state.input.value.clone();
                    if password.is_empty() {
                        state.error = Some("password cannot be empty".to_string());
                        self.overlay = Some(Overlay::Password(state));
                    } else if let Some(account) = self.accounts.get_mut(state.account) {
                        account.set_password(state.account, password);
                        self.spawn_account_sync(state.account);
                        self.next_password_prompt();
                        self.try_open_compose();
                    }
                }
                Action::CancelOverlay => {
                    self.next_password_prompt();
                    self.try_open_compose();
                }
                action => {
                    let _ = ui::compose::edit_field(&mut state.input, action);
                    self.overlay = Some(Overlay::Password(state));
                }
            },
            Overlay::AttachmentPath(mut state) => {
                use crate::ui::attachment_prompt::expand_path;
                match key.code {
                    KeyCode::Esc => {}
                    KeyCode::Enter => {
                        let target = state
                            .selected_path()
                            .map(std::path::Path::to_path_buf)
                            .or_else(|| {
                                let raw = state.input.value.trim();
                                if raw.is_empty() {
                                    None
                                } else {
                                    Some(expand_path(raw))
                                }
                            });
                        let Some(target) = target else {
                            state.error = Some("enter a file path".to_string());
                            self.overlay = Some(Overlay::AttachmentPath(state));
                            return;
                        };
                        if target.is_dir() {
                            state.complete(&target);
                            self.overlay = Some(Overlay::AttachmentPath(state));
                        } else {
                            let raw = target.to_string_lossy().to_string();
                            match self.add_attachment_from_path(&raw) {
                                Ok(()) => {
                                    self.toast(
                                        ToastKind::Info,
                                        format!(
                                            "attached {}",
                                            target
                                                .file_name()
                                                .map(|name| name.to_string_lossy().to_string())
                                                .unwrap_or(raw)
                                        ),
                                    );
                                    state.clear();
                                    self.overlay = Some(Overlay::AttachmentPath(state));
                                }
                                Err(error) => {
                                    state.error = Some(error);
                                    self.overlay = Some(Overlay::AttachmentPath(state));
                                }
                            }
                        }
                    }
                    KeyCode::Tab => {
                        state.tab_complete();
                        self.overlay = Some(Overlay::AttachmentPath(state));
                    }
                    KeyCode::Up => {
                        state.move_selection(false);
                        self.overlay = Some(Overlay::AttachmentPath(state));
                    }
                    KeyCode::Down => {
                        state.move_selection(true);
                        self.overlay = Some(Overlay::AttachmentPath(state));
                    }
                    KeyCode::Char('p') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                        state.move_selection(false);
                        self.overlay = Some(Overlay::AttachmentPath(state));
                    }
                    KeyCode::Char('n') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                        state.move_selection(true);
                        self.overlay = Some(Overlay::AttachmentPath(state));
                    }
                    _ => {
                        let action = keys::text_prompt_action(&key);
                        if ui::compose::edit_field(&mut state.input, action) {
                            state.refresh();
                        }
                        self.overlay = Some(Overlay::AttachmentPath(state));
                    }
                }
            }
            Overlay::Recipient(mut state) => match keys::text_prompt_action(&key) {
                Action::Confirm => {
                    let address = state.input.value.trim().to_string();
                    if address.is_empty() {
                        state.error = Some("enter an address".to_string());
                        self.overlay = Some(Overlay::Recipient(state));
                    } else if address.parse::<lettre::Address>().is_err() {
                        state.error = Some("not a valid email address".to_string());
                        self.overlay = Some(Overlay::Recipient(state));
                    } else if let Some(compose) = self.compose.as_mut() {
                        compose.add_recipient(state.kind, address);
                    }
                }
                Action::CancelOverlay => {}
                action => {
                    let _ = ui::compose::edit_field(&mut state.input, action);
                    self.overlay = Some(Overlay::Recipient(state));
                }
            },
            Overlay::Subject(mut state) => match keys::text_prompt_action(&key) {
                Action::Confirm => {
                    if let Some(compose) = self.compose.as_mut() {
                        compose.subject = TextField::new(state.input.value.trim().to_string());
                        compose.error = None;
                    }
                }
                Action::CancelOverlay => {}
                action => {
                    let _ = ui::compose::edit_field(&mut state.input, action);
                    self.overlay = Some(Overlay::Subject(state));
                }
            },
            Overlay::AttachmentPicker(mut state) => match keys::attachment_action(&key) {
                Action::MoveDown => {
                    if !state.names.is_empty() {
                        state.selected = (state.selected + 1) % state.names.len();
                    }
                    self.overlay = Some(Overlay::AttachmentPicker(state));
                }
                Action::MoveUp => {
                    if !state.names.is_empty() {
                        state.selected =
                            (state.selected + state.names.len() - 1) % state.names.len();
                    }
                    self.overlay = Some(Overlay::AttachmentPicker(state));
                }
                Action::Confirm => {
                    self.save_attachment(&state.key, state.selected);
                }
                Action::CancelOverlay => {}
                _ => self.overlay = Some(Overlay::AttachmentPicker(state)),
            },
            Overlay::LinkPicker(mut state) => {
                let action = keys::palette_action(&key);
                match action {
                    Action::Input(c) => {
                        state.input.insert(c);
                        state.refilter();
                        self.overlay = Some(Overlay::LinkPicker(state));
                    }
                    Action::Backspace => {
                        state.input.backspace();
                        state.refilter();
                        self.overlay = Some(Overlay::LinkPicker(state));
                    }
                    Action::MoveDown => {
                        state.move_selection(true);
                        self.overlay = Some(Overlay::LinkPicker(state));
                    }
                    Action::MoveUp => {
                        state.move_selection(false);
                        self.overlay = Some(Overlay::LinkPicker(state));
                    }
                    Action::Confirm => {
                        if let Some(url) = state.selected_url() {
                            self.open_external_link(url);
                        } else {
                            self.toast(ToastKind::Warning, "no matching links");
                            self.overlay = Some(Overlay::LinkPicker(state));
                        }
                    }
                    Action::CancelOverlay => {}
                    _ => self.overlay = Some(Overlay::LinkPicker(state)),
                }
            }
            Overlay::FolderPalette(mut state) => {
                let action = keys::palette_action(&key);
                match action {
                    Action::Input(c) => {
                        state.input.insert(c);
                        state.refilter();
                        self.overlay = Some(Overlay::FolderPalette(state));
                    }
                    Action::Backspace => {
                        state.input.backspace();
                        state.refilter();
                        self.overlay = Some(Overlay::FolderPalette(state));
                    }
                    Action::MoveDown => {
                        state.move_selection(true);
                        self.overlay = Some(Overlay::FolderPalette(state));
                    }
                    Action::MoveUp => {
                        state.move_selection(false);
                        self.overlay = Some(Overlay::FolderPalette(state));
                    }
                    Action::Confirm => {
                        if let Some(entry) = state.selected_entry().cloned() {
                            self.activate_palette_entry(entry, state.move_keys);
                        } else {
                            self.overlay = Some(Overlay::FolderPalette(state));
                        }
                    }
                    Action::CancelOverlay => {}
                    _ => self.overlay = Some(Overlay::FolderPalette(state)),
                }
            }
            Overlay::ThemePicker(mut state) => match keys::theme_action(&key) {
                Action::MoveDown => {
                    state.move_selection(true);
                    self.preview_theme(&state);
                    self.overlay = Some(Overlay::ThemePicker(state));
                }
                Action::MoveUp => {
                    state.move_selection(false);
                    self.preview_theme(&state);
                    self.overlay = Some(Overlay::ThemePicker(state));
                }
                Action::Confirm => {
                    if let Some(theme) = state.selected_theme() {
                        self.config.theme = theme.name.clone();
                        let name = self.config.theme.clone();
                        self.theme = AppTheme::load(&name);
                        self.save_config(SaveIntent::Theme);
                        self.resume_settings();
                    } else {
                        self.overlay = Some(Overlay::ThemePicker(state));
                    }
                }
                Action::CancelOverlay => {
                    self.theme = state.previous;
                    self.resume_settings();
                }
                action => {
                    if ui::compose::edit_field(&mut state.input, action) {
                        state.refilter();
                        self.preview_theme(&state);
                    }
                    self.overlay = Some(Overlay::ThemePicker(state));
                }
            },
            Overlay::Wizard(state) => {
                self.overlay = Some(Overlay::Wizard(state));
                self.handle_wizard_key(key);
                if self.overlay.is_none() {
                    if self.settings_suspended.is_some() {
                        self.resume_settings();
                    }
                    self.try_open_compose();
                    if self.compose_only && !self.compose_started {
                        // The wizard was cancelled and there is no account to compose from.
                        self.quit = true;
                    }
                }
            }
        }
    }

    fn preview_theme(&mut self, state: &ui::theme_picker::ThemePickerState) {
        if let Some(theme) = state.selected_theme() {
            self.theme = AppTheme::load(&theme.name);
        }
    }

    fn activate_palette_entry(
        &mut self,
        entry: ui::folder_palette::PaletteEntry,
        move_keys: Vec<MessageKey>,
    ) {
        match (move_keys.is_empty(), entry.account, entry.folder) {
            (false, _, Some(folder)) => {
                let op = self.next_op();
                for key in move_keys {
                    self.start_move(key, folder.clone(), ActionKind::Move, op);
                }
                self.bulk.clear();
            }
            (true, None, _) => {
                self.selected_folder = None;
                self.filter.clear();
                self.view = View::List;
                self.refresh_visible();
            }
            (true, Some(account), Some(folder)) => {
                if self
                    .accounts
                    .get(account)
                    .map(|a| !a.folders_loaded)
                    .unwrap_or(true)
                {
                    self.toast(ToastKind::Info, "Folders not loaded yet");
                } else {
                    self.open_folder(account, folder);
                }
            }
            _ => {}
        }
    }

    fn execute_confirm(&mut self, intent: ConfirmIntent) {
        match intent {
            ConfirmIntent::DeletePermanently(key) => {
                let op = self.next_op();
                self.start_delete_permanent(key, op);
            }
            ConfirmIntent::BulkDelete(plans) => {
                let op = self.next_op();
                for (key, plan) in plans {
                    match plan {
                        DeletePlan::Permanent => self.start_delete_permanent(key, op),
                        DeletePlan::Trash(dest) => {
                            self.start_move(key, dest, ActionKind::Delete, op)
                        }
                    }
                }
                self.bulk.clear();
            }
        }
    }

    fn handle_wizard_key(&mut self, key: KeyEvent) {
        let Some(Overlay::Wizard(mut wizard)) = self.overlay.take() else {
            return;
        };
        use crate::ui::wizard::{IdentityEdit, ReviewField, WizardStep};
        let mut keep = true;
        let ctrl_d = keys::is_ctrl(&key)
            && matches!(key.code, ratatui::crossterm::event::KeyCode::Char('d'));
        match wizard.step {
            WizardStep::Candidates => match key.code {
                ratatui::crossterm::event::KeyCode::Char('j')
                | ratatui::crossterm::event::KeyCode::Down => wizard.move_selection(true),
                ratatui::crossterm::event::KeyCode::Char('k')
                | ratatui::crossterm::event::KeyCode::Up => wizard.move_selection(false),
                ratatui::crossterm::event::KeyCode::Enter => {
                    if let Some(candidate) = wizard.select_candidate().cloned() {
                        wizard.apply_candidate(&candidate);
                        wizard.step = WizardStep::Review;
                        wizard.focus = 0;
                    }
                }
                ratatui::crossterm::event::KeyCode::Esc => keep = false,
                _ => {
                    if ctrl_d {
                        self.overlay = Some(Overlay::Wizard(wizard));
                        self.wizard_discover();
                        return;
                    }
                }
            },
            WizardStep::Credentials => {
                let action = keys::wizard_action(&key, keys::WizardFieldKind::Text);
                let mut invalidate = false;
                match action {
                    Action::Discover => {
                        self.overlay = Some(Overlay::Wizard(wizard));
                        self.wizard_discover();
                        return;
                    }
                    Action::TestConnection => {
                        wizard.leave_credentials();
                        self.overlay = Some(Overlay::Wizard(wizard));
                        self.wizard_prepare_test();
                        return;
                    }
                    Action::Input(_)
                    | Action::Backspace
                    | Action::DeleteForward
                    | Action::CursorLeft
                    | Action::CursorRight
                    | Action::CursorHome
                    | Action::CursorEnd
                    | Action::CursorWordLeft
                    | Action::CursorWordRight
                    | Action::DeleteWordBack
                    | Action::KillToStart
                    | Action::KillToEnd => {
                        let field = wizard.credential_field_mut();
                        ui::compose::edit_field(field, action);
                        invalidate = true;
                    }
                    Action::NextField => {
                        if wizard.focus + 1 >= crate::ui::wizard::CREDENTIAL_FIELDS.len() {
                            wizard.leave_credentials();
                            wizard.step = WizardStep::Review;
                            wizard.focus = 0;
                        } else {
                            wizard.next_focus();
                        }
                    }
                    Action::PrevField => wizard.prev_focus(),
                    Action::CancelOverlay => keep = false,
                    _ => {}
                }
                if invalidate {
                    wizard.invalidate_tests();
                }
            }
            WizardStep::Review => {
                let field = wizard.review_field();
                if field == ReviewField::Identities && wizard.identity_edit == IdentityEdit::None {
                    if key.code == ratatui::crossterm::event::KeyCode::Enter {
                        wizard.identity_edit = IdentityEdit::Name;
                    } else if key.code == ratatui::crossterm::event::KeyCode::Esc {
                        keep = false;
                    } else {
                        let action = keys::wizard_action(&key, keys::WizardFieldKind::Cycle);
                        match action {
                            Action::MoveDown => wizard.move_selection(true),
                            Action::MoveUp => wizard.move_selection(false),
                            Action::AddIdentity => {
                                wizard.identity_add();
                                wizard.invalidate_tests();
                            }
                            Action::RemoveIdentity => {
                                wizard.identity_remove();
                                wizard.invalidate_tests();
                            }
                            Action::NextField => wizard.next_focus(),
                            Action::PrevField => wizard.prev_focus(),
                            Action::TestConnection => {
                                self.overlay = Some(Overlay::Wizard(wizard));
                                self.wizard_start_tests();
                                return;
                            }
                            Action::SaveWizard => {
                                self.overlay = Some(Overlay::Wizard(wizard));
                                self.wizard_save();
                                return;
                            }
                            Action::Discover => {
                                self.overlay = Some(Overlay::Wizard(wizard));
                                self.wizard_discover();
                                return;
                            }
                            Action::CycleNext => wizard.identity_edit = IdentityEdit::Name,
                            Action::CyclePrev => wizard.identity_edit = IdentityEdit::Email,
                            Action::CancelOverlay => keep = false,
                            _ => {}
                        }
                    }
                } else if field == ReviewField::Identities {
                    let action = keys::wizard_action(&key, keys::WizardFieldKind::Text);
                    match action {
                        Action::NextField => {
                            wizard.identity_edit = match wizard.identity_edit {
                                IdentityEdit::Name => IdentityEdit::Email,
                                _ => IdentityEdit::None,
                            };
                        }
                        Action::CancelOverlay => wizard.identity_edit = IdentityEdit::None,
                        Action::SaveWizard => {
                            self.overlay = Some(Overlay::Wizard(wizard));
                            self.wizard_save();
                            return;
                        }
                        Action::TestConnection => {
                            self.overlay = Some(Overlay::Wizard(wizard));
                            self.wizard_start_tests();
                            return;
                        }
                        action => {
                            if crate::ui::wizard::handle_identity_text(&mut wizard, action) {
                                wizard.invalidate_tests();
                            }
                        }
                    }
                } else {
                    let action = keys::wizard_action(&key, wizard.review_kind());
                    match action {
                        Action::TestConnection => {
                            self.overlay = Some(Overlay::Wizard(wizard));
                            self.wizard_start_tests();
                            return;
                        }
                        Action::SaveWizard => {
                            self.overlay = Some(Overlay::Wizard(wizard));
                            self.wizard_save();
                            return;
                        }
                        Action::AddIdentity => {
                            wizard.identity_add();
                            wizard.invalidate_tests();
                        }
                        Action::NextField => wizard.next_focus(),
                        Action::PrevField => wizard.prev_focus(),
                        Action::CycleNext => wizard.cycle_review(true),
                        Action::CyclePrev => wizard.cycle_review(false),
                        Action::Discover => {
                            self.overlay = Some(Overlay::Wizard(wizard));
                            self.wizard_discover();
                            return;
                        }
                        Action::CancelOverlay => keep = false,
                        action => {
                            let mut handled = false;
                            if let Some(field) = wizard.review_field_mut() {
                                handled = ui::compose::edit_field(field, action);
                            }
                            if handled {
                                wizard.invalidate_tests();
                            }
                        }
                    }
                }
            }
            WizardStep::Testing => {
                let action = keys::wizard_action(&key, keys::WizardFieldKind::Text);
                match action {
                    Action::TestConnection => {
                        self.overlay = Some(Overlay::Wizard(wizard));
                        self.wizard_start_tests();
                        return;
                    }
                    Action::SaveWizard => {
                        self.overlay = Some(Overlay::Wizard(wizard));
                        self.wizard_save();
                        return;
                    }
                    Action::NextField => wizard.step = WizardStep::Review,
                    Action::CancelOverlay => keep = false,
                    _ => {}
                }
            }
            WizardStep::Done => keep = false,
        }
        if keep {
            self.overlay = Some(Overlay::Wizard(wizard));
        }
    }

    fn wizard_discover(&mut self) {
        let Some(Overlay::Wizard(wizard)) = self.overlay.as_mut() else {
            return;
        };
        let email = wizard.email.value.trim().to_string();
        if email.is_empty() || !email.contains('@') {
            wizard.error = Some("enter a valid email address first".to_string());
            return;
        }
        wizard.leave_credentials();
        wizard.busy = true;
        wizard.error = None;
        self.wizard_id += 1;
        let id = self.wizard_id;
        let tx = self.events_tx.clone();
        tokio::spawn(async move {
            let outcome = discovery::discover(&email).await;
            let _ = tx.send(AppEvent::DiscoveryDone {
                wizard_id: id,
                candidates: outcome.candidates,
                warnings: outcome.warnings,
                error: None,
            });
        });
    }

    fn wizard_prepare_test(&mut self) {
        let Some(Overlay::Wizard(wizard)) = self.overlay.as_mut() else {
            return;
        };
        if wizard.host.value.trim().is_empty() {
            let email = wizard.email.value.trim().to_string();
            if let Some(candidate) = discovery::preset_for(&email) {
                wizard.apply_candidate(&candidate);
            }
        }
        wizard.step = crate::ui::wizard::WizardStep::Review;
        self.wizard_start_tests();
    }

    fn wizard_start_tests(&mut self) {
        let Some(Overlay::Wizard(wizard)) = self.overlay.as_mut() else {
            return;
        };
        let incoming = match wizard.incoming_config() {
            Ok(cfg) => cfg,
            Err(error) => {
                wizard.error = Some(error);
                return;
            }
        };
        let outgoing = match wizard.outgoing_config() {
            Ok(cfg) => cfg,
            Err(error) => {
                wizard.error = Some(error);
                return;
            }
        };
        let password = wizard.password.value.clone();
        let password2 = password.clone();
        wizard.step = crate::ui::wizard::WizardStep::Testing;
        wizard.busy = true;
        wizard.error = None;
        wizard.invalidate_tests();
        self.wizard_id += 1;
        let id = self.wizard_id;
        let tx = self.events_tx.clone();
        let tx2 = self.events_tx.clone();
        tokio::spawn(async move {
            let result = discovery::test_incoming(&incoming, &password).await;
            let _ = tx.send(AppEvent::TestIncoming {
                wizard_id: id,
                result,
            });
        });
        tokio::spawn(async move {
            let result = discovery::test_outgoing(&outgoing, &password2).await;
            let _ = tx2.send(AppEvent::TestOutgoing {
                wizard_id: id,
                result,
            });
        });
    }

    fn wizard_save(&mut self) {
        let Some(Overlay::Wizard(wizard)) = self.overlay.as_mut() else {
            return;
        };
        if !wizard.can_save() {
            wizard.error = Some("run and pass both connection tests first".to_string());
            return;
        }
        let mut account = match wizard.build_account() {
            Ok(account) => account,
            Err(error) => {
                wizard.error = Some(error);
                return;
            }
        };
        let base = account.name.clone();
        let mut candidate = base.clone();
        let mut counter = 2;
        while self
            .config
            .accounts
            .iter()
            .any(|existing| existing.name.eq_ignore_ascii_case(&candidate))
        {
            candidate = format!("{base} {counter}");
            counter += 1;
        }
        account.name = candidate;
        let mut config = self.config.clone();
        config.accounts.push(account.clone());
        if let Err(error) = config.validate() {
            wizard.error = Some(error.to_string());
            return;
        }
        self.wizard_pending_account = Some(account);
        self.save_config_with(config, SaveIntent::Wizard);
    }

    fn save_config(&mut self, intent: SaveIntent) {
        let config = self.config.clone();
        self.save_config_with(config, intent);
    }

    fn save_config_with(&mut self, config: Config, intent: SaveIntent) {
        let path = self.config_path.clone();
        let tx = self.events_tx.clone();
        self.save_intent = Some(intent);
        tokio::spawn(async move {
            let result = tokio::task::spawn_blocking(move || config.save(&path))
                .await
                .map_err(|error| error.to_string())
                .and_then(|result| result.map_err(|error| error.to_string()));
            let _ = tx.send(AppEvent::ConfigSaved { result });
        });
    }

    fn open_message(&mut self, key: MessageKey) {
        self.list
            .select(self.visible.iter().position(|item| item.key == key));
        if let Some(index) = self.visible.iter().position(|item| item.key == key) {
            self.list.select(Some(index));
        }
        self.view = View::Reader(key.clone());
        let mut reader = ReaderState::new(key.clone());
        if let Some(message) = self.bodies.get(&key) {
            reader.set_message(message.clone());
        } else {
            if let Some(runtime) = self.accounts.get(key.account) {
                accounts::spawn_body(&self.events_tx, key.clone(), runtime.mail.clone());
            }
            reader.loading = true;
        }
        let loaded = self.bodies.contains_key(&key);
        self.reader = Some(reader);
        if loaded {
            self.mark_seen(key, true, true);
        }
    }

    fn mark_seen(&mut self, key: MessageKey, seen: bool, send_server: bool) {
        let already = self
            .visible
            .iter()
            .find(|item| item.key == key)
            .map(|item| item.envelope.flags.seen)
            .unwrap_or(seen);
        if already == seen {
            return;
        }
        let pop3 = self
            .accounts
            .get(key.account)
            .map(|a| a.cfg.is_pop3())
            .unwrap_or(false);
        if pop3 {
            let id = self
                .visible
                .iter()
                .find(|item| item.key == key)
                .and_then(|item| {
                    item.envelope
                        .uidl
                        .clone()
                        .or_else(|| Some(item.envelope.uid.to_string()))
                })
                .unwrap_or_else(|| key.uid.to_string());
            self.seen_pop3.insert((key.account, id));
            self.recompute_pop3_unread(key.account);
            self.adjust_unread(key.account, &key.folder, if seen { -1 } else { 1 });
        }
        self.mutate_envelope(&key, |envelope| envelope.flags.seen = seen);
        if send_server && !pop3 {
            let add: Vec<Flag> = if seen { vec![Flag::Seen] } else { Vec::new() };
            let remove: Vec<Flag> = if seen { Vec::new() } else { vec![Flag::Seen] };
            self.spawn_action(key, ActionKind::Read, add, remove, None, 0);
        }
        self.refresh_visible();
    }

    fn mutate_envelope(&mut self, key: &MessageKey, mut f: impl FnMut(&mut Envelope)) {
        if let Some(account) = self.accounts.get_mut(key.account)
            && key.folder == "INBOX"
        {
            for envelope in &mut account.inbox {
                if envelope.uid == key.uid {
                    f(envelope);
                }
            }
        }
        if let Some(list) = self
            .folder_cache
            .get_mut(&(key.account, key.folder.clone()))
        {
            for envelope in list.iter_mut() {
                if envelope.uid == key.uid {
                    f(envelope);
                }
            }
        }
        for item in self.unified.iter_mut() {
            if item.key == *key {
                f(&mut item.envelope);
            }
        }
        for item in self.visible.iter_mut() {
            if item.key == *key {
                f(&mut item.envelope);
            }
        }
        if let Some(reader) = self.reader.as_mut()
            && reader.key == *key
            && let Some(message) = reader.message.as_mut()
        {
            f(&mut message.envelope);
        }
    }

    fn adjust_total(&mut self, account: AccountId, folder: &str, delta: i32) {
        if let Some(runtime) = self.accounts.get_mut(account)
            && let Some(folder) = runtime.folders.iter_mut().find(|f| f.raw_name == folder)
        {
            folder.total = (folder.total as i32 + delta).max(0) as u32;
        }
    }

    fn adjust_unread(&mut self, account: AccountId, folder: &str, delta: i32) {
        if let Some(runtime) = self.accounts.get_mut(account)
            && let Some(folder) = runtime.folders.iter_mut().find(|f| f.raw_name == folder)
        {
            folder.unread = (folder.unread as i32 + delta).max(0) as u32;
        }
    }

    fn recompute_pop3_unread(&mut self, account: AccountId) {
        let Some(runtime) = self.accounts.get_mut(account) else {
            return;
        };
        if !runtime.cfg.is_pop3() {
            return;
        }
        let total = runtime.inbox.len() as u32;
        let seen = runtime
            .inbox
            .iter()
            .filter(|envelope| {
                let id = envelope
                    .uidl
                    .clone()
                    .unwrap_or_else(|| envelope.uid.to_string());
                self.seen_pop3.contains(&(account, id))
            })
            .count() as u32;
        if let Some(folder) = runtime
            .folders
            .iter_mut()
            .find(|f| f.kind == FolderKind::Inbox)
        {
            folder.total = total;
            folder.unread = total.saturating_sub(seen);
        }
    }

    fn toggle_select(&mut self) {
        let Some(key) = self.selected_key() else {
            return;
        };
        if !self.bulk.remove(&key) {
            self.bulk.insert(key);
        }
        let last = self.visible.len().saturating_sub(1);
        if self.list.selected().unwrap_or(0) < last {
            self.nav(1, false);
        }
    }

    fn select_all(&mut self) {
        if matches!(self.view, View::Reader(_)) {
            return;
        }
        self.bulk = self.visible.iter().map(|item| item.key.clone()).collect();
    }

    /// Messages an action applies to: the bulk selection when there is one, else the cursor row.
    fn target_keys(&self) -> Vec<MessageKey> {
        if matches!(self.view, View::Reader(_)) || self.bulk.is_empty() {
            return self.selected_key().into_iter().collect();
        }
        self.visible
            .iter()
            .filter(|item| self.bulk.contains(&item.key))
            .map(|item| item.key.clone())
            .collect()
    }

    fn is_pop3(&self, key: &MessageKey) -> bool {
        self.accounts
            .get(key.account)
            .map(|account| account.cfg.is_pop3())
            .unwrap_or(false)
    }

    fn is_seen(&self, key: &MessageKey) -> bool {
        self.visible
            .iter()
            .find(|item| item.key == *key)
            .map(|item| item.envelope.flags.seen)
            .unwrap_or(false)
    }

    fn is_flagged(&self, key: &MessageKey) -> bool {
        self.visible
            .iter()
            .find(|item| item.key == *key)
            .map(|item| item.envelope.flags.flagged)
            .unwrap_or(false)
    }

    fn toggle_read_current(&mut self) {
        let bulk_active = !self.bulk.is_empty() && !matches!(self.view, View::Reader(_));
        let keys = self.target_keys();
        if keys.is_empty() {
            return;
        }
        let target = !keys.iter().all(|key| self.is_seen(key));
        for key in keys {
            self.mark_seen(key, target, true);
        }
        if bulk_active {
            self.bulk.clear();
        }
    }

    fn toggle_flag_current(&mut self) {
        let bulk_active = !self.bulk.is_empty() && !matches!(self.view, View::Reader(_));
        let keys = self.target_keys();
        if keys.is_empty() {
            return;
        }
        let mut pop3_skipped = false;
        let imap_keys: Vec<MessageKey> = keys
            .into_iter()
            .filter(|key| {
                if self.is_pop3(key) {
                    pop3_skipped = true;
                    false
                } else {
                    true
                }
            })
            .collect();
        if pop3_skipped {
            self.toast(ToastKind::Warning, "POP3 does not support flags");
        }
        if imap_keys.is_empty() {
            return;
        }
        let target = !imap_keys.iter().all(|key| self.is_flagged(key));
        for key in imap_keys {
            self.mutate_envelope(&key, |envelope| envelope.flags.flagged = target);
            let (add, remove) = if target {
                (vec![Flag::Flagged], Vec::new())
            } else {
                (Vec::new(), vec![Flag::Flagged])
            };
            self.spawn_action(key, ActionKind::Flag, add, remove, None, 0);
        }
        self.refresh_visible();
        if bulk_active {
            self.bulk.clear();
        }
    }

    fn current_folder_kind(&self, key: &MessageKey) -> FolderKind {
        self.accounts
            .get(key.account)
            .and_then(|a| a.folders.iter().find(|f| f.raw_name == key.folder))
            .map(|f| f.kind)
            .unwrap_or(FolderKind::Custom)
    }

    fn delete_current(&mut self) {
        let keys = self.target_keys();
        if keys.is_empty() {
            return;
        }
        if keys.len() == 1 {
            let key = keys.into_iter().next().expect("one key");
            if self.is_pop3(&key) || self.current_folder_kind(&key) == FolderKind::Trash {
                self.open_confirm(ConfirmIntent::DeletePermanently(key));
                return;
            }
            let trash = self.trash_folder_of(key.account);
            match trash {
                Some(dest) => {
                    let op = self.next_op();
                    self.start_move(key, dest, ActionKind::Delete, op);
                }
                None => self.toast(
                    ToastKind::Warning,
                    "No Trash folder found; set trash_folder in config",
                ),
            }
            return;
        }

        let mut plans: Vec<(MessageKey, DeletePlan)> = Vec::new();
        let mut missing_trash = false;
        for key in keys {
            if self.is_pop3(&key) || self.current_folder_kind(&key) == FolderKind::Trash {
                plans.push((key, DeletePlan::Permanent));
            } else if let Some(dest) = self.trash_folder_of(key.account) {
                plans.push((key, DeletePlan::Trash(dest)));
            } else {
                missing_trash = true;
            }
        }
        if missing_trash {
            self.toast(
                ToastKind::Warning,
                "No Trash folder found; set trash_folder in config",
            );
        }
        if plans.is_empty() {
            return;
        }
        if plans.iter().any(|(_, plan)| *plan == DeletePlan::Permanent) {
            self.open_confirm(ConfirmIntent::BulkDelete(plans));
        } else {
            let op = self.next_op();
            for (key, plan) in plans {
                if let DeletePlan::Trash(dest) = plan {
                    self.start_move(key, dest, ActionKind::Delete, op);
                }
            }
            self.bulk.clear();
        }
    }

    fn trash_folder_of(&self, account: AccountId) -> Option<String> {
        self.accounts
            .get(account)
            .and_then(|a| crate::mail::find_kind(&a.folders, FolderKind::Trash))
            .map(|folder| folder.raw_name.clone())
    }

    fn go_special_folder(
        &mut self,
        primary: FolderKind,
        secondary: Option<FolderKind>,
        missing: &str,
    ) {
        let preferred = self
            .selected_folder
            .as_ref()
            .map(|(account, _)| *account)
            .or_else(|| self.selected_key().map(|key| key.account));
        let folder_of = |account: AccountId| {
            self.accounts.get(account).and_then(|runtime| {
                crate::mail::find_kind(&runtime.folders, primary)
                    .or_else(|| {
                        secondary.and_then(|kind| crate::mail::find_kind(&runtime.folders, kind))
                    })
                    .map(|folder| folder.raw_name.clone())
            })
        };
        let found =
            preferred.and_then(|account| folder_of(account).map(|folder| (account, folder)));
        let found = found.or_else(|| {
            (0..self.accounts.len())
                .find_map(|account| folder_of(account).map(|folder| (account, folder)))
        });
        match found {
            Some((account, folder)) => self.open_folder(account, folder),
            None => self.toast(ToastKind::Warning, missing),
        }
    }

    fn archive_current(&mut self) {
        let bulk_active = !self.bulk.is_empty() && !matches!(self.view, View::Reader(_));
        let keys = self.target_keys();
        if keys.is_empty() {
            return;
        }
        let mut pop3_skipped = false;
        let mut missing_folder = false;
        let op = self.next_op();
        for key in keys {
            if self.is_pop3(&key) {
                pop3_skipped = true;
                continue;
            }
            let dest = self.archive_folder_of(key.account);
            match dest {
                Some(dest) => self.start_move(key, dest, ActionKind::Archive, op),
                None => missing_folder = true,
            }
        }
        if pop3_skipped {
            self.toast(ToastKind::Warning, "POP3 does not support archive");
        }
        if missing_folder {
            self.toast(
                ToastKind::Warning,
                "No Archive folder found; set archive_folder in config",
            );
        }
        if bulk_active {
            self.bulk.clear();
        }
    }

    fn archive_folder_of(&self, account: AccountId) -> Option<String> {
        self.accounts.get(account).and_then(|a| {
            crate::mail::find_kind(&a.folders, FolderKind::Archive)
                .or_else(|| crate::mail::find_kind(&a.folders, FolderKind::All))
                .map(|f| f.raw_name.clone())
        })
    }

    fn move_current(&mut self) {
        let keys = self.target_keys();
        if keys.is_empty() {
            return;
        }
        if keys.iter().any(|key| self.is_pop3(key)) {
            self.toast(ToastKind::Warning, "POP3 does not support moving messages");
            return;
        }
        let first = &keys[0];
        if keys
            .iter()
            .any(|key| key.account != first.account || key.folder != first.folder)
        {
            self.toast(
                ToastKind::Warning,
                "Select messages from one folder to move them together",
            );
            return;
        }
        self.open_folder_palette(keys);
    }

    fn start_move(&mut self, key: MessageKey, dest: String, action: ActionKind, op: u64) {
        if key.folder == dest {
            return;
        }
        self.spawn_action(key, action, Vec::new(), Vec::new(), Some(dest), op);
    }

    fn start_delete_permanent(&mut self, key: MessageKey, op: u64) {
        self.spawn_action(key, ActionKind::Delete, Vec::new(), Vec::new(), None, op);
    }

    fn spawn_action(
        &mut self,
        key: MessageKey,
        action: ActionKind,
        add: Vec<Flag>,
        remove: Vec<Flag>,
        dest: Option<String>,
        op: u64,
    ) {
        if !self.pending.insert(key.clone()) {
            return;
        }
        let Some(runtime) = self.accounts.get(key.account) else {
            self.pending.remove(&key);
            return;
        };
        let mail = runtime.mail.clone();
        let tx = self.events_tx.clone();
        let event_key = key.clone();
        let event_dest = dest.clone();
        tokio::spawn(async move {
            let result = match action {
                ActionKind::Delete => {
                    if let Some(dest) = &dest {
                        mail.move_message(&key.folder, key.uid, dest).await
                    } else {
                        mail.delete_permanently(&key.folder, key.uid).await
                    }
                }
                ActionKind::Archive | ActionKind::Move => match &dest {
                    Some(dest) => mail.move_message(&key.folder, key.uid, dest).await,
                    None => Ok(()),
                },
                ActionKind::Flag => mail.set_flags(&key.folder, key.uid, &add, &remove).await,
                ActionKind::Read => mail.set_flags(&key.folder, key.uid, &add, &remove).await,
            }
            .map_err(|error| error.to_string());
            let _ = tx.send(AppEvent::ActionDone {
                key: event_key,
                action,
                dest: event_dest,
                op,
                result,
            });
        });
    }

    fn action_succeeded(
        &mut self,
        key: &MessageKey,
        action: ActionKind,
        dest: Option<&str>,
        op: u64,
    ) {
        match action {
            ActionKind::Read | ActionKind::Flag => {}
            ActionKind::Delete | ActionKind::Archive | ActionKind::Move => {
                let removed = self.visible.iter().find(|item| item.key == *key).cloned();
                let was_unread = removed
                    .as_ref()
                    .map(|item| !item.envelope.flags.seen)
                    .unwrap_or(false);
                let removed_index = self.visible.iter().position(|item| item.key == *key);
                if let (Some(item), Some(dest)) = (removed.as_ref(), dest) {
                    self.record_undo(
                        op,
                        crate::mail::UndoEntry {
                            key: key.clone(),
                            dest: dest.to_string(),
                            message_id: item.envelope.message_id.clone(),
                            subject: item.envelope.subject.clone(),
                            sender: item.envelope.sender(),
                        },
                    );
                }
                if was_unread {
                    self.adjust_unread(key.account, &key.folder, -1);
                }
                self.adjust_total(key.account, &key.folder, -1);
                if let Some(dest) = dest {
                    self.adjust_total(key.account, dest, 1);
                    if was_unread {
                        self.adjust_unread(key.account, dest, 1);
                    }
                }
                self.remove_message(key);
                // Keep the cursor near the removed row: next message, or the previous
                // one when the removed message was last. Never jump back to the top.
                if let Some(index) = removed_index {
                    if self.visible.is_empty() {
                        self.list.select(None);
                    } else {
                        self.list.select(Some(index.min(self.visible.len() - 1)));
                    }
                }
                self.toast(
                    ToastKind::Success,
                    match action {
                        ActionKind::Delete if dest.is_some() => "Moved to Trash",
                        ActionKind::Delete => "Message deleted",
                        ActionKind::Archive => "Archived",
                        _ => "Message moved",
                    },
                );
            }
        }
    }

    /// Start a fresh operation id, grouping every action of one user gesture.
    fn next_op(&mut self) -> u64 {
        self.next_op += 1;
        self.next_op
    }

    /// Attach a completed move to the batch opened for this operation.
    fn record_undo(&mut self, op: u64, entry: crate::mail::UndoEntry) {
        if let Some(batch) = self.undo.last_mut()
            && batch.id == op
        {
            batch.entries.push(entry);
            return;
        }
        self.undo.push(UndoBatch {
            id: op,
            entries: vec![entry],
        });
        if self.undo.len() > 10 {
            self.undo.remove(0);
        }
    }

    /// Move the messages of the last completed batch back where they came from.
    fn undo_last(&mut self) {
        let Some(batch) = self.undo.pop() else {
            self.toast(ToastKind::Info, "nothing to undo");
            return;
        };
        let mut grouped: HashMap<AccountId, Vec<crate::mail::UndoEntry>> = HashMap::new();
        for entry in batch.entries {
            grouped.entry(entry.key.account).or_default().push(entry);
        }
        let mut jobs: Vec<(
            AccountId,
            Arc<dyn crate::mail::MailAccount>,
            Vec<crate::mail::UndoEntry>,
        )> = Vec::new();
        for (account, entries) in grouped {
            if let Some(runtime) = self.accounts.get(account) {
                jobs.push((account, runtime.mail.clone(), entries));
            }
        }
        if jobs.is_empty() {
            self.toast(ToastKind::Warning, "nothing to undo");
            return;
        }
        accounts::spawn_undo(&self.events_tx, jobs, self.config.page_size);
        self.toast(ToastKind::Info, "undoing…");
    }

    fn remove_message(&mut self, key: &MessageKey) {
        if let Some(account) = self.accounts.get_mut(key.account) {
            account
                .inbox
                .retain(|envelope| envelope.uid != key.uid || key.folder != "INBOX");
        }
        if let Some(list) = self
            .folder_cache
            .get_mut(&(key.account, key.folder.clone()))
        {
            list.retain(|envelope| envelope.uid != key.uid);
        }
        self.bodies.remove(key);
        if let View::Reader(reader_key) = &self.view
            && reader_key == key
        {
            self.back_to_list();
        }
        if let Some(reader) = &self.reader
            && reader.key == *key
        {
            self.reader = None;
            self.view = View::List;
        }
        self.rebuild_unified();
        self.refresh_visible();
    }

    fn action_failed(&mut self, key: &MessageKey, action: ActionKind, error: String) {
        match action {
            ActionKind::Read => {
                let seen = self
                    .visible
                    .iter()
                    .find(|item| item.key == *key)
                    .map(|item| item.envelope.flags.seen)
                    .unwrap_or(false);
                self.mutate_envelope(key, |envelope| envelope.flags.seen = !seen);
                self.adjust_unread(key.account, &key.folder, if seen { 1 } else { -1 });
            }
            ActionKind::Flag => {
                let flagged = self
                    .visible
                    .iter()
                    .find(|item| item.key == *key)
                    .map(|item| item.envelope.flags.flagged)
                    .unwrap_or(false);
                self.mutate_envelope(key, |envelope| envelope.flags.flagged = !flagged);
            }
            _ => {}
        }
        self.refresh_visible();
        self.toast(ToastKind::Error, error);
    }

    fn start_compose_from_current(&mut self, kind: PendingComposeKind) {
        let Some(key) = self.selected_key() else {
            return;
        };
        if self.bodies.contains_key(&key) {
            self.build_compose_from_message(&key, kind);
        } else {
            self.pending_compose = Some((key.clone(), kind));
            if let Some(runtime) = self.accounts.get(key.account) {
                accounts::spawn_body(&self.events_tx, key, runtime.mail.clone());
            }
        }
    }

    fn finish_compose(&mut self, account: AccountId, identity_idx: usize, draft: ComposeDraft) {
        let signature = self
            .accounts
            .get(account)
            .and_then(|runtime| {
                Config::effective_identities(&runtime.cfg)
                    .get(identity_idx)
                    .cloned()
            })
            .and_then(|identity| identity.signature);
        let mut compose = ui::compose::ComposeState::new(account, identity_idx, draft, Vec::new());
        compose.signature = signature;
        self.compose = Some(compose);
    }

    fn build_compose_from_message(&mut self, key: &MessageKey, kind: PendingComposeKind) {
        let Some(message) = self.bodies.get(key).cloned() else {
            return;
        };
        let Some(runtime) = self.accounts.get(key.account) else {
            return;
        };
        let identities = Config::effective_identities(&runtime.cfg);
        let addresses: Vec<String> = message
            .envelope
            .reply_to
            .iter()
            .chain(message.envelope.to.iter())
            .chain(message.envelope.cc.iter())
            .map(|m| m.address.to_lowercase())
            .collect();
        let identity_idx = identities
            .iter()
            .position(|identity| addresses.contains(&identity.email.to_lowercase()))
            .unwrap_or_else(|| runtime.cfg.default_identity_index());
        let draft = match kind {
            PendingComposeKind::Reply => {
                crate::mail::mime::reply_draft(&message, &identities, false)
            }
            PendingComposeKind::ReplyAll => {
                crate::mail::mime::reply_draft(&message, &identities, true)
            }
            PendingComposeKind::Forward => crate::mail::mime::forward_draft(&message),
        };
        self.finish_compose(key.account, identity_idx, draft);
    }

    fn abort_compose(&mut self) {
        let Some(compose) = self.compose.as_ref() else {
            return;
        };
        if compose.sending {
            return;
        }
        if !compose.body_has_changes() {
            self.compose = None;
            return;
        }
        let Some(runtime) = self.accounts.get(compose.account) else {
            self.toast(ToastKind::Error, "cannot save draft: account unavailable");
            return;
        };
        if runtime.cfg.is_pop3() {
            self.toast(
                ToastKind::Warning,
                "POP3 does not support saving drafts; message kept",
            );
            return;
        }
        let folder = crate::mail::find_kind(&runtime.folders, FolderKind::Drafts)
            .map(|folder| folder.raw_name.clone())
            .or_else(|| runtime.cfg.drafts_folder.clone());
        let Some(folder) = folder else {
            self.toast(
                ToastKind::Warning,
                "No Drafts folder found; set drafts_folder in config",
            );
            return;
        };
        let identities = Config::effective_identities(&runtime.cfg);
        let Some(identity) = identities.get(compose.identity_idx).cloned() else {
            self.toast(ToastKind::Error, "no sender identity configured");
            return;
        };
        let draft = compose.draft_message(identity);
        let raw = match crate::mail::smtp::build_draft_message(&draft) {
            Ok(raw) => raw,
            Err(error) => {
                self.toast(ToastKind::Error, format!("cannot save draft: {error}"));
                return;
            }
        };
        let mail = runtime.mail.clone();
        let account = compose.account;
        self.compose = None;
        accounts::spawn_draft_append(&self.events_tx, account, mail, folder, raw);
        self.toast(ToastKind::Info, "saving draft…");
    }

    fn compose_new(&mut self) {
        let draft = self.initial_draft.take().unwrap_or_default();
        self.start_compose(draft);
    }

    fn start_compose(&mut self, draft: ComposeDraft) {
        if self.accounts.is_empty() {
            self.initial_draft = Some(draft);
            self.open_wizard();
            return;
        }
        let account = self
            .selected_key()
            .map(|key| key.account)
            .unwrap_or(0)
            .min(self.accounts.len() - 1);
        let identity = self
            .accounts
            .get(account)
            .map(|runtime| runtime.cfg.default_identity_index())
            .unwrap_or(0);
        self.finish_compose(account, identity, draft);
    }

    fn handle_compose_key(&mut self, key: KeyEvent) {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        if (ctrl && matches!(key.code, KeyCode::Char('q') | KeyCode::Char('c')))
            || matches!(key.code, KeyCode::Esc | KeyCode::Char('q'))
        {
            self.abort_compose();
            return;
        }
        let Some(compose) = self.compose.as_mut() else {
            return;
        };
        if compose.sending {
            return;
        }
        if ctrl && key.code == KeyCode::Char('s') {
            self.send_compose();
            return;
        }
        if !ctrl && key.code == KeyCode::Char('e') {
            self.pending_external_edit = true;
            return;
        }
        if !ctrl && key.code == KeyCode::Char('a') {
            self.overlay = Some(Overlay::AttachmentPath(
                crate::ui::attachment_prompt::AttachmentPathState::new(),
            ));
            return;
        }
        if !ctrl && key.code == KeyCode::Char('s') {
            let input = TextField::new(compose.subject.value.clone());
            self.overlay = Some(Overlay::Subject(crate::state::SubjectPrompt {
                input,
                error: None,
            }));
            return;
        }
        if !ctrl && let KeyCode::Char(kind @ ('t' | 'c' | 'b')) = key.code {
            let kind = match kind {
                't' => RecipientKind::To,
                'c' => RecipientKind::Cc,
                _ => RecipientKind::Bcc,
            };
            self.overlay = Some(Overlay::Recipient(crate::state::RecipientPrompt {
                kind,
                input: TextField::new(String::new()),
                error: None,
            }));
            return;
        }
        if !ctrl && key.code == KeyCode::Char('x') {
            match compose.selected_item() {
                Some(ComposeItem::Recipient(kind, index)) => compose.remove_recipient(kind, index),
                Some(ComposeItem::Attachment(index)) => compose.remove_attachment(index),
                None => {}
            }
            return;
        }
        if !ctrl && matches!(key.code, KeyCode::Char('j') | KeyCode::Down) {
            compose.move_selection(true);
            return;
        }
        if !ctrl && matches!(key.code, KeyCode::Char('k') | KeyCode::Up) {
            compose.move_selection(false);
            return;
        }
        if !ctrl && key.code == KeyCode::Char('i') {
            let identities = self
                .accounts
                .get(compose.account)
                .map(|account| Config::effective_identities(&account.cfg))
                .unwrap_or_default();
            let count = identities.len().max(1);
            compose.identity_idx = (compose.identity_idx + 1) % count;
            compose.signature = identities
                .get(compose.identity_idx)
                .and_then(|identity| identity.signature.clone());
        }
    }

    fn send_compose(&mut self) {
        let Some(compose) = self.compose.as_mut() else {
            return;
        };
        if compose.sending {
            return;
        }
        let account = compose.account;
        let identities = self
            .accounts
            .get(account)
            .map(|a| Config::effective_identities(&a.cfg))
            .unwrap_or_default();
        let Some(identity) = identities.get(compose.identity_idx).cloned() else {
            compose.error = Some("no sender identity configured".to_string());
            return;
        };
        let message = match compose.outgoing(identity) {
            Ok(message) => message,
            Err(error) => {
                compose.error = Some(error.clone());
                self.toast(ToastKind::Warning, error);
                return;
            }
        };
        compose.sending = true;
        compose.error = None;
        let cfg = self.accounts[account].cfg.clone();
        let password = if cfg.outgoing.password.is_some() {
            cfg.outgoing_password().to_string()
        } else {
            self.accounts[account].password.clone()
        };
        let tx = self.events_tx.clone();
        tokio::spawn(async move {
            match crate::mail::smtp::send(&cfg, &message, &password).await {
                Ok(raw) => {
                    let _ = tx.send(AppEvent::SendDone {
                        account,
                        raw: Some(raw),
                        result: Ok(()),
                    });
                }
                Err(error) => {
                    let _ = tx.send(AppEvent::SendDone {
                        account,
                        raw: None,
                        result: Err(error.to_string()),
                    });
                }
            }
        });
    }

    fn add_attachment_from_path(&mut self, raw: &str) -> Result<(), String> {
        let (path, size) = resolve_attachment(raw)?;
        let Some(compose) = self.compose.as_mut() else {
            return Err("no message being composed".to_string());
        };
        if compose.attachments.contains(&path) {
            return Ok(());
        }
        let total: u64 = compose
            .attachments
            .iter()
            .filter_map(|p| std::fs::metadata(p).ok())
            .map(|m| m.len())
            .sum();
        if total + size > crate::mail::smtp::MAX_ATTACHMENT_BYTES {
            return Err("attachments exceed 25 MiB in total".to_string());
        }
        compose.attachments.push(path);
        compose.selection = compose.recipient_rows().len() + compose.attachments.len() - 1;
        Ok(())
    }

    pub(crate) fn prepare_reader_images(&mut self, width: u16) {
        let App {
            reader,
            image_picker,
            ..
        } = self;
        if let (Some(reader), picker) = (reader.as_mut(), image_picker) {
            reader.prepare_images(picker, width);
        }
    }

    fn toggle_full_headers(&mut self) {
        let Some(reader) = self.reader.as_mut() else {
            return;
        };
        reader.show_full_headers = !reader.show_full_headers;
        let full = reader.show_full_headers;
        self.toast(
            ToastKind::Info,
            if full {
                "full headers on"
            } else {
                "headers hidden"
            },
        );
    }

    fn toggle_images(&mut self) {
        self.images_enabled = !self.images_enabled;
        if self.images_enabled {
            let width = self.size.width.saturating_sub(6);
            self.prepare_reader_images(width);
            self.toast(ToastKind::Info, "images on");
        } else {
            if let Some(reader) = self.reader.as_mut() {
                reader.clear_images();
            }
            self.toast(ToastKind::Info, "images off");
        }
    }

    fn unsubscribe_current(&mut self) {
        let Some(message) = self
            .reader
            .as_ref()
            .and_then(|reader| reader.message.as_ref())
        else {
            self.toast(ToastKind::Info, "message is still loading");
            return;
        };
        let Some(unsubscribe) = message.envelope.unsubscribe.clone() else {
            self.toast(ToastKind::Info, "this message has no unsubscribe link");
            return;
        };
        if let Some(url) = unsubscribe
            .http
            .iter()
            .find(|url| url.starts_with("https://"))
            .or_else(|| unsubscribe.http.first())
        {
            if unsubscribe.one_click && url.starts_with("https://") {
                let url = url.clone();
                let tx = self.events_tx.clone();
                self.toast(ToastKind::Info, "unsubscribing…");
                tokio::spawn(async move {
                    let result = reqwest::Client::builder()
                        .timeout(Duration::from_secs(15))
                        .build()
                        .map_err(|error| error.to_string());
                    let result = match result {
                        Ok(client) => client
                            .post(&url)
                            .header("Content-Type", "application/x-www-form-urlencoded")
                            .body("List-Unsubscribe=One-Click")
                            .send()
                            .await
                            .map_err(|error| error.to_string())
                            .and_then(|response| {
                                if response.status().is_success() {
                                    Ok(())
                                } else {
                                    Err(format!("unsubscribe returned {}", response.status()))
                                }
                            }),
                        Err(error) => Err(error),
                    };
                    let (kind, text) = match result {
                        Ok(()) => (ToastKind::Success, "unsubscribed".to_string()),
                        Err(error) => (ToastKind::Error, format!("unsubscribe failed: {error}")),
                    };
                    let _ = tx.send(AppEvent::ShowToast { kind, text });
                });
            } else {
                self.open_external_link(url.clone());
            }
            return;
        }
        if let Some(mailto) = unsubscribe.mailto.first() {
            self.open_mailto(mailto);
            return;
        }
        self.toast(ToastKind::Info, "no unsubscribe target");
    }

    fn open_link_picker(&mut self) {
        let Some(reader) = self.reader.as_ref() else {
            return;
        };
        if reader.links.is_empty() {
            self.toast(ToastKind::Info, "no links in this message");
            return;
        }
        self.overlay = Some(Overlay::LinkPicker(ui::link_picker::LinkPickerState::new(
            reader.links.clone(),
        )));
    }

    fn open_external_link(&mut self, url: String) {
        self.overlay = None;
        let lower = url.to_ascii_lowercase();
        if lower.starts_with("mailto:") {
            self.open_mailto(&url);
            return;
        }
        if !(lower.starts_with("http://") || lower.starts_with("https://")) {
            self.toast(
                ToastKind::Warning,
                format!("unsupported link scheme: {url}"),
            );
            return;
        }
        let configured = self
            .config
            .browser
            .as_deref()
            .map(str::trim)
            .filter(|command| !command.is_empty())
            .map(str::to_string);
        let opener = configured.clone().unwrap_or_else(|| "xdg-open".to_string());
        let mut command = match configured.as_deref() {
            Some(browser) => {
                let mut command = std::process::Command::new("sh");
                command
                    .arg("-c")
                    .arg(format!("{browser} \"$1\""))
                    .arg("bail-browser")
                    .arg(&url);
                command
            }
            None => {
                let mut command = std::process::Command::new("xdg-open");
                command.arg(&url);
                command
            }
        };
        let mut child = match command
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
        {
            Ok(child) => child,
            Err(error) => {
                self.toast(ToastKind::Error, format!("cannot run {opener}: {error}"));
                return;
            }
        };
        self.toast(ToastKind::Success, format!("opened link in browser: {url}"));
        let events = self.events_tx.clone();
        std::thread::spawn(move || {
            if let Ok(status) = child.wait()
                && !status.success()
            {
                let _ = events.send(AppEvent::ShowToast {
                    kind: ToastKind::Error,
                    text: format!("{opener} exited with {status}"),
                });
            }
        });
    }

    fn open_mailto(&mut self, url: &str) {
        let draft = parse_mailto(url);
        if self.accounts.is_empty() {
            self.open_wizard();
            return;
        }
        let account = self
            .reader
            .as_ref()
            .map(|reader| reader.key.account)
            .or_else(|| self.selected_key().map(|key| key.account))
            .unwrap_or(0)
            .min(self.accounts.len().saturating_sub(1));
        let identity = self
            .accounts
            .get(account)
            .map(|runtime| runtime.cfg.default_identity_index())
            .unwrap_or(0);
        self.finish_compose(account, identity, draft);
    }

    fn open_attachments(&mut self) {
        let Some(reader) = &self.reader else {
            return;
        };
        let key = reader.key.clone();
        let Some(message) = self.bodies.get(&key) else {
            self.toast(ToastKind::Info, "message is still loading");
            return;
        };
        if message.attachments.is_empty() {
            self.toast(ToastKind::Info, "no attachments");
            return;
        }
        if message.attachments.len() == 1 {
            self.save_attachment(&key, 0);
            return;
        }
        self.overlay = Some(Overlay::AttachmentPicker(AttachmentPickerState {
            key,
            names: message
                .attachments
                .iter()
                .map(|a| format!("{} ({}, {})", a.name, a.mime, a.size_label()))
                .collect(),
            selected: 0,
        }));
    }

    fn save_attachment(&mut self, key: &MessageKey, index: usize) {
        let Some(attachment) = self
            .bodies
            .get(key)
            .and_then(|message| message.attachments.get(index))
            .cloned()
        else {
            self.toast(ToastKind::Error, "attachment not available");
            return;
        };
        let dir = dirs::download_dir().unwrap_or_else(|| PathBuf::from("."));
        let name = crate::mail::sanitize_filename(&attachment.name);
        let path = unique_path(&dir, &name);
        match std::fs::write(&path, &attachment.data) {
            Ok(()) => self.toast(ToastKind::Success, format!("saved {}", path.display())),
            Err(error) => self.toast(
                ToastKind::Error,
                format!("cannot save {}: {error}", path.display()),
            ),
        }
    }
}

fn write_private(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

fn editor_command() -> (String, Vec<String>) {
    let raw = std::env::var("VISUAL")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .or_else(|| {
            std::env::var("EDITOR")
                .ok()
                .filter(|value| !value.trim().is_empty())
        })
        .unwrap_or_else(|| "vi".to_string());
    let mut parts = raw.split_whitespace();
    let program = parts.next().unwrap_or("vi").to_string();
    (program, parts.map(str::to_string).collect())
}

pub fn resolve_attachment(raw: &str) -> Result<(PathBuf, u64), String> {
    let expanded = if let Some(rest) = raw.strip_prefix("~/") {
        dirs::home_dir()
            .map(|home| home.join(rest))
            .unwrap_or_else(|| PathBuf::from(raw))
    } else {
        PathBuf::from(raw)
    };
    let path = expanded
        .canonicalize()
        .map_err(|error| format!("{}: {error}", expanded.display()))?;
    let metadata = std::fs::metadata(&path).map_err(|error| error.to_string())?;
    if !metadata.is_file() {
        return Err(format!("{} is not a regular file", path.display()));
    }
    if metadata.len() > crate::mail::smtp::MAX_ATTACHMENT_BYTES {
        return Err(format!("{} exceeds 25 MiB", path.display()));
    }
    Ok((path, metadata.len()))
}

fn unique_path(dir: &std::path::Path, name: &str) -> PathBuf {
    let candidate = dir.join(name);
    if !candidate.exists() {
        return candidate;
    }
    let path = std::path::Path::new(name);
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "attachment".to_string());
    let ext = path.extension().map(|e| e.to_string_lossy().to_string());
    for n in 1..10_000 {
        let file_name = match &ext {
            Some(ext) => format!("{stem} ({n}).{ext}"),
            None => format!("{stem} ({n})"),
        };
        let candidate = dir.join(file_name);
        if !candidate.exists() {
            return candidate;
        }
    }
    dir.join(name)
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            let high = (bytes[index + 1] as char).to_digit(16);
            let low = (bytes[index + 2] as char).to_digit(16);
            if let (Some(high), Some(low)) = (high, low) {
                out.push((high * 16 + low) as u8);
                index += 3;
                continue;
            }
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn push_mailto_addresses(target: &mut Vec<String>, value: &str) {
    for address in value.split(',') {
        let address = percent_decode(address.trim());
        if !address.is_empty() {
            target.push(address);
        }
    }
}

fn parse_mailto(url: &str) -> ComposeDraft {
    let mut draft = ComposeDraft::default();
    let Some(rest) = url.get("mailto:".len()..) else {
        return draft;
    };
    let (addresses, query) = rest.split_once('?').unwrap_or((rest, ""));
    push_mailto_addresses(&mut draft.to, addresses);
    for pair in query.split('&').filter(|pair| !pair.is_empty()) {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        let key = key.to_ascii_lowercase();
        let value = percent_decode(value);
        match key.as_str() {
            "to" => push_mailto_addresses(&mut draft.to, &value),
            "cc" => push_mailto_addresses(&mut draft.cc, &value),
            "subject" => draft.subject = value,
            "body" => draft.body = value,
            _ => {}
        }
    }
    draft
}

/// Group rows into conversations, honouring the set of expanded thread ids.
///
/// `items` is ordered newest first; the first row of a conversation is its root.
pub fn project_threads(
    items: &[EnvelopeRef],
    expanded: &HashSet<String>,
) -> (Vec<EnvelopeRef>, HashMap<MessageKey, ThreadInfo>) {
    fn thread_id(item: &EnvelopeRef) -> String {
        let id = item
            .envelope
            .references
            .first()
            .or(item.envelope.in_reply_to.as_ref())
            .or(item.envelope.message_id.as_ref())
            .map(|id| crate::mail::mime::normalize_message_id(id).to_lowercase());
        match id {
            Some(id) => format!("{}:{}", item.key.account, id),
            None => format!(
                "{}:uid:{}:{}",
                item.key.account, item.key.folder, item.key.uid
            ),
        }
    }

    let mut order: Vec<String> = Vec::new();
    let mut groups: HashMap<String, (EnvelopeRef, Vec<EnvelopeRef>)> = HashMap::new();
    for item in items {
        let id = thread_id(item);
        match groups.get_mut(&id) {
            Some((_, members)) => members.push(item.clone()),
            None => {
                order.push(id.clone());
                groups.insert(id, (item.clone(), Vec::new()));
            }
        }
    }

    let mut rows = Vec::with_capacity(items.len());
    let mut info = HashMap::new();
    for id in order {
        let Some((root, members)) = groups.remove(&id) else {
            continue;
        };
        let count = members.len() + 1;
        if count == 1 {
            rows.push(root);
            continue;
        }
        let is_expanded = expanded.contains(&id);
        info.insert(
            root.key.clone(),
            ThreadInfo {
                id: id.clone(),
                count,
                depth: 0,
                expanded: is_expanded,
            },
        );
        rows.push(root);
        if is_expanded {
            for member in members {
                info.insert(
                    member.key.clone(),
                    ThreadInfo {
                        id: id.clone(),
                        count,
                        depth: 1,
                        expanded: true,
                    },
                );
                rows.push(member);
            }
        }
    }
    (rows, info)
}

/// Sort unified rows newest first; undated messages go last.
pub fn sort_unified(items: &mut [EnvelopeRef]) {
    items.sort_by(|a, b| {
        b.envelope
            .sort_date()
            .cmp(&a.envelope.sort_date())
            .then_with(|| a.account_name.cmp(&b.account_name))
            .then_with(|| a.key.folder.cmp(&b.key.folder))
            .then_with(|| a.key.uid.cmp(&b.key.uid))
    });
}

impl std::fmt::Debug for ReaderState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReaderState")
            .field("key", &self.key)
            .field("loading", &self.loading)
            .field("scroll", &self.scroll)
            .field("links", &self.links.len())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mail::MessageKey;

    fn row(
        account_name: &str,
        uid: u32,
        date: Option<chrono::DateTime<chrono::Utc>>,
    ) -> EnvelopeRef {
        EnvelopeRef {
            key: MessageKey {
                account: 0,
                folder: "INBOX".to_string(),
                uid,
            },
            account_name: account_name.to_string(),
            envelope: Envelope {
                uid,
                date,
                ..Envelope::default()
            },
        }
    }

    #[test]
    fn unified_sort_is_newest_first_with_undated_last() {
        let date = |day: u32| {
            chrono::DateTime::parse_from_rfc3339(&format!("2024-01-{day:02}T00:00:00Z"))
                .unwrap()
                .with_timezone(&chrono::Utc)
        };
        let mut items = vec![
            row("B", 9, None),
            row("A", 1, Some(date(2))),
            row("A", 2, Some(date(4))),
            row("A", 3, Some(date(3))),
        ];
        sort_unified(&mut items);
        let uids: Vec<u32> = items.iter().map(|item| item.key.uid).collect();
        assert_eq!(uids, [2, 3, 1, 9]);
        assert_eq!(items[3].account_name, "B");
    }

    #[test]
    fn mailto_drafts_addresses_and_headers() {
        let draft = parse_mailto(
            "mailto:one@example.com,two@example.com?cc=cc%40example.com&subject=Hello%20there&body=Line%20one%0ALine%20two",
        );
        assert_eq!(
            draft.to,
            vec!["one@example.com".to_string(), "two@example.com".to_string()]
        );
        assert_eq!(draft.cc, vec!["cc@example.com".to_string()]);
        assert_eq!(draft.subject, "Hello there");
        assert_eq!(draft.body, "Line one\nLine two");
    }

    #[test]
    fn unique_attachment_paths_do_not_overwrite() {
        let dir = tempfile::tempdir().unwrap();
        let first = unique_path(dir.path(), "report.pdf");
        std::fs::write(&first, b"x").unwrap();
        let second = unique_path(dir.path(), "report.pdf");
        assert_eq!(second.file_name().unwrap(), "report (1).pdf");
    }

    fn thread_row(account: AccountId, uid: u32, id: &str, references: &[&str]) -> EnvelopeRef {
        EnvelopeRef {
            key: MessageKey {
                account,
                folder: "INBOX".to_string(),
                uid,
            },
            account_name: format!("Account {account}"),
            envelope: Envelope {
                uid,
                message_id: Some(id.to_string()),
                references: references.iter().map(|r| r.to_string()).collect(),
                ..Envelope::default()
            },
        }
    }

    #[test]
    fn project_threads_collapses_replies_into_the_first_row() {
        let items = vec![
            thread_row(0, 3, "<root@x>", &[]),
            thread_row(0, 2, "<two@x>", &["<root@x>"]),
            thread_row(0, 1, "<one@x>", &["<root@x>"]),
        ];
        let (rows, info) = project_threads(&items, &HashSet::new());
        assert_eq!(rows.len(), 1, "members are hidden while collapsed");
        assert_eq!(rows[0].key.uid, 3);
        let root = info.get(&rows[0].key).expect("root info");
        assert_eq!(root.count, 3);
        assert_eq!(root.depth, 0);
        assert!(!root.expanded);
        assert_eq!(info.len(), 1, "hidden members carry no row info");
    }

    #[test]
    fn project_threads_shows_expanded_members_in_order() {
        let items = vec![
            thread_row(0, 3, "<root@x>", &[]),
            thread_row(0, 2, "<two@x>", &["<root@x>"]),
            thread_row(0, 1, "<one@x>", &["<root@x>"]),
        ];
        let id = info_id(&items[0]);
        let (rows, info) = project_threads(&items, &HashSet::from([id]));
        let uids: Vec<u32> = rows.iter().map(|row| row.key.uid).collect();
        assert_eq!(uids, [3, 2, 1]);
        let depths: Vec<u8> = rows
            .iter()
            .map(|row| info.get(&row.key).expect("row info").depth)
            .collect();
        assert_eq!(depths, [0, 1, 1]);
        assert!(info.get(&rows[0].key).expect("root info").expanded);
    }

    #[test]
    fn project_threads_leaves_singletons_alone() {
        let items = vec![
            thread_row(0, 2, "<solo-two@x>", &[]),
            thread_row(0, 1, "<solo-one@x>", &[]),
        ];
        let (rows, info) = project_threads(&items, &HashSet::new());
        assert_eq!(rows.len(), 2);
        assert!(info.is_empty(), "single-message threads get no metadata");
    }

    #[test]
    fn project_threads_separates_accounts() {
        let items = vec![
            thread_row(0, 2, "<same@x>", &[]),
            thread_row(1, 2, "<same@x>", &[]),
        ];
        let (rows, info) = project_threads(&items, &HashSet::new());
        assert_eq!(
            rows.len(),
            2,
            "equal message ids in different accounts differ"
        );
        assert!(info.is_empty());
    }

    fn info_id(item: &EnvelopeRef) -> String {
        format!(
            "{}:{}",
            item.key.account,
            crate::mail::mime::normalize_message_id(
                item.envelope.message_id.as_deref().expect("message id")
            )
        )
    }
}
