# bail

A vim-style terminal email client: IMAP and POP3 inboxes, a unified inbox, server-side search, conversation threads, compose with attachments and identities, and desktop notifications with actions.

## Features

- Unified inbox across accounts, plus a folder palette (`Ctrl+K`) with unread/total counts.
- IMAP (SSL, STARTTLS, plain) and POP3; IDLE is used when the server supports it, polling otherwise.
- Local fuzzy filter (`/`) that never touches the server, and separate server-side search (`F`, IMAP `TEXT`).
- Compose, reply, reply-all, forward; per-identity signatures; external editor round-trip; attachments; drafts saved on exit.
- Undo (`z`) for the last move/archive/delete batch (up to ten batches).
- Optional threaded conversations (`T`, or `threads = true` in the config).
- HTML mail rendered to text, inline images, link picker, one-click `List-Unsubscribe`.
- Account wizard with autodiscovery, plus a settings screen (`S`) with account subsections.
- `bail watch` reports new mail as it arrives and raises notifications with **Mark read** and **Archive** buttons.

## Install

Requires Rust 1.98 or newer and a native TLS stack (`native-tls`; on Linux this means OpenSSL headers).

```sh
cargo build --release
install -m 755 target/release/bail ~/.local/bin/bail
```

## Commands

```
bail [--config PATH]              # start the TUI (default)
bail send [OPTIONS]               # send a message; body is read from stdin
bail compose [-t TO] [-s SUBJECT] # open the compose screen without the mailbox views
bail check                        # scan inboxes once and notify about new mail
bail watch [-d|--daemon]          # watch inboxes and notify as mail arrives
```

