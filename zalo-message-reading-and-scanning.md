# How Muse reads and scans Zalo messages via Zalux export

Date: 2026-12-21
Purpose: Viet modifies Zalux to export Zalo messages to files. Muse reads those files, scans new messages, filters recruiter messages and JDs, and reports for Viet's approval. Muse never logs into Zalo and never touches the Zalux session.

## 1. Principles

- Zalux alone holds the Zalo session and message history. Muse only reads exported files.
- Export is **incremental**: append new messages only, never re-export full history.
- Muse scans on a schedule or on request, processes only unseen messages, never reports duplicates.
- Muse is **read-only**. Viet sends Zalo messages himself, unless a separate send bridge is added later with per-message approval.
- Exports contain personal messages: keep them where Viet controls access. No public sharing, no third-party tools.

## 2. File format Muse needs

### 2.1. Message files: daily JSONL

- One file per day, named `zalo-export/2026-12-21.jsonl`.
- One JSON object per line, one message per line. Append-only within the day.
- Why JSONL: Muse reads only the new tail, one bad line does not break the file, dedupe by message ID.

Sample line:

```json
{"message_id":"...","thread_id":"...","thread_name":"Thanh Thanh","thread_type":"dm","sender_id":"...","sender_name":"Thanh Thanh","is_self":false,"sent_at":"2026-12-21T13:05:00+07:00","text":"em gửi JD nhé","attachments":[{"type":"file","name":"JD.pdf","path":"attachments/2026-12-21/JD.pdf","url":null}],"reply_to":null,"edited":false,"deleted":false}
```

### 2.2. Required fields

| Field | Meaning | Why |
|---|---|---|
| `message_id` | Stable, unique per message | Dedupe; detect edits/recalls |
| `thread_id` | Stable conversation ID | Group messages by person/group, keep context separate |
| `thread_name` | Conversation display name | Human-readable reports |
| `thread_type` | `dm` or `group` | Separate private chats from groups |
| `sender_id` | Stable sender ID | Recognize a recruiter across messages |
| `sender_name` | Sender display name | Reports; match against job posters |
| `is_self` | `true` if Viet sent it | Never mistake Viet's own text for a JD |
| `sent_at` | ISO 8601 with timezone, e.g. `2026-12-21T13:05:00+07:00` | Ordering, new-message filtering, no guessing "today" |
| `text` | Verbatim content, real newlines inside the JSON string | Accurate JD extraction; never truncate or merge messages |

### 2.3. Recommended fields

| Field | Meaning |
|---|---|
| `attachments` | List of `type` (`file`, `image`, `link`...), `name`, relative `path` inside the export folder, `url` if any. Keep attachment files in a subfolder; no base64 in JSONL |
| `reply_to` | `message_id` of the replied-to message, or `null` |
| `edited` | `true` if this line is an edit of the same `message_id` |
| `deleted` | `true` if the same `message_id` was recalled/deleted |

Edits and recalls: append a new line with the same `message_id` and `edited: true` or `deleted: true`. Never rewrite old lines.

### 2.4. Manifest

Small file `zalo-export/manifest.json`, updated on every export:

```json
{"exported_at":"2026-12-21T14:00:00+07:00","last_message_id":"...","last_sent_at":"2026-12-21T13:58:00+07:00","files":["2026-12-20.jsonl","2026-12-21.jsonl"]}
```

The manifest tells Muse how fresh the data is, whether export has gaps, and which files to read.

## 3. Conditions for Muse to read

All four required:

1. **Files somewhere Muse can reach.** One of:
   - A connected Google Drive folder that Zalux writes into via sync on Viet's machine. Simplest route today.
   - Viet's machine and Muse on the same Tailscale network, export folder shared over the private network. More private than Drive.
   - Viet sends the file in chat. Fine for validation or one-off scans, not for recurring scans.
2. **Export runs regularly.** Best: automatic on new message or every few minutes. If export is manual, Muse can only scan up to the last manual export, and reports state data freshness from the manifest.
3. **Format per section 2**, especially `message_id`, `thread_id`, `is_self`, ISO 8601 `sent_at`. Missing `message_id` still works but dedupe is unreliable; missing `is_self` forces Muse to infer the sender from `sender_id`.
4. **Attachments included** when the JD is a PDF/image: the real file under the recorded relative `path`, or an openable `url`. A filename without the file means Muse reports that JD as unread.

Not needed: Zalo password, QR code, Zalux session/token, control of Viet's machine. Muse neither receives nor stores any of those.

