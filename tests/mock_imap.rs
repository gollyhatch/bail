use std::sync::{Arc, Mutex};
use std::time::Duration;

use bail::config::{AccountConfig, IncomingConfig, IncomingProtocol, OutgoingConfig, Security};
use bail::mail::imap::ImapAccount;
use bail::mail::{FolderKind, FolderOverrides, MailAccount};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

struct MailboxData {
    name: &'static str,
    attributes: &'static str,
    messages: u32,
    unseen: u32,
    messages_body: Vec<(u32, &'static str, bool, &'static str)>,
}

fn mailboxes() -> Vec<MailboxData> {
    vec![
        MailboxData {
            name: "INBOX",
            attributes: "",
            messages: 2,
            unseen: 1,
            messages_body: vec![
                (
                    1,
                    "First seeded subject",
                    true,
                    "From: Ann <ann@example.org>\r\nSubject: First seeded subject\r\nDate: Tue, 02 Jan 2024 03:04:05 +0000\r\nMessage-ID: <1@example.org>\r\n\r\nHello one\r\n",
                ),
                (
                    2,
                    "Second seeded subject",
                    false,
                    "From: Bob <bob@example.org>\r\nSubject: Second seeded subject\r\nDate: Wed, 03 Jan 2024 03:04:05 +0000\r\nMessage-ID: <2@example.org>\r\n\r\nHello body\r\n",
                ),
            ],
        },
        MailboxData {
            name: "Sent",
            attributes: "\\Sent",
            messages: 0,
            unseen: 0,
            messages_body: Vec::new(),
        },
        MailboxData {
            name: "Archive",
            attributes: "\\Archive",
            messages: 0,
            unseen: 0,
            messages_body: Vec::new(),
        },
        MailboxData {
            name: "Trash",
            attributes: "\\Trash",
            messages: 3,
            unseen: 1,
            messages_body: Vec::new(),
        },
    ]
}

fn find_message(uid: u32) -> Option<(&'static str, bool)> {
    mailboxes()
        .into_iter()
        .find(|m| m.name == "INBOX")
        .and_then(|m| {
            m.messages_body
                .into_iter()
                .find(|(id, _, _, _)| *id == uid)
                .map(|(_, _, seen, raw)| (raw, seen))
        })
}

async fn fetch_response(uid: u32, headers_only: bool) -> Vec<u8> {
    let Some((raw, seen)) = find_message(uid) else {
        return Vec::new();
    };
    let flags = if seen { "\\Seen" } else { "" };
    let section = if headers_only { "HEADER" } else { "" };
    let payload: &[u8] = if headers_only {
        raw.split("\r\n\r\n").next().unwrap_or(raw).as_bytes()
    } else {
        raw.as_bytes()
    };
    let mut out = Vec::new();
    out.extend_from_slice(
        format!(
            "* {uid} FETCH (UID {uid} FLAGS ({flags}) INTERNALDATE \"02-Jan-2024 03:04:05 +0000\" BODY[{section}] {{{}}}\r\n",
            payload.len()
        )
        .as_bytes(),
    );
    out.extend_from_slice(payload);
    out.extend_from_slice(b")\r\n");
    out
}

async fn serve(listener: TcpListener, commands: Arc<Mutex<Vec<String>>>, advertise_move: bool) {
    // The watcher keeps a dedicated IDLE connection while scanning on another.
    loop {
        let Ok((socket, _)) = listener.accept().await else {
            return;
        };
        let commands = commands.clone();
        tokio::spawn(async move {
            let _ = handle(socket, commands, advertise_move).await;
        });
    }
}

