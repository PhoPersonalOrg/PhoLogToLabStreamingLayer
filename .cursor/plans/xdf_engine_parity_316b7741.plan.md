---
name: XDF engine parity
overview: "Port App-LabRecorder’s recording engine into lab-recorder-python so .xdf files follow the same write rules: timestamp compression, phase-locked headers/footers, 500 ms pulls, clock offsets, boundaries, predicate watchlists, and per-stream sync flags. The Qt desktop shell stays out of scope."
todos:
  - id: engine
    content: "Add recording_engine.py: per-stream threads, ts=0 compression, phase barriers, offsets, boundaries, watchlist dedupe, sync flags"
    status: completed
  - id: wire-api
    content: Point LabRecorder start/stop/attach/rotate at the engine and add sync_options, watchfor, and timing config
    status: completed
  - id: tests-docs
    content: Add compression, phase-order, and watchlist tests; update existing recorder tests and the README parity section
    status: completed
isProject: false
---

# App-LabRecorder XDF recording equivalence

The Python recorder already writes valid XDF chunks. It does not yet follow the C++ recording engine in [App-LabRecorder/src/recording.cpp](c:\Users\pho\repos\EmotivEpoc\ACTIVE_DEV\App-LabRecorder\src\recording.cpp). This work ports that engine. Study folders, filename templates, session blocks, and the Qt window stay out of scope: they do not change `.xdf` contents. Two live processes still will not be byte-identical, because sample chunks from different streams interleave as threads run. Equivalence means the same write rules.

## Engine to port

New [labrecorder/recording_engine.py](c:\Users\pho\repos\EmotivEpoc\ACTIVE_DEV\lab-recorder-python\labrecorder\recording_engine.py), modeled on `recording`:

```mermaid
flowchart TD
  openFile[Open file: magic plus FileHeader]
  headers[Each initial stream writes StreamHeader]
  barrier1[Wait until all initial headers done, max 10s]
  stream[Per stream: first pull_sample then 500ms pulls]
  offsets[Per stream offset thread, sleep 5s then time_correction]
  boundary[Boundary thread every 10s]
  watch[Watchlist threads, not phase-locked]
  barrier2[On stop, wait for initial streams to leave streaming, max 2s]
  footers[Write StreamFooter per stream]
  openFile --> headers --> barrier1 --> stream
  stream --> offsets
  stream --> boundary
  watch --> stream
  stream --> barrier2 --> footers
```

Match these C++ rules from `typed_transfer_loop`, `record_offsets`, `record_boundaries`, and `record_from_query_results`:

- **Timestamp compression** uses exact equality, no epsilon. After the first explicit sample, if `last_timestamp + (1/nominal_srate) == ts`, store `ts = 0` and set the tracker to `ts + interval`. Irregular rate (`srate == 0`) compresses only duplicate timestamps. [writer.py](c:\Users\pho\repos\EmotivEpoc\ACTIVE_DEV\lab-recorder-python\labrecorder\xdf\writer.py) `_encode_timestamp` already writes a lone `0x00` for `0.0`; compression happens before that call, as in C++.
- **Footer `last_timestamp`** is that tracker, so after a perfect regular run it is one sample interval ahead of the last real stamp. `first_timestamp` is the first pulled stamp. Build this XML in the record thread (`precision` 16, same fields as `recording.cpp` lines 254–270) and pass it to `write_stream_footer`.
- **First sample** is its own chunk: `pull_sample` with a 4 s timeout, repeated while the stamp is `0.0` and recording is still running. Later pulls drain the inlet (same effect as `pull_chunk_multiplexed` with `1e-6`) and then `sleep_until` the next 500 ms boundary.
- **Phase barriers** apply only to the streams selected at start. Late streams write header, samples, and footer as soon as they reach each stage.
- **Clock offsets** start after a 5 s sleep, then `time_correction(2)` and `local_clock()`. Do not write the current synthetic offset taken from the first sample. On `time_correction` timeout, log and skip the chunk (the C++ path writes uninitialized values; do not copy that).
- **Boundaries** poll every 500 ms and write the existing UUID chunk when 10 s have elapsed, then schedule the next one from that moment.
- **Inlets** use `max_buflen=360`, `max_chunklen=0`, `recover=True`. If `sync_options` has `name (hostname)`, call `set_postprocessing` before `open_stream(5)`.
- **Watchlist**: one thread per LSL predicate, `resolve_stream(query, minimum=0, timeout=5)`. Attach only when `uid` is new and `source_id` is non-empty and unseen. Empty `source_id` is never auto-attached. Explicit `attach_streams` still records the streams the caller named, including empty `source_id`, and those attaches are not phase-locked.

