# LuxPilot — Changelog

Reverse-chronological log of LuxPilot customizations on branch `luxpilot`.

## 2026-12-26
### Added
- In-app Windows-only `Muse` button (`src/luxpilot.rs`, `src/ui/composer.rs`, `172408f`) spawning `D:\zalux-r-windows-x64\sync_muse_drive.ps1 -Manual` off the GPUI UI thread.
- `D:\zalux-r-windows-x64\muse_retention.json` per-label retention config (finalized: `Source`/`Nguồn phòng` text `90d` / media `30d`; `default` & all others `0`/`0` keep forever).
- `D:\zalux-r-windows-x64\Upload-Muse-Now.cmd` launcher + Desktop shortcut `Upload Muse Now.lnk`.
- Windows Task Scheduler `LuxPilot-Muse-Export`: hourly `07:00–02:00` (`PT1H` / `PT19H`), hidden window, `MultipleInstances: IgnoreNew`.
### Fixed & Improved (`D:\zalux-r-windows-x64\`)
- `export_muse.py`: added `load_existing_ids()` (prevents duplicate `message_id` after interruption), per-thread cursor save, `last_scan_started_ms` (60s overlap), `jsonl_dumps()` escaping Unicode line breaks (`\u2028`/`\u2029`/`\x85`/`\x0b`/`\x0c`), `socket.setdefaulttimeout(2.0)`, `ai_permission` (`read`/`reply`), DM `thread_name` fallback, `labels` array per line, skip video downloads (URL only), and retry images 3× (`5.0s` timeout).
- `sync_muse_drive.ps1`: checks `http://127.0.0.1:8766/api/bridge/health` before running, supports `-Manual`, auto-locates WinGet `rclone.exe`, and adds `--transfers 16 --checkers 16 --fast-list`.
- Backfilled `ai_permission`, `thread_name`, and `labels` across `61` day files (`26,457` lines, `21,964` attachments, `missing=0`), validated `OK: export is valid for Muse.`, and uploaded to `gdrive:zalo-export` (including `2026-12-21..26.jsonl` + updated `manifest.json`).

## 2026-12-25
### Added
- 1-line one-shot AI steering input (`Steer AI…`, clears on `Enter`/`AI Suggest`), per-customer note toggle/bar (`customer_notes` in `luxpilot.json`), optional `custom_instructions` forwarding, and bearer-auth `GET /api/bridge/recalls` ring endpoint (`src/luxpilot.rs`, `src/ui/composer.rs`, `f2f8806`, `05c19d6` fixing `pal.line` → `pal.border`). Windows-only CI run `51797435439`: **success**.
- Companion `Real_estate` repo: optional `custom_instructions`, `customer_note`, `steering_prompt` on `InquiryRequest` (`reply_agent.rs` injects them subordinate to hard privacy rules and relaxes `acknowledgment` 1-sentence limit when steered) + `AppSettings.reply_custom_instructions` visual field in Settings UI (`core-types`, `core-ai`, `ui/dist` verified).
- Phase 3 Muse export: updated `D:\zalux-r-windows-x64\export_muse.py` (`/api/bridge/threads`, `chat.undo` → `deleted: true`, post-export `/api/bridge/recalls` polling), added stdlib `validate_zalo_export.py` (`--preview-groups`), and drafted `sync_muse_drive.ps1` (not installed/scheduled).
- `auto_reply_labels: Vec<String>` in `LuxPilotConfig` and `UpdateRoutesPayload` (`PUT /api/bridge/routes`), upgrading the `LabelManagerModal` pill to a 3-state toggle (`AI: Off` → `AI: Read` → `AI: Reply` → `AI: Off`, `src/luxpilot.rs`, `ece8ca9`). Explicit route overrides still win over label rules; `auto_reply_labels` takes precedence over `auto_read_labels`.
- Deployed Windows Release run `51772898865` (`ece8ca9`, artifact `17844746482`, `D:\zalux-r-windows-x64\zalux-r.exe`, SHA-256 `C3AE92AB0964F19622FA8EF418FAF76895C434DCEE68076AE42A7CA23190C564`); backup `zalux-r.orig.exe` intact (`74CDEAEF...`).
- CI run `51770308524` (`ece8ca9`): Linux & Windows passed; macOS was auto-cancelled while queued.
- In-app `auto_read_labels` toggle pill (`AI: Read` / `AI: Off`, EN/VI localized) per label row inside `LabelManagerModal` (`src/luxpilot.rs`, `src/ui/modals.rs`, `899e06b`), backed by `config_write_lock()` + `mutate_and_save_config_at()` off the UI thread, live `luxpilot.threads.json` refresh, and unit test `toggle_auto_read_label_unicode_case_insensitive_and_preserves_routes`.
- Automated weekly + `workflow_dispatch` upstream sync workflow (`.github/workflows/luxpilot-sync-upstream.yml`, `899e06b`) that checks `todo-laterx/zalux-r`, dry-runs merge, runs Windows tests/Clippy, bundles pinned FFmpeg, generates `latest.json`, publishes a `Nicolasugoi/zalux-r` release, and opens/comments on a deduplicated `luxpilot-sync` GitHub Issue on conflict or failure.
### Changed
- Re-pointed `src/system/updater.rs` to `Nicolasugoi/zalux-r` and re-enabled `can_self_replace()` (`899e06b`, Option A; HTTPS + URL allowlist + mandatory SHA-256 enforced, optional Ed25519 secrets deferred).
- CI run `51758680103` (`899e06b`): Linux, macOS, and Windows passed.
- Recorded deployed Windows Release run `51258403934` (`d9ab2a0` / code `8ae6040`, `D:\zalux-r-windows-x64\zalux-r.exe`, `134,311,936` bytes, SHA-256 `66CA0932B5B426A57D02F8A5ED3E27A8EDED67BB241B6F0B0ECA0896B3DBA94C`).

