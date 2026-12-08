---
name: Transcript versioning
overview: Keep the active transcript flat at the output-dir top level; archive other runs under `_transcriptVERSIONS/{param_hash8}/`. Skip when the same params already exist unless Alt-click opens an override dialog. Add version listing, promote-to-active, and a simple compare view in the GUI.
todos:
  - id: params-fingerprint
    content: Add canonical_transcription_params + params_fingerprint + VersionInfo / list_transcript_versions / archive path helpers in transcript_outputs.py
    status: completed
  - id: skip-write-archive
    content: "Change process_recordings skip/write path: same-params skip, demote-active-to-_transcriptVERSIONS/{base}/{hash}, force_new / overwrite / promote flags"
    status: completed
  - id: discovery
    content: Update discovery/collect_extant to keep active top-level and enumerate archives under _transcriptVERSIONS
    status: completed
  - id: alt-dialog
    content: Extend TranscribeConfigDialog + TranscribeWorker for Alt-click version policy (skip / new / overwrite / use existing)
    status: completed
  - id: viewer-compare
    content: Version picker in TranscriptViewerDialog; Promote action; simple two-pane compare dialog
    status: completed
  - id: tests
    content: Unit tests for fingerprint, archive layout, skip/promote, discovery of legacy + versioned outputs
    status: completed
isProject: false
---

# Transcript versioning (active top-level + hash archives)

## Decisions (locked)

- **Active set** stays at today’s flat paths: `{output_dir}/{base}.{words.json,txt,…}` + `{base}.params.json`. Filelist `transcript_*` columns always point at the active set.
- **Archives** live under `{output_dir}/_transcriptVERSIONS/{base}/{hash8}/` with the same artifact filenames inside each hash folder (1A fingerprinting).
- **Same params** → skip (manual + auto). **Alt+click** on Transcribe opens the existing config dialog plus explicit version actions (Skip / New version / Promote existing / Overwrite active).

## On-disk layout

```text
transcriptions/
  20261204_231116_audio.words.json      # ACTIVE
  20261204_231116_audio.params.json
  20261204_231116_audio.txt
  …
  _transcriptVERSIONS/
    20261204_231116_audio/
      a1b2c3d4/                         # older or non-active param set
        20261204_231116_audio.words.json
        20261204_231116_audio.params.json
        …
      e5f6a7b8/
        …
```

Constant: `_transcriptVERSIONS` (exact spelling as requested).

## Param identity

Extend helpers in [`scripts/transcript_outputs.py`](c:\Users\pho\repos\EmotivEpoc\ACTIVE_DEV\whisper-timestamped\scripts\transcript_outputs.py):

- `canonical_transcription_params(params) -> dict` — stable subset used for identity (at least: `backend`, `model_name`, mode fields, `language`, `vad`, `remove_empty_words`, `device`, `hotwords`, `initial_prompt`, `crisper_runtime` / `cohere_transcript_mode` as applicable). Drop volatile-only fields if any appear later.
- `params_fingerprint(params) -> str` — SHA-256 of canonical JSON (`sort_keys=True`, compact) truncated to 8 hex chars.
- Enrich written params with `params_hash`, `created_at` (ISO), and keep embedding in `.words.json` via existing `transcription_params`.

`run_params` construction in [`scripts/process_recordings.py`](c:\Users\pho\repos\EmotivEpoc\ACTIVE_DEV\whisper-timestamped\scripts\process_recordings.py) (~512–524) stays the source of truth; hash is derived at write/skip time.

## Skip / write / archive algorithm

Replace pure existence skip (~595–611 in `process_recordings`) with:

```mermaid
flowchart TD
  start[Job starts] --> loadActive[Load active params if top-level outputs exist]
  loadActive --> sameActive{Active params match run?}
  sameActive -->|yes and not force_new| skipDone[Skip: refresh filelist from active]
  sameActive -->|no| findArch[Find archive dir with matching hash]
  findArch --> archHit{Archive hit?}
  archHit -->|yes and not force_new| skipArch[Skip: optionally leave active unchanged]
  archHit -->|no or force_new| maybeArchive[If active exists: move active set into _transcriptVERSIONS/base/oldHash]
  maybeArchive --> writeTop[write_results to top-level active paths]
  writeTop --> done[Update filelist transcript_* + params cols]
```

