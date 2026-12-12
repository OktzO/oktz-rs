<div align="center">

<picture>
  <img src="assets/banner.svg" alt="oktz-rs — Modular Rust WhatsApp Bot Engine" width="100%" />
</picture>

<br />
<br />

<p>
  <a href="https://github.com/OktzO/oktz-rs/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/OktzO/oktz-rs/ci.yml?branch=main&style=for-the-badge&logo=githubactions&logoColor=white&label=CI&labelColor=0f172a" alt="CI Status" /></a>
  <a href="https://github.com/OktzO/oktz-rs/releases/latest"><img src="https://img.shields.io/github/v/release/OktzO/oktz-rs?style=for-the-badge&logo=github&logoColor=white&label=Release&labelColor=0f172a&color=0ea5e9" alt="Latest Release" /></a>
  <a href="LICENSE"><img src="https://img.shields.io/github/license/OktzO/oktz-rs?style=for-the-badge&logo=opensourceinitiative&logoColor=white&label=License&labelColor=0f172a&color=14b8a6" alt="License" /></a>
  <a href=".github/workflows/release.yml"><img src="https://img.shields.io/badge/Linux-x86__64%20Static-475569?style=for-the-badge&logo=linux&logoColor=white&labelColor=0f172a" alt="Platform Linux x86_64 Static" /></a>
</p>

<p>
  <a href="Cargo.toml"><img src="https://img.shields.io/badge/Rust-1.95%2B-ea580c?style=for-the-badge&logo=rust&logoColor=white&labelColor=0f172a" alt="Rust 1.95+" /></a>
  <a href="package.json"><img src="https://img.shields.io/badge/Node.js-18%2B-16a34a?style=for-the-badge&logo=nodedotjs&logoColor=white&labelColor=0f172a" alt="Node.js 18+" /></a>
  <a href="lib/oktz-wa"><img src="https://img.shields.io/badge/WhatsApp-Multi--Device-25D366?style=for-the-badge&logo=whatsapp&logoColor=white&labelColor=0f172a" alt="WhatsApp Multi-Device" /></a>
  <a href="plugin/src"><img src="https://img.shields.io/badge/Plugins-500%2B-8b5cf6?style=for-the-badge&labelColor=0f172a" alt="500+ Plugins" /></a>
  <a href="locales"><img src="https://img.shields.io/badge/Locales-ID%20%7C%20EN-f59e0b?style=for-the-badge&logo=googletranslate&logoColor=white&labelColor=0f172a" alt="Locales ID | EN" /></a>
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

`oktz-rs` is a ground-up Rust implementation of the legacy `ourin-md` WhatsApp bot. Rust is now the single source of truth for behavior—the legacy JavaScript codebase is no longer a compatibility target. Every command runs as a strongly typed plugin compiled directly into a single static binary with per-plugin permissions, cooldowns, and energy gates.

This repository **never commits compiled binaries**. On first boot, the zero-dependency `launcher.js` fetches the latest static Linux `x86_64` binary from GitHub Releases into `bin/oktz`, keeping clones lightweight and letting hosting panels run without a Rust toolchain.

<table>
  <tr>
    <td width="50%" valign="top">
      <strong>Compile-Time Plugin Registry</strong><br />
      Over <strong>500+ commands</strong> across 34 categories linked statically via <code>linkme</code>—zero runtime scanning or manifest files.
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
      <strong>Cloud-Backed Session Sync</strong><br />
      Local SQLite ratchet &amp; JSON stores mirrored write-behind to Turso, with full session snapshots for zero-re-pairing panel migrations.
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

The architecture splits cleanly into five layers: a zero-dependency bootstrap supervisor, a vendored WhatsApp multi-device transport, a gated command router, a statically linked plugin engine, and a write-behind persistence layer synced to Turso.

```mermaid
%%{init: {'flowchart': {'nodeSpacing': 55, 'rankSpacing': 55, 'padding': 20, 'curve': 'basis'}}}%%
flowchart TB
    subgraph L1["  1 · Bootstrap & Lifecycle  "]
        direction LR
        LAUNCHER["launcher.js<br/>Zero-dep Node 18+ supervisor<br/>Signal forwarding & auto-update"]
        RELEASE["GitHub Releases<br/>Static x86_64 binary (+crt-static)<br/>Tag resolution via HTTP redirect"]
        LAUNCHER <-->|"fetch latest tag<br/>into bin/oktz"| RELEASE
    end

    subgraph L2["  2 · WhatsApp Transport  "]
        direction LR
        WA(["WhatsApp Multi-Device<br/>Live events & encrypted media"])
        WA_CRATE["oktz-wa<br/>Vendored wacore client<br/>Media I/O & typed Reply renderer"]
        WA <-->|"multi-device<br/>protocol"| WA_CRATE
    end

    subgraph L3["  3 · Routing & Gate Pipeline (oktz-router)  "]
        direction LR
        SERIALIZE["Message Serializer<br/>Normalizes text, quotes<br/>& mentions"]
        PARSER["Command Parser<br/>Matches prefix, command<br/>& plugin aliases"]
        GATES["Gatekeeper<br/>Owner · Admin · Premium<br/>Cooldown · Energy · Anti-Spam"]
        SERIALIZE --> PARSER --> GATES
    end

    subgraph L4["  4 · Static Plugin Engine  "]
        direction LR
        REG["Compile-Time Registry<br/>linkme distributed slice<br/>500+ plugins · 34 categories"]
        PLUGIN["Isolated Plugin Handler<br/>fn(Ctx) -> Reply<br/>catch_unwind + jemalloc"]
        SERVICES["Shared Services<br/>oktz-core (i18n, config)<br/>oktz-plugin-api · oktz-scraper"]
        REG --> PLUGIN
        PLUGIN <--> SERVICES
    end

    subgraph L5["  5 · Persistence & Cloud Sync (oktz-store)  "]
        direction LR
        LOCAL[("Local Persistence<br/>SQLite ratchet (oktz-run.db)<br/>JSON stores & creds.json")]
        TURSO[("Turso Cloud Mirror<br/>Write-behind JSON blobs<br/>Gzipped session_state snapshots")]
        LOCAL <-->|"periodic sync &<br/>session snapshot"| TURSO
    end

    LAUNCHER ==>|"spawns & supervises"| WA_CRATE
    WA_CRATE ==>|"incoming events"| SERIALIZE
    GATES ==>|"dispatches"| REG
    PLUGIN -.->|"typed Reply"| WA_CRATE
    PLUGIN <-->|"user & group state"| LOCAL
    LAUNCHER -.->|"cold-start restore"| TURSO

    classDef boot fill:#0f172a,stroke:#38bdf8,stroke-width:2px,color:#f8fafc
    classDef wa fill:#052e16,stroke:#22c55e,stroke-width:2px,color:#f0fdf4
    classDef router fill:#1e1b4b,stroke:#818cf8,stroke-width:2px,color:#eef2ff
    classDef engine fill:#2e1065,stroke:#a855f7,stroke-width:2px,color:#faf5ff
    classDef handler fill:#431407,stroke:#fb923c,stroke-width:2.5px,color:#fff7ed
    classDef store fill:#042f2e,stroke:#2dd4bf,stroke-width:2px,color:#f0fdfa

    class LAUNCHER,RELEASE boot
    class WA,WA_CRATE wa
    class SERIALIZE,PARSER,GATES router
    class REG,SERVICES engine
    class PLUGIN handler
    class LOCAL,TURSO store
```

### Core Architectural Pillars

| Pillar | How It Works |
| --- | --- |
| **Compile-Time Registry** | `#[plugin]` expands into a `linkme` distributed slice—no dynamic loading and no external manifest files. The root binary explicitly references the plugin crate (`use_plugin_crates()`), preventing the linker from dead-stripping the slice. |
| **Single Typed Contract** | Every plugin shares one signature: `fn(Ctx) -> Reply`. `Reply` is a strongly typed model (text, quote, image, video, audio, sticker, contacts, buttons, etc.), keeping wire serialization owned strictly by the router and `oktz-wa`. |
| **Explicit Context (`Ctx`)** | Handlers never reach into globals. Media downloads, user/group fields, mentions, config, translations (`ctx.tr`), HTTP calls, jadibot controls, and quoted message inspection all flow through explicit `Ctx` accessors. |
| **Isolation & Memory Control** | Built with `panic = "unwind"` so `catch_unwind` isolates a failing plugin without crashing the process, paired with `tikv-jemallocator` (5s `dirty_decay_ms` / `muzzy_decay_ms` + background thread) so freed memory returns to the OS. |
| **Write-Behind Persistence** | Bot stores are JSON blobs mirrored asynchronously to Turso, while the entire WhatsApp session (`oktz-run.db` + `creds.json` + `.ident`) is periodically snapshotted so panels can migrate hosts without re-pairing. |

---

## Quick Start

**Requirements:** Linux `x86_64`, Node.js `18+`, and a WhatsApp account to pair.

```bash
git clone https://github.com/OktzO/oktz-rs
cd oktz-rs
cp .env.example .env      # configure at least OWNER_NUMBERS and PAIRING_NUMBER
node launcher.js          # local creds -> Turso restore -> pairing -> run
```

### Launcher Modes

| Command | Behavior |
| --- | --- |
| `node launcher.js` | Runs the default bootstrap flow (see below). |
| `node launcher.js pair-code 628xxx` | Forces pairing code authentication for a specific phone number. |
| `node launcher.js pair-qr` | Forces QR code pairing mode. |
| `node launcher.js verify-db <path>` | Inspects and verifies an existing SQLite session database. |

### Default Startup Flow

1. **Local session found** — `storage/session/creds.json` exists and is paired → starts the bot immediately (`run`).
2. **Turso restore** — No local session, but `TURSO_URL` and `TURSO_AUTH_TOKEN` are set → restores the `main` `session_state` snapshot (SQLite DB + creds + marker), writes `database/wa/oktz-run.db`, `creds.json`, and `.ident`, then starts (`run`).
3. **Fresh pairing** — No local session and no Turso → initiates pairing code (or QR when `USE_PAIRING_CODE=false`), saves `creds.json`, then starts (`run`).

> [!IMPORTANT]
> After pairing, credentials live in `storage/session/creds.json` and the Signal ratchet session lives in `database/wa/oktz-run.db`. Make sure **both directories are persistent** across restarts.

<details>
<summary><strong>Binary Resolution, Auto-Updates &amp; Offline Installation</strong></summary>

- **Lookup order:** `launcher.js` checks `bin/oktz`, then `target/release/oktz`. If neither exists, it downloads `oktz-linux-x64-static` from the latest GitHub Release (falling back to `oktz-linux-x64`). Override the path anytime with `OKTZ_BIN=/path/to/oktz`.
- **Rate-limit-safe version checks:** The latest tag is resolved via the `releases/latest` HTTP redirect rather than the GitHub REST API (shared panel IPs frequently hit `403` API limits). The active tag is cached in `bin/.oktz-versi`; a new tag triggers an automatic re-download. If GitHub is unreachable, the existing binary continues running normally.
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
2. Copy `.env.example` to `.env` and fill in your credentials (`PAIRING_NUMBER` for fresh pairing, or `TURSO_*` to auto-restore an existing session).
3. Start the server—panel stop signals are forwarded cleanly to the Rust binary, and the binary's exit code is mirrored as the launcher's exit code.

> [!TIP]
> Open **Startup → Start Configuration** and set `done` to `oktz bot online` (the line printed once WhatsApp connects). Without it, Pterodactyl will stay stuck on *Starting* even while the bot is online. Setting `{}` also marks the server *Running* as soon as the process launches.

---

## Project Structure

