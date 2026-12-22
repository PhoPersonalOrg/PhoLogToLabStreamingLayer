---
name: Rust PhoLog rewrite
overview: Explore and recommend a phased Rust reimplementation of PhoLogToLabStreamingLayer in a `rust/` subfolder, reusing emotiv-rs-recorder LSL/XDF/marker crates and running Cohere Transcribe 2 natively with Silero VAD.
todos:
  - id: scaffold-workspace
    content: Create rust/ Cargo workspace with path deps on emotiv-rs-recorder lsl-ffi, markers-core, and recorder-core
    status: completed
  - id: lsl-xdf-core
    content: Implement PhoLog marker outlets, stream discovery, and XDF start/stop with current stream defaults
    status: completed
  - id: recording-lifecycle
    content: Add attach/split/raw-audio pairing, tray, singleton, settings JSON, and live CSV
    status: completed
  - id: audio-hub
    content: Implement shared mic capture, crash-safe WAV+sidecar, Silero VAD footer, and mic meter
    status: completed
  - id: native-cohere
    content: Integrate transcribe-cpp Cohere nano/full with domain corrections, live JSONL, and WhisperLiveLogger
    status: completed
  - id: parity-docs
    content: Compare Rust outputs against the Python logger and document PowerShell cargo run commands
    status: completed
isProject: false
---

# Rust reimplementation of PhoLogToLabStreamingLayer

The Python logger stays the daily driver. A new Cargo workspace in [`rust/`](rust/) would reimplement the live app, path-depending on sibling [`emotiv-rs-recorder`](../emotiv-rs-recorder) crates, and keep the same file/LSL contracts so offline tools and [`transcript_browser_rs`](../whisper-timestamped/transcript_browser_rs) keep working.

## What the current app is

Single-process Tkinter logger: [`src/phologtolabstreaminglayer/logger_app.py`](src/phologtolabstreaminglayer/logger_app.py) (~3280 lines) plus feature modules. It publishes `TextLogger` / `EventBoard` / `WhisperLiveLogger`, records XDF in-process via lab-recorder-python, shares one 16 kHz mic across transcription, crash-safe WAV, and footer VAD, and writes live CSV.

Contracts that must not drift:

- Stream names/source_ids, EventBoard `NAME|TEXT|ISO` (+ `_START`/`_END`/`TOGGLE`)
- EasyTimeSync `<phopylslhelper>` desc XML (v1.0.3)
- `{YYYYMMDD_HHMMSS}_log.xdf`, `CSV/live_log_*.csv`, `raw_audio/{ts}_audio.wav` + sidecar JSON
- Live JSONL schema consumed by `transcript_browser_rs`
- Default XDF folder, own streams always recorded, `IOGraph_Mouse` unchecked
- Raw-audio markers around XDF start/stop/split so `AUDIO_FILE_STOPPED` lands in the closing file

Legacy FIF/RAM backup, InfluxDB notebooks, LabRecorder RCS, and the disabled global hotkey can be dropped from the first Rust app.

## Existing Rust to reuse

[`../emotiv-rs-recorder`](../emotiv-rs-recorder) already ports PhoLog markers, EasyTimeSync, liblsl FFI, XDF 1.0 recording, tray, singleton, and Ctrl+Alt+L. Path-depend on:

- `lsl-ffi`, `markers-core`, `recorder-core`

Do **not** pull `emotiv-core` / Emotiv USB-BLE into this GUI. Gaps vs current PhoLog:

- No live audio, VAD footer, raw WAV, live CSV, Cohere, or confirm-exit
- Split is stop+start rather than in-place `rotate_file`
- No `attach_streams` API; late streams today go through watch predicates
- Default output path is `recordings/`, not the Dropbox PhoLog folder

Those gaps belong in the new PhoLog app (and, if needed, small upstream patches to `recorder-core`).

```mermaid
flowchart TB
  gui[egui PhoLog GUI]
  markers[markers-core]
  recorder[recorder-core]
  lsl[lsl-ffi liblsl]
  hub[Mic hub cpal]
  vad[Silero VAD ort]
  asr[transcribe-cpp Cohere]
  files[XDF WAV CSV JSONL]
  gui --> markers
  gui --> recorder
  markers --> lsl
  recorder --> lsl
  hub --> vad
  hub --> asr
  hub --> files
  asr --> markers
  recorder --> files
```