Details:

- **Move, don’t copy**, when demoting active → archive (reuse `_discard` / collect path lists from `_TRANSCRIPT_OUTPUT_SPECS` + `.params.json`).
- If archive target hash folder already exists when demoting (edge case: promoting then re-running), merge carefully: prefer not to clobber; if force overwrite of that hash, replace folder contents.
- **`force_new`**: after Alt dialog chooses “New version”, always run transcription; demote current active first when present.
- **`force_overwrite_active`**: run transcription and write on top of active without preserving the previous active set (destructive; Alt dialog only).
- **Promote existing archive**: no re-inference — swap: move current active into archives (under its hash), move chosen archive folder’s files up to top level; update filelist.

Auto-queue ([`main_window._enqueue_auto_transcribe`](c:\Users\pho\repos\EmotivEpoc\ACTIVE_DEV\whisper-timestamped\scripts\gui\main_window.py)) and skip checks use **same-params** logic (active or any archive), not “any file exists.”

## Discovery

Update `discover_row_transcript_updates` / `collect_extant_*`:

- Active paths remain primary for CSV columns.
- Add `list_transcript_versions(output_dir, base_name) -> List[VersionInfo]` scanning top-level + `_transcriptVERSIONS/{base}/*/`, each with `params`, `hash`, `paths`, `is_active`, `mtime`.
- Legacy flat files without hash in params: compute fingerprint from loaded params (or `"legacy"` if no params) and treat as active.

## GUI

### Alt+click Transcribe override

Extend [`TranscribeConfigDialog`](c:\Users\pho\repos\EmotivEpoc\ACTIVE_DEV\whisper-timestamped\scripts\gui\dialogs.py) (opened when `alt_held()` already today):

- Show whether current prefs/params already have an active or archived match.
- Radio / combo actions: **Skip if exists (default)** | **Create new version** | **Overwrite active** | **Use existing version…** (picker of matching/other hashes).
- Wire choice into `TranscribeWorker` → `process_recordings` via a small `version_policy` / flags argument (no new global prefs required unless useful).

Normal (non-Alt) Transcribe keeps today’s defaults and **skips when same params exist**.

### Viewer / preview

- [`TranscriptViewerDialog`](c:\Users\pho\repos\EmotivEpoc\ACTIVE_DEV\whisper-timestamped\scripts\gui\transcript_viewer.py): version combo (label: `hash · backend · model · mode · mtime`); changing selection loads that version’s paths without requiring promote.
- Preview dock: optional compact version combo or “Active” badge + backend/model (tooltip already shows backend/model).
- Context menu: **Promote to active**, **Compare versions…**.

### Compare

New lightweight dialog (or split pane in viewer): pick two versions → side-by-side plain text from `load_transcript` / `render_plain` (segment-level is enough for v1; no word-diff engine required). Show param summaries above each pane.

## Filelist / status

- Status stays **transcribed** if active paths exist (unchanged `has_transcript_path_values`).
- Keep/enrich `transcript_backend` / `transcript_model` / `transcript_crisper_mode` / `transcript_params` from **active** only.
- Optional new column later: `transcript_version_count` — skip unless cheap to add during discovery; tooltip on Transcript column can show `N versions`.

## Tests

Extend [`tests/test_transcript_outputs.py`](c:\Users\pho\repos\EmotivEpoc\ACTIVE_DEV\whisper-timestamped\tests\test_transcript_outputs.py):

- fingerprint stability / canonicalization
- demote active → `_transcriptVERSIONS/{base}/{hash}/`
- skip when active or archive matches params
- promote swaps active ↔ archive
- discovery lists active + archives; legacy flat still discovered

## Out of scope (this pass)

- Deleting individual archive versions from UI (can add later)
- Word-level visual diff
- Changing CSV schema to store every version path (archives are filesystem-indexed)