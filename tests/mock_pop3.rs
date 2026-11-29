use std::sync::{Arc, Mutex};

use bail::config::{AccountConfig, IncomingConfig, IncomingProtocol, OutgoingConfig, Security};
use bail::mail::pop3::{Pop3Account, Pop3Client};
use bail::mail::{Flag, FolderKind, MailAccount};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

fn message(n: u32) -> String {
    format!(
        "From: Sender {n} <sender{n}@example.org>\r\nSubject: Subject {n}\r\nDate: Tue, 0{n} Jan 2024 03:04:05 +0000\r\nMessage-ID: <{n}@example.org>\r\n\r\nbody {n}\r\n"
    )
}

fn headers(n: u32) -> String {
    message(n)
        .split("\r\n\r\n")
        .next()
        .unwrap_or("")
        .to_string()
}

fn uidl_for(n: u32) -> String {
    format!("uidl-{n}")
}

#[derive(Default)]
struct State {
    commands: Vec<String>,
    deleted: Vec<u32>,
}

async fn handle(socket: TcpStream, state: Arc<Mutex<State>>) {
    let (read_half, mut writer) = socket.into_split();
    let mut reader = BufReader::new(read_half);
    let mut line = String::new();
    let _ = writer.write_all(b"+OK mock pop3 ready\r\n").await;
    loop {
        line.clear();
        match reader.read_line(&mut line).await {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        let command = line.trim_end_matches(['\r', '\n']).to_string();
        if command.is_empty() {
            continue;
        }
        state.lock().unwrap().commands.push(command.clone());
        let upper = command.to_uppercase();
        let mut out = String::new();
        if upper.starts_with("USER") || upper.starts_with("PASS") {
            out.push_str("+OK\r\n");
        } else if upper == "STAT" {
            out.push_str("+OK 3 300\r\n");
        } else if upper == "LIST" {
            out.push_str("+OK scan listing follows\r\n1 100\r\n2 100\r\n3 100\r\n.\r\n");
        } else if upper == "UIDL" {
            out.push_str("+OK unique-id listing follows\r\n");
            for n in 1..=3 {
                out.push_str(&format!("{n} {}\r\n", uidl_for(n)));
            }
            out.push_str(".\r\n");
        } else if upper.starts_with("TOP ") {
            let n = upper
                .split_whitespace()
                .nth(1)
                .and_then(|v| v.parse::<u32>().ok())
                .unwrap_or(0);
            if n >= 3 {
                out.push_str("-ERR TOP not supported for this message\r\n");
            } else {
                out.push_str("+OK top of message follows\r\n");
                for header in headers(n).split("\r\n") {
                    out.push_str(header);
                    out.push_str("\r\n");
                }
                out.push_str(".\r\n");
            }
        } else if upper.starts_with("RETR ") {
            let n = upper
                .split_whitespace()
                .nth(1)
                .and_then(|v| v.parse::<u32>().ok())
                .unwrap_or(0);
            out.push_str("+OK message follows\r\n");
            for line in message(n).split("\r\n") {
                out.push_str(line);
                out.push_str("\r\n");
            }
            out.push_str(".\r\n");
        } else if upper.starts_with("DELE ") {
            let n = upper
                .split_whitespace()
                .nth(1)
                .and_then(|v| v.parse::<u32>().ok())
                .unwrap_or(0);
            state.lock().unwrap().deleted.push(n);
            out.push_str("+OK marked for deletion\r\n");
        } else if upper == "QUIT" {
            out.push_str("+OK bye\r\n");
            let _ = writer.write_all(out.as_bytes()).await;
            break;
        } else {
            out.push_str("-ERR unsupported\r\n");
        }
        let _ = writer.write_all(out.as_bytes()).await;
    }
}

fn config(port: u16) -> AccountConfig {
    AccountConfig {
        name: "Pop".to_string(),
        email: "me@example.com".to_string(),
        password: "secret".to_string(),
        identities: Vec::new(),
        default_identity: 0,
        incoming: IncomingConfig {
            protocol: IncomingProtocol::Pop3,
            host: "127.0.0.1".to_string(),
            port,
            security: Security::None,
            username: "me".to_string(),
            password: None,
            ca_file: None,
        },
        outgoing: OutgoingConfig {
            host: "127.0.0.1".to_string(),
            port: 25,
            security: Security::None,
            username: "me".to_string(),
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
async fn pop3_account_roundtrip() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let state = Arc::new(Mutex::new(State::default()));
    let server_state = state.clone();
    tokio::spawn(async move {
        loop {
            let Ok((socket, _)) = listener.accept().await else {
                break;
            };
            let state = server_state.clone();
            tokio::spawn(async move { handle(socket, state).await });
        }
    });

    let cfg = config(port);
    let account = Pop3Account::new(0, cfg.incoming.clone(), "secret".to_string());

    let folders = account.list_folders().await.unwrap();
    assert_eq!(folders.len(), 1);
    assert_eq!(folders[0].kind, FolderKind::Inbox);
    assert_eq!(folders[0].total, 3);
    assert_eq!(folders[0].unread, 3);

    let envelopes = account.fetch_envelopes("INBOX", 200).await.unwrap();
    assert_eq!(envelopes.len(), 3);
    assert_eq!(envelopes[0].uid, 3, "newest message first");
    assert_eq!(envelopes[0].subject, "Subject 3");
    assert_eq!(envelopes[0].uidl.as_deref(), Some("uidl-3"));
    assert!(!envelopes[0].flags.seen);

    let message = account.fetch_message("INBOX", 3).await.unwrap();
    assert!(message.text.contains("body 3"), "{}", message.text);
    assert_eq!(message.envelope.uid, 3);

    account.delete_permanently("INBOX", 2).await.unwrap();

    assert!(
        account
            .set_flags("INBOX", 1, &[Flag::Seen], &[])
            .await
            .is_err()
    );
    assert!(account.move_message("INBOX", 1, "Trash").await.is_err());
    assert!(account.append("Sent", b"x").await.is_err());

    let snapshot = state.lock().unwrap();
    let joined = snapshot.commands.join("\n");
    assert!(joined.contains("TOP 3 0"), "{joined}");
    assert!(
        joined.contains("RETR 3"),
        "TOP fallback did not run: {joined}"
    );
    assert!(joined.contains("DELE 2"), "{joined}");
    assert!(!snapshot.deleted.contains(&1), "{:?}", snapshot.deleted);
}

#[tokio::test(flavor = "multi_thread")]
async fn pop3_wire_dot_stuffing_and_top_fallback() {
    let (client_side, server_side) = tokio::io::duplex(8192);
    let mut client = Pop3Client::new(client_side);
    let mut server = BufReader::new(server_side);

    async fn reply(server: &mut BufReader<tokio::io::DuplexStream>, data: &[u8]) {
        server.get_mut().write_all(data).await.unwrap();
    }
    async fn expect(server: &mut BufReader<tokio::io::DuplexStream>, expected: &str) {
        let mut line = String::new();
        assert!(server.read_line(&mut line).await.unwrap() > 0);
        assert_eq!(line.trim_end(), expected);
    }

    reply(&mut server, b"+OK ready\r\n").await;
    client.greeting().await.unwrap();
    reply(&mut server, b"+OK\r\n").await;
    client.user("me").await.unwrap();
    expect(&mut server, "USER me").await;
    reply(&mut server, b"+OK\r\n").await;
    client.pass("secret").await.unwrap();
    expect(&mut server, "PASS secret").await;
    reply(&mut server, b"-ERR bad credentials for hunter2\r\n").await;
    let error = client.pass("hunter2").await.unwrap_err().to_string();
    assert!(!error.contains("hunter2"), "password leaked: {error}");
    expect(&mut server, "PASS hunter2").await;

    reply(&mut server, b"+OK 2 20\r\n").await;
    assert_eq!(client.stat().await.unwrap(), (2, 20));
    expect(&mut server, "STAT").await;

    reply(&mut server, b"+OK\r\n1 10\r\n2 20\r\n.\r\n").await;
    assert_eq!(client.list().await.unwrap(), vec![(1, 10), (2, 20)]);
    expect(&mut server, "LIST").await;

    reply(&mut server, b"+OK\r\n1 uidl-a\r\n2 uidl-b\r\n.\r\n").await;
    assert_eq!(
        client.uidl().await.unwrap(),
        vec![(1, "uidl-a".to_string()), (2, "uidl-b".to_string())]
    );
    expect(&mut server, "UIDL").await;

    reply(&mut server, b"+OK\r\nHeader: one\r\n..dotted\r\n.\r\n").await;
    let raw = client.retr(1).await.unwrap();
    assert!(raw.contains("Header: one"), "{raw}");
    assert!(raw.contains("\n.dotted"), "dot stuffing not undone: {raw}");
    expect(&mut server, "RETR 1").await;

    reply(&mut server, b"-ERR TOP unsupported\r\n").await;
    reply(&mut server, b"+OK\r\nFull: body\r\n.\r\n").await;
    let raw = client.top(7).await.unwrap();
    assert!(raw.contains("Full: body"), "{raw}");
    expect(&mut server, "TOP 7 0").await;
    expect(&mut server, "RETR 7").await;

    reply(&mut server, b"-ERR no such message\r\n").await;
    let error = client.dele(9).await.unwrap_err().to_string();
    assert!(error.contains("no such message"), "{error}");
    expect(&mut server, "DELE 9").await;

    reply(&mut server, b"+OK bye\r\n").await;
    client.quit().await.unwrap();
    expect(&mut server, "QUIT").await;
}
