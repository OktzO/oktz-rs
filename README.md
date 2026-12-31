<div align="center">

# oktz-rs

**Modular Rust WhatsApp bot engine with compile-time plugins, multi-language support, and Turso database backup.**

<p>
  <a href="https://github.com/OktzO/oktz-rs/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/OktzO/oktz-rs/ci.yml?branch=main&style=flat&logo=githubactions&logoColor=white&label=CI&labelColor=18181b" alt="CI Status" /></a>
  <a href="https://github.com/OktzO/oktz-rs/releases/latest"><img src="https://img.shields.io/github/v/release/OktzO/oktz-rs?style=flat&logo=github&logoColor=white&label=release&labelColor=18181b&color=0ea5e9" alt="Latest Release" /></a>
  <a href="LICENSE"><img src="https://img.shields.io/github/license/OktzO/oktz-rs?style=flat&logo=opensourceinitiative&logoColor=white&label=license&labelColor=18181b&color=14b8a6" alt="License" /></a>
  <a href=".github/workflows/release.yml"><img src="https://img.shields.io/badge/linux-x86__64%20static-475569?style=flat&logo=linux&logoColor=white&labelColor=18181b" alt="Platform Linux x86_64 Static" /></a>
  <br />
  <a href="Cargo.toml"><img src="https://img.shields.io/badge/rust-1.95%2B-ea580c?style=flat&logo=rust&logoColor=white&labelColor=18181b" alt="Rust 1.95+" /></a>
  <a href="package.json"><img src="https://img.shields.io/badge/node-18%2B-16a34a?style=flat&logo=nodedotjs&logoColor=white&labelColor=18181b" alt="Node.js 18+" /></a>
  <a href="lib/oktz-wa"><img src="https://img.shields.io/badge/WhatsApp-multi--device-25D366?style=flat&logo=whatsapp&logoColor=white&labelColor=18181b" alt="WhatsApp Multi-Device" /></a>
  <a href="plugin/src"><img src="https://img.shields.io/badge/plugins-800%2B-8b5cf6?style=flat&labelColor=18181b" alt="800+ Plugins" /></a>
  <a href="locales"><img src="https://img.shields.io/badge/locales-id%20%7C%20en-f59e0b?style=flat&logo=googletranslate&logoColor=white&labelColor=18181b" alt="Locales ID | EN" /></a>
</p>

<p>
  <a href="#quick-start">Quick Start</a> &nbsp;·&nbsp;
  <a href="#how-it-works">How It Works</a> &nbsp;·&nbsp;
  <a href="#pterodactyl-panel">Pterodactyl</a> &nbsp;·&nbsp;
  <a href="#project-structure">Structure</a> &nbsp;·&nbsp;
  <a href="#adding-a-plugin">Plugins</a> &nbsp;·&nbsp;
  <a href="#configuration">Config</a> &nbsp;·&nbsp;
  <a href="#building-from-source">Build</a>
</p>

<p>
  <strong>English</strong> &nbsp;|&nbsp; <a href="README.id.md">Bahasa Indonesia</a>
</p>

</div>

---

## Overview

`oktz-rs` is a standalone Rust WhatsApp bot engine. Rust is the single source of truth for behavior: every command runs as a strongly typed plugin compiled directly into a single static binary with per-plugin permissions, cooldowns, and energy gates. Node.js is only a thin bootstrap for hosting panels, not a plugin runtime.

This repository **never commits compiled binaries**. On first boot, the zero-dependency `launcher.js` fetches the latest static Linux `x86_64` binary from GitHub Releases into `bin/oktz`, keeping clones lightweight and letting hosting panels run without a Rust toolchain.

<table>
  <tr>
    <td width="50%" valign="top">
      <strong>Compile-Time Plugin Registry</strong><br />
      Over <strong>800 commands</strong> across 34 categories linked statically via <code>linkme</code>—zero runtime scanning or manifest files.
    </td>
    <td width="50%" valign="top">
      <strong>Zero-Toolchain Deployment</strong><br />
      Static Linux <code>x86_64</code> binary (<code>+crt-static</code>) auto-downloaded by a zero-dependency Node.js launcher. Works on Alpine/musl panels.
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <strong>Fault-Isolated &amp; Memory-Tuned</strong><br />
      Plugin handlers run behind <code>catch_unwind</code> so panics never kill the bot, paired with <code>jemalloc</code> (5s decay) to stop RSS memory creep.
    </td>
    <td width="50%" valign="top">
      <strong>Cloud-Backed Database Backup</strong><br />
      Relational SQLite rows backed up row-level to Turso via outbox with retry, dedupe, and final flush on shutdown.
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <strong>Built-In Internationalization</strong><br />
      Embedded <code>id</code> and <code>en</code> catalogs with per-group <code>.lang</code> switching, lazy LRU caching, and graceful fallback chains.
    </td>
    <td width="50%" valign="top">
      <strong>Centralized Jadibot</strong><br />
      Premium multi-session support with per-user &amp; global caps, RSS memory guards, 3-minute pairing expiry, and interactive cancel buttons.
    </td>
  </tr>
</table>

---

## How It Works

```mermaid
%%{init: {'themeVariables': {'fontSize': '16px'}, 'flowchart': {'nodeSpacing': 50, 'rankSpacing': 50, 'padding': 22, 'curve': 'basis'}}}%%
flowchart TD
  subgraph IN["Transport"]
    direction LR
    WA(["WhatsApp"]) -->|"multi-device events"| WA_CRATE["oktz-wa<br/>wacore client"]
  end

  subgraph PIPE["Routing Pipeline"]
    direction LR
    ROUTER["oktz-router<br/>serialize + parse"] --> CMD["command parser"] --> GATES["permission / cooldown / energy"]
  end

  subgraph EXEC["Plugin Engine"]
    direction LR
    REG["plugin registry<br/>linkme static"] --> PLUGIN["plugin handler<br/>Ctx -> Reply"]
  end

  subgraph DATA["Persistence"]
    direction LR
    STORE[("SQLite relational<br/>oktz.db")] <--> TURSO[("Turso row-level backup")]
  end

  WA_CRATE --> ROUTER
  GATES --> REG
  PLUGIN -->|"Reply"| WA_CRATE
  PLUGIN <--> STORE

  classDef primary fill:#0a0a0a,stroke:#ffffff,stroke-width:2px,color:#ffffff
  classDef node fill:#171717,stroke:#a3a3a3,stroke-width:1.5px,color:#f5f5f5

  class WA,PLUGIN,TURSO primary
  class WA_CRATE,ROUTER,CMD,GATES,REG,STORE node

  style IN fill:transparent,stroke:#737373,stroke-width:1px,stroke-dasharray: 4 4
  style PIPE fill:transparent,stroke:#737373,stroke-width:1px,stroke-dasharray: 4 4
  style EXEC fill:transparent,stroke:#737373,stroke-width:1px,stroke-dasharray: 4 4
  style DATA fill:transparent,stroke:#737373,stroke-width:1px,stroke-dasharray: 4 4
```

- **Compile-time registry.** `#[plugin]` expands into a `linkme` distributed slice—no dynamic loading and no manifest files. The root binary must reference the plugin crate (`use_plugin_crates()`), or the linker strips the slice and the registry becomes empty.
- **One handler shape.** Every plugin is `fn(Ctx) -> Reply`; `Reply` is a strongly typed model (text, quote, image, video, audio, sticker, contacts, buttons, …), so wire serialization stays owned by the router and `oktz-wa`.
- **Shared state via `Ctx`.** Download media, read/write user and group fields, send mentions, read config, translate strings, call HTTP, manage jadibot, and inspect quoted messages through explicit accessors.
- **Write-behind persistence.** Relational SQLite (`<database.path>/oktz.db`) is the source of truth; `StoreContext` reads rows through PK/index lookups with bounded caches. Typed mutations update targeted rows/columns; legacy `SetUser`/`SetGroup`/`SetSetting` adapters still rewrite the affected parent/collection rows. Changed parent rows are mirrored to Turso through `sync_outbox`; `oktz.db` itself is not uploaded as a file snapshot, while other non-relational SQLite files may use compressed `VACUUM INTO` snapshots. WhatsApp session credentials/ratchet DB stay local-only.

---

## Quick Start

**Requirements:** Linux `x86_64`, Node.js `18+`, and a WhatsApp account to pair.

```bash
git clone https://github.com/OktzO/oktz-rs
cd oktz-rs
cp .env.example .env      # configure at least OWNER_NUMBERS and PAIRING_NUMBER
node launcher.js          # local creds -> pairing -> run
```

### Launcher Modes

| Command | Behavior |
| --- | --- |
| `node launcher.js` | Runs the default bootstrap flow (see below). |
| `node launcher.js pair-code 628xxx` | Forces pairing code authentication for a specific phone number. |
| `node launcher.js pair-qr` | Forces QR code pairing mode. |
| `node launcher.js verify-db <path>` | Validates legacy JSON files still present in `<path>` (migration aid, not the relational DB). |

### Default Startup Flow

1. **Local session found** — `storage/session/creds.json` exists and is paired → `oktz boot` starts the bot immediately.
2. **Fresh pairing** — No local session → the Rust `boot` command runs pairing code (or QR when `USE_PAIRING_CODE=false`), saves `creds.json`, then starts. WhatsApp session is not backed up to Turso.

> [!IMPORTANT]
> After pairing, credentials live in `storage/session/creds.json` and the Signal ratchet session lives in `database/wa/oktz-run.db`. Make sure **both directories are persistent** across restarts.

<details>
<summary><strong>Binary Resolution, Auto-Updates &amp; Offline Installation</strong></summary>

- **Lookup order:** `launcher.js` checks `bin/oktz`, then `target/release/oktz`. If neither exists, it downloads `oktz-linux-x64-static` from the latest GitHub Release (falling back to `oktz-linux-x64`). Override the path anytime with `OKTZ_BIN=/path/to/oktz`.
- **Rate-limit-safe version checks:** The latest tag is resolved first via the `releases/latest` HTTP redirect, falling back to the GitHub REST API if needed (shared panel IPs frequently hit `403` API limits). The active tag is cached in `bin/.oktz-versi`; a new tag triggers an automatic re-download. If GitHub is unreachable, the existing binary continues running normally.
- **Offline / manual install:** Download `oktz-linux-x64-static` from the [Releases](https://github.com/OktzO/oktz-rs/releases/latest) page, place it at `bin/oktz`, and run `chmod +x bin/oktz`.

</details>

---

## Pterodactyl Panel

`oktz-rs` is designed to drop straight into standard **Node.js eggs** on Linux `x86_64` panels (including Alpine/musl containers—no glibc loader required).

| Setting | Recommended Value |
| --- | --- |
| **Startup Command** | `node launcher.js` (or `npm start`) |
| **Runtime** | Node.js `18+` — zero dependencies, no `npm install` needed |
| **Timezone** | `TZ=Asia/Jakarta` (aligns timestamps and greeting plugins) |
| **Start Configuration (`done`)** | `oktz bot online` (or `{}` to mark Running immediately) |

1. Upload or clone this repository into the server directory.
2. Copy `.env.example` to `.env` and fill in your credentials (`PAIRING_NUMBER` for fresh pairing, or `TURSO_*` for automatic database backup).
3. Start the server—panel stop signals are forwarded cleanly to the Rust binary, and the binary's exit code is mirrored as the launcher's exit code.

> [!TIP]
> Open **Startup → Start Configuration** and set `done` to `oktz bot online` (the line printed once WhatsApp connects). Without it, Pterodactyl will stay stuck on *Starting* even while the bot is online. Setting `{}` also marks the server *Running* as soon as the process launches.

---

## Project Structure

```text
oktz-rs/
├── src/main.rs                  # Binary entrypoint, jemalloc setup, subcommands
├── launcher.js                  # Thin zero-dep Node bootstrap: download, assets, signal relay
├── lib/
│   ├── oktz-core/               # Config, env parsing, errors, i18n, logging
│   ├── oktz-wa/                 # WhatsApp transport, boot/pairing, media, typed Reply variants
│   ├── oktz-router/             # Event serializer, command parser, gates, permissions
│   ├── oktz-plugin-api/         # Ctx, Reply, registry, sticker/ffmpeg/HTTP helpers
│   ├── oktz-plugin-macros/      # #[plugin] procedural macro
│   ├── oktz-store/              # Legacy JSON helper, session DB, Turso backup
│   └── oktz-scraper/            # Native Rust scrapers (YouTube, X/Twitter, Google, …)
├── plugin/
│   ├── src/lib.rs               # 34 category modules + compile-time registry test
│   ├── src/<category>/          # One self-contained module per command
│   └── examples/dump_keys.rs    # Utility to dump all registered plugin keys
├── vendor/                      # Patched wacore, whatsapp-rust, libsql, waproto
├── locales/                     # Embedded modular id/en catalogs (locales/{id,en}/*.json)
├── assets/                      # Fonts, images, audio, video
├── tests/                       # Workspace integration tests
├── docs/                        # Architecture and developer documentation
├── database/                    # Runtime SQLite & store DB (gitignored, persistent)
└── storage/session/             # Pairing creds & session markers (gitignored, persistent)
```

### Plugin Categories (34)

| Domain | Categories |
| --- | --- |
| **Core & Administration** | `main`, `info`, `owner`, `group`, `user`, `panel`, `vps` |
| **Media & Creation** | `download`, `media`, `sticker`, `canvas`, `ephoto`, `tts` |
| **AI, Search & OSINT** | `ai`, `search`, `stalker`, `tools`, `utility` |
| **Entertainment & Games** | `fun`, `game`, `games`, `rpg`, `clan`, `cek`, `random`, `primbon` |
| **Community & Commerce** | `store`, `jpm`, `pushkontak` |
| **Content & Lifestyle** | `anime`, `asupan`, `islamic`, `religi`, `nsfw` |

---

## Adding a Plugin

Every plugin is **one Rust file** plus **one `pub mod` export**.

**1. Create the handler** (e.g., `plugin/src/cek/hello.rs`):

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

**2. Export the module** in `plugin/src/cek/mod.rs`:

```rust
pub mod hello;
```

### Authoring Checklist

1. **Place the file** in an existing category (`plugin/src/<category>/<name>.rs`). Adding a brand-new category also requires `pub mod <category>;` in `plugin/src/lib.rs`.
2. **Declare metadata & gates** in `#[plugin(...)]`. `name`, `alias`, `category`, `description`, `usage`, and `example` automatically populate `.menu` and help screens; gates (`is_owner`, `is_premium`, `is_group`, `is_admin`, `is_bot_admin`, `cooldown`, `energi`) are enforced by the router before execution.
3. **Return a typed `Reply`** (`Reply::text`, `.with_mentions(...)`, `.with_reaction(...)`, media variants, etc.). Never manually serialize wire messages.
4. **Consume inputs via `Ctx`** (`ctx.text`, `ctx.sender`, `ctx.mentioned`, `ctx.quoted()`, `ctx.download_media()`, `ctx.config()`, `ctx.tr("key")`, `ctx.http.call(...)`, `ctx.user_field` / `ctx.group_field`). Shared utilities live in `plugin/src/common.rs` and `oktz_plugin_api`.
5. **Write unit tests** inside `#[cfg(test)] mod tests` using `Ctx { ..Default::default() }`, asserting both the returned `Reply` and `find("name")` metadata (see `plugin/src/cek/cekbaik.rs` for reference).
6. **Verify locally** with `cargo test -p oktz-plugins <name>` and `cargo clippy --release --all-targets`.

> [!WARNING]
> If you introduce a **new plugin crate** (not just a new category), you must add it to `Cargo.toml` and `plugin/Cargo.toml`, and reference at least one handler inside `use_plugin_crates()` in `src/main.rs`—otherwise the linker strips the crate and its `linkme` registry entries disappear.

---

## Configuration

All runtime settings are loaded from `.env` (copy from `.env.example`) and shared between the Rust binary and `launcher.js`. Structured JSON overrides can be injected via `OKTZ_CONFIG_JSON`.

| Group | Environment Keys |
| --- | --- |
| **Owner & Identity** | `OWNER_NUMBERS`, `OWNER_NAME`, `BOT_NAME`, `BOT_VERSION`, `BOT_DEVELOPER`, `BOT_WEBSITE` |
| **Pairing** | `PAIRING_NUMBER`, `USE_PAIRING_CODE`, `OKTZ_PAIRING_CODE`, `SESSION_PAIRING_FALLBACK_TO_QR`, `SESSION_QR_*` |
| **Database & Turso** | `DATABASE_PATH`, `TURSO_URL`, `TURSO_AUTH_TOKEN`, `TURSO_SYNC_INTERVAL`, `TURSO_ENABLED` |
| **Jadibot** | `JADIBOT_MAX_TOTAL`, `JADIBOT_MAX_PER_USER`, `JADIBOT_MEM_GUARD_MB` |
| **Stickers & Channel** | `STICKER_PACKNAME`, `STICKER_AUTHOR`, `SALURAN_ID`, `SALURAN_NAME`, `SALURAN_LINK` |
| **Energy & Anti-Spam** | `ENERGI_*`, `ANTI_SPAM_ENABLED`, `AUTO_WORK_*` |
| **Logging** | `OKTZ_LOG` (`off\|error\|warn\|info\|debug\|trace`, default `info`), `RUST_LOG` |
| **Language (i18n)** | `OKTZ_LANG`, `OKTZ_I18N_CACHE`, `OKTZ_LOCALE_DIR` |
| **External API Keys** | `APIKEY_*`, `GROQ_API_KEY`, `GITHUB_TOKEN`, `OKTZ_HORDE_*`, `RULE34_*`, `DIGITALOCEAN_*` |
| **Custom Paths** | `OKTZ_BIN`, `OKTZ_ASSETS_JSON`, `OKTZ_PAYMENT_JSON`, `OKTZ_DONASI_JSON`, `OKTZ_MESSAGES_JSON` |

> [!NOTE]
> Set `OKTZ_LOG=off` to disable tracing unless `RUST_LOG` explicitly overrides it. Missing or malformed optional values generally fall back to defaults, but an explicitly malformed `OKTZ_CONFIG_JSON`/`config.json` returns a config error and aborts boot.

---

## Internationalization

System copy is powered by per-language JSON catalogs. The modular `locales/id/` and `locales/en/` catalogs are embedded directly into the binary.

| Command | Action |
| --- | --- |
| `.lang` | Displays the active language and available locale codes. |
| `.lang en` / `.lang id` | Overrides the language for the current group (admin only). |
| `.lang reset` | Resets the group back to the global `OKTZ_LANG` default. |

- **Adding custom locales:** Drop `locales/<code>.json` (`{"key": "text"}`) or `locales/<code>/*.json` next to the bot (or point `OKTZ_LOCALE_DIR` elsewhere).
- **Lazy LRU caching:** External catalogs load on demand into an LRU cache (`OKTZ_I18N_CACHE`, default `0` = auto `min(4, available languages)`, currently `2` for embedded `id` + `en`); the startup default is pinned and never evicted.
- **Zero-crash fallback chain:** Missing files or invalid JSON fall back cleanly (`custom → en → id`), and untranslated keys inherit the Indonesian string so new languages can be translated incrementally.

---

## Testing

CI runs `cargo test --workspace` alongside commit-identity verification, while releases run the static build pipeline.

```bash
# Fast compilation & lint checks
cargo check --workspace
cargo clippy --release --all-targets
cargo fmt --check

# Rust test suites
cargo test --workspace                  # all crates, including plugin tests
cargo test --release -p oktz-plugins    # optimized plugin suite
cargo test --release cekbaik            # filter by single plugin name
cargo test --test live_route            # workspace integration test

# Node.js launcher tests
node --test launcher.test.js            # release-version & download logic
```

> [!NOTE]
> `Cargo.toml` configures `default-members = [".", "lib/*", "plugin"]` so running `cargo test` at the workspace root exercises every crate instead of silently skipping the plugin suite. The registry test in `plugin/src/lib.rs` asserts **500+ registered entries** and unique names—catching missing `pub mod` declarations or unlinked crates immediately; alias lookups are tested per plugin, not exhaustively in the registry test.

---

## Building from Source

Release artifacts are statically linked (`+crt-static`) so containers without a glibc dynamic loader can execute the binary natively:

```bash
RUSTFLAGS="-C target-feature=+crt-static" \
  cargo build --release --target x86_64-unknown-linux-gnu
cp target/x86_64-unknown-linux-gnu/release/oktz bin/oktz
```

| Profile Setting | Value | Purpose |
| --- | --- | --- |
| `opt-level` | `"z"` | Optimizes binary size for fast panel downloads |
| `lto` | `"fat"` (`"thin"` in CI) | Maximum link-time optimization (`thin` + 16 units in CI for speed) |
| `codegen-units` | `1` (`16` in CI) | Tighter cross-module optimization |
| `strip` | `true` | Removes debug symbols from release binaries |
| `panic` | `"unwind"` | Preserves `catch_unwind` isolation around plugin handlers |

The `vendor/` directory holds patched upstream crates (static `wacore` with custom pairing alphabet, minimal `<biz>` payload, sound-sticker protobuf field, and single-copy SQLite linking with `libsql`). Read the inline notes in [`Cargo.toml`](Cargo.toml) before modifying any vendored crate.

---

## Maintenance & Releases

> [!IMPORTANT]
> Both **author** and **committer** identities are strictly enforced in CI as `OktzO <oktznih@outlook.com>`. Enable the local hook once per clone:
> ```bash
> git config core.hooksPath .githooks
> ```

### Release Pipeline

1. Commit changes with conventional prefixes (`feat:`, `fix:`, `chore:`). Never commit secrets.
2. Push to `main` / `master` — CI verifies commit identity, runs `cargo test --workspace`, and builds the workspace.
3. Push a `v*` tag — `.github/workflows/release.yml` compiles and publishes:
   - `oktz-linux-x64-static` *(primary static binary)*
   - `oktz-linux-x64` *(dynamic fallback)*
   - `ffmpeg-linux-x64-static.gz` + `.sha256`
   - `yt-dlp-linux-x64` + `.sha256`
   - `cf-solve-linux-x64.gz` + `.sha256`
   - `obscura-linux-x64.gz` + `.sha256`
   - `obscura-worker-linux-x64.gz` + `.sha256`
4. Verify the workflow completes and release assets are live. Because `launcher.js` updates whenever the cached tag changes, tagging a release is how updates roll out to panels.

---

## Known Limits

- **Welcome / Goodbye banners:** Text type `1`, image+caption type `2`, and interactive card+photo type `7` (with channel badge) are implemented; types `3..6`/`8` and promote/demote banners are not implemented.
- **Backup/reset commands:** `.resetdb`/`.hapusdata` create SQLite snapshots (`VACUUM INTO`) but currently do not clear all users/groups/clans. `.savedb` still targets legacy `database/db.json`; `.backupdb`/`.autobackup` are informational only and do not create an archive.
- **Obscura:** task-scoped browser process: `obscura mcp --http --port <ephemeral> --stealth` starts only when a task calls it, one tab per task, then cookies/tab are cleared and the process group is killed + waited; no idle cache, reaper thread, or persistent child state. Lifecycle lives in `lib/oktz-scraper/obscura.rs` and `plugin/src/nsfw/nekopoi.rs`.
- **Turnstile solver:** local `cf-solve` is spawned per task by `lib/oktz-scraper/turnstile.rs` (timeout + process-group kill + temp cleanup), used by `.betabanana` (`plugin/src/ai/betabanana.rs` + `oktz-scraper::ezmaker`), `.rch` (`plugin/src/tools/rch.rs` + `oktz-scraper::rch`), and Nekopoi DoodStream downloads (`plugin/src/nsfw/nekopoi.rs`). `launcher.js` installs `bin/cf-solve` from release assets; override with `OTKZ_TURNSTILE_SOLVER_PATH`. Requires Linux x86_64 glibc >= 2.34.
- **Plugin coverage:** Over 800 plugins are registered; commands that need unavailable external services or assets return their normal error path.
- **QR pairing display:** QR pairing prints the raw pairing payload to the console rather than rendering an ASCII/image QR code.
- **Jadibot guardrails:** Centralized and premium-only—max 2 numbers per user, global limit via `.setjadibotlimit` or `JADIBOT_MAX_TOTAL` (default `8`). Sessions live under `main:jadibot:<owner>:<number>` and auto-clean when premium expires. `JADIBOT_MEM_GUARD_MB` (default `700`, `0` = off) terminates sessions if RSS exceeds the cap. Pairing codes expire after 3 minutes with auto-logout on failure, and `.jadibot` replies include an interactive **Cancel** button (equivalent to `.bataljadibot <number>`).
- **Turso schema:** Bot data lives in relational SQLite `<database.path>/oktz.db` and mirrors rows through `sync_outbox` (CAS revision/updated_at/origin + tombstones). Typed mutations target affected rows; legacy `SetUser`/`SetGroup`/`SetSetting` adapters still rewrite the affected parent/collection rows, and only parent rows are enqueued to the outbox. `oktz.db` is not uploaded as a file snapshot; other non-relational SQLite files may be uploaded as compressed `VACUUM INTO` snapshots. Relational mode loads no full DB snapshot into RAM: reads use PK/index lookups with bounded caches and shutdown clears/shrinks caches. Legacy `stores`/JSON `database_files` artifacts are cleaned via `migration_cleanup`; WhatsApp session artifacts (`creds.json`, `oktz-run.db`, `session_state`) are not backed up or restored.

---

## Documentation

| Resource | Description |
| --- | --- |
| [`docs/architecture.md`](docs/architecture.md) | Rust architecture, boot flow, persistence, and contribution rules |
| [`docs/ios-menu.md`](docs/ios-menu.md) | Notes on WhatsApp iOS menu rendering behavior |

---

<div align="center">

**[Bahasa Indonesia](README.id.md)** &nbsp;·&nbsp; Built with Rust 🦀

</div>