`send` options: `-s/--subject`, `-t/--to` (repeatable), `-c/--cc`, `-b/--bcc`, `-a/--attachment` (repeatable), `-f/--from` (identity email or name; defaults to the first account's default identity).

```sh
printf 'Body text\n' | bail send -t you@example.org -s 'Hello' -f me@example.com
```

`bail compose` skips the mailbox entirely: no header, message list, or loading state, just the compose screen using the default identity of the first account. `-t/--to` (repeatable) prefills the recipients and `-s/--subject` the subject; recipients can also be added in the screen with `t`/`c`/`b`, and the body is written in the editor. Sending (`Ctrl+S`) or leaving (`Esc`/`q`, which saves a draft when the body changed) ends the session. With no account configured it opens the account wizard and exits if that is cancelled.

`check` and `watch` share a TOML cache of already-reported messages (`$XDG_CACHE_HOME/bail/check-seen.toml`), so a message is reported once. `watch -d` re-launches itself detached in its own process group and prints the child PID. IMAP accounts use IDLE with a 29 minute refresh, reconnect after 30 seconds, and fall back to polling every 60 seconds; POP3 accounts always poll every 60 seconds. Notifications from `watch` carry **Mark read** and **Archive** actions (archive needs `archive_folder`).

Set `BAIL_NO_NOTIFY=1` to keep the stdout output (`New mail: …`) but skip desktop notifications entirely — useful for scripts, `watch --daemon`, or desktops without a notification daemon.

## Configuration

The config file is resolved in this order: `--config`, `BAIL_CONFIG`, then the platform config dir (`~/.config/bail/config.toml` on Linux). The file is written with mode `0600`; bail warns when an existing file is readable by others. Logs go to the state dir (`~/.local/state/bail/bail.log`), filtered by `RUST_LOG`.

```toml
theme = "catppuccin-mocha"      # any theme name from the picker (Ctrl+T)
page_size = 200                 # messages fetched per folder
list_margin_horizontal = 2      # blank columns beside the message list
list_margin_vertical = 1        # blank lines above and below the list
images = false                  # show image attachments in the reader at startup
threads = false                 # group messages into conversations at startup
browser = "firefox --new-tab"   # optional; the URL is appended as the last argument

[[accounts]]
name = "Personal"               # unique, shown in the UI
email = "me@example.com"
password = "app-password"       # optional; prefer password_command
# password_command = "secret-tool lookup service bail account me@example.com"
trash_folder = "Deleted"
archive_folder = "Archives"
sent_folder = "Sent Items"
drafts_folder = "Drafts"
default_identity = 0

[[accounts.identities]]
name = "Me"
email = "me@example.com"
signature = """Regards,
Ann"""

[accounts.incoming]
protocol = "imap"               # imap | pop3
host = "imap.example.com"
port = 993
security = "ssl"                # ssl | starttls | none
username = "me@example.com"
# password = "override"         # per-server override of the account password
# ca_file = "/etc/ssl/private-ca.pem"

[accounts.outgoing]
host = "smtp.example.com"
port = 587
security = "starttls"
username = "me@example.com"
```

Identities: an account without `identities` gets one synthetic identity from `name`/`email`. `signature` is appended to composed messages (`None`/blank disables it). `default_identity` is an index into the effective identity list.

Folder names: `trash_folder`, `archive_folder`, `sent_folder` and `drafts_folder` override server special-use attributes; otherwise common names and IMAP attributes are used.

Passwords are resolved in this order: `incoming.password` (or `outgoing.password` for SMTP), then the account `password`, then `password_command`. The command runs through `sh -c` and may print the password on stdout (trailing newlines are trimmed); a non-zero exit or empty output aborts the connection and leaves the TUI asking for the password. Any Secret Service, `pass`, or `gpg` helper works, for example `secret-tool lookup service bail account me@example.com`.

## Key bindings

Press `?` in the app for the searchable help.

| Global | |
|---|---|
| `Ctrl+K` | folder palette |
| `Ctrl+T` | theme picker |
| `Ctrl+R` | refresh accounts |
| `Ctrl+C` | quit |
| `S`, `Ctrl+,` | settings screen |
| `?` | help |
| `gi` `ga` `gd` `gs` `gt` | unified inbox, archive, drafts, sent, trash |

| Message list | |
|---|---|
| `j` `k`, `PgDn` `PgUp`, `Ctrl+D` `Ctrl+U` | move |
| `gg` `G` | first / last |
| `Enter`, `l` | open |
| `Space` | select (bulk actions) |
| `Ctrl+A` | select all |
| `/` | local fuzzy filter |
| `F` | server-side search |
| `T` | toggle threads |
| `z` | undo the last move |
| `D` `e` `s` `u` `M` | delete, archive, flag, read/unread, move |
| `r` `R` `f` `c` | reply, reply all, forward, compose |
| `Esc` | clear selection or filter |

| Reader | |
|---|---|
| `j` `k`, `Space` `b`, `Ctrl+D` `Ctrl+U` | scroll |
| `gg` `G` | top / bottom |
| `a` | save attachment |
| `i` | toggle images |
| `H` | toggle full message headers |
| `L` | link list |
| `U` | unsubscribe |
| `F` `T` `z` | search, threads, undo |
| `r` `R` `f` `c` | reply, reply all, forward, compose |
| `q` `h` `Esc` | back to the list |

| Compose | |
|---|---|
| `i` | change sender identity |
| `s` | edit subject |
| `t` / `c` / `b` | add a To / Cc / Bcc recipient |
| `a` | attach file |
| `j` / `k` | select a recipient or attachment |
| `Enter` | edit the selected recipient |
| `x` | remove the selected recipient or attachment |
| `e` | edit in `$VISUAL`/`$EDITOR` |
| `Ctrl+S` | send |
| `Esc` `q` `Ctrl+Q` `Ctrl+C` | leave; body edits are saved as a draft |

Settings screen (`S`): `j`/`k` rows, `h`/`l` change a value or toggle, `Enter` edits a value, opens the theme picker, an account subsection, or the account wizard (`+ Add account`), `Ctrl+S` saves, `Esc`/`q` closes. Account rows open the account subsection, which has its own `Insert`/`Delete` identity handling and `Ctrl+S` save.

Server-side search uses IMAP `TEXT "<query>"` and shows the newest matches first; POP3 accounts and servers without search report that searching is unsupported. Threads group messages by `References`/`In-Reply-To`/`Message-ID` within one account; a collapsed row shows the conversation size, and bulk selection only covers visible rows.

## Development

```sh
cargo fmt
cargo clippy --all-targets
cargo test
```

`tests/mock_imap.rs` and `tests/mock_pop3.rs` run the real client against in-process mock servers; `tests/ui_render.rs` drives the TUI through `TestBackend` buffers.
