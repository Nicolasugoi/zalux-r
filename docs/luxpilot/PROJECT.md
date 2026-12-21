# LuxPilot — Project Overview

## Goal & Vision
**LuxPilot** is a pure-Rust AI message-aggregation and reply-assist copilot embedded inside a fork of `todo-laterx/zalux-r` (`Nicolasugoi/zalux-r`, branch `luxpilot`). It connects **strictly over localhost HTTP/JSON** (no merged codebases) to the companion **Real Estate Operations Platform** (`http://127.0.0.1:8765`), and is expanding to support explicit per-conversation AI access toggles and read-only JSONL export for **Muse AI**.

## Core Philosophy & Constraints
- **Minimal upstream diff:** Keep all LuxPilot code inside `src/luxpilot.rs` with tiny hooks across ~10 upstream files so future `origin/main` merges stay easy.
- **Pure Rust + GPUI:** Never introduce Electron/WebView, never block the GPUI UI thread (all HTTP/SQLite/file IO runs on Tokio), and keep zero new Cargo dependencies beyond `"net", "io-util"` on `tokio`.
- **Privacy & anti-abuse:**
  - Passive read-only for `ingest_room`; **no bulk spam or automated mass messaging**.
  - Explicit broker action required before sending in `customer_chat` (rate-limited loopback send: `1 msg / 1.5s`, max `12/min`).
  - Never commit or log Zalo cookies, `secret_key`, bearer tokens (`luxpilot_bearer_v1`), or real thread/customer IDs.
  - Default unmapped threads to `"ignore"` (explicit per-conversation consent).
- **Cloud builds only:** No local CMake/NASM/Strawberry Perl installs and no Cargo `target/` inside OneDrive. Build/test via GitHub Actions on branch `luxpilot` (`windows-latest` release artifact deployed to `D:\zalux-r-windows-x64\zalux-r.exe`).
- **Keep `main` clean:** Never open or merge a PR from `luxpilot` into `main`; sync `main` with upstream `todo-laterx/zalux-r`, then merge `origin/main` into `luxpilot`.

## Scope & Non-Goals
**In scope**
- Non-blocking `tap_events()` wrapper in `src/api.rs` (bounded `256` Tokio worker, 512-entry dedup).
- Hot-reloaded `luxpilot.json` config (3s mtime check) + read-only `luxpilot.threads.json` catalog.
- On-demand + auto `AI Suggest` pill (`src/ui/composer.rs`) calling `POST http://127.0.0.1:8765/api/inquiries/suggest` with 1-click Insert / Send / Copy / Dismiss and `POST /api/inquiries/feedback` on edited send.
- Loopback server `127.0.0.1:8766` (bearer-authenticated via Windows Credential Manager `luxpilot_bearer_v1`):
  - `GET /api/bridge/health` (unauthenticated status)
  - `GET /api/bridge/threads`
  - `GET/PUT /api/bridge/routes`
  - `GET /api/bridge/messages` (SQLCipher `history_local` pull, `403` on `"ignore"`)
  - `POST /api/bridge/send` (`customer_chat` only, rate-limited)
- Updater guard (`src/system/updater.rs`: `can_self_replace() -> false`) so auto-updates notify without overwriting LuxPilot.
- **Next feature:** Per-conversation composer AI permission toggle (`Off` / `Read` / `Reply`) writing directly to `luxpilot.json`, plus incremental daily JSONL export for Muse AI (per `zalo-message-reading-and-scanning.md`).

**Non-goals**
- Merging `zalux-r` and `Real_estate` codebases.
- Automated mass outreach, cold blasting, or unapproved auto-sending.
- Modifying upstream Zalux Sidebar context menus when a composer toggle suffices.
- Storing Zalo credentials or session tokens in plaintext.

## Architecture & Assets
| Component | Path / Endpoint | Role |
|---|---|---|
| Core bridge module | `src/luxpilot.rs` | Config, event tap, HTTP client, `:8766` server, composer pill & suggestion bar |
| Keyring helper | `crates/zalo-app/src/vault.rs` | Stores `luxpilot_bearer_v1` in OS Credential Manager |
| Event hook | `src/api.rs` | `tap_events()` wrapper on `take_events()` |
| State & UI hooks | `src/app/store.rs`, `src/app/events.rs`, `src/app/chat_actions.rs`, `src/ui/composer.rs` | Suggestion state, `luxpilot-suggest` event, thread catalog refresh, composer UI |
| Update & CI guards | `src/system/updater.rs`, `.github/workflows/ci.yml`, `src/main.rs`, `Cargo.toml` | Prevent self-replace, run CI on `[main, luxpilot]`, `tokio` features |
| Runtime config (local) | `%APPDATA%\me.zalo.lite.unofficial\luxpilot.json` | Active routing rules, `enabled`, `reply_language`, `default_1on1_mode` |
| Portable deploy (local) | `D:\zalux-r-windows-x64\zalux-r.exe` | Deployed Windows build (`zalux-r.orig.exe` backup preserved) |
| Companion backend | `Real_estate` (`http://127.0.0.1:8765`) | Separate repo exposing `/api/inquiries/suggest` & `/api/inquiries/feedback` |
| Muse export spec | `zalo-message-reading-and-scanning.md` | Daily JSONL schema, manifest, cursor, and validation rules |

## Key Config Schema (`luxpilot.json`)
- `enabled`: `bool` (starts `:8766` server when `true`)
- `real_estate_base_url`: `"http://127.0.0.1:8765"`
- `bind_addr`: `"127.0.0.1:8766"`
- `default_1on1_mode`: `"ignore"` (default) | `"customer_chat"`
- `reply_language`: `"vi"` (default) | `"en"` | `"auto"`
- `ingest_include_self`: `bool` (default `false`)
- `ingest_max_age_secs`: `u64` (default `86400`)
- `suggest_max_age_secs`: `u64` (default `300`)
- `routes`: `Vec<{ group_id, group_name, owner_label, source_tag, mode: "ingest_room" | "customer_chat" | "ignore" }>`

## AI Reading Guide
1. Read `AGENTS.md` (upstream Zalux rules) and `docs/luxpilot/HANDOFF.md` (current state & next step).
2. Read `docs/luxpilot/PROJECT.md` (this file) and `docs/luxpilot/DECISIONS.md` before changing architecture or adding UI.
3. Read `zalo-message-reading-and-scanning.md` when working on Muse JSONL export.
4. Read `src/luxpilot.rs` and `src/ui/composer.rs` (only around `luxpilot` hooks) for exact implementation details.
