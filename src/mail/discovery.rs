use std::time::Duration;

use roxmltree::Document;

use crate::config::{IncomingConfig, IncomingProtocol, OutgoingConfig, Security};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiscoverySource {
    Preset,
    Autoconfig,
    Srv,
    Guess,
}

#[derive(Clone, Debug)]
pub struct Candidate {
    pub source: DiscoverySource,
    pub protocol: IncomingProtocol,
    pub incoming: IncomingConfig,
    pub outgoing: OutgoingConfig,
}

#[derive(Clone, Debug)]
pub struct SrvEntry {
    pub service: String,
    pub target: String,
    pub port: u16,
    pub priority: u16,
    pub weight: u16,
}

#[derive(Clone, Debug, Default)]
pub struct DiscoveryOutcome {
    pub candidates: Vec<Candidate>,
    pub warnings: Vec<String>,
}

struct Preset {
    domains: &'static [&'static str],
    incoming_host: &'static str,
    incoming_port: u16,
    incoming_security: Security,
    outgoing_host: &'static str,
    outgoing_port: u16,
    outgoing_security: Security,
}

const PRESETS: &[Preset] = &[
    Preset {
        domains: &["gmail.com", "googlemail.com"],
        incoming_host: "imap.gmail.com",
        incoming_port: 993,
        incoming_security: Security::Ssl,
        outgoing_host: "smtp.gmail.com",
        outgoing_port: 465,
        outgoing_security: Security::Ssl,
    },
    Preset {
        domains: &["outlook.com", "hotmail.com", "live.com", "msn.com"],
        incoming_host: "outlook.office365.com",
        incoming_port: 993,
        incoming_security: Security::Ssl,
        outgoing_host: "smtp.office365.com",
        outgoing_port: 587,
        outgoing_security: Security::Starttls,
    },
    Preset {
        domains: &["yahoo.com", "ymail.com"],
        incoming_host: "imap.mail.yahoo.com",
        incoming_port: 993,
        incoming_security: Security::Ssl,
        outgoing_host: "smtp.mail.yahoo.com",
        outgoing_port: 465,
        outgoing_security: Security::Ssl,
    },
    Preset {
        domains: &["icloud.com", "me.com", "mac.com"],
        incoming_host: "imap.mail.me.com",
        incoming_port: 993,
        incoming_security: Security::Ssl,
        outgoing_host: "smtp.mail.me.com",
        outgoing_port: 587,
        outgoing_security: Security::Starttls,
    },
    Preset {
        domains: &["fastmail.com", "fastmail.fm"],
        incoming_host: "imap.fastmail.com",
        incoming_port: 993,
        incoming_security: Security::Ssl,
        outgoing_host: "smtp.fastmail.com",
        outgoing_port: 465,
        outgoing_security: Security::Ssl,
    },
    Preset {
        domains: &["zoho.com"],
        incoming_host: "imap.zoho.com",
        incoming_port: 993,
        incoming_security: Security::Ssl,
        outgoing_host: "smtp.zoho.com",
        outgoing_port: 465,
        outgoing_security: Security::Ssl,
    },
    Preset {
        domains: &["gmx.com", "gmx.net"],
        incoming_host: "imap.gmx.com",
        incoming_port: 993,
        incoming_security: Security::Ssl,
        outgoing_host: "smtp.gmx.com",
        outgoing_port: 465,
        outgoing_security: Security::Ssl,
    },
];

pub fn domain_of(email: &str) -> Option<String> {
    email
        .rsplit_once('@')
        .map(|(_, domain)| domain.trim().to_lowercase())
        .filter(|d| !d.is_empty())
}

pub fn preset_for(email: &str) -> Option<Candidate> {
    let domain = domain_of(email)?;
    let preset = PRESETS
        .iter()
        .find(|p| p.domains.contains(&domain.as_str()))?;
    Some(preset_candidate(preset, email))
}

fn preset_candidate(preset: &Preset, email: &str) -> Candidate {
    Candidate {
        source: DiscoverySource::Preset,
        protocol: IncomingProtocol::Imap,
        incoming: IncomingConfig {
            protocol: IncomingProtocol::Imap,
            host: preset.incoming_host.to_string(),
            port: preset.incoming_port,
            security: preset.incoming_security,
            username: email.to_string(),
            password: None,
            ca_file: None,
        },
        outgoing: OutgoingConfig {
            host: preset.outgoing_host.to_string(),
            port: preset.outgoing_port,
            security: preset.outgoing_security,
            username: email.to_string(),
            password: None,
            ca_file: None,
        },
    }
}

