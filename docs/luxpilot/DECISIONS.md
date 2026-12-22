# LuxPilot — Decisions (ADR Log)

Append-only record of accepted decisions, rationale, and rejected options.

## ADR-001 · Name & Role: `LuxPilot` (Accepted)
- **Why:** Matches an AI message-aggregation and reply-assist copilot and avoids the `"Zalo"` trademark prefix per `TRADEMARK.md`.
- **Rejected options:** `LuxBridge`, `LuxRelay` (too pipe-like), `Zaloft` (trademark prefix + drug name).

## ADR-002 · Cloud Builds Only via GitHub Actions (Accepted)
- **Why:** Avoids installing CMake, NASM, and Strawberry Perl locally and prevents 5–15 GB Cargo `target/` bloat inside OneDrive.
- **Rejected options:** Local MSVC build inside OneDrive.

## ADR-003 · Separate `luxpilot` Branch, Never PR to `main` (Accepted)
- **Why:** Keeps `main` clean for 1-click GitHub `Sync fork` with upstream `todo-laterx/zalux-r`, while `luxpilot` carries customizations via merges (`origin/main` → `luxpilot`).
- **Rejected options:** Opening/merging PR from `luxpilot` into `main`; force-pushing/rebasing `luxpilot`.

## ADR-004 · No Plaintext `luxpilot.spool.jsonl` by Default (Accepted)
- **Why:** Avoids storing unencrypted personal message copies on disk. Uses fire-and-forget live push plus bearer-auth pull (`GET /api/bridge/messages`) backed by Zalux's encrypted SQLCipher DB.
- **Rejected options:** Default plaintext JSONL spool on disk. *(Note: Muse export is an explicit opt-in exception scoped only to user-selected threads.)*

## ADR-005 · Notify-Only Upstream Updater (Accepted)
- **Why:** `can_self_replace() -> false` in `src/system/updater.rs` prevents in-app auto-updates from silently overwriting the custom LuxPilot binary.
- **Rejected options:** Leaving self-replace enabled.

## ADR-006 · Configurable `reply_language` (`"vi" | "en" | "auto"`, default `"vi"`) (Accepted)
- **Why:** Decouples AI reply language from Zalux's UI language.
- **Rejected options:** Tying AI reply language to the Zalux UI language setting.

## ADR-007 · Composer Permission Toggle Instead of Sidebar Menu (Accepted — Pending Build)
- **Why:** Adding a single 3-state toggle (`Off` / `Read` / `Reply`) next to `render_ai_pill` in `src/ui/composer.rs` removes manual `luxpilot.json` editing, gives explicit per-conversation consent, and keeps changes inside an already-hooked file for tiny upstream diffs.
- **Rejected options:** Manual JSON editing only; modifying Zalux Sidebar context menus.

## ADR-008 · Stateless Worker Pattern for Muse AI (Accepted)
- **Why:** Keep customer/recruiter context in daily JSONL files (plus optional short `notes/<thread_id>.md`) and use **1–3 pinned Muse chats max** instead of 1 chat per customer, avoiding unbounded chat clutter.
- **Rejected options:** Creating one Muse side chat per customer.

## ADR-009 · Real-Estate Ingestion Focus, 1-Min Grouping & Zalo Bot Override (Accepted)
- **Why:** Live customer reply consulting via Muse is paused because inventory lives offline in `Real_estate`. Focus on exporting `AI: Read` threads (including read-only groups and `auto_read_labels`), grouping consecutive `(thread_id, sender_id)` messages within **1 minute** (+ `reply_to`), generating a visual preview for review, and using a dedicated Zalo bot/chat as the canonical override for ambiguous rooms (preserving original `owner_label`/`source_tag`, asking when ≥2 match, allowing brand-new rooms).
- **Transport:** One-shot Windows Task Scheduler + `rclone copy` (never `sync`, narrow `drive.file` scope, upload order: attachments → day JSONL → `manifest.json` last), skipping Drive for Desktop and Tailscale.
- **Rejected options:** Manual message reordering UI inside Zalux; forwarding every listing manually; auto-overwriting on fuzzy text match alone; Google Drive for Desktop background app.
