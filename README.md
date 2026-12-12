<div align="center">

# oktz-rs

**A Rust WhatsApp bot — a from-scratch implementation of the legacy ourin-md bot, with a plugin system, multi-language support, and session persistence.**

[![CI](https://img.shields.io/github/actions/workflow/status/OktzO/oktz-rs/ci.yml?branch=main&style=flat-square&label=CI&logo=github)](https://github.com/OktzO/oktz-rs/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/OktzO/oktz-rs?style=flat-square&color=14b8a6&label=release)](https://github.com/OktzO/oktz-rs/releases/latest)
[![License](https://img.shields.io/badge/license-ISC-0f766e?style=flat-square)](LICENSE)
[![Rust](https://img.shields.io/badge/rust-1.95%2B-CE422B?style=flat-square&logo=rust&logoColor=white)](Cargo.toml)
[![Node](https://img.shields.io/badge/node-18%2B-339933?style=flat-square&logo=nodedotjs&logoColor=white)](package.json)
[![Platform](https://img.shields.io/badge/platform-linux%20x86__64-334155?style=flat-square&logo=linux&logoColor=white)](.github/workflows/release.yml)
[![Plugins](https://img.shields.io/badge/plugins-500%2B-8b5cf6?style=flat-square)](plugin/src)
[![Locales](https://img.shields.io/badge/locales-id%20%7C%20en-f59e0b?style=flat-square)](locales)
[![WhatsApp](https://img.shields.io/badge/WhatsApp-multi--device-25D366?style=flat-square&logo=whatsapp&logoColor=white)](lib/oktz-wa)

**English** · [Bahasa Indonesia](README.id.md)

</div>

---

## Why this repo

`oktz-rs` is the Rust port of the legacy JavaScript bot. Rust is the reference
for behavior; the old bot is no longer a compatibility target. Everything runs
as a plugin: commands are registered at compile time, routed by category, and
executed with per-plugin permissions, cooldowns, and energy costs.

The repository **does not ship binaries**. On first run, `launcher.js` downloads
the latest Linux x64 binary from GitHub Releases into `bin/oktz`, so the clone
stays small and the panel needs no Rust toolchain.

## Table of contents

- [Quick start](#quick-start)
- [Pterodactyl panel (Node.js egg)](#pterodactyl-panel-nodejs-egg)
- [How it works](#how-it-works)
- [Project structure](#project-structure)
- [Testing](#testing)
- [Adding a plugin](#adding-a-plugin)
- [Configuration](#configuration)
- [Internationalization](#internationalization)
- [Building from source](#building-from-source)
- [Maintenance and releases](#maintenance-and-releases)
- [Known limits](#known-limits)
- [Documentation](#documentation)

## Quick start

Requirements: Linux x86_64, Node.js 18+, and a WhatsApp account to pair.

```bash
git clone https://github.com/OktzO/oktz-rs
cd oktz-rs
cp .env.example .env      # fill in at least OWNER_NUMBERS / PAIRING_NUMBER
node launcher.js          # creds -> Turso -> pairing, then run
```

Launcher modes:

```bash
node launcher.js                   # default flow (see below)
node launcher.js pair-code 628xxx  # force pairing code for a number
node launcher.js pair-qr           # force QR pairing
node launcher.js verify-db <path>  # inspect a session database
```

Default flow:

1. `storage/session/creds.json` exists and is paired → `run`.
2. No local session and Turso is configured (`TURSO_URL` / `TURSO_AUTH_TOKEN`) →
   restore the `main` `session_state` snapshot (SQLite DB + creds + marker),
   write `database/wa/oktz-run.db`, `creds.json`, and `.ident`, then `run`.
3. No local session and no Turso → pairing code (or QR when
   `USE_PAIRING_CODE=false`), save `creds.json`, then `run`.

The launcher looks for `bin/oktz`, then `target/release/oktz`. If neither
exists it downloads the `oktz-linux-x64-static` asset from the latest release
(falling back to `oktz-linux-x64`). Override the binary with
`OKTZ_BIN=/path/to/oktz`.

The release version is read from the latest GitHub tag via the
`releases/latest` redirect (not the API — panel IPs often hit 403 rate limits).
The tag is cached in `bin/.oktz-versi`; a different tag re-downloads the binary.
If GitHub is unreachable, the existing binary keeps working.

Manual install for offline machines: download `oktz-linux-x64-static` from the
release page, save it as `bin/oktz`, then `chmod +x bin/oktz`.

After pairing, credentials live in `storage/session/creds.json` and the ratchet
session in `database/wa/oktz-run.db`. Both directories must be persistent.

## Pterodactyl panel (Node.js egg)

1. Upload or clone this repo.
2. Startup command: `node launcher.js` (or `npm start`).
3. Node 18+; no `npm install` (zero dependencies).
4. The panel must be Linux x86_64. The static binary is chosen so no glibc
   loader is required (Alpine/musl panels work).
5. Set `TZ=Asia/Jakarta` so dates and greetings match.
6. Fill `.env` (copy from `.env.example`). Without a session, the launcher pairs
   via `PAIRING_NUMBER`; with Turso configured it restores first.
7. Panel "Running" detection: open *Startup* → **Start Configuration** and set
   `done` to `oktz bot online` (the line printed when WhatsApp connects).
   Without it the server stays "Starting" even though the bot runs. You can
   also set `{}` so the panel marks Running as soon as the process starts.

Panel stop signals are forwarded to the binary; the binary's exit code becomes
the launcher's exit code.

## How it works

```mermaid
flowchart LR
  WA[WhatsApp] -->|multi-device events| WA_CRATE[oktz-wa<br/>wacore client]
  WA_CRATE --> ROUTER[oktz-router<br/>serialize + parse]
  ROUTER --> CMD[command parser]
  CMD --> GATES[permission / cooldown / energy]
  GATES --> REG[plugin registry<br/>linkme static]
  REG --> PLUGIN[plugin handler<br/>Ctx -> Reply]
  PLUGIN --> WA_CRATE
  PLUGIN <--> STORE[oktz-store<br/>JSON + SQLite]
  STORE <--> TURSO[(Turso snapshot)]
```

- **Compile-time registry.** `#[plugin]` expands to a `linkme` distributed
  slice. No dynamic loading, no manifest files. The root binary must reference
  the plugin crate or the linker drops the slice and the registry becomes empty.
- **One handler shape.** A plugin is `fn(Ctx) -> Reply`; `Reply` is a typed
  model (text, quote, image, video, audio, sticker, contacts, buttons, …), so
  the router owns message serialization.
- **Shared state via `Ctx`.** Download media, read/store user and group fields,
  send mentions, read config, translate strings, call HTTP, manage jadibot, and
  inspect quoted messages through explicit accessors.
- **Write-behind persistence.** Bot stores are JSON blobs mirrored to Turso;
  the whole session (SQLite DB + creds) is snapshotted so a panel can move
  machines without re-pairing.

## Project structure

```text
oktz-rs/
├── src/main.rs                  # binary entrypoint, allocator, subcommands
├── launcher.js                  # Node launcher: download, pair, signal handling
├── lib/
│   ├── oktz-core/               # config, env, errors, i18n, logging
│   ├── oktz-wa/                 # WhatsApp client wrapper, media, reply variants
│   ├── oktz-router/             # serialize, command parsing, gates, permissions
│   ├── oktz-plugin-api/         # Ctx, Reply, registry, sticker/ffmpeg helpers
│   ├── oktz-plugin-macros/      # #[plugin] proc macro
│   ├── oktz-store/              # JSON store, session DB, LowDB compatibility
│   └── oktz-scraper/            # ported scrapers (YouTube, Google, …)
├── plugin/
│   ├── src/lib.rs               # 34 category modules + registry test
│   ├── src/<category>/          # one module per command
│   └── examples/dump_keys.rs    # dump registered plugin keys
├── vendor/                      # patched wacore, whatsapp-rust, libsql, waproto
├── locales/                     # id.json, en.json (embedded in the binary)
├── assets/                      # fonts, images, audio, video
├── tests/                       # workspace integration tests
├── docs/
│   ├── superpowers/specs/       # design documents
│   ├── superpowers/plans/       # implementation plans
│   └── arsip/                   # archived design docs
├── database/                    # runtime DB (gitignored, persistent)
└── storage/session/             # creds + session (gitignored, persistent)
```

Plugin categories (34): `ai`, `anime`, `asupan`, `canvas`, `cek`, `clan`,
`download`, `ephoto`, `fun`, `game`, `games`, `group`, `info`, `islamic`,
`jpm`, `main`, `media`, `nsfw`, `owner`, `panel`, `primbon`, `pushkontak`,
`random`, `religi`, `rpg`, `search`, `stalker`, `sticker`, `store`, `tools`,
`tts`, `user`, `utility`, `vps`.

## Testing

CI runs `cargo test --workspace` plus a identity check; release runs the static
build. Locally:

```bash
cargo check --workspace                 # fastest iteration
cargo test --workspace                  # all crates, including plugin tests
cargo test --release -p oktz-plugins    # plugin suite, optimized
cargo test --release cekbaik            # one plugin by name filter
cargo test --test live_route            # workspace integration test
cargo clippy --release --all-targets
cargo fmt --check
node --test launcher.test.js            # launcher release-version logic
```

`Cargo.toml` sets `default-members = [".", "lib/*", "plugin"]`; without that,
`cargo test` at the root only tests the binary and thousands of plugin tests
silently do not run.

The registry test in `plugin/src/lib.rs` asserts that the registry has more
than 500 entries, that names are unique, and that every alias resolves. If a
plugin is not registered (`pub mod` missing) or the plugin crate is not linked,
this test fails first.

## Adding a plugin

A plugin is one file plus one `pub mod` line. Example
(`plugin/src/cek/hello.rs`):

```rust
use oktz_plugin_api::{Ctx, Reply, plugin};

#[plugin(
    name = "hello",
    alias = ["hi"],
    category = "cek",
    description = "Say hello",
    usage = ".hello <name>",
    example = ".hello Budi",
    cooldown = 5,
    energi = 0,
    is_group = false,
    is_private = false,
    is_owner = false,
    is_premium = false,
    is_admin = false,
    is_bot_admin = false
)]
pub fn hello(ctx: Ctx) -> Reply {
    let target = ctx.text.trim();
    if target.is_empty() {
        return Reply::text(format!("Usage: {}hello <name>", ctx.prefix));
    }
    Reply::text(format!("Hello, {target}!")).with_reaction("👋")
}
```

Register it in `plugin/src/cek/mod.rs` (or the category module file):

```rust
pub mod hello;
```

Checklist:

1. **Create the file** under an existing category: `plugin/src/<category>/<name>.rs`.
   Prefer a category that already exists; adding a new category also requires
   `pub mod <category>;` in `plugin/src/lib.rs`.
2. **Fill the attribute.** `name` is the command name; `alias` holds extra
   names; `category`, `description`, `usage`, and `example` feed `.menu` and
   help. Gates (`is_owner`, `is_premium`, `is_group`, `is_admin`, …) are
   enforced by the router before the handler runs.
3. **Return a `Reply`.** Use `Reply::text`, `.with_mentions(...)`,
   `.with_reaction(...)`, media variants, etc. Do not serialize messages
   yourself.
4. **Read input from `Ctx`.** `ctx.text`, `ctx.sender`, `ctx.mentioned`,
   `ctx.quoted()`, `ctx.download_media()`, `ctx.config()`, `ctx.tr("key")`,
   `ctx.http.call(...)`, and `ctx.user_field` / `ctx.group_field`.
5. **Add tests.** Put a `#[cfg(test)] mod tests` in the same file and drive the
   handler with a `Ctx { ..Default::default() }`; assert on `Reply` and on
   `find("name")` metadata, the same way `plugin/src/cek/cekbaik.rs` does.
6. **Run** `cargo test -p oktz-plugins <name>` and `cargo clippy --release
   --all-targets`.

New crate (not just a new category): add it to `Cargo.toml` dependencies, to
`plugin/Cargo.toml`, and reference one handler in `use_plugin_crates()` in
`src/main.rs`. That reference is what keeps the `linkme` slice alive.

Useful helpers live in `plugin/src/common.rs` (error template, percentage
rolls, Jakarta time, JS-truthiness) and `oktz_plugin_api` (stickers, brat,
ffmpeg, media fetch, HTTP).

## Configuration

All configuration comes from `.env` (copy `.env.example`), read by both the Rust
binary and the launcher. Complex JSON config can be passed through
`OKTZ_CONFIG_JSON`.

| Group | Keys |
| --- | --- |
| Owner / identity | `OWNER_NUMBERS`, `OWNER_NAME`, `BOT_NAME`, `BOT_VERSION`, `BOT_DEVELOPER`, `BOT_WEBSITE` |
| Pairing | `PAIRING_NUMBER`, `USE_PAIRING_CODE`, `OKTZ_PAIRING_CODE`, `SESSION_PAIRING_FALLBACK_TO_QR`, `SESSION_QR_*` |
| Database | `DATABASE_PATH`, `TURSO_URL`, `TURSO_AUTH_TOKEN`, `TURSO_SYNC_INTERVAL`, `TURSO_ENABLED` |
| Jadibot | `JADIBOT_MAX_TOTAL`, `JADIBOT_MAX_PER_USER`, `JADIBOT_MEM_GUARD_MB` |
| Stickers / channel | `STICKER_PACKNAME`, `STICKER_AUTHOR`, `SALURAN_ID`, `SALURAN_NAME`, `SALURAN_LINK` |
| Energy / anti-spam | `ENERGI_*`, `ANTI_SPAM_ENABLED`, `AUTO_WORK_*` |
| Logging | `OKTZ_LOG` (`off\|error\|warn\|info\|debug\|trace`, default `info`), `RUST_LOG` |
| Language | `OKTZ_LANG`, `OKTZ_I18N_CACHE`, `OKTZ_LOCALE_DIR` |
| API keys | `APIKEY_*`, `GROQ_API_KEY`, `OKTZ_HORDE_*`, `RULE34_*`, `DIGITALOCEAN_*` |
| Paths | `OKTZ_BIN`, `OKTZ_ASSETS_JSON`, `OKTZ_PAYMENT_JSON`, `OKTZ_DONASI_JSON`, `OKTZ_MESSAGES_JSON` |

`OKTZ_LOG=off` silences tracing entirely. Invalid or missing values fall back to
built-in defaults; the bot does not crash on malformed optional keys.

## Internationalization

System text comes from per-language catalogs: `locales/id.json` and
`locales/en.json` are embedded in the binary. `OKTZ_LANG` sets the startup
default; group admins can override it per group with `.lang en`, `.lang id`, or
`.lang reset`. `.lang` without arguments shows the active language and the code
list.

To add a language, drop `locales/<code>.json` (format `{"key": "text"}`) next
to the panel; `OKTZ_LOCALE_DIR` can point elsewhere. Catalogs load lazily with
an LRU cache (`OKTZ_I18N_CACHE`, default 4); the default language is never
evicted. Missing files or broken JSON fall back to `en`, then `id`, instead of
crashing. Untranslated keys automatically use the Indonesian text, so a new
language can be filled in gradually.

## Building from source

The release binary is statically linked so panels without a glibc loader can
run it:

```bash
RUSTFLAGS="-C target-feature=+crt-static" \
  cargo build --release --target x86_64-unknown-linux-gnu
cp target/x86_64-unknown-linux-gnu/release/oktz bin/oktz
```

Release profile optimizes for size: `opt-level = "z"`, `lto = "fat"`,
`codegen-units = 1`, `strip = true`, `panic = "unwind"` (unwind keeps
`catch_unwind` able to isolate a failing plugin handler). CI overrides LTO to
`thin` and codegen units to 16 for build speed.

`vendor/` carries patched crates (static `wacore`, minimal `<biz>` payload,
sound-sticker field, single SQLite copy). Read the comments in `Cargo.toml`
before changing them.

## Maintenance and releases

Commit identity is enforced for both author and committer:

```text
OktzO <oktznih@outlook.com>
```

Enable the hook once per workspace:

```bash
git config core.hooksPath .githooks
```

Release flow:

1. Commit with a clear message (`feat:`, `fix:`, `chore:`).
2. Push to `main` / `master`. CI runs the identity check,
   `cargo test --workspace`, and `cargo build --workspace`.
3. Push a `v*` tag. `release.yml` builds and uploads:
   - `oktz-linux-x64-static` (primary, static)
   - `oktz-linux-x64` (fallback, dynamic)
   - `ffmpeg-linux-x64-static.gz` + `.sha256`
   - `yt-dlp-linux-x64` + `.sha256`
4. Verify the workflow succeeded and the release assets are current.

The launcher downloads only when the cached tag differs, so a release is what
actually ships behavior changes to panels. Never commit secrets.

## Known limits

- Welcome/goodbye supports text only (type 1); card/album types 2..8, promote
  and demote banners, and newsletter badges are not implemented.
- Some legacy JS plugins are not ported yet (specific AI, stalker, game, and
  archive plugins); stub plugins are not registered.
- Jadibot is centralized and premium-only: max 2 numbers per user, global cap
  via `.setjadibotlimit` or `JADIBOT_MAX_TOTAL` (default 8). Sessions are stored
  under `main:jadibot:<owner>:<number>` and dropped when premium expires;
  `JADIBOT_MEM_GUARD_MB` (default 700, 0 = off) stops a session when RSS is too
  high. Pairing codes expire in 3 minutes; failed pairings are logged out
  automatically. `.jadibot` replies include a **Cancel** button, same as
  `.bataljadibot <number>`.
- Turso stores the bot DB (JSON blob per store in the `stores` table) and whole
  session snapshots (`session_state` scope `main`: gzipped+base64 SQLite DB,
  `creds.json`, `.ident` marker), written periodically by the Rust bot and read
  by the launcher when the local files are gone. Logout deletes the snapshot
  (backup under `purged-<ts>` for 24 hours). Legacy `session_creds` /
  `session_keys` tables are no longer used.
- QR pairing prints the payload; it is not rendered as a QR image.

## Documentation

- [`docs/superpowers/specs/`](docs/superpowers/specs) — design documents for
  implemented features.
- [`docs/superpowers/plans/`](docs/superpowers/plans) — implementation plans.
- [`docs/arsip/`](docs/arsip) — archived designs kept for context.
- [`AGENTS.md`](AGENTS.md) — repository conventions for contributors and agents.

<div align="center">

**[Bahasa Indonesia](README.id.md)** · Built with Rust 🦀

</div>
