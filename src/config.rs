use std::fmt;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum IncomingProtocol {
    Imap,
    Pop3,
}

impl fmt::Display for IncomingProtocol {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            IncomingProtocol::Imap => f.write_str("imap"),
            IncomingProtocol::Pop3 => f.write_str("pop3"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Security {
    Ssl,
    Starttls,
    None,
}

impl fmt::Display for Security {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Security::Ssl => f.write_str("ssl"),
            Security::Starttls => f.write_str("starttls"),
            Security::None => f.write_str("none"),
        }
    }
}

impl Security {
    pub fn next(self) -> Self {
        match self {
            Security::Ssl => Security::Starttls,
            Security::Starttls => Security::None,
            Security::None => Security::Ssl,
        }
    }

    pub fn prev(self) -> Self {
        match self {
            Security::Ssl => Security::None,
            Security::Starttls => Security::Ssl,
            Security::None => Security::Starttls,
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Config {
    #[serde(default = "default_theme")]
    pub theme: String,
    #[serde(default = "default_page_size")]
    pub page_size: usize,
    /// Blank columns on each side of the message list.
    #[serde(default = "default_list_margin_horizontal")]
    pub list_margin_horizontal: u16,
    /// Blank lines above and below the message list.
    #[serde(default = "default_list_margin_vertical")]
    pub list_margin_vertical: u16,
    /// Optional browser command. The URL is appended as its final argument.
    #[serde(default)]
    pub browser: Option<String>,
    /// Show image attachments in the reader by default.
    #[serde(default)]
    pub images: bool,
    /// Group messages into conversations at startup.
    #[serde(default)]
    pub threads: bool,
    #[serde(default)]
    pub accounts: Vec<AccountConfig>,
}

fn default_theme() -> String {
    "catppuccin-mocha".to_string()
}

pub fn default_page_size() -> usize {
    200
}

fn default_list_margin_horizontal() -> u16 {
    2
}

fn default_list_margin_vertical() -> u16 {
    1
}

impl Default for Config {
    fn default() -> Self {
        Self {
            theme: default_theme(),
            page_size: default_page_size(),
            list_margin_horizontal: default_list_margin_horizontal(),
            list_margin_vertical: default_list_margin_vertical(),
            browser: None,
            images: false,
            threads: false,
            accounts: Vec::new(),
        }
    }
}

impl fmt::Debug for Config {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Config")
            .field("theme", &self.theme)
            .field("page_size", &self.page_size)
            .field("list_margin_horizontal", &self.list_margin_horizontal)
            .field("list_margin_vertical", &self.list_margin_vertical)
            .field("browser", &self.browser)
            .field("images", &self.images)
            .field("threads", &self.threads)
            .field("accounts", &self.accounts)
            .finish()
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct AccountConfig {
    pub name: String,
    pub email: String,
    #[serde(default)]
    pub password: String,
    #[serde(default)]
    pub identities: Vec<Identity>,
    #[serde(default)]
    pub default_identity: usize,
    pub incoming: IncomingConfig,
    pub outgoing: OutgoingConfig,
    #[serde(default)]
    pub trash_folder: Option<String>,
    #[serde(default)]
    pub archive_folder: Option<String>,
    #[serde(default)]
    pub sent_folder: Option<String>,
    #[serde(default)]
    pub drafts_folder: Option<String>,
    /// Shell command that prints the password, e.g.
    /// `secret-tool lookup service bail account me@example.com`.
    #[serde(default)]
    pub password_command: Option<String>,
}

impl fmt::Debug for AccountConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AccountConfig")
            .field("name", &self.name)
            .field("email", &self.email)
            .field("password", &"<redacted>")
            .field("identities", &self.identities)
            .field("default_identity", &self.default_identity)
            .field("incoming", &self.incoming)
            .field("outgoing", &self.outgoing)
            .field("trash_folder", &self.trash_folder)
            .field("archive_folder", &self.archive_folder)
            .field("sent_folder", &self.sent_folder)
            .field("drafts_folder", &self.drafts_folder)
            .field("password_command", &self.password_command)
            .finish()
    }
}

impl AccountConfig {
    pub fn incoming_password(&self) -> &str {
        self.incoming
            .password
            .as_deref()
            .unwrap_or(self.password.as_str())
    }

    pub fn outgoing_password(&self) -> &str {
        self.outgoing
            .password
            .as_deref()
            .unwrap_or(self.password.as_str())
    }

    pub fn is_pop3(&self) -> bool {
        self.incoming.protocol == IncomingProtocol::Pop3
    }

    /// Index into the effective identity list, clamped to a valid entry.
    pub fn default_identity_index(&self) -> usize {
        let count = if self.identities.is_empty() {
            1
        } else {
            self.identities.len()
        };
        self.default_identity.min(count.saturating_sub(1))
    }

    /// Run `password_command` when no password is configured.
    ///
    /// `Ok(None)` means the caller should keep the configured password (or has
    /// none to offer); `Err` carries a message safe to show to the user.
    fn password_command_output(&self) -> Result<Option<String>, String> {
        if !self.incoming_password().is_empty() {
            return Ok(None);
        }
        let Some(command) = self
            .password_command
            .as_deref()
            .map(str::trim)
            .filter(|command| !command.is_empty())
        else {
            return Ok(None);
        };
        let output = std::process::Command::new("sh")
            .arg("-c")
            .arg(command)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .output()
            .map_err(|error| format!("cannot run password command: {error}"))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(format!(
                "password command failed ({}): {}",
                output.status,
                stderr.trim()
            ));
        }
        let secret = String::from_utf8_lossy(&output.stdout)
            .trim_end_matches(['\r', '\n'])
            .to_string();
        if secret.is_empty() {
            return Err("password command produced no output".to_string());
        }
        Ok(Some(secret))
    }
}

/// Resolve the incoming password: the configured value first, then
/// `password_command` when the config holds no password at all.
pub async fn resolve_password(account: &AccountConfig) -> Result<String, String> {
    let configured = account.incoming_password();
    if !configured.is_empty() {
        return Ok(configured.to_string());
    }
    let account = account.clone();
    tokio::task::spawn_blocking(move || account.password_command_output())
        .await
        .map_err(|error| format!("password command task failed: {error}"))?
        .map(|secret| secret.unwrap_or_default())
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Identity {
    pub name: String,
    pub email: String,
    /// Appended to composed messages from this identity.
    #[serde(default)]
    pub signature: Option<String>,
}

impl fmt::Debug for Identity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Identity")
            .field("name", &self.name)
            .field("email", &self.email)
            .field("signature", &self.signature)
            .finish()
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct IncomingConfig {
    pub protocol: IncomingProtocol,
    pub host: String,
    pub port: u16,
    pub security: Security,
    pub username: String,
    #[serde(default)]
    pub password: Option<String>,
    #[serde(default)]
    pub ca_file: Option<PathBuf>,
}

impl fmt::Debug for IncomingConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IncomingConfig")
            .field("protocol", &self.protocol)
            .field("host", &self.host)
            .field("port", &self.port)
            .field("security", &self.security)
            .field("username", &self.username)
            .field("password", &self.password.as_ref().map(|_| "<redacted>"))
            .field("ca_file", &self.ca_file)
            .finish()
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct OutgoingConfig {
    pub host: String,
    pub port: u16,
    pub security: Security,
    pub username: String,
    #[serde(default)]
    pub password: Option<String>,
    #[serde(default)]
    pub ca_file: Option<PathBuf>,
}

impl fmt::Debug for OutgoingConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OutgoingConfig")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("security", &self.security)
            .field("username", &self.username)
            .field("password", &self.password.as_ref().map(|_| "<redacted>"))
            .field("ca_file", &self.ca_file)
            .finish()
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("cannot read config: {0}")]
    Read(String),
    #[error("cannot parse config: {0}")]
    Parse(String),
    #[error("{0}")]
    Invalid(String),
    #[error("cannot save config: {0}")]
    Save(String),
}

