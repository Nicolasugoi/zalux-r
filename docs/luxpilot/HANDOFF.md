# LuxPilot — Session Handoff

- **Last updated:** `2026-12-23`
- **Source platform:** Antigravity
- **Baseline / Branch:** `Nicolasugoi/zalux-r` branch `luxpilot` (deployed commit `a1a0afc`, `v1.4.0 + LuxPilot` + 3-state AI permission toggle)
- **Status:** 3-state permission toggle is built, deployed to `D:\zalux-r-windows-x64\zalux-r.exe`, and `export_muse.py` exported 109 messages from 3 test threads. Live Muse customer reply consulting is **paused**; current priority is: (1) show the AI toggle on read-only/admin-only chats, and (2) add `auto_read_labels` auto-assignment to `AI: Read` for Muse real-estate listing ingestion.

## Completed
- Implemented `src/luxpilot.rs` and minimal hooks across `Cargo.toml`, `crates/zalo-app/src/vault.rs`, `src/api.rs`, `src/app/store.rs`, `src/app/events.rs`, `src/app/chat_actions.rs`, `src/ui/composer.rs`, `src/system/updater.rs`, `src/main.rs`, and `.github/workflows/ci.yml`.
- Merged upstream `v1.4.0` (`b9cbe38` → `8eb569f`), passed CI (`50723174018`: Linux, macOS, Windows) and Windows-only Release (`50729755938`, artifact `17408822445`).
- Deployed `D:\zalux-r-windows-x64\zalux-r.exe` (`131,752,448` bytes, SHA-256 `1F04214433FDB38DB18C210E9688275179AC48EEF26B773F4C77B10FF2113776`). Original backup `zalux-r.orig.exe` intact (`74CDEAEF...`).
- Verified live `GET http://127.0.0.1:8766/api/bridge/health` returned `{"ok":true,"tool":"LuxPilot","version":"0.1.0","logged_in":true,"routes_active":1}`.
- Implemented the **3-state per-conversation AI permission toggle** (`6c0c6cd`, borrow fix `6cf34db`) in `src/luxpilot.rs` and `src/ui/composer.rs`:
  - Shared `config_write_lock()` + `mutate_and_save_config_at()` wrapping `write_json_atomic()` and `ConfigCache` (reused by UI toggle, `PUT /api/bridge/routes`, and `refresh_config_if_changed()`).
  - `RouteMode::next_permission()` and `apply_thread_route_mode()` cycling `Off` (`ignore`, persisted explicitly) → `Read` (`ingest_room`, default `source_tag: "muse_export"`) → `Reply` (`customer_chat`, enables `AI Suggest` pill), preserving custom `owner_label` / non-empty `source_tag`.
  - Non-blocking `cycle_active_thread_permission()` on Tokio `spawn_blocking` via `spawn_bg`, clearing stale suggestions when leaving `Reply` and refreshing `luxpilot.threads.json`.
  - `render_permission_toggle()` (`AI: Off` / `AI: Read` / `AI: Reply`, EN/VI localized with tooltips) rendered next to `render_ai_pill` for all active non-Cloud/non-OA threads.
  - Added 2 unit tests (`permission_cycle_and_apply_route_mode`, `mutate_and_save_config_persists_atomically_and_updates_cache`).
- Verified CI run `50892972656` on `6cf34db`: Linux (`check, test, clippy`) **success**, Windows (`build, test, clippy`) **success**; macOS was **cancelled** while queued (15 min queue timeout, zero code errors).
- Reviewed `zalo-message-reading-and-scanning.md`: all required JSONL fields (`message_id`, `thread_id`, `thread_name`, `thread_type`, `sender_id`, `sender_name`, `is_self`, `sent_at` via existing `time` crate, `text`, `reply_to` via `quote.msg_id`) are already available with zero new crates.

- Deployed `D:\zalux-r-windows-x64\zalux-r.exe` (`132,443,648` bytes, SHA-256 `2B141B71FC90126FCBAA3DEE22A9D08108A7D45D85E2A112A8BE90F1BD043CF7`, Release run `50896437432`, artifact `17482055165`). Original backup `zalux-r.orig.exe` intact (`74CDEAEF...`).
- Created standalone stdlib exporter `D:\zalux-r-windows-x64\export_muse.py` (reads `luxpilot_bearer_v1.me.zalo.lite.unofficial` from Windows Credential Manager, exits immediately when Zalux is closed, outputs `D:\zalux-r-windows-x64\zalo-export\YYYY-MM-DD.jsonl` + atomic `manifest.json` + `attachments/`). Verified live run: exported 109 messages from 3 allowed threads.

## Exact Stop Point
- **UI gap discovered:** On read-only/admin-only groups showing `"Only group owners and admins can send messages in this group"`, Zalux hides `ComposerView::render_action_row`, so `luxpilot::render_permission_toggle` is not visible and users cannot turn on `AI: Read`.
- **Missing feature:** Tag/label-based auto-assignment (`auto_read_labels: Vec<String>` in `LuxPilotConfig`) so labeled conversations automatically resolve to `AI: Read` (`RouteMode::IngestRoom`) unless overridden by an explicit route.
- **Muse workflow updated (ADR-009):** Live customer reply consulting via Muse is **paused**. Focus is now listing ingestion: 1-minute `(thread_id, sender_id)` grouping + `reply_to` → visual review preview → dedicated Zalo bot/chat as canonical override for ambiguous items (keeping original `owner_label`/`source_tag`, asking when ≥2 match, allowing brand-new rooms).
- **Transport agreed with Muse:** One-shot Windows Task Scheduler + `rclone copy` (never `sync`, narrow `drive.file` scope, upload order: attachments → day JSONL → `manifest.json` last), **after** sample validation passes.

## Next Steps (Executable)
1. In `src/ui/composer.rs` (or chat header), also render `luxpilot::render_permission_toggle` on the read-only locked banner (`"Only group owners and admins can send messages in this group"`) for active non-Cloud/non-OA threads.
2. In `src/luxpilot.rs`, add `auto_read_labels: Vec<String>` (`#[serde(default)]`) to `LuxPilotConfig`, inspect how Zalux stores labels/tags on `Thread`/`AppStore`, update `resolve_route()` priority (explicit route → `auto_read_labels` match to `IngestRoom` → fallback), expose optional `auto_read_labels` in `GET/PUT /api/bridge/routes`, and reflect it in `active_thread_route_mode()`.
3. Ensure `export_muse.py` / `:8766` discovers both explicit and label-matched `AI: Read` threads. Add unit tests, push to `origin luxpilot` only, verify CI passes, and update `docs/luxpilot/`.
