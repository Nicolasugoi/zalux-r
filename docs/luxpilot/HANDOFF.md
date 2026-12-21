# LuxPilot — Session Handoff

- **Last updated:** `2026-12-22`
- **Source platform:** Antigravity
- **Baseline / Branch:** `Nicolasugoi/zalux-r` branch `luxpilot` (merged with upstream Zalux `v1.4.0` `b9cbe38` at `8eb569f`, permission toggle at `6cf34db`)
- **Status:** 3-state per-conversation AI permission toggle (`Off` / `Read` / `Reply`) is implemented and pushed (`6cf34db`); Linux & Windows CI passed (`50892972656`, macOS auto-cancelled while queued); Windows Release build dispatched for deployment to `D:\zalux-r-windows-x64\zalux-r.exe`.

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

## Exact Stop Point
- **Codebase state:** 3-state permission toggle is merged on `luxpilot` (`6cf34db`) and passed Linux + Windows CI. Windows Release artifact (`release.yml`, `build_windows=true`) is being built for deployment.
- **Companion Muse workflow:** Manage Muse AI with **1–3 pinned chats max** reading daily JSONL files (stateless worker pattern), never 1 chat per customer.
- **Local environment note:** Google Drive for Desktop is **not** installed yet on this Windows PC (`C:\Program Files\Google\Drive File Stream` missing; only `C:` and `D:` mounted). `Real_estate` (`127.0.0.1:8765`) was stopped at last check.

## Blockers, Risks & Open Questions
- `[TBD - confirm: for Muse export, start with a standalone Python polling script against GET /api/bridge/messages or build a native exporter directly into src/luxpilot.rs?]`
- `[TBD - confirm: does src/api.rs emit separate edit/recall events with the original message_id for edited: true / deleted: true JSONL lines?]`
- **Build time:** Upstream `v1.4.0` added `tract-onnx`, so GitHub Actions Windows CI/Release takes ~11–30 min per run.
- **macOS CI queue:** macOS job in `50892972656` timed out while queued (`15 min`). Re-run macOS later if verifying macOS binaries.
- **Privacy risk:** Exporting daily JSONL to Google Drive puts plaintext personal messages in Drive — keep export strictly opt-in for user-allowed threads only.
- **Branch rule:** Push to branch `luxpilot` only. Do **not** open/merge a PR to `main`.
- **Release dispatch rule:** Always run `.github/workflows/release.yml` on ref `luxpilot` with `build_windows=true`, `build_linux_deb_appimage=false`, and empty `draft_release_tag`.

## User Instructions (Verbatim)
- Anti-abuse & architecture: `"passive reading only for room-listing groups; no bulk spam or automated mass messaging; 1-click broker-approved suggest/send for customer chats"`
- No manual JSON editing / permission toggle idea: `"i don't wanna change of whom I can fetch the message to muse manually in .json file. I want a button next to luxpilot that allow the AI to see the message - you have to give permission to AI so luxpilot could work anyway. is that a good idea?"`
- Prompt-box vision & Muse chat management: `"My idea was to use Muse AI as my assisstant, instead of the current model set up in realestateapp. It will read the allowed conversations' context, then suggest the reply (with prompt or without prompt - like in photoshop, there is a box to type the prompt, if you don't type, it will still proceed). but how should i manage the chat in muse ai. I don't want unlimited side chat in muse, but in real life, there will be lot of customer and a lot of chat"`
- Muse Drive export: `"I want to connect the current zalux app to muse ai by exporting the chat log to google drive for it to read. read the document zalo-message-reading-and-scanning.md and tell me the possibility of this plan"`
- Branch/PR rule: `"bạn cứ tiếp tục làm. tôi muốn hỏi: tôi có cần compare & pull request không? hay thực hiện thao tác nào không"` (confirmed: NO PR to `main`).
- Handover target: `"well, i also wanna push my customization to github so that i can continue working on gemini. use handoff and project-docs skills so that gemini can understand, then push on github or drive and tell me the prompt to command gemini to do the task"`

## Next Steps (Executable)
1. Download the `zalux-windows-x64` artifact from the dispatched `.github/workflows/release.yml` run for `luxpilot` (`6cf34db`), stop `zalux-r.exe` (including System Tray), and replace `D:\zalux-r-windows-x64\zalux-r.exe` while keeping `zalux-r.orig.exe`, `bin\ffmpeg.exe`, and `bin\ffprobe.exe` intact.
2. Live-verify the new `AI: Off` / `AI: Read` / `AI: Reply` toggle in `ComposerView` on both an unmapped thread and a mapped thread (confirming `luxpilot.json` updates atomically and `AI Suggest` appears only in `Reply` mode).
3. Follow `zalo-message-reading-and-scanning.md` to implement the Muse JSONL export (start with a minimal script polling `GET http://127.0.0.1:8766/api/bridge/messages` using `luxpilot_bearer_v1`, or native Rust exporter in `src/luxpilot.rs` once confirmed).