## 2026-12-23
### Added
- Read-only/admin-only group AI permission toggle inside `composer-locked-banner` (`src/ui/composer.rs`, `8ae6040`).
- `auto_read_labels: Vec<String>` in `LuxPilotConfig`, `labels` in `ThreadCatalogItem`, `label_names_for_thread()`, `resolve_route_with_labels()` wired across all 8 call sites, `auto_read_labels` + optional `routes` support in `PUT /api/bridge/routes`, and 2 unit tests (`src/luxpilot.rs`, `8ae6040`).
- CI run `51255319297`: Linux & Windows passed; macOS was auto-cancelled while queued.

## 2026-12-22
### Added
- 3-state per-conversation AI permission toggle (`AI: Off` / `AI: Read` / `AI: Reply`, EN/VI localized) in `src/ui/composer.rs` and `src/luxpilot.rs` (`6c0c6cd`), backed by `config_write_lock()` + `mutate_and_save_config_at()` (shared with `PUT /api/bridge/routes` and `refresh_config_if_changed()`), non-blocking `cycle_active_thread_permission()`, and 2 unit tests.
### Fixed
- Resolved `E0500` borrow error in `apply_thread_route_mode` using `position()` + index mutation (`6cf34db`). CI run `50892972656`: Linux & Windows passed; macOS was auto-cancelled while queued (15 min timeout).
### Docs
- Added `docs/luxpilot/` 5-file project-docs set (`PROJECT.md`, `ROADMAP.md`, `DECISIONS.md`, `CHANGELOG.md`, `HANDOFF.md`) and committed `zalo-message-reading-and-scanning.md` to branch `luxpilot` for cross-platform Gemini handoff (`672d446`).
- Documented ADR-007 (composer 3-state AI permission toggle) and ADR-008 (stateless Muse AI chat management).

## 2026-12-21
### Changed
- Merged upstream Zalux `v1.4.0` (`b9cbe38`) into `luxpilot` (`8eb569f`).
- Resolved the single content conflict in `src/app/store.rs`, keeping both `luxpilot_*` fields and `v1.4.0`'s `screenshot_*` / `ocr_*` fields.
- Verified all 3 GitHub Actions CI jobs (`50723174018`) and Windows-only Release workflow (`50729755938`, artifact `17408822445`).
- Deployed `D:\zalux-r-windows-x64\zalux-r.exe` (`v1.4.0 + LuxPilot`, SHA-256 `1F04214433FDB38DB18C210E9688275179AC48EEF26B773F4C77B10FF2113776`) while keeping `zalux-r.orig.exe` intact (`74CDEAEF...`).

## 2026-12-20 (`cdbd961`, `5a263e5`, `fb65782`)
### Added
- `src/luxpilot.rs` core bridge with `tap_events()`, hot-reloaded `luxpilot.json`, `luxpilot.threads.json`, `AI Suggest` pill + suggestion bar, feedback call, and bearer-auth loopback server on `127.0.0.1:8766`.
- `luxpilot_bearer_v1` keyring helper in `crates/zalo-app/src/vault.rs`.
- `reply_language` (`"vi"` | `"en"` | `"auto"`, default `"vi"`) config field (`cdbd961`).
- `can_self_replace() -> false` updater guard in `src/system/updater.rs` and `luxpilot` CI branch trigger in `.github/workflows/ci.yml`.
### Fixed
- Split `spawn_blocking` match arms (`E0308`) and replaced deprecated `ring::constant_time::verify_slices_are_equal` with inline `ct_eq` (`5a263e5`).