async fn handle(
    socket: TcpStream,
    commands: Arc<Mutex<Vec<String>>>,
    advertise_move: bool,
) -> std::io::Result<()> {
    let (read_half, mut writer) = socket.into_split();
    let mut reader = BufReader::new(read_half);
    let capabilities = if advertise_move {
        "IMAP4rev1 MOVE UIDPLUS IDLE"
    } else {
        "IMAP4rev1 UIDPLUS IDLE"
    };
    writer
        .write_all(format!("* OK [CAPABILITY {capabilities}] bail mock ready\r\n").as_bytes())
        .await?;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).await? == 0 {
            break;
        }
        let line = line.trim_end_matches(['\r', '\n']).to_string();
        if line.is_empty() {
            continue;
        }
        commands.lock().unwrap().push(line.clone());
        let (tag, rest) = line.split_once(' ').unwrap_or((line.as_str(), ""));
        let upper = rest.to_uppercase();
        let mut response: Vec<u8> = Vec::new();
        let mut status = "OK";
        if upper.starts_with("CAPABILITY") {
            response.extend_from_slice(format!("* CAPABILITY {capabilities}\r\n").as_bytes());
        } else if upper.starts_with("LOGIN") {
            // Authenticated.
        } else if upper.starts_with("LIST") {
            for mailbox in mailboxes() {
                let attrs = if mailbox.attributes.is_empty() {
                    "(\\HasNoChildren)".to_string()
                } else {
                    format!("(\\HasNoChildren {})", mailbox.attributes)
                };
                response.extend_from_slice(
                    format!("* LIST {} \"/\" \"{}\"\r\n", attrs, mailbox.name).as_bytes(),
                );
            }
        } else if upper.starts_with("STATUS") {
            if let Some(mailbox) = mailboxes()
                .iter()
                .find(|m| upper.contains(&m.name.to_uppercase()))
            {
                response.extend_from_slice(
                    format!(
                        "* STATUS \"{}\" (MESSAGES {} UNSEEN {})\r\n",
                        mailbox.name, mailbox.messages, mailbox.unseen
                    )
                    .as_bytes(),
                );
            } else {
                status = "NO";
            }
        } else if upper.starts_with("SELECT") {
            let exists = if upper.contains("TRASH") {
                3
            } else if upper.contains("INBOX") {
                2
            } else {
                0
            };
            response.extend_from_slice(
                format!(
                    "* {exists} EXISTS\r\n* 0 RECENT\r\n* FLAGS (\\Seen \\Answered \\Flagged \\Deleted \\Draft)\r\n* OK [UIDVALIDITY 1] UIDs valid\r\n* OK [UIDNEXT 3] Predicted next UID\r\n"
                )
                .as_bytes(),
            );
        } else if upper.starts_with("UID SEARCH") {
            response.extend_from_slice(b"* SEARCH 1 2\r\n");
        } else if upper.starts_with("FETCH") {
            let headers_only = upper.contains("BODY.PEEK[HEADER]");
            let exists = 2;
            let range = rest
                .split_whitespace()
                .skip_while(|token| !token.eq_ignore_ascii_case("FETCH"))
                .nth(1)
                .unwrap_or("1:*");
            let (start, end) = range
                .split_once(':')
                .map(|(start, end)| {
                    (
                        start.parse::<u32>().unwrap_or(1),
                        if end == "*" {
                            exists
                        } else {
                            end.parse::<u32>().unwrap_or(exists)
                        },
                    )
                })
                .unwrap_or((1, exists));
            for sequence in start..=end {
                response.extend_from_slice(&fetch_response(sequence, headers_only).await);
            }
        } else if upper.starts_with("UID FETCH") {
            let headers_only = upper.contains("BODY.PEEK[HEADER]");
            let uids: Vec<u32> = rest
                .split_whitespace()
                .skip_while(|token| !token.eq_ignore_ascii_case("FETCH"))
                .nth(1)
                .map(|set| {
                    set.split(',')
                        .filter_map(|part| part.parse::<u32>().ok())
                        .collect()
                })
                .unwrap_or_default();
            for uid in uids {
                response.extend_from_slice(&fetch_response(uid, headers_only).await);
            }
        } else if upper.starts_with("UID STORE") {
            let uid = rest
                .split_whitespace()
                .skip_while(|token| !token.eq_ignore_ascii_case("STORE"))
                .nth(1)
                .and_then(|value| value.parse::<u32>().ok())
                .unwrap_or(1);
            let flags = if upper.contains("\\DELETED") {
                "\\Deleted"
            } else if upper.contains("\\FLAGGED") {
                "\\Flagged"
            } else {
                "\\Seen"
            };
            response.extend_from_slice(
                format!("* {uid} FETCH (UID {uid} FLAGS ({flags}))\r\n").as_bytes(),
            );
        } else if upper.starts_with("UID MOVE") {
            response.extend_from_slice(b"* OK [COPYUID 1 1 2] moved\r\n");
        } else if upper.starts_with("UID COPY") {
            response.extend_from_slice(b"* OK [COPYUID 1 1 2] copied\r\n");
        } else if upper.starts_with("UID EXPUNGE") || upper.starts_with("EXPUNGE") {
            response.extend_from_slice(b"* 1 EXPUNGE\r\n");
        } else if upper.starts_with("APPEND") {
            let size = rest
                .rsplit_once('{')
                .and_then(|(_, tail)| tail.trim_end_matches('}').parse::<usize>().ok())
                .unwrap_or(0);
            writer.write_all(b"+ Ready for literal data\r\n").await?;
            let mut literal = vec![0u8; size];
            reader.read_exact(&mut literal).await?;
            let mut crlf = [0u8; 2];
            reader.read_exact(&mut crlf).await?;
        } else if upper.starts_with("IDLE") {
            writer.write_all(b"+ idling\r\n").await?;
            writer.flush().await?;
            tokio::time::sleep(Duration::from_millis(100)).await;
            writer.write_all(b"* 3 EXISTS\r\n").await?;
            writer.flush().await?;
            let mut done = String::new();
            let _ = reader.read_line(&mut done).await?;
            commands.lock().unwrap().push(done.trim_end().to_string());
        } else if upper.starts_with("LOGOUT") {
            response.extend_from_slice(b"* BYE logging out\r\n");
        }
        response.extend_from_slice(format!("{tag} {status} completed\r\n").as_bytes());
        writer.write_all(&response).await?;
        writer.flush().await?;
        if upper.starts_with("LOGOUT") {
            break;
        }
    }
    Ok(())
}

fn config() -> AccountConfig {
    AccountConfig {
        name: "Mock".to_string(),
        email: "me@example.com".to_string(),
        password: "secret".to_string(),
        identities: Vec::new(),
        default_identity: 0,
        incoming: IncomingConfig {
            protocol: IncomingProtocol::Imap,
            host: "127.0.0.1".to_string(),
            port: 0,
            security: Security::None,
            username: "me@example.com".to_string(),
            password: None,
            ca_file: None,
        },
        outgoing: OutgoingConfig {
            host: "127.0.0.1".to_string(),
            port: 0,
            security: Security::None,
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

#[tokio::test(flavor = "multi_thread")]
async fn imap_roundtrip_against_mock_server() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let commands = Arc::new(Mutex::new(Vec::new()));
    let server_commands = commands.clone();
    tokio::spawn(async move { serve(listener, server_commands, true).await });

    let mut account_cfg = config();
    account_cfg.incoming.port = port;
    let account = ImapAccount::new(
        0,
        account_cfg.incoming.clone(),
        "secret".to_string(),
        FolderOverrides::from_account(&account_cfg),
    );

    let folders = account.list_folders().await.unwrap();
    let by_name: Vec<(&str, FolderKind, u32, u32)> = folders
        .iter()
        .map(|f| (f.raw_name.as_str(), f.kind, f.unread, f.total))
        .collect();
    assert!(
        by_name.contains(&("INBOX", FolderKind::Inbox, 1, 2)),
        "{by_name:?}"
    );
    assert!(by_name.contains(&("Trash", FolderKind::Trash, 1, 3)));
    assert!(by_name.contains(&("Sent", FolderKind::Sent, 0, 0)));
    assert!(by_name.contains(&("Archive", FolderKind::Archive, 0, 0)));
    assert_eq!(folders[0].kind, FolderKind::Inbox, "sorted inbox first");

    let envelopes = account.fetch_envelopes("INBOX", 200).await.unwrap();
    assert_eq!(envelopes.len(), 2);
    assert_eq!(envelopes[0].uid, 1);
    assert!(envelopes[0].flags.seen);
    assert!(!envelopes[1].flags.seen);
    assert_eq!(envelopes[1].subject, "Second seeded subject");
    assert_eq!(envelopes[1].from[0].address, "bob@example.org");

    let message = account.fetch_message("INBOX", 2).await.unwrap();
    assert_eq!(message.envelope.uid, 2);
    assert!(message.text.contains("Hello body"), "{}", message.text);
    assert!(message.headers.iter().any(|(name, _)| name == "Subject"));

    account
        .set_flags("INBOX", 2, &[bail::mail::Flag::Flagged], &[])
        .await
        .unwrap();
    account.move_message("INBOX", 2, "Trash").await.unwrap();
    account.move_message("INBOX", 1, "Archive").await.unwrap();
    account.delete_permanently("Trash", 2).await.unwrap();
    account
        .append("Sent", b"Subject: sent\r\n\r\nbody")
        .await
        .unwrap();
    account.logout().await;

    let seen = commands.lock().unwrap().clone();
    let joined = seen.join("\n");
    assert!(joined.contains("LOGIN"), "{joined}");
    assert!(joined.contains("UID MOVE 2 \"Trash\""), "{joined}");
    assert!(
        joined.contains("UID STORE 2 +FLAGS.SILENT (\\Flagged)"),
        "{joined}"
    );
    assert!(
        joined.contains("UID STORE 2 +FLAGS.SILENT (\\Deleted)"),
        "{joined}"
    );
    assert!(joined.contains("UID EXPUNGE 2"), "{joined}");
    assert!(joined.contains("APPEND \"Sent\""), "{joined}");
    assert!(joined.contains("(\\Seen)"), "{joined}");
}

#[tokio::test(flavor = "multi_thread")]
async fn imap_falls_back_to_copy_and_expunge_without_move() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let commands = Arc::new(Mutex::new(Vec::new()));
    let server_commands = commands.clone();
    tokio::spawn(async move { serve(listener, server_commands, false).await });

    let mut account_cfg = config();
    account_cfg.incoming.port = port;
    let account = ImapAccount::new(
        0,
        account_cfg.incoming.clone(),
        "secret".to_string(),
        FolderOverrides::from_account(&account_cfg),
    );
    account.move_message("INBOX", 1, "Archive").await.unwrap();
    account.logout().await;

    let joined = commands.lock().unwrap().join("\n");
    assert!(joined.contains("UID COPY 1 \"Archive\""), "{joined}");
    assert!(joined.contains("+FLAGS.SILENT (\\Deleted)"), "{joined}");
    assert!(joined.contains("UID EXPUNGE 1"), "{joined}");
    assert!(!joined.contains("UID MOVE"), "{joined}");
}

#[tokio::test(flavor = "multi_thread")]
async fn imap_idle_reports_mailbox_activity() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let commands = Arc::new(Mutex::new(Vec::new()));
    let server_commands = commands.clone();
    tokio::spawn(async move { serve(listener, server_commands, true).await });

    let mut account_cfg = config();
    account_cfg.incoming.port = port;
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    bail::accounts::spawn_idle(
        &tx,
        0,
        account_cfg.incoming.clone(),
        "secret".to_string(),
        Arc::new(std::sync::atomic::AtomicU64::new(1)),
        1,
    );
    let account = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match rx.recv().await {
                Some(bail::app::AppEvent::IdleRefresh { .. }) => continue,
                Some(bail::app::AppEvent::IdleActivity { account }) => break account,
                other => panic!("unexpected event: {other:?}"),
            }
        }
    })
    .await
    .expect("idle activity timed out");
    assert_eq!(account, 0);

    for _ in 0..50 {
        if commands
            .lock()
            .unwrap()
            .iter()
            .any(|command| command == "DONE")
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let seen = commands.lock().unwrap().join("\n");
    assert!(seen.contains("IDLE"), "{seen}");
    assert!(seen.contains("DONE"), "{seen}");
}

#[derive(Default)]
struct RecordingNotifier {
    notified: Mutex<Vec<String>>,
}

#[async_trait::async_trait]
impl bail::watch::Notifier for RecordingNotifier {
    async fn notify(
        &self,
        account: &AccountConfig,
        envelope: &bail::mail::Envelope,
    ) -> Result<(), String> {
        self.notified
            .lock()
            .unwrap()
            .push(format!("{}: {}", account.name, envelope.subject));
        Ok(())
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn watch_rescans_inbox_after_idle_activity() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let commands = Arc::new(Mutex::new(Vec::new()));
    tokio::spawn(serve(listener, commands.clone(), true));

    let mut account_cfg = config();
    account_cfg.incoming.port = port;

    // Both seeded messages are already reported, so the initial scan stays quiet.
    let cache = tokio::sync::Mutex::new(bail::watch::SeenCache::default());
    {
        let mut seen = cache.lock().await;
        for uid in [1, 2] {
            seen.seen.insert(bail::watch::mail_key(
                &account_cfg,
                &bail::mail::Envelope {
                    uid,
                    ..Default::default()
                },
            ));
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let cache_path = dir.path().join("check-seen.toml");
    let notifier = Arc::new(RecordingNotifier::default());
    let worker_notifier = notifier.clone();
    let mail = bail::accounts::build_mail(0, &account_cfg, "secret");
    let worker = tokio::spawn(async move {
        bail::watch::watch_account(
            &account_cfg,
            "secret",
            mail,
            50,
            &cache,
            &cache_path,
            worker_notifier.as_ref(),
        )
        .await
    });

    // The mock server sends "* 3 EXISTS" from IDLE, which must trigger a rescan.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let fetches = commands
            .lock()
            .unwrap()
            .iter()
            .filter(|command| command.contains("FETCH") && command.contains("UID"))
            .count();
        if fetches >= 2 {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "watcher did not rescan after IDLE activity: {:?}",
            commands.lock().unwrap()
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    worker.abort();
    assert!(
        notifier.notified.lock().unwrap().is_empty(),
        "cached messages are not reported again"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn imap_search_returns_newest_first() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let commands = Arc::new(Mutex::new(Vec::new()));
    tokio::spawn(serve(listener, commands.clone(), true));

    let mut account_cfg = config();
    account_cfg.incoming.port = port;
    let account = ImapAccount::new(
        0,
        account_cfg.incoming.clone(),
        "secret".to_string(),
        FolderOverrides::from_account(&account_cfg),
    );
    let hits = account.search("INBOX", "seeded", 10).await.unwrap();
    let uids: Vec<u32> = hits.iter().map(|envelope| envelope.uid).collect();
    assert_eq!(uids, [2, 1], "newest match first");
    assert!(hits[0].subject.contains("Second seeded subject"));
    account.logout().await;

    let joined = commands.lock().unwrap().join("\n");
    assert!(joined.contains("UID SEARCH TEXT \"seeded\""), "{joined}");
}

#[tokio::test(flavor = "multi_thread")]
async fn undo_moves_message_back() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let commands = Arc::new(Mutex::new(Vec::new()));
    tokio::spawn(serve(listener, commands.clone(), true));

    let mut account_cfg = config();
    account_cfg.incoming.port = port;
    let mail = bail::accounts::build_mail(0, &account_cfg, "secret");
    let entry = bail::mail::UndoEntry {
        key: bail::mail::MessageKey {
            account: 0,
            folder: "INBOX".to_string(),
            uid: 2,
        },
        dest: "Trash".to_string(),
        message_id: Some("<2@example.org>".to_string()),
        subject: "Second seeded subject".to_string(),
        sender: "Bob".to_string(),
    };
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    bail::accounts::spawn_undo(&tx, vec![(0, mail.clone(), vec![entry])], 200);
    let event = tokio::time::timeout(Duration::from_secs(5), rx.recv())
        .await
        .expect("undo timed out")
        .expect("event channel closed");
    match event {
        bail::app::AppEvent::UndoDone { restored, errors } => {
            assert!(errors.is_empty(), "{errors:?}");
            assert_eq!(restored.len(), 1);
            assert_eq!(restored[0].folder, "INBOX");
        }
        other => panic!("unexpected event: {other:?}"),
    }
    let joined = commands.lock().unwrap().join("\n");
    assert!(joined.contains("UID MOVE 2 \"INBOX\""), "{joined}");
}

#[tokio::test(flavor = "multi_thread")]
async fn check_uses_password_command() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(serve(listener, Arc::new(Mutex::new(Vec::new())), true));

    let dir = tempfile::tempdir().unwrap();
    let config_path = dir.path().join("bail.toml");
    std::fs::write(
        &config_path,
        format!(
            r#"
[[accounts]]
name = "Mock"
email = "me@example.com"
password_command = "printf secret"

[accounts.incoming]
protocol = "imap"
host = "127.0.0.1"
port = {port}
security = "none"
username = "me@example.com"

[accounts.outgoing]
host = "127.0.0.1"
port = 1
security = "none"
username = "me@example.com"
"#
        ),
    )
    .unwrap();

    let output = std::process::Command::new(env!("CARGO_BIN_EXE_bail"))
        .arg("--config")
        .arg(&config_path)
        .arg("check")
        .env("XDG_CACHE_HOME", dir.path().join("cache"))
        .env("XDG_STATE_HOME", dir.path().join("state"))
        .env("BAIL_NO_NOTIFY", "1")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert!(
        stdout.contains("New mail: Second seeded subject"),
        "{stdout}"
    );
    let cache = std::fs::read_to_string(
        dir.path()
            .join("cache")
            .join("bail")
            .join("check-seen.toml"),
    )
    .expect("the run writes a TOML cache");
    assert!(cache.contains("seen = ["), "{cache}");
}

#[tokio::test(flavor = "multi_thread")]
async fn watch_command_notifies_about_new_mail() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(serve(listener, Arc::new(Mutex::new(Vec::new())), true));

    let dir = tempfile::tempdir().unwrap();
    let config_path = dir.path().join("bail.toml");
    std::fs::write(
        &config_path,
        format!(
            r#"
[[accounts]]
name = "Mock"
email = "me@example.com"
password = "secret"

[accounts.incoming]
protocol = "imap"
host = "127.0.0.1"
port = {port}
security = "none"
username = "me@example.com"

[accounts.outgoing]
host = "127.0.0.1"
port = 1
security = "none"
username = "me@example.com"
"#
        ),
    )
    .unwrap();

    let exe = env!("CARGO_BIN_EXE_bail");
    let mut child = std::process::Command::new(exe)
        .arg("--config")
        .arg(&config_path)
        .arg("watch")
        .env("XDG_CACHE_HOME", dir.path().join("cache"))
        .env("XDG_STATE_HOME", dir.path().join("state"))
        .env("BAIL_NO_NOTIFY", "1")
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();

    let stdout = child.stdout.take().unwrap();
    let collected = Arc::new(Mutex::new(String::new()));
    let sink = collected.clone();
    let reader = std::thread::spawn(move || {
        use std::io::BufRead;
        let mut reader = std::io::BufReader::new(stdout);
        let mut line = String::new();
        while matches!(reader.read_line(&mut line), Ok(size) if size > 0) {
            sink.lock().unwrap().push_str(&line);
            line.clear();
        }
    });

    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    let both_reported = |text: &str| {
        text.contains("New mail: First seeded subject")
            && text.contains("New mail: Second seeded subject")
    };
    while !both_reported(&collected.lock().unwrap()) {
        assert!(
            std::time::Instant::now() < deadline,
            "watch did not report the seeded mail: {}",
            collected.lock().unwrap()
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(
        matches!(child.try_wait(), Ok(None)),
        "watch keeps running after the initial scan"
    );
    child.kill().unwrap();
    child.wait().unwrap();
    reader.join().unwrap();
}
