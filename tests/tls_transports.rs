use std::path::PathBuf;
use std::time::Duration;

use bail::config::Identity;
use bail::config::{AccountConfig, IncomingConfig, IncomingProtocol, OutgoingConfig, Security};
use bail::mail::OutgoingMessage;
use bail::mail::discovery::{test_incoming, test_outgoing};
use rcgen::{CertifiedKey, generate_simple_self_signed};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
use tokio_native_tls::TlsAcceptor;

struct Cert {
    _dir: tempfile::TempDir,
    ca_file: PathBuf,
    acceptor: TlsAcceptor,
}

fn certificate() -> Cert {
    let CertifiedKey { cert, signing_key } =
        generate_simple_self_signed(vec!["localhost".to_string()]).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let ca_file = dir.path().join("ca.pem");
    std::fs::write(&ca_file, cert.pem()).unwrap();
    let identity = native_tls::Identity::from_pkcs8(
        cert.pem().as_bytes(),
        signing_key.serialize_pem().as_bytes(),
    )
    .unwrap();
    let acceptor = TlsAcceptor::from(native_tls::TlsAcceptor::new(identity).unwrap());
    Cert {
        _dir: dir,
        ca_file,
        acceptor,
    }
}

async fn imap_loop<S>(stream: S) -> std::io::Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let mut reader = BufReader::new(stream);
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).await? == 0 {
            break;
        }
        let line = line.trim_end().to_string();
        if line.is_empty() {
            continue;
        }
        let (tag, rest) = line.split_once(' ').unwrap_or((line.as_str(), ""));
        let upper = rest.to_uppercase();
        let mut response = String::new();
        if upper.starts_with("CAPABILITY") {
            response.push_str("* CAPABILITY IMAP4rev1\r\n");
        } else if upper.starts_with("LIST") {
            response.push_str("* LIST (\\HasNoChildren) \"/\" \"INBOX\"\r\n");
        } else if upper.starts_with("LOGOUT") {
            response.push_str("* BYE bye\r\n");
        }
        response.push_str(&format!("{tag} OK done\r\n"));
        reader.get_mut().write_all(response.as_bytes()).await?;
        if upper.starts_with("LOGOUT") {
            break;
        }
    }
    Ok(())
}

async fn imap_ssl(listener: TcpListener, acceptor: TlsAcceptor) {
    let (socket, _) = listener.accept().await.unwrap();
    let tls = acceptor.accept(socket).await.unwrap();
    let mut reader = BufReader::new(tls);
    reader
        .get_mut()
        .write_all(b"* OK mock IMAP TLS ready\r\n")
        .await
        .unwrap();
    let _ = imap_loop(reader.into_inner()).await;
}

async fn imap_starttls(listener: TcpListener, acceptor: TlsAcceptor) {
    let (socket, _) = listener.accept().await.unwrap();
    let mut reader = BufReader::new(socket);
    reader
        .get_mut()
        .write_all(b"* OK mock IMAP ready for STARTTLS\r\n")
        .await
        .unwrap();
    let mut line = String::new();
    reader.read_line(&mut line).await.unwrap();
    assert!(line.to_uppercase().contains("STARTTLS"), "{line}");
    let tag = line.split_once(' ').map(|(tag, _)| tag).unwrap_or("a1");
    reader
        .get_mut()
        .write_all(format!("{tag} OK begin TLS\r\n").as_bytes())
        .await
        .unwrap();
    let tcp = reader.into_inner();
    let tls = acceptor.accept(tcp).await.unwrap();
    let _ = imap_loop(tls).await;
}

async fn pop3_loop<S>(stream: S, send_greeting: bool) -> std::io::Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let mut reader = BufReader::new(stream);
    if send_greeting {
        reader
            .get_mut()
            .write_all(b"+OK mock POP3 ready\r\n")
            .await?;
    }
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).await? == 0 {
            break;
        }
        let upper = line.trim_end().to_uppercase();
        let response = if upper.starts_with("USER") || upper.starts_with("PASS") {
            "+OK\r\n"
        } else if upper == "STAT" {
            "+OK 1 10\r\n"
        } else if upper == "QUIT" {
            "+OK bye\r\n"
        } else {
            "-ERR unsupported\r\n"
        };
        reader.get_mut().write_all(response.as_bytes()).await?;
        if upper == "QUIT" {
            break;
        }
    }
    Ok(())
}

async fn pop3_ssl(listener: TcpListener, acceptor: TlsAcceptor) {
    let (socket, _) = listener.accept().await.unwrap();
    let tls = acceptor.accept(socket).await.unwrap();
    let _ = pop3_loop(tls, true).await;
}