impl Config {
    /// Load config from `path`. A missing file yields a default config.
    pub fn load(path: &Path) -> Result<Self, ConfigError> {
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(ConfigError::Read(e.to_string())),
        };
        let cfg: Config = toml::from_str(&text).map_err(|e| ConfigError::Parse(e.to_string()))?;
        cfg.validate()?;
        Ok(cfg)
    }

    pub fn effective_identities(account: &AccountConfig) -> Vec<Identity> {
        if account.identities.is_empty() {
            vec![Identity {
                name: account.name.clone(),
                email: account.email.clone(),
                signature: None,
            }]
        } else {
            account.identities.clone()
        }
    }

    pub fn validate(&self) -> Result<(), ConfigError> {
        let mut seen: Vec<String> = Vec::new();
        for (idx, account) in self.accounts.iter().enumerate() {
            let label = if account.name.trim().is_empty() {
                format!("account #{}", idx + 1)
            } else {
                format!("account {:?}", account.name)
            };
            if account.name.trim().is_empty() {
                return Err(ConfigError::Invalid(format!(
                    "account #{}: name is required",
                    idx + 1
                )));
            }
            let lowered = account.name.to_lowercase();
            if seen.contains(&lowered) {
                return Err(ConfigError::Invalid(format!(
                    "duplicate account name {:?}",
                    account.name
                )));
            }
            seen.push(lowered);
            if account.email.trim().is_empty() {
                return Err(ConfigError::Invalid(format!("{label}: email is required")));
            }
            if !account.email.contains('@') {
                return Err(ConfigError::Invalid(format!(
                    "{label}: email {:?} is not a valid address",
                    account.email
                )));
            }
            if account.incoming.host.trim().is_empty() {
                return Err(ConfigError::Invalid(format!(
                    "{label}: incoming host is required"
                )));
            }
            if account.incoming.username.trim().is_empty() {
                return Err(ConfigError::Invalid(format!(
                    "{label}: incoming username is required"
                )));
            }
            if account.incoming.port == 0 {
                return Err(ConfigError::Invalid(format!(
                    "{label}: incoming port must be greater than zero"
                )));
            }
            if account.outgoing.host.trim().is_empty() {
                return Err(ConfigError::Invalid(format!(
                    "{label}: outgoing host is required"
                )));
            }
            if account.outgoing.username.trim().is_empty() {
                return Err(ConfigError::Invalid(format!(
                    "{label}: outgoing username is required"
                )));
            }
            if account.outgoing.port == 0 {
                return Err(ConfigError::Invalid(format!(
                    "{label}: outgoing port must be greater than zero"
                )));
            }
            let identities = Self::effective_identities(account);
            if account.default_identity >= identities.len() {
                return Err(ConfigError::Invalid(format!(
                    "{label}: default identity index {} is out of range",
                    account.default_identity
                )));
            }
            if identities.is_empty() {
                return Err(ConfigError::Invalid(format!(
                    "{label}: at least one identity is required"
                )));
            }
            for identity in &identities {
                if !identity.email.contains('@') {
                    return Err(ConfigError::Invalid(format!(
                        "{label}: identity email {:?} is not a valid address",
                        identity.email
                    )));
                }
            }
        }
        Ok(())
    }

    pub fn save(&self, path: &Path) -> Result<(), ConfigError> {
        self.validate()?;
        let text = toml::to_string_pretty(self).map_err(|e| ConfigError::Save(e.to_string()))?;
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent).map_err(|e| ConfigError::Save(e.to_string()))?;
        }
        let tmp = tmp_path(path);
        write_private(&tmp, text.as_bytes())?;
        std::fs::rename(&tmp, path).map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            ConfigError::Save(e.to_string())
        })?;
        tighten_permissions(path)?;
        Ok(())
    }
}

