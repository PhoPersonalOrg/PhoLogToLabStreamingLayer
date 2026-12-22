# PhoLog Rust rewrite

This folder is a Cargo workspace that reimplements the PhoLogToLabStreamingLayer logger. The Python app remains the daily driver (`uv run logger_app` from the repo root).

The Rust app path-depends on sibling crates in `../emotiv-rs-recorder` (`lsl-ffi`, `markers-core`, `recorder-core`) and keeps the same LSL/XDF/WAV/CSV/JSONL contracts.

## Layout

```text
rust/
  crates/pholog-app       egui GUI, tray, singleton, recording lifecycle
  crates/pholog-audio     shared mic hub, crash-safe WAV, Silero VAD, live CSV
  crates/pholog-asr       Cohere Transcribe 2 via transcribe-cpp + domain corrections
  crates/pholog-settings  cwd JSON compatible with the Python logger
  models/                 downloaded Silero ONNX and Cohere GGUF files
```

## Prerequisites

- Rust 1.80+
- CMake
- `liblsl` (`lsl.dll` is discovered the same way as the Python `pylsl` stack)
- On this Windows machine, CMake 3.31 does not know the Visual Studio 18 2026 generator. Use the VS 2022 generator:

```powershell
$env:CMAKE_GENERATOR = "Visual Studio 17 2022"
```

## Run

From the **repository root** so cwd JSON files (`eventboard_config.json`, `recording_settings.json`, …) match the Python app:

```powershell
$env:CMAKE_GENERATOR = "Visual Studio 17 2022"
cargo run --manifest-path rust/Cargo.toml -p pholog-app -- --unsafe
```

Optional flags:

```powershell
cargo run --manifest-path rust/Cargo.toml -p pholog-app -- --xdf-folder "E:\Dropbox (Personal)\Databases\UnparsedData\PhoLogToLabStreamingLayer_logs"
cargo run --manifest-path rust/Cargo.toml -p pholog-app -- --smoke --unsafe --xdf-folder "$env:TEMP\pholog-rs-smoke"
```

CUDA build of Cohere (optional):

```powershell
$env:CMAKE_GENERATOR = "Visual Studio 17 2022"
cargo run --manifest-path rust/Cargo.toml -p pholog-app --features cuda -- --unsafe
```

## Tests

```powershell
$env:CMAKE_GENERATOR = "Visual Studio 17 2022"
cargo test --manifest-path rust/Cargo.toml --workspace
```

`pholog-app` includes a live LSL loopback that records `TextLogger` into XDF when `liblsl` is available.

## Batch transcription

```powershell
$env:CMAKE_GENERATOR = "Visual Studio 17 2022"
cargo run --manifest-path rust/Cargo.toml -p pholog-asr --bin pholog-transcribe -- "E:\Dropbox (Personal)\Databases\UnparsedData\PhoLogToLabStreamingLayer_logs\raw_audio\20261222_112437_audio.wav" --model cohere-transcribe-2-nano --cohere-transcript-mode verbatim
```

The first run downloads:

- `rust/models/silero_vad.onnx`
- `rust/models/cohere-transcribe-2.0-nano-Q8_0.gguf` (or the full 2.0 Q8_0 file)

Override with `PHOLOG_SILERO_VAD_ONNX`, `PHOLOG_COHERE_GGUF`, or `PHOLOG_ASR_MODEL_DIR`.

## Parity checklist vs the Python logger

Keep these contracts aligned:

- Streams: `TextLogger` / `textlogger_001`, `EventBoard` / `eventboard_001`, `WhisperLiveLogger` / `textlogger_002`
- EventBoard payloads: `NAME|TEXT|ISO` and toggle `NAME_START` / `NAME_END` with `TOGGLE:True/False`
- EasyTimeSync `<phopylslhelper>` desc XML v1.0.3
- Files: `{YYYYMMDD_HHMMSS}_log.xdf`, `CSV/live_log_*.csv`, `raw_audio/{ts}_audio.wav` + sidecar JSON
- Live JSONL fields: `text`, `start`, `end`, `absolute_start`, `absolute_end`, `words[]`
- Default XDF selection records every stream except `IOGraph_Mouse`; own streams stay selected
- Raw-audio markers `AUDIO_FILE_STARTED` / `AUDIO_FILE_STOPPED` are emitted around XDF start/stop/split

Known first-pass differences:

- Split is stop-then-start rather than in-place `rotate_file`
- Late streams attach through recorder-core watch predicates (`name!='IOGraph_Mouse'`)
- Live Cohere uses a 15 s / 2 s sliding window; transcribe.cpp has no streaming API
- Domain vocabulary is applied as a post-decode corrector (Cohere has no hotword prompt)
- Console Output currently shows status notices rather than a full stdout redirect
- Global hotkey remains off, matching the Python default

## Dual-run notes

1. Record a short session with the Python logger and with `pholog-app`.
2. Confirm both XDF files contain TextLogger / EventBoard samples and footers.
3. Confirm WAV sidecar JSON has `complete: true` after a clean stop, and that a header-patched WAV stays playable.
4. Transcribe the same `*_audio.wav` with Python Cohere nano and `pholog-transcribe`, then compare text after domain corrections.

Golden check run on this machine (2026-12-22):

- `whisper.cpp` `samples/jfk.wav` with Cohere nano: Python transformers and Rust `transcribe-cpp` Q8_0 produced the same transcript, `And so, my fellow Americans, ask not what your country can do for you, ask what you can do for your country.`
- The 22 word start/end times matched to 10 ms on that clip.
- A quiet 10.9 s PhoLog raw WAV (`20261214_231901_audio.wav`) returned empty text from both engines.
