# LuxPilot — Session Handoff

- **Last updated:** `2026-12-25`
- **Source platform:** Antigravity
- **Baseline / Branch:** `Nicolasugoi/zalux-r` branch `luxpilot` (code commit `ece8ca9`, CI run `51770308524`: Linux & Windows **success**, macOS auto-cancelled in queue; Release run `51772898865`: **success**)
- **Status:** Deployed `D:\zalux-r-windows-x64\zalux-r.exe` (`ece8ca9`, SHA-256 `C3AE92AB0964F19622FA8EF418FAF76895C434DCEE68076AE42A7CA23190C564`) with 3-state `AI: Off` / `AI: Read` / `AI: Reply` label toggle (`auto_reply_labels` + `auto_read_labels`), Option A fork self-updater (`Nicolasugoi/zalux-r`), and automated upstream sync workflow (`.github/workflows/luxpilot-sync-upstream.yml`).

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

- Deployed `D:\zalux-r-windows-x64\zalux-r.exe` (`134,311,936` bytes, SHA-256 `66CA0932B5B426A57D02F8A5ED3E27A8EDED67BB241B6F0B0ECA0896B3DBA94C`, Release run `51258403934`, commit `d9ab2a0` / code `8ae6040`). Original backup `zalux-r.orig.exe` intact (`74CDEAEF5E97BD0B1B7973CE7689F99D73C4EC73166363A8131163C1AA1DE938`).
- Implemented **in-app `auto_read_labels` toggle**, **Option A fork self-updater**, and **automated upstream sync workflow** (`899e06b`):
  - `src/luxpilot.rs` + `src/ui/modals.rs`: added compact `AI: Read` / `AI: Off` pill button per row in `LabelManagerModal` (reusing `config_write_lock()` + `mutate_and_save_config_at()` off the UI thread, trim + Unicode `.to_lowercase()` matching, refreshes `luxpilot.threads.json` and active thread badges while explicit route overrides still win). Added unit test `toggle_auto_read_label_unicode_case_insensitive_and_preserves_routes`.
  - `src/system/updater.rs`: re-pointed `GITHUB_REPO`, manifest, API, release, and issue URLs to `Nicolasugoi/zalux-r` and restored `can_self_replace()` (`!matches!(self, Self::SystemPackage)`). HTTPS + repo URL allowlist + mandatory SHA-256 enforced; Ed25519 signing secrets deferred (workflow embeds `ZALUX_UPDATER_PUBKEY` only when both `UPDATER_SIGNING_KEY` and `UPDATER_PUBLIC_KEY` are set).
  - `.github/workflows/luxpilot-sync-upstream.yml`: weekly (`0 2 * * 1`) + `workflow_dispatch` sync from `todo-laterx/zalux-r` that dry-runs merge, runs Windows checks/Clippy, bundles pinned FFmpeg, generates `latest.json`, pushes verified `luxpilot`, publishes a GitHub Release on `Nicolasugoi/zalux-r`, and opens/comments on a deduplicated `luxpilot-sync` GitHub Issue on merge conflict or CI failure.

## Exact Stop Point
- **Ed25519 updater signing (deferred):** Releases currently use HTTPS + `Nicolasugoi/zalux-r` URL allowlist + mandatory SHA-256 only. To enable Ed25519 later, add **both** `UPDATER_SIGNING_KEY` and `UPDATER_PUBLIC_KEY` repository secrets together.
- **Muse workflow updated (ADR-009):** Live customer reply consulting via Muse is **paused**. Focus is now listing ingestion: 1-minute `(thread_id, sender_id)` grouping + `reply_to` → visual review preview → dedicated Zalo bot/chat as canonical override for ambiguous items (keeping original `owner_label`/`source_tag`, asking when ≥2 match, allowing brand-new rooms).
- **Transport agreed with Muse:** One-shot Windows Task Scheduler + `rclone copy` (never `sync`, narrow `drive.file` scope, upload order: attachments → day JSONL → `manifest.json` last), **after** sample validation passes.

## Next Steps (Executable)
1. Download the new Windows-only `zalux-r.exe` artifact from the dispatched `release.yml` run on `luxpilot`, verify SHA-256, and deploy to `D:\zalux-r-windows-x64\zalux-r.exe` (keep `zalux-r.orig.exe`, `bin/ffmpeg.exe`, and `bin/ffprobe.exe` intact).
2. Smoke-test the `AI: Read` / `AI: Off` pill inside `LabelManagerModal` (Settings/Manage Labels) and confirm labeled threads update their badge and `luxpilot.threads.json` immediately.
3. Optionally configure `UPDATER_SIGNING_KEY` and `UPDATER_PUBLIC_KEY` secrets to turn on Ed25519 release signing in `luxpilot-sync-upstream.yml`, and monitor the first Monday `02:00 UTC` (or manual `workflow_dispatch`) sync run.