fn tmp_path(path: &Path) -> PathBuf {
    let mut name = path
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_else(|| "config.toml".into());
    name.push(".tmp");
    path.with_file_name(name)
}

fn write_private(path: &Path, bytes: &[u8]) -> Result<(), ConfigError> {
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts
        .open(path)
        .map_err(|e| ConfigError::Save(e.to_string()))?;
    file.write_all(bytes)
        .map_err(|e| ConfigError::Save(e.to_string()))?;
    file.sync_all()
        .map_err(|e| ConfigError::Save(e.to_string()))?;
    Ok(())
}

fn tighten_permissions(_path: &Path) -> Result<(), ConfigError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(_path, std::fs::Permissions::from_mode(0o600))
            .map_err(|e| ConfigError::Save(e.to_string()))?;
    }
    Ok(())
}

/// True when an existing config file is readable by group or others.
#[cfg(unix)]
pub fn permissions_are_wide(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .map(|m| m.permissions().mode() & 0o077 != 0)
        .unwrap_or(false)
}

#[cfg(not(unix))]
pub fn permissions_are_wide(_path: &Path) -> bool {
    false
}

/// Resolve config path: CLI flag, `BAIL_CONFIG`, then the platform config dir.
pub fn resolve_path(cli: Option<PathBuf>) -> PathBuf {
    if let Some(path) = cli {
        return path;
    }
    if let Some(path) = std::env::var_os("BAIL_CONFIG") {
        return PathBuf::from(path);
    }
    config_default_path()
}