pub fn preset_hint(email: &str) -> Option<String> {
    let domain = domain_of(email)?;
    let preset = PRESETS
        .iter()
        .find(|p| p.domains.contains(&domain.as_str()))?;
    if preset.domains.iter().any(|d| {
        matches!(
            *d,
            "gmail.com"
                | "googlemail.com"
                | "yahoo.com"
                | "ymail.com"
                | "icloud.com"
                | "me.com"
                | "mac.com"
        )
    }) {
        Some(
            "This provider may require an app password; OAuth2 sign-in is not supported."
                .to_string(),
        )
    } else {
        None
    }
}

fn candidate_with_username(
    source: DiscoverySource,
    protocol: IncomingProtocol,
    incoming_host: &str,
    incoming_port: u16,
    incoming_security: Security,
    outgoing_host: &str,
    outgoing_port: u16,
    outgoing_security: Security,
    email: &str,
    username: &str,
) -> Candidate {
    let _ = email;
    Candidate {
        source,
        protocol,
        incoming: IncomingConfig {
            protocol,
            host: incoming_host.to_string(),
            port: incoming_port,
            security: incoming_security,
            username: username.to_string(),
            password: None,
            ca_file: None,
        },
        outgoing: OutgoingConfig {
            host: outgoing_host.to_string(),
            port: outgoing_port,
            security: outgoing_security,
            username: username.to_string(),
            password: None,
            ca_file: None,
        },
    }
}

fn substitute(value: &str, email: &str) -> String {
    let local = email.split('@').next().unwrap_or("");
    let domain = domain_of(email).unwrap_or_default();
    value
        .replace("%EMAILADDRESS%", email)
        .replace("%EMAILLOCALPART%", local)
        .replace("%EMAILDOMAIN%", &domain)
}

fn child_text(node: roxmltree::Node<'_, '_>, name: &str) -> Option<String> {
    node.children()
        .find(|c| c.is_element() && c.tag_name().name() == name)
        .and_then(|c| c.text())
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
}

fn socket_type(node: roxmltree::Node<'_, '_>) -> Option<Security> {
    let value = child_text(node, "socketType")?;
    match value.to_lowercase().as_str() {
        "ssl" | "ssl/tls" => Some(Security::Ssl),
        "starttls" => Some(Security::Starttls),
        "plain" | "none" => Some(Security::None),
        _ => None,
    }
}

fn parse_port(node: roxmltree::Node<'_, '_>) -> Option<u16> {
    child_text(node, "port")?
        .parse::<u16>()
        .ok()
        .filter(|p| *p > 0)
}

fn auth_is_unsupported(node: roxmltree::Node<'_, '_>) -> bool {
    child_text(node, "authentication")
        .map(|a| {
            let a = a.to_lowercase();
            a.contains("oauth2") || a.contains("gssapi")
        })
        .unwrap_or(false)
}

fn parse_server(
    node: roxmltree::Node<'_, '_>,
    email: &str,
) -> Option<(String, u16, Security, String)> {
    if auth_is_unsupported(node) {
        return None;
    }
    let host = substitute(&child_text(node, "hostname")?, email);
    let port = parse_port(node)?;
    let security = socket_type(node)?;
    let username = child_text(node, "username")
        .map(|u| substitute(&u, email))
        .unwrap_or_else(|| email.to_string());
    Some((host, port, security, username))
}