async fn pop3_stls(listener: TcpListener, acceptor: TlsAcceptor) {
    let (socket, _) = listener.accept().await.unwrap();
    let mut reader = BufReader::new(socket);
    reader
        .get_mut()
        .write_all(b"+OK mock POP3 ready for STLS\r\n")
        .await
        .unwrap();
    let mut line = String::new();
    reader.read_line(&mut line).await.unwrap();
    assert!(line.to_uppercase().starts_with("STLS"), "{line}");
    reader
        .get_mut()
        .write_all(b"+OK begin TLS\r\n")
        .await
        .unwrap();
    let tcp = reader.into_inner();
    let tls = acceptor.accept(tcp).await.unwrap();
    let _ = pop3_loop(tls, false).await;
}

async fn smtp_commands<S>(
    mut reader: BufReader<S>,
    offer_starttls: bool,
) -> std::io::Result<Option<S>>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let mut in_data = false;
    let mut login_stage = 0u8;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).await? == 0 {
            return Ok(None);
        }
        if in_data {
            if line == ".\r\n" || line == ".\n" {
                in_data = false;
                reader.get_mut().write_all(b"250 queued\r\n").await?;
            }
            continue;
        }
        if login_stage == 1 {
            login_stage = 2;
            reader.get_mut().write_all(b"334 UGFzc3dvcmQ6\r\n").await?;
            continue;
        }
        if login_stage == 2 {
            login_stage = 0;
            reader
                .get_mut()
                .write_all(b"235 2.7.0 authenticated\r\n")
                .await?;
            continue;
        }
        let upper = line.trim_end().to_uppercase();
        if upper == "STARTTLS" {
            reader.get_mut().write_all(b"220 go ahead\r\n").await?;
            return Ok(Some(reader.into_inner()));
        }
        let response: String = if upper.starts_with("EHLO") {
            if offer_starttls {
                "250-localhost\r\n250-STARTTLS\r\n250 AUTH PLAIN LOGIN\r\n".to_string()
            } else {
                "250-localhost\r\n250 AUTH PLAIN LOGIN\r\n".to_string()
            }
        } else if upper.starts_with("AUTH PLAIN") {
            "235 2.7.0 authenticated\r\n".to_string()
        } else if upper.starts_with("AUTH LOGIN") {
            login_stage = 1;
            "334 VXNlcm5hbWU6\r\n".to_string()
        } else if upper.starts_with("MAIL FROM")
            || upper.starts_with("RCPT TO")
            || upper == "NOOP"
            || upper == "RSET"
        {
            "250 ok\r\n".to_string()
        } else if upper == "DATA" {
            in_data = true;
            "354 send data\r\n".to_string()
        } else if upper == "QUIT" {
            "221 bye\r\n".to_string()
        } else {
            "250 ok\r\n".to_string()
        };
        reader.get_mut().write_all(response.as_bytes()).await?;
        if upper == "QUIT" {
            return Ok(None);
        }
    }
}

async fn smtp_session<S>(
    stream: S,
    greeting: bool,
    starttls: Option<TlsAcceptor>,
) -> std::io::Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let mut reader = BufReader::new(stream);
    if greeting {
        reader.get_mut().write_all(b"220 mock ESMTP\r\n").await?;
    }
    if let Some(tcp) = smtp_commands(reader, starttls.is_some()).await? {
        let acceptor = starttls.expect("STARTTLS requested but not offered");
        let tls = acceptor.accept(tcp).await.map_err(std::io::Error::other)?;
        let _ = smtp_commands(BufReader::new(tls), false).await?;
    }
    Ok(())
}

async fn smtp_ssl(listener: TcpListener, acceptor: TlsAcceptor) {
    let (socket, _) = listener.accept().await.unwrap();
    let tls = acceptor.accept(socket).await.unwrap();
    let _ = smtp_session(tls, true, None).await;
}

async fn smtp_starttls(listener: TcpListener, acceptor: TlsAcceptor) {
    let (socket, _) = listener.accept().await.unwrap();
    let _ = smtp_session(socket, true, Some(acceptor)).await;
}

fn incoming(port: u16, security: Security, ca_file: Option<PathBuf>) -> IncomingConfig {
    IncomingConfig {
        protocol: IncomingProtocol::Imap,
        host: "localhost".to_string(),
        port,
        security,
        username: "me@example.com".to_string(),
        password: None,
        ca_file,
    }
}

fn outgoing(port: u16, security: Security, ca_file: Option<PathBuf>) -> OutgoingConfig {
    OutgoingConfig {
        host: "localhost".to_string(),
        port,
        security,
        username: "me@example.com".to_string(),
        password: None,
        ca_file,
    }
}

async fn bind() -> (TcpListener, u16) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    (listener, port)
}

async fn with_timeout<F, T>(future: F) -> T
where
    F: std::future::Future<Output = T>,
{
    tokio::time::timeout(Duration::from_secs(20), future)
        .await
        .expect("timed out")
}