pub fn config_default_path() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("bail")
        .join("config.toml")
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"
theme = "catppuccin-mocha"
page_size = 100
browser = "firefox --new-tab"
images = true

[[accounts]]
name = "Personal"
email = "me@example.com"
password = "app-password"
trash_folder = "Deleted"
archive_folder = "Archives"
sent_folder = "Sent Items"
drafts_folder = "Drafts"
default_identity = 1
[[accounts.identities]]
name = "Me"
email = "me@example.com"
[[accounts.identities]]
name = "Me at work"
email = "me@work.example.com"
[accounts.incoming]
protocol = "imap"
host = "imap.example.com"
port = 993
security = "ssl"
username = "me@example.com"
ca_file = "/tmp/ca.pem"
[accounts.outgoing]
host = "smtp.example.com"
port = 587
security = "starttls"
username = "me@example.com"

[[accounts]]
name = "Old"
email = "old@example.org"
password = "secret"
[accounts.incoming]
protocol = "pop3"
host = "pop.example.org"
port = 110
security = "none"
username = "old"
password = "override"
[accounts.outgoing]
host = "smtp.example.org"
port = 25
security = "none"
username = "old"
"#;

    #[test]
    fn parses_sample() {
        let cfg: Config = toml::from_str(SAMPLE).unwrap();
        cfg.validate().unwrap();
        assert_eq!(cfg.page_size, 100);
        assert_eq!(cfg.list_margin_horizontal, 2);
        assert_eq!(cfg.list_margin_vertical, 1);
        assert_eq!(cfg.browser.as_deref(), Some("firefox --new-tab"));
        assert!(cfg.images);
        assert_eq!(cfg.accounts.len(), 2);
        let a = &cfg.accounts[0];
        assert_eq!(a.incoming.protocol, IncomingProtocol::Imap);
        assert_eq!(a.incoming.security, Security::Ssl);
        assert_eq!(
            a.incoming.ca_file.as_deref(),
            Some(Path::new("/tmp/ca.pem"))
        );
        assert_eq!(
            a.incoming_password(),
            "app-password",
            "account password fallback"
        );
        assert_eq!(
            cfg.accounts[1].incoming_password(),
            "override",
            "per-server password override"
        );
        assert_eq!(Config::effective_identities(a).len(), 2);
        assert_eq!(a.default_identity, 1);
        assert_eq!(a.default_identity_index(), 1);
        assert_eq!(Config::effective_identities(&cfg.accounts[1]).len(), 1);
    }

    #[test]
    fn missing_file_yields_default() {
        let cfg = Config::load(Path::new("/nonexistent/bail/config.toml")).unwrap();
        assert!(cfg.accounts.is_empty());
        assert_eq!(cfg.theme, "catppuccin-mocha");
        assert_eq!(cfg.page_size, 200);
        assert_eq!(cfg.list_margin_horizontal, 2);
        assert_eq!(cfg.list_margin_vertical, 1);
        assert!(cfg.browser.is_none());
        assert!(!cfg.images);
        assert!(!cfg.threads, "threads are off by default");
    }

    #[test]
    fn threads_option_roundtrips() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let cfg: Config = toml::from_str("threads = true\n").unwrap();
        assert!(cfg.threads);
        cfg.save(&path).unwrap();
        assert!(Config::load(&path).unwrap().threads);
    }

    #[test]
    fn rejects_invalid_values() {
        let mut cfg: Config = toml::from_str(SAMPLE).unwrap();
        cfg.accounts[0].incoming.port = 0;
        assert!(cfg.validate().is_err());

        let mut cfg: Config = toml::from_str(SAMPLE).unwrap();
        cfg.accounts[0].incoming.host = "  ".into();
        assert!(cfg.validate().is_err());

        let mut cfg: Config = toml::from_str(SAMPLE).unwrap();
        cfg.accounts[1].name = "personal".into();
        let err = cfg.validate().unwrap_err().to_string();
        assert!(err.contains("duplicate"), "{err}");

        let mut cfg: Config = toml::from_str(SAMPLE).unwrap();
        cfg.accounts[0].identities[0].email = "nope".into();
        assert!(cfg.validate().is_err());

        let mut cfg: Config = toml::from_str(SAMPLE).unwrap();
        cfg.accounts[0].default_identity = 9;
        let err = cfg.validate().unwrap_err().to_string();
        assert!(err.contains("default identity"), "{err}");
        let mut account = cfg.accounts[0].clone();
        account.default_identity = 9;
        assert_eq!(account.default_identity_index(), 1);
    }

    #[test]
    fn roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested").join("config.toml");
        let cfg: Config = toml::from_str(SAMPLE).unwrap();
        cfg.save(&path).unwrap();
        let loaded = Config::load(&path).unwrap();
        assert_eq!(loaded.accounts.len(), 2);
        assert_eq!(loaded.accounts[0].incoming.host, "imap.example.com");
        assert_eq!(
            loaded.accounts[1].incoming.password.as_deref(),
            Some("override")
        );
    }

    #[cfg(unix)]
    #[test]
    fn save_sets_private_mode() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let cfg: Config = toml::from_str(SAMPLE).unwrap();
        cfg.save(&path).unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        assert!(!permissions_are_wide(&path));
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(permissions_are_wide(&path));
    }

    #[test]
    fn debug_redacts_passwords() {
        let cfg: Config = toml::from_str(SAMPLE).unwrap();
        let dbg = format!("{cfg:?}");
        assert!(!dbg.contains("app-password"), "{dbg}");
        assert!(!dbg.contains("override"), "{dbg}");
        assert!(dbg.contains("<redacted>"));
    }

    fn password_account(command: &str) -> AccountConfig {
        let mut cfg: Config = toml::from_str(SAMPLE).unwrap();
        let mut account = cfg.accounts.swap_remove(0);
        account.password.clear();
        account.incoming.password = None;
        account.password_command = Some(command.to_string());
        account
    }

    #[tokio::test]
    async fn password_command_fills_a_missing_password() {
        let account = password_account("printf 'secret\\n'");
        assert_eq!(resolve_password(&account).await.unwrap(), "secret");
    }

    #[tokio::test]
    async fn configured_passwords_win_over_the_command() {
        let mut cfg: Config = toml::from_str(SAMPLE).unwrap();
        cfg.accounts[0].password_command = Some("exit 3".to_string());
        assert_eq!(
            resolve_password(&cfg.accounts[0]).await.unwrap(),
            "app-password"
        );
        assert_eq!(cfg.accounts[0].password_command_output(), Ok(None));
    }

    #[tokio::test]
    async fn failing_password_commands_report_the_reason() {
        let account = password_account("echo boom >&2; exit 3");
        let error = resolve_password(&account).await.unwrap_err();
        assert!(error.contains("password command failed"), "{error}");
        assert!(error.contains("boom"), "{error}");
    }

    #[tokio::test]
    async fn blank_password_command_output_is_an_error() {
        let account = password_account("printf '\\n'");
        let error = resolve_password(&account).await.unwrap_err();
        assert!(error.contains("no output"), "{error}");
    }
}
