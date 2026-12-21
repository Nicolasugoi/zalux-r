# LuxPilot — Session Handoff

- **Last updated:** `2026-12-22`
- **Source platform:** Antigravity
- **Baseline / Branch:** `Nicolasugoi/zalux-r` branch `luxpilot` (merged with upstream Zalux `v1.4.0` `b9cbe38` at commit `8eb569f`)
- **Status:** `v1.4.0 + LuxPilot` is deployed on Windows and live on `127.0.0.1:8766`; next task is building the **per-conversation AI permission toggle button** in `src/ui/composer.rs` (+ optional Muse JSONL export).

## Completed
- Implemented `src/luxpilot.rs` and minimal hooks across `Cargo.toml`, `crates/zalo-app/src/vault.rs`, `src/api.rs`, `src/app/store.rs`, `src/app/events.rs`, `src/app/chat_actions.rs`, `src/ui/composer.rs`, `src/system/updater.rs`, `src/main.rs`, and `.github/workflows/ci.yml`.
- Merged upstream `v1.4.0` (`b9cbe38` → `8eb569f`), passed CI (`50723174018`: Linux, macOS, Windows) and Windows-only Release (`50729755938`, artifact `17408822445`).
- Deployed `D:\zalux-r-windows-x64\zalux-r.exe` (`131,752,448` bytes, SHA-256 `1F04214433FDB38DB18C210E9688275179AC48EEF26B773F4C77B10FF2113776`). Original backup `zalux-r.orig.exe` intact (`74CDEAEF...`).
- Verified live `GET http://127.0.0.1:8766/api/bridge/health` returned `{"ok":true,"tool":"LuxPilot","version":"0.1.0","logged_in":true,"routes_active":1}`.
- Reviewed `zalo-message-reading-and-scanning.md`: all required JSONL fields (`message_id`, `thread_id`, `thread_name`, `thread_type`, `sender_id`, `sender_name`, `is_self`, `sent_at` via existing `time` crate, `text`, `reply_to` via `quote.msg_id`) are already available with zero new crates.

## Exact Stop Point
- **Codebase state:** `src/luxpilot.rs` and `src/ui/composer.rs` still require manual `luxpilot.json` editing before `render_ai_pill` appears (line 3111 checks `is_customer_chat_active()`).
- **Desired next feature:** Add a compact toggle button right next to `render_ai_pill` in `src/ui/composer.rs` visible on **all** conversations so the user can grant/revoke AI access directly inside any chat without editing `luxpilot.json`.
- **Companion Muse workflow:** Manage Muse AI with **1–3 pinned chats max** reading daily JSONL files (stateless worker pattern), never 1 chat per customer.
- **Local environment note:** Google Drive for Desktop is **not** installed yet on this Windows PC (`C:\Program Files\Google\Drive File Stream` missing; only `C:` and `D:` mounted). `Real_estate` (`127.0.0.1:8765`) was stopped at last check.

## Blockers, Risks & Open Questions
- `[TBD - confirm: should the composer toggle be 2-state (Off ↔ Allowed) or 3-state (Off → Read/muse_export → Reply/customer_chat)?]`
- `[TBD - confirm: for Muse export, start with a standalone Python polling script against GET /api/bridge/messages or build a native exporter directly into src/luxpilot.rs?]`
- `[TBD - confirm: does src/api.rs emit separate edit/recall events with the original message_id for edited: true / deleted: true JSONL lines?]`
- **Build time:** Upstream `v1.4.0` added `tract-onnx`, so GitHub Actions Windows CI/Release takes ~20–30 min per run.
- **Privacy risk:** Exporting daily JSONL to Google Drive puts plaintext personal messages in Drive — keep export strictly opt-in for user-allowed threads only.
- **Concurrency:** When writing `luxpilot.json` from the new UI toggle, reuse the existing atomic write / config lock in `src/luxpilot.rs` so it doesn't race with `PUT /api/bridge/routes`.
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
1. In `src/luxpilot.rs` + `src/ui/composer.rs` (keeping diffs minimal and reusing existing config/atomic-write helpers):
   - Add a compact permission toggle button on the composer toolbar for **all** active conversations (right next to `render_ai_pill`).
   - Toggle writes the thread's `GroupRoute` directly to `luxpilot.json` (3-state cycle `Off -> Read -> Reply`, or confirm 2-state with the user first) and refreshes runtime state immediately.
   - Keep `render_ai_pill` showing whenever the active thread is in `customer_chat` (`Reply`) mode.
2. Push changes to `Nicolasugoi/zalux-r` branch `luxpilot`, wait for `.github/workflows/ci.yml` (Linux, macOS, Windows) to pass, then trigger `.github/workflows/release.yml` (`build_windows=true`, `build_linux_deb_appimage=false`, empty `draft_release_tag`) and download `zalux-windows-x64`.
3. Follow `zalo-message-reading-and-scanning.md` to implement the Muse JSONL export (start with a minimal script polling `GET http://127.0.0.1:8766/api/bridge/messages` using `luxpilot_bearer_v1`, or native Rust exporter in `src/luxpilot.rs` once confirmed).