## How hard is native Cohere + VAD

**Silero VAD is the easy part.** The footer already runs Silero ONNX on 512-sample 16 kHz frames with hysteresis ([`features/vad_status.py`](src/phologtolabstreaminglayer/features/vad_status.py)). In Rust that is `ort` + the same state machine and mic meter. Offline batch still uses Silero speech segments before transcription; that is also a solved `ort` path.

**Rewriting Cohere from Hugging Face weights in pure Rust is hard.** Transcribe 2 is `cohere_asr_v2`: FastConformer encoder, GQA decoder, CTC + word-boundary heads, 10 ms timestamps, verbatim/clean prompt tokens, energy-split long-form chunking. Matching `align_word_timestamps` by hand would be a model-port project.

**Integrating an existing native port is medium.** [transcribe.cpp](https://github.com/handy-computer/transcribe.cpp) already ports nano and 2B with word timestamps, verbatim/clean, and long-form chunking. The Rust crate is `transcribe-cpp`. Timestamp heads stay F32; Q8_0 or better is the right default when word times matter. Gaps that matter here:

- No streaming API: keep the current live loop (15 s window, 2 s step, emit only new words)
- No initial-prompt/hotword support: Cohere live already ignores those; PhoLog domain vocab is applied as a post-decode corrector ([`domain_vocabulary.py`](src/phologtolabstreaminglayer/domain_vocabulary.py))
- Live Cohere currently does **not** apply `vad_filter` inside `CohereLiveEngine.transcribe_window`; footer VAD is independent. Native live can keep that behavior, and batch can keep Silero gating

CUDA/Vulkan/CPU packaging of `transcribe-cpp` plus a golden WAV comparison against current transformers output is the real risk, not VAD.

Default models to target: live/batch **`cohere-transcribe-2-nano`**, with full **`cohere-transcribe-2`** selectable. On-disk [`transcription_settings.json`](transcription_settings.json) already uses nano.

## Recommended `rust/` layout

```text
rust/
  Cargo.toml                 # workspace
  crates/pholog-app          # egui GUI + tray + lifecycle
  crates/pholog-audio        # mic hub, WAV, VAD, meter
  crates/pholog-asr          # Cohere via transcribe-cpp + domain corrections
  crates/pholog-settings     # cwd JSON compatible with the Python app
```

GUI: `eframe`/`egui`, matching other local Rust desktops. Recreate Recording + Settings, log dock, VAD footer, EventBoard, Manual Log, tray Quick Log, confirm-exit.

Keep the Python app launchable (`uv run logger_app`) until a parity pass against the same LSL/XDF/WAV/JSONL outputs.

## Phased work

1. **Workspace + LSL logger core.** Cargo workspace, path deps, TextLogger/EventBoard, stream discovery, XDF start/stop, PhoLog defaults (Dropbox folder, `IOGraph_Mouse`, own streams). Prove `TextLogger` loopback + pyxdf/reader round-trip.
2. **Recording lifecycle.** Attach new streams, 90-minute split coordinated with raw audio, confirm-exit, singleton, tray, settings JSON, live CSV.
3. **Audio hub.** Shared 16 kHz capture, crash-safe WAV + sidecar, VAD footer/meter, C920 default + saved mic.
4. **Native Cohere + VAD.** `transcribe-cpp` Q8_0 nano/full, verbatim/clean, domain corrections, WhisperLiveLogger + live JSONL, batch CLI for `*_audio.wav`. Golden-file compare vs current Python Cohere on a few WAVs.
5. **Parity and docs.** Dual-run checklist: XDF contents, marker payloads, WAV recoverability, transcript timestamps. README run commands for PowerShell (`cargo run -p pholog-app`).

## Out of scope for the first Rust app

- Replacing the Python app or changing offline PhoPyLSLhelper / pyPhoTimeline readers
- Emotiv USB/BLE acquisition
- faster-whisper / Crisper / MLX backends
- Reimplementing Cohere architecture from scratch
- PyInstaller / uv-deps-switcher packaging

## First implementation step after approval

Scaffold [`rust/`](rust/) as a workspace, wire path deps to `../emotiv-rs-recorder`, and land a headless marker + XDF smoke test before any egui work.