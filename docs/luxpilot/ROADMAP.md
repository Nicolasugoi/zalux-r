# LuxPilot — Roadmap

Status tags: `[x]` done · `[~]` in progress / partially ready · `[ ]` planned · `[!]` blocked

## Phase 1 · Core Local Bridge & Reply Assist (`v1.3.1` → `v1.4.0`)
- [x] Non-blocking event tap (`src/api.rs`) and `src/luxpilot.rs` module (zero new crates)
- [x] Hot-reloaded `luxpilot.json`, read-only `luxpilot.threads.json`, and bearer-auth `:8766` server (`health`, `threads`, `routes`, `messages`, rate-limited `send`)
- [x] `AI Suggest` pill + Insert / Send / Copy / Dismiss suggestion bar + privacy lock + feedback endpoint
- [x] Configurable `reply_language` (`"vi"` | `"en"` | `"auto"`, default `"vi"`)
- [x] Notify-only updater guard (`can_self_replace() -> false`)
- [x] Merge upstream Zalux `v1.4.0` (`b9cbe38`) into `luxpilot` (`8eb569f`), pass Linux/macOS/Windows CI, deploy `v1.4.0 + LuxPilot` Windows binary

## Phase 2 · Per-Conversation AI Permission Toggle (Next Up)
- [x] Add a compact composer toggle button next to `render_ai_pill` in `src/ui/composer.rs` visible on **all** active non-Cloud/non-OA conversations (`6c0c6cd`, `6cf34db`)
- [x] Cycle 3 states persisted atomically to `luxpilot.json`:
  - `Off` (`mode: "ignore"`) — private, explicit override for `default_1on1_mode`
  - `Read` (`mode: "ingest_room"`, `source_tag: "muse_export"`) — readable by Muse/bridge, no `Real_estate` auto-suggest
  - `Reply` (`mode: "customer_chat"`) — readable + shows `AI Suggest` pill
- [x] Verify CI (`50892972656`: Linux & Windows passed, macOS auto-cancelled in queue) and deploy Windows artifact (`50896437432`, `zalux-r.exe` SHA-256 `2B141B71...`)
- [x] Show AI permission toggle on read-only/admin-only groups (locked banner with no composer row) (`8ae6040`)
- [x] Add `auto_read_labels: Vec<String>` in `LuxPilotConfig` to auto-assign `AI: Read` by conversation label/tag (`8ae6040`)
- [x] Add in-app `AI: Read` / `AI: Off` `auto_read_labels` toggle inside `LabelManagerModal` (`899e06b`, CI `51758680103`)
- [x] Re-point in-app updater (`src/system/updater.rs`) to `Nicolasugoi/zalux-r` and re-enable `can_self_replace()` (`899e06b`)
- [x] Add automated weekly upstream sync & Windows `LuxPilot` release workflow (`.github/workflows/luxpilot-sync-upstream.yml`) with deduplicated GitHub Issue alerts on conflict/failure (`899e06b`)
- [x] Add `auto_reply_labels` and upgrade `LabelManagerModal` pill to 3-state `AI: Off` → `AI: Read` → `AI: Reply` (`ece8ca9`, CI `51770308524`, Release `51772898865`, deployed SHA-256 `C3AE92AB...`)

## Phase 3 · Muse AI Export & Read/Scan Workflow
- [x] Define export contract in `zalo-message-reading-and-scanning.md` (daily `YYYY-MM-DD.jsonl`, Asia/Saigon, atomic `manifest.json`, persistent cursor, attachments)
- [x] Build standalone `export_muse.py` polling `GET http://127.0.0.1:8766/api/bridge/messages` (exits immediately when Zalux closed; exported 109 test messages)
- [x] Validate sample export with `validate_zalo_export.py` (61 files / 26,457 lines / 21,964 attachments, `missing=0`, `OK: export is valid for Muse.`)
- [x] Enable hourly Windows Task Scheduler `LuxPilot-Muse-Export` (`07:00–02:00`, `IgnoreNew`) + `sync_muse_drive.ps1` (`rclone copy` 16 transfers, strict order, health check) + `Upload-Muse-Now.cmd` / Desktop shortcut
- [x] Add per-label retention (`muse_retention.json`: `Source` text `90d` / media `30d`; others `0`/`0` forever), `ai_permission`, `labels`, DM `thread_name` fallback, skip video downloads, retry images 3×
- [x] Add in-app Windows `Muse` button in `zalux-r` (`172408f`)
- [ ] Deploy `zalux-r.exe` from `172408f` release and wire Muse `curated_listings.json` import into `Real_estate`
- [x] Verify edit/recall events (`src/api.rs` / `crates/zalo-app/src/live.rs`: no edit event; `chat.undo` emits `recall`) and add `GET /api/bridge/recalls` consumed by `export_muse.py` (`f2f8806`, `05c19d6`)

## Phase 4 · Optional Enhancements & Companion Backend Follow-ups
- [x] Optional 1-line prompt box next to `AI Suggest` ("Photoshop Generative Fill" style: one-shot clear on `Enter`/click, `f2f8806`, `05c19d6`)
- [x] Per-customer notes (`customer_notes` in `luxpilot.json` + composer `Note` toggle/bar) & configurable `custom_instructions` (`luxpilot.json` + `Real_estate` Settings UI `reply_custom_instructions`) (`f2f8806`, `05c19d6`)
- [ ] `Real_estate` backend: implement `POST /api/integrations/zalo/message` *(deferred — Muse-first ingestion active)*
- [ ] LuxPilot Map Image Delivery: call `POST http://127.0.0.1:8765/api/properties/:uuid/route-image` and send privacy-safe route PNG on explicit broker click
- [ ] Live end-to-end check of `AI Suggest` against rebuilt `Real_estate` (`127.0.0.1:8765`) + `v1.4.0` screenshot/OCR UI