## 4. How Muse scans

1. **Read the manifest first**: which files have new messages, how fresh the data is.
2. **Read the unscanned tail** of the relevant JSONL files. Muse keeps its own watermark: processed `message_id`s and last scan time, so the next run resumes exactly there.
3. **Filter for relevant messages** per Viet's current task. Example, job search:
   - Only `is_self: false`.
   - Prioritize senders matching recruiters already asked for a JD, or content with JD signals: title, experience requirement, salary, location, deadline, JD link/file.
   - Group consecutive messages in the same `thread_id` into one context before concluding, since JDs often arrive split across messages.
4. **Extract and score** under the agreed workflow: hard gates first, 0–10 fit, unverified parts flagged. Read JD attachments; open JD links and verify on the employer's original posting when needed.
5. **Report as a numbered list** for Viet to answer by number: which jobs have a JD, which do not, key content, fit score, warning flags. Irrelevant messages are not reported.
6. **Update the watermark** after every run, including runs with nothing to report.
7. **Never send.** When a reply to a recruiter is needed, Muse drafts it for Viet's approval, or hands over a ready-to-paste block under the current Zalo rule.

## 5. Limits

- Muse sees only exported messages. Messages arriving after the last export, threads Zalux has not synced, or messages recalled before export are invisible.
- Export gives Muse no ability to send, react, mark read, or interact on Zalo.
- If Zalux changes the export format, Muse needs a new sample file to adjust the scanner. Renaming fields or dropping `message_id` is a breaking change.
- Fuller data scans better: missing `thread_id` or `is_self` still runs, but reports are less certain and Muse flags every inference.

## 6. Validation before recurring scans

1. Viet exports a sample file per section 2: at least one thread with a real or simulated JD, one message from Viet, one file attachment.
2. Muse reads the sample and reports what it extracted, which fields are missing, and whether dedupe works.
3. One full trial run: fresh export, Muse scans, numbered report, Viet approves.
4. Only after the trial is correct: set the recurring scan schedule and export cadence.

## 7. Zalux exporter: implementation rules

For whoever modifies Zalux. These prevent the failures that silently break scanning:

- **Append whole lines only.** Serialize one message fully, write it plus `\n` in one write, flush. Never rewrite, sort, or truncate an existing day file. A crash may lose the last line; it must never corrupt earlier lines.
- **Persist the export cursor** (last exported `message_id` per thread, or a global sequence) in Zalux's own storage, updated only after the line is flushed. On restart, resume from the cursor: no re-export of history, no gap. If the cursor is lost, stop and ask; do not silently re-export everything.
- **First enable = from now.** Optional backfill only if Viet picks a date range; backfilled lines go into their own day files by `sent_at`, same format.
- **Day file by `sent_at` in Asia/Saigon**, not by export time. A message arriving late for yesterday still belongs in yesterday's file; Muse dedupes by `message_id`, so out-of-order appends are fine.
- **Manifest last, atomically.** After appending, write `manifest.json.tmp`, then rename over `manifest.json`. Manifest must never point past lines actually flushed.
- **Attachments before the line.** Copy/download the file into `attachments/YYYY-MM-DD/` first, then append the message line referencing it. If the download fails, still export the message with `path: null` and the original `url` if any, so Muse reports it as unread instead of missing it.
- **Non-text messages:** sticker/voice/video/location/contact still get a line: `text` = short placeholder like `[sticker]`, `[voice 0:42]`, plus an attachment entry when a file exists. System notices (joined/left/pinned) may be skipped, but never skip a message with text.
- **IDs as strings**, even if numeric internally. `sender_id`/`thread_id` must not change when a display name changes; update `thread_name`/`sender_name` freely, IDs never.
- **UTF-8, no BOM.** Keep Vietnamese diacritics and emoji as-is; do not strip or transliterate.
- **One writer.** Only one Zalux instance appends to a folder. If the folder is synced (Drive), sync conflicts create duplicate files Muse cannot trust; prefer one machine exporting.

Acceptance test: send yourself a text, a file, and a sticker from another account; restart Zalux; send one more text. Export must contain exactly 4 new lines, no duplicates, manifest `last_message_id` = the 4th message.

## 8. Validator

Muse keeps `validate_zalo_export.py`: point it at the export folder, it checks required fields, ISO timestamps, duplicate `message_id`s, missing attachment files, and manifest consistency, without printing message text. Exit 0 = Muse can scan it. Run it on the first sample before any recurring schedule.