/// Parse a Thunderbird autoconfig document into candidates.
pub fn parse_autoconfig(xml: &str, email: &str) -> (Vec<Candidate>, Vec<String>) {
    let mut warnings = Vec::new();
    let doc = match Document::parse(xml) {
        Ok(doc) => doc,
        Err(e) => {
            warnings.push(format!("autoconfig XML could not be parsed: {e}"));
            return (Vec::new(), warnings);
        }
    };
    let mut incoming_servers = Vec::new();
    let mut outgoing_servers = Vec::new();
    let mut skipped_oauth = false;
    for node in doc.descendants().filter(|n| n.is_element()) {
        let name = node.tag_name().name();
        if name == "incomingServer" || name == "outgoingServer" {
            let kind = node.attribute("type").unwrap_or("").to_lowercase();
            if auth_is_unsupported(node) {
                skipped_oauth = true;
                continue;
            }
            let Some(parsed) = parse_server(node, email) else {
                continue;
            };
            if name == "incomingServer" {
                let protocol = match kind.as_str() {
                    "imap" => IncomingProtocol::Imap,
                    "pop3" => IncomingProtocol::Pop3,
                    _ => continue,
                };
                incoming_servers.push((protocol, parsed));
            } else if kind == "smtp" {
                outgoing_servers.push(parsed);
            }
        }
    }
    if skipped_oauth {
        warnings.push(
            "some autoconfig servers require OAuth2/GSSAPI and were skipped; app passwords are required"
                .to_string(),
        );
    }
    let Some(domain) = domain_of(email) else {
        return (Vec::new(), warnings);
    };
    let smtp_guess = guess_outgoing(&domain);
    let mut candidates = Vec::new();
    for (protocol, (host, port, security, username)) in &incoming_servers {
        let outgoing_list: Vec<(String, u16, Security, String)> = if outgoing_servers.is_empty() {
            smtp_guess
                .iter()
                .map(|(h, p, s)| (h.to_string(), *p, *s, email.to_string()))
                .collect()
        } else {
            outgoing_servers.clone()
        };
        for (out_host, out_port, out_security, out_user) in &outgoing_list {
            let mut candidate = candidate_with_username(
                DiscoverySource::Autoconfig,
                *protocol,
                host,
                *port,
                *security,
                out_host,
                *out_port,
                *out_security,
                email,
                username,
            );
            candidate.outgoing.username = out_user.clone();
            candidates.push(candidate);
        }
    }
    if incoming_servers.is_empty() && !outgoing_servers.is_empty() {
        let imap_guess = guess_incoming(&domain);
        if let Some((host, port, security)) = imap_guess.first() {
            for (out_host, out_port, out_security, _) in &outgoing_servers {
                candidates.push(candidate_with_username(
                    DiscoverySource::Autoconfig,
                    IncomingProtocol::Imap,
                    host,
                    *port,
                    *security,
                    out_host,
                    *out_port,
                    *out_security,
                    email,
                    email,
                ));
            }
        }
    }
    candidates.sort_by_key(|c| protocol_rank(c.protocol));
    (candidates, warnings)
}

fn protocol_rank(protocol: IncomingProtocol) -> u8 {
    match protocol {
        IncomingProtocol::Imap => 0,
        IncomingProtocol::Pop3 => 1,
    }
}

pub fn guess_incoming(domain: &str) -> Vec<(&'static str, u16, Security)> {
    let mut out = Vec::new();
    for host in ["imap", "mail"] {
        out.push((host, 993, Security::Ssl));
        out.push((host, 143, Security::Starttls));
    }
    let _ = domain;
    out
}

pub fn guess_pop3(domain: &str) -> Vec<(&'static str, u16, Security)> {
    let mut out = Vec::new();
    for host in ["pop", "pop3", "mail"] {
        out.push((host, 995, Security::Ssl));
        out.push((host, 110, Security::Starttls));
    }
    let _ = domain;
    out
}

pub fn guess_outgoing(domain: &str) -> Vec<(&'static str, u16, Security)> {
    let mut out = Vec::new();
    for host in ["smtp", "mail"] {
        out.push((host, 465, Security::Ssl));
        out.push((host, 587, Security::Starttls));
    }
    let _ = domain;
    out
}