```text
oktz-rs/
├── src/main.rs                  # Binary entrypoint, jemalloc setup, subcommands
├── launcher.js                  # Zero-dep Node launcher: download, pair, signal relay
├── lib/
│   ├── oktz-core/               # Config, env parsing, errors, i18n, logging
│   ├── oktz-wa/                 # WhatsApp client wrapper, media, typed Reply variants
│   ├── oktz-router/             # Event serializer, command parser, gates, permissions
│   ├── oktz-plugin-api/         # Ctx, Reply, registry, sticker/ffmpeg/HTTP helpers
│   ├── oktz-plugin-macros/      # #[plugin] procedural macro
│   ├── oktz-store/              # JSON store, session DB, LowDB compatibility, Turso sync
│   └── oktz-scraper/            # Native Rust scrapers (YouTube, X/Twitter, Google, …)
├── plugin/
│   ├── src/lib.rs               # 34 category modules + compile-time registry test
│   ├── src/<category>/          # One self-contained module per command
│   └── examples/dump_keys.rs    # Utility to dump all registered plugin keys
├── vendor/                      # Patched wacore, whatsapp-rust, libsql, waproto
├── locales/                     # Embedded id.json & en.json catalogs
├── assets/                      # Fonts, images, audio, video, banner
├── tests/                       # Workspace integration tests
├── docs/
│   ├── superpowers/specs/       # Feature design specifications
│   ├── superpowers/plans/       # Implementation plans
│   └── arsip/                   # Archived design docs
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
| **External API Keys** | `APIKEY_*`, `GROQ_API_KEY`, `OKTZ_HORDE_*`, `RULE34_*`, `DIGITALOCEAN_*` |
| **Custom Paths** | `OKTZ_BIN`, `OKTZ_ASSETS_JSON`, `OKTZ_PAYMENT_JSON`, `OKTZ_DONASI_JSON`, `OKTZ_MESSAGES_JSON` |

> [!NOTE]
> Setting `OKTZ_LOG=off` disables tracing completely. Missing or malformed optional values automatically fall back to safe built-in defaults—the bot never crashes on bad optional config keys.

---

## Internationalization

System copy is powered by per-language JSON catalogs. Both `locales/id.json` and `locales/en.json` are embedded directly into the binary.

| Command | Action |
| --- | --- |
| `.lang` | Displays the active language and available locale codes. |
| `.lang en` / `.lang id` | Overrides the language for the current group (admin only). |
| `.lang reset` | Resets the group back to the global `OKTZ_LANG` default. |

- **Adding custom locales:** Drop `locales/<code>.json` (`{"key": "text"}`) next to the bot (or point `OKTZ_LOCALE_DIR` elsewhere).
- **Lazy LRU caching:** External catalogs load on demand into an LRU cache (`OKTZ_I18N_CACHE`, default `4`); the startup default is pinned and never evicted.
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
cargo test --workspace                  # all crates, including 500+ plugin tests
cargo test --release -p oktz-plugins    # optimized plugin suite
cargo test --release cekbaik            # filter by single plugin name
cargo test --test live_route            # workspace integration test

# Node.js launcher tests
node --test launcher.test.js            # release-version & download logic
```

> [!NOTE]
> `Cargo.toml` configures `default-members = [".", "lib/*", "plugin"]` so running `cargo test` at the workspace root exercises every crate instead of silently skipping the plugin suite. The registry test in `plugin/src/lib.rs` asserts **500+ registered entries**, unique names, and valid aliases—catching missing `pub mod` declarations or unlinked crates immediately.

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
4. Verify the workflow completes and release assets are live. Because `launcher.js` updates whenever the cached tag changes, tagging a release is how updates roll out to panels.

---

## Known Limits

- **Welcome / Goodbye banners:** Text-only (type `1`) is currently implemented; card/album types `2..8`, promote/demote banners, and newsletter badges are not yet implemented.
- **Legacy plugin parity:** A subset of legacy JS plugins (specific AI, stalker, game, and archive commands) has not been ported; stub plugins are intentionally left unregistered.
- **QR pairing display:** QR pairing prints the raw pairing payload to the console rather than rendering an ASCII/image QR code.
- **Jadibot guardrails:** Centralized and premium-only—max 2 numbers per user, global limit via `.setjadibotlimit` or `JADIBOT_MAX_TOTAL` (default `8`). Sessions live under `main:jadibot:<owner>:<number>` and auto-clean when premium expires. `JADIBOT_MEM_GUARD_MB` (default `700`, `0` = off) terminates sessions if RSS exceeds the cap. Pairing codes expire after 3 minutes with auto-logout on failure, and `.jadibot` replies include an interactive **Cancel** button (equivalent to `.bataljadibot <number>`).
- **Turso schema:** Bot stores are persisted as JSON blobs in the `stores` table, and full session snapshots live under `session_state` scope `main` (gzipped + base64 SQLite DB, `creds.json`, `.ident`), written periodically by the Rust binary and restored by `launcher.js` on cold start. Logout removes the snapshot (retaining a 24-hour `purged-<ts>` backup). Legacy `session_creds` / `session_keys` tables are retired.

---

## Documentation

| Resource | Description |
| --- | --- |
| [`docs/superpowers/specs/`](docs/superpowers/specs) | Design specifications for implemented features |
| [`docs/superpowers/plans/`](docs/superpowers/plans) | Step-by-step implementation plans |
| [`docs/arsip/`](docs/arsip) | Archived architecture & design records kept for historical context |
| [`AGENTS.md`](AGENTS.md) | Repository conventions and workflow rules for contributors and agents |

---

<div align="center">

**[Bahasa Indonesia](README.id.md)** &nbsp;·&nbsp; Built with Rust 🦀

</div>