#[tokio::test(flavor = "multi_thread")]
async fn imap_ssl_and_starttls_verify_ca() {
    let cert = certificate();

    let (listener, port) = bind().await;
    let acceptor = cert.acceptor.clone();
    tokio::spawn(async move { imap_ssl(listener, acceptor).await });
    let cfg = incoming(port, Security::Ssl, Some(cert.ca_file.clone()));
    with_timeout(test_incoming(&cfg, "secret"))
        .await
        .expect("imap ssl should connect");

    let (listener, port) = bind().await;
    let acceptor = cert.acceptor.clone();
    tokio::spawn(async move { imap_starttls(listener, acceptor).await });
    let cfg = incoming(port, Security::Starttls, Some(cert.ca_file.clone()));
    with_timeout(test_incoming(&cfg, "secret"))
        .await
        .expect("imap starttls should connect");

    let (listener, port) = bind().await;
    let acceptor = cert.acceptor.clone();
    tokio::spawn(async move { imap_ssl(listener, acceptor).await });
    let cfg = incoming(port, Security::Ssl, None);
    let result = with_timeout(test_incoming(&cfg, "secret")).await;
    assert!(
        result.is_err(),
        "certificate verification must fail without ca_file"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn pop3_ssl_and_stls_verify_ca() {
    let cert = certificate();

    let (listener, port) = bind().await;
    let acceptor = cert.acceptor.clone();
    tokio::spawn(async move { pop3_ssl(listener, acceptor).await });
    let mut cfg = incoming(port, Security::Ssl, Some(cert.ca_file.clone()));
    cfg.protocol = IncomingProtocol::Pop3;
    with_timeout(test_incoming(&cfg, "secret"))
        .await
        .expect("pop3 ssl should connect");

    let (listener, port) = bind().await;
    let acceptor = cert.acceptor.clone();
    tokio::spawn(async move { pop3_stls(listener, acceptor).await });
    let mut cfg = incoming(port, Security::Starttls, Some(cert.ca_file.clone()));
    cfg.protocol = IncomingProtocol::Pop3;
    with_timeout(test_incoming(&cfg, "secret"))
        .await
        .expect("pop3 stls should connect");

    let (listener, port) = bind().await;
    let acceptor = cert.acceptor.clone();
    tokio::spawn(async move { pop3_ssl(listener, acceptor).await });
    let mut cfg = incoming(port, Security::Ssl, None);
    cfg.protocol = IncomingProtocol::Pop3;
    assert!(with_timeout(test_incoming(&cfg, "secret")).await.is_err());
}

fn message() -> OutgoingMessage {
    OutgoingMessage {
        identity: Identity {
            name: "Me".to_string(),
            email: "me@example.com".to_string(),
            signature: None,
        },
        to: vec!["you@example.org".to_string()],
        cc: Vec::new(),
        bcc: Vec::new(),
        subject: "TLS smoke".to_string(),
        body: "hello over tls".to_string(),
        attachments: Vec::new(),
        in_reply_to: Vec::new(),
        references: Vec::new(),
    }
}

fn account(out: OutgoingConfig) -> AccountConfig {
    AccountConfig {
        name: "TLS".to_string(),
        email: "me@example.com".to_string(),
        password: "secret".to_string(),
        identities: Vec::new(),
        default_identity: 0,
        incoming: incoming(1, Security::None, None),
        outgoing: out,
        trash_folder: None,
        archive_folder: None,
        sent_folder: None,
        drafts_folder: None,
        password_command: None,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn smtp_ssl_and_starttls_send_with_auth() {
    let cert = certificate();

    let (listener, port) = bind().await;
    let acceptor = cert.acceptor.clone();
    tokio::spawn(async move { smtp_ssl(listener, acceptor).await });
    let out = outgoing(port, Security::Ssl, Some(cert.ca_file.clone()));
    let cfg = account(out.clone());
    with_timeout(bail::mail::smtp::send(&cfg, &message(), "secret"))
        .await
        .expect("smtp ssl send");

    let (listener, port) = bind().await;
    let acceptor = cert.acceptor.clone();
    tokio::spawn(async move { smtp_ssl(listener, acceptor).await });
    let out = outgoing(port, Security::Ssl, Some(cert.ca_file.clone()));
    with_timeout(test_outgoing(&out, "secret"))
        .await
        .expect("smtp ssl test");

    let (listener, port) = bind().await;
    let acceptor = cert.acceptor.clone();
    tokio::spawn(async move { smtp_starttls(listener, acceptor).await });
    let out = outgoing(port, Security::Starttls, Some(cert.ca_file.clone()));
    let cfg = account(out.clone());
    with_timeout(bail::mail::smtp::send(&cfg, &message(), "secret"))
        .await
        .expect("smtp starttls send");

    let (listener, port) = bind().await;
    let acceptor = cert.acceptor.clone();
    tokio::spawn(async move { smtp_ssl(listener, acceptor).await });
    let out = outgoing(port, Security::Ssl, None);
    let cfg = account(out.clone());
    let result = with_timeout(bail::mail::smtp::send(&cfg, &message(), "secret")).await;
    assert!(
        result.is_err(),
        "certificate verification must fail without ca_file"
    );
}