pub fn guess_candidates(email: &str) -> Vec<Candidate> {
    let Some(domain) = domain_of(email) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let incoming_guesses: [(IncomingProtocol, &'static str, u16, Security); 4] = [
        (IncomingProtocol::Imap, "imap", 993, Security::Ssl),
        (IncomingProtocol::Imap, "imap", 143, Security::Starttls),
        (IncomingProtocol::Imap, "mail", 993, Security::Ssl),
        (IncomingProtocol::Imap, "mail", 143, Security::Starttls),
    ];
    let pop_guesses: [(IncomingProtocol, &'static str, u16, Security); 6] = [
        (IncomingProtocol::Pop3, "pop", 995, Security::Ssl),
        (IncomingProtocol::Pop3, "pop", 110, Security::Starttls),
        (IncomingProtocol::Pop3, "pop3", 995, Security::Ssl),
        (IncomingProtocol::Pop3, "pop3", 110, Security::Starttls),
        (IncomingProtocol::Pop3, "mail", 995, Security::Ssl),
        (IncomingProtocol::Pop3, "mail", 110, Security::Starttls),
    ];
    let outgoing_guesses: [(&'static str, u16, Security); 4] = [
        ("smtp", 465, Security::Ssl),
        ("smtp", 587, Security::Starttls),
        ("mail", 465, Security::Ssl),
        ("mail", 587, Security::Starttls),
    ];
    for (protocol, host_prefix, port, security) in incoming_guesses.into_iter().chain(pop_guesses) {
        for (out_prefix, out_port, out_security) in outgoing_guesses {
            let incoming_host = format!("{host_prefix}.{domain}");
            let outgoing_host = format!("{out_prefix}.{domain}");
            out.push(candidate_with_username(
                DiscoverySource::Guess,
                protocol,
                &incoming_host,
                port,
                security,
                &outgoing_host,
                out_port,
                out_security,
                email,
                email,
            ));
        }
    }
    out
}

pub fn candidates_from_srv(domain: &str, entries: &[SrvEntry]) -> Vec<Candidate> {
    let mut out = Vec::new();
    for entry in entries {
        let service = entry.service.to_lowercase();
        let (protocol, security, outgoing_host, outgoing_port, outgoing_security) =
            match service.as_str() {
                "_imaps._tcp" => (
                    IncomingProtocol::Imap,
                    Security::Ssl,
                    format!("smtp.{domain}"),
                    465,
                    Security::Ssl,
                ),
                "_imap._tcp" => (
                    IncomingProtocol::Imap,
                    Security::Starttls,
                    format!("smtp.{domain}"),
                    587,
                    Security::Starttls,
                ),
                "_pop3s._tcp" => (
                    IncomingProtocol::Pop3,
                    Security::Ssl,
                    format!("smtp.{domain}"),
                    465,
                    Security::Ssl,
                ),
                "_pop3._tcp" => (
                    IncomingProtocol::Pop3,
                    Security::Starttls,
                    format!("smtp.{domain}"),
                    587,
                    Security::Starttls,
                ),
                "_submissions._tcp" | "_submission._tcp" => {
                    let outgoing_security = if service == "_submissions._tcp" {
                        Security::Ssl
                    } else {
                        Security::Starttls
                    };
                    out.push(Candidate {
                        source: DiscoverySource::Srv,
                        protocol: IncomingProtocol::Imap,
                        incoming: IncomingConfig {
                            protocol: IncomingProtocol::Imap,
                            host: format!("imap.{domain}"),
                            port: 993,
                            security: Security::Ssl,
                            password: None,
                            ca_file: None,
                            username: String::new(),
                        },
                        outgoing: OutgoingConfig {
                            host: entry.target.clone(),
                            port: entry.port,
                            security: outgoing_security,
                            username: String::new(),
                            password: None,
                            ca_file: None,
                        },
                    });
                    continue;
                }
                _ => continue,
            };
        out.push(Candidate {
            source: DiscoverySource::Srv,
            protocol,
            incoming: IncomingConfig {
                protocol,
                host: entry.target.clone(),
                port: entry.port,
                security,
                password: None,
                ca_file: None,
                username: String::new(),
            },
            outgoing: OutgoingConfig {
                host: outgoing_host,
                port: outgoing_port,
                security: outgoing_security,
                username: String::new(),
                password: None,
                ca_file: None,
            },
        });
    }
    out.sort_by_key(|c| protocol_rank(c.protocol));
    out
}

fn dedup_key(
    c: &Candidate,
) -> (
    IncomingProtocol,
    String,
    u16,
    Security,
    String,
    u16,
    Security,
) {
    (
        c.protocol,
        c.incoming.host.to_lowercase(),
        c.incoming.port,
        c.incoming.security,
        c.outgoing.host.to_lowercase(),
        c.outgoing.port,
        c.outgoing.security,
    )
}

pub fn merge_candidates(groups: Vec<Vec<Candidate>>) -> Vec<Candidate> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for group in groups {
        for candidate in group {
            if seen.insert(dedup_key(&candidate)) {
                out.push(candidate);
            }
        }
    }
    out
}

fn encode_query(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'@' => {
                out.push(byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

async fn fetch_autoconfig(client: &reqwest::Client, email: &str) -> (Vec<Candidate>, Vec<String>) {
    let Some(domain) = domain_of(email) else {
        return (Vec::new(), Vec::new());
    };
    let query = encode_query(email);
    let urls = [
        format!("https://autoconfig.{domain}/mail/config-v1.1.xml?emailaddress={query}"),
        format!(
            "https://{domain}/.well-known/autoconfig/mail/config-v1.1.xml?emailaddress={query}"
        ),
    ];
    let mut warnings = Vec::new();
    for url in urls {
        match client.get(&url).send().await {
            Ok(response) => {
                if !response.status().is_success() {
                    continue;
                }
                match response.text().await {
                    Ok(body) => {
                        let (candidates, mut parse_warnings) = parse_autoconfig(&body, email);
                        warnings.append(&mut parse_warnings);
                        if !candidates.is_empty() {
                            return (candidates, warnings);
                        }
                    }
                    Err(e) => warnings.push(format!("autoconfig download failed: {e}")),
                }
            }
            Err(e) => {
                if e.is_timeout() {
                    warnings.push(format!("autoconfig request to {url} timed out"));
                }
            }
        }
    }
    (Vec::new(), warnings)
}

async fn fetch_srv(domain: &str) -> (Vec<Candidate>, Vec<String>) {
    let mut warnings = Vec::new();
    let resolver = match hickory_resolver::Resolver::builder_tokio() {
        Ok(builder) => match builder.build() {
            Ok(resolver) => resolver,
            Err(e) => {
                warnings.push(format!("cannot initialise DNS resolver: {e}"));
                return (Vec::new(), warnings);
            }
        },
        Err(e) => {
            warnings.push(format!("cannot initialise DNS resolver: {e}"));
            return (Vec::new(), warnings);
        }
    };
    let services = [
        "_imaps._tcp",
        "_imap._tcp",
        "_pop3s._tcp",
        "_pop3._tcp",
        "_submissions._tcp",
        "_submission._tcp",
    ];
    let mut entries = Vec::new();
    for service in services {
        let name = format!("{service}.{domain}");
        let lookup =
            match tokio::time::timeout(Duration::from_secs(3), resolver.srv_lookup(name.as_str()))
                .await
            {
                Ok(Ok(lookup)) => lookup,
                _ => continue,
            };
        let mut records: Vec<SrvEntry> = lookup
            .answers()
            .iter()
            .filter_map(|record| match &record.data {
                hickory_resolver::proto::rr::RData::SRV(srv) => Some(SrvEntry {
                    service: service.to_string(),
                    target: srv.target.to_utf8(),
                    port: srv.port,
                    priority: srv.priority,
                    weight: srv.weight,
                }),
                _ => None,
            })
            .collect();
        records.retain(|r| !r.target.trim_end_matches('.').is_empty());
        records.sort_by(|a, b| a.priority.cmp(&b.priority).then(b.weight.cmp(&a.weight)));
        if let Some(first) = records.into_iter().next() {
            if first.target == "." || first.target.is_empty() {
                continue;
            }
            entries.push(SrvEntry {
                service: service.to_string(),
                target: first.target.trim_end_matches('.').to_string(),
                port: first.port,
                priority: first.priority,
                weight: first.weight,
            });
        }
    }
    (candidates_from_srv(domain, &entries), warnings)
}

/// Run full discovery: preset, autoconfig XML, DNS SRV, hostname guesses.
pub async fn discover(email: &str) -> DiscoveryOutcome {
    let mut warnings = Vec::new();
    let mut groups: Vec<Vec<Candidate>> = Vec::new();
    if let Some(preset) = preset_for(email) {
        groups.push(vec![preset]);
    }
    let client = match reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .redirect(reqwest::redirect::Policy::limited(3))
        .user_agent(format!("bail/{}", env!("CARGO_PKG_VERSION")))
        .build()
    {
        Ok(client) => Some(client),
        Err(e) => {
            warnings.push(format!("cannot create HTTP client: {e}"));
            None
        }
    };
    if let Some(client) = &client {
        let (candidates, mut w) = fetch_autoconfig(client, email).await;
        warnings.append(&mut w);
        if !candidates.is_empty() {
            let mut imap: Vec<Candidate> = candidates
                .iter()
                .filter(|c| c.protocol == IncomingProtocol::Imap)
                .cloned()
                .collect();
            let pop: Vec<Candidate> = candidates
                .into_iter()
                .filter(|c| c.protocol == IncomingProtocol::Pop3)
                .collect();
            imap.extend(pop);
            groups.push(imap);
        }
    }
    if let Some(domain) = domain_of(email) {
        let (srv, mut w) = fetch_srv(&domain).await;
        warnings.append(&mut w);
        if !srv.is_empty() {
            groups.push(srv);
        }
    }
    groups.push(guess_candidates(email));
    let mut candidates = merge_candidates(groups);
    if candidates.is_empty() {
        if let Some(domain) = domain_of(email) {
            candidates.push(fallback_candidate(&domain, email));
        }
    }
    DiscoveryOutcome {
        candidates,
        warnings,
    }
}

fn fallback_candidate(domain: &str, email: &str) -> Candidate {
    candidate_with_username(
        DiscoverySource::Guess,
        IncomingProtocol::Imap,
        &format!("imap.{domain}"),
        993,
        Security::Ssl,
        &format!("smtp.{domain}"),
        465,
        Security::Ssl,
        email,
        email,
    )
}

pub async fn test_incoming(cfg: &IncomingConfig, password: &str) -> Result<(), String> {
    let result = tokio::time::timeout(Duration::from_secs(10), async {
        match cfg.protocol {
            IncomingProtocol::Imap => {
                let session = super::imap::connect(cfg, password).await?;
                let mut session = session;
                let names: Vec<async_imap::types::Name> = {
                    use futures_util::TryStreamExt;
                    session
                        .list(None, Some("INBOX"))
                        .await
                        .map_err(|e| super::MailError::Protocol(e.to_string()))?
                        .try_collect()
                        .await
                        .map_err(|e| super::MailError::Protocol(e.to_string()))?
                };
                let _ = session.logout().await;
                if names.is_empty() {
                    return Err(super::MailError::Protocol(
                        "server returned no mailboxes".to_string(),
                    ));
                }
                Ok::<(), super::MailError>(())
            }
            IncomingProtocol::Pop3 => {
                let mut client = super::pop3::connect(cfg, password).await?;
                let result = client.stat().await.map(|_| ());
                let _ = client.quit().await;
                result
            }
        }
    })
    .await;
    match result {
        Ok(Ok(())) => Ok(()),
        Ok(Err(e)) => Err(e.to_string()),
        Err(_) => Err("connection test timed out".to_string()),
    }
}

pub async fn test_outgoing(cfg: &OutgoingConfig, password: &str) -> Result<(), String> {
    super::smtp::test_outgoing(cfg, password).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Security;

    #[test]
    fn finds_presets_case_insensitively() {
        let candidate = preset_for("User@GMAIL.com").expect("gmail preset");
        assert_eq!(candidate.incoming.host, "imap.gmail.com");
        assert_eq!(candidate.incoming.port, 993);
        assert_eq!(candidate.incoming.security, Security::Ssl);
        assert_eq!(candidate.outgoing.host, "smtp.gmail.com");
        assert_eq!(candidate.outgoing.port, 465);
        assert!(preset_for("unknown.example").is_none());
        assert!(preset_hint("me@gmail.com").is_some());
        assert!(preset_hint("me@outlook.com").is_none());
    }

    #[test]
    fn parses_autoconfig_xml() {
        let xml = r#"<?xml version="1.0"?>
<clientConfig version="1.1">
  <emailProvider id="example.com">
    <domain>example.com</domain>
    <incomingServer type="imap">
      <hostname>imap.example.com</hostname>
      <port>993</port>
      <socketType>SSL</socketType>
      <username>%EMAILADDRESS%</username>
      <authentication>password-cleartext</authentication>
    </incomingServer>
    <incomingServer type="pop3">
      <hostname>pop.example.com</hostname>
      <port>995</port>
      <socketType>SSL</socketType>
      <username>%EMAILLOCALPART%</username>
      <authentication>password-cleartext</authentication>
    </incomingServer>
    <outgoingServer type="smtp">
      <hostname>smtp.example.com</hostname>
      <port>587</port>
      <socketType>STARTTLS</socketType>
      <username>%EMAILADDRESS%</username>
      <authentication>password-cleartext</authentication>
    </outgoingServer>
    <outgoingServer type="smtp">
      <hostname>smtp2.example.com</hostname>
      <port>465</port>
      <socketType>SSL</socketType>
      <username>%EMAILADDRESS%</username>
      <authentication>OAuth2</authentication>
    </outgoingServer>
  </emailProvider>
</clientConfig>"#;
        let (candidates, warnings) = parse_autoconfig(xml, "me@example.com");
        assert_eq!(candidates.len(), 2);
        assert_eq!(candidates[0].protocol, IncomingProtocol::Imap);
        assert_eq!(candidates[0].incoming.host, "imap.example.com");
        assert_eq!(candidates[0].incoming.username, "me@example.com");
        assert_eq!(candidates[0].outgoing.port, 587);
        assert_eq!(candidates[0].outgoing.security, Security::Starttls);
        assert_eq!(candidates[1].protocol, IncomingProtocol::Pop3);
        assert_eq!(candidates[1].incoming.username, "me");
        assert!(
            warnings.iter().any(|w| w.contains("OAuth2")),
            "{warnings:?}"
        );
        assert!(
            candidates
                .iter()
                .all(|c| c.outgoing.host != "smtp2.example.com")
        );
    }

    #[test]
    fn autoconfig_plain_socket() {
        let xml = r#"<clientConfig>
  <emailProvider>
    <incomingServer type="imap">
      <hostname>%EMAILDOMAIN%</hostname><port>143</port>
      <socketType>plain</socketType><username>u</username>
    </incomingServer>
    <outgoingServer type="smtp">
      <hostname>smtp.%EMAILDOMAIN%</hostname><port>25</port>
      <socketType>plain</socketType>
    </outgoingServer>
  </emailProvider>
</clientConfig>"#;
        let (candidates, _) = parse_autoconfig(xml, "me@example.org");
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].incoming.host, "example.org");
        assert_eq!(candidates[0].incoming.security, Security::None);
        assert_eq!(candidates[0].outgoing.host, "smtp.example.org");
        assert_eq!(candidates[0].outgoing.username, "me@example.org");
    }

    #[test]
    fn builds_guesses_and_dedups() {
        let guesses = guess_candidates("me@example.com");
        assert_eq!(guesses.len(), 10 * 4);
        assert_eq!(guesses[0].incoming.host, "imap.example.com");
        assert_eq!(guesses[0].incoming.security, Security::Ssl);
        assert_eq!(guesses[0].outgoing.host, "smtp.example.com");
        assert_eq!(guesses[0].outgoing.port, 465);

        let deduped = merge_candidates(vec![guesses.clone(), guesses.clone()]);
        assert_eq!(deduped.len(), guesses.len());
    }

    #[test]
    fn builds_srv_candidates() {
        let entries = vec![
            SrvEntry {
                service: "_imap._tcp".to_string(),
                target: "mail.example.com.".to_string(),
                port: 143,
                priority: 5,
                weight: 10,
            },
            SrvEntry {
                service: "_imap._tcp".to_string(),
                target: "alt.example.com.".to_string(),
                port: 143,
                priority: 1,
                weight: 1,
            },
            SrvEntry {
                service: "_pop3s._tcp".to_string(),
                target: "pop.example.com".to_string(),
                port: 995,
                priority: 0,
                weight: 0,
            },
        ];
        let candidates = candidates_from_srv("example.com", &entries);
        assert_eq!(candidates.len(), 3);
        assert_eq!(candidates[0].protocol, IncomingProtocol::Imap);
        assert_eq!(candidates[0].incoming.security, Security::Starttls);
        assert_eq!(candidates[2].protocol, IncomingProtocol::Pop3);
        assert_eq!(candidates[2].incoming.host, "pop.example.com");
        assert_eq!(candidates[2].outgoing.host, "smtp.example.com");
    }

    #[test]
    fn unknown_domain_still_gets_guesses() {
        let candidates = guess_candidates("me@nope.invalid");
        assert!(!candidates.is_empty());
        let fallback = fallback_candidate("nope.invalid", "me@nope.invalid");
        assert_eq!(fallback.incoming.host, "imap.nope.invalid");
        assert_eq!(fallback.incoming.port, 993);
    }
}