## Keep the existing LabRecorder API

[recorder.py](c:\Users\pho\repos\EmotivEpoc\ACTIVE_DEV\lab-recorder-python\labrecorder\recorder.py) keeps `start_recording`, `stop_recording`, `attach_streams`, and `rotate_file`. PhoLog calls those. `start_recording` builds the initial stream list, the watch predicates, and the sync map, then runs the engine. `stop_recording` sets shutdown and joins (5 s, same as C++). `attach_streams` starts a non-phase-locked record thread. `rotate_file` still drains, writes footers, closes, opens the new file, and rewrites headers for the streams that are still active.

The per-stream `pull_chunk` loops and the central writer thread in [acquisition.py](c:\Users\pho\repos\EmotivEpoc\ACTIVE_DEV\lab-recorder-python\labrecorder\streams\acquisition.py) stop being the live path. Leave the module only if something else still imports it.

Config in [config.py](c:\Users\pho\repos\EmotivEpoc\ACTIVE_DEV\lab-recorder-python\labrecorder\utils\config.py):

- `recording.chunk_interval` = 0.5, `recording.max_headers_wait` = 10, `recording.max_footers_wait` = 2
- `recording.sync_options`: map or LabRecorder.cfg `OnlineSync` lines (`post_clocksync`, `post_dejitter`, `post_monotonize`, `post_threadsafe`, `post_ALL`)
- `recording.watchfor`: LSL predicates, plus `RequiredStreams` entries that are not already in the initial set, converted the same way as [mainwindow.cpp](c:\Users\pho\repos\EmotivEpoc\ACTIVE_DEV\App-LabRecorder\src\mainwindow.cpp) lines 558–581 (`name='…' and hostname='…'`)

`streams.watch_for_new_streams` stays available for PhoLog’s “record streams I attach” behavior. It does not turn into a second copy of every predicate match.

## Tests and docs

- Unit test: a regular-rate series compresses to `0x00` runs, `pyxdf` expands them back to the original times, and the footer `last_timestamp` is one interval ahead.
- Unit test: with several streams, every initial `StreamHeader` appears before any `Samples` chunk for those streams; a late attach may appear after samples have started.
- Unit test: watchlist drops a second outlet with the same `source_id`, and drops an outlet with an empty `source_id`; an explicit `attach_streams` of an empty-`source_id` stream is kept.
- Update [test_labrecorder_example_parity.py](c:\Users\pho\repos\EmotivEpoc\ACTIVE_DEV\lab-recorder-python\tests\test_labrecorder_example_parity.py) and [test_attach_and_rotate.py](c:\Users\pho\repos\EmotivEpoc\ACTIVE_DEV\lab-recorder-python\tests\test_attach_and_rotate.py) for sleep-first offsets and the per-stream write path. Direct `SimpleXDFWriter` round-trip in [test_xdf_roundtrip.py](c:\Users\pho\repos\EmotivEpoc\ACTIVE_DEV\lab-recorder-python\tests\test_xdf_roundtrip.py) stays on explicit timestamps.
- Keep [test_dual_xdf_recording.py](c:\Users\pho\repos\EmotivEpoc\ACTIVE_DEV\lab-recorder-python\tests\test_dual_xdf_recording.py) as the live check against `LabRecorderCLI` when that binary exists.
- Rewrite the README parity section so it describes the matched rules and the remaining limit: live chunk interleaving is not byte-identical, and the Qt app is not part of this package. Drop the link to the missing `docs/lsl-xdf-recording-spec.md`.
