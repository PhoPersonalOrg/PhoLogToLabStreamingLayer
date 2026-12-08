---
name: PhoLog Cohere defaults
overview: Point PhoLog at the Cohere-enabled sibling whisper-timestamped checkout, bump Python to 3.11+, and switch batch transcription defaults from CrisperWhisper/turbo to Cohere Transcribe 2 (nano by default). Live mic stays on faster-whisper.
todos:
  - id: uv-python-cohere
    content: Bump PhoLog requires-python to 3.11+; point uv.sources whisper to ../whisper-timestamped; depend on whisper-timestamped[cohere]
    status: completed
  - id: batch-defaults-cli
    content: Switch process_recordings_with_domain defaults to cohere/nano + add --backend/--model/--cohere_transcript_mode overrides
    status: completed
  - id: tests-docs
    content: Add mocked default-kwargs test; note batch-only Cohere vs live faster-whisper in script/README
    status: completed
isProject: false
---

# PhoLog: Cohere Transcribe 2 as batch default

## Context

- Batch path today hardcodes Crisper in [`scripts/process_recordings_with_domain.py`](c:\Users\pho\repos\EmotivEpoc\ACTIVE_DEV\PhoLogToLabStreamingLayer\scripts\process_recordings_with_domain.py):
  `backend="crisperwhisper"`, `model_name="turbo"`.
- Editable dep is [`./EXTERNAL/whisper-timestamped`](c:\Users\pho\repos\EmotivEpoc\ACTIVE_DEV\PhoLogToLabStreamingLayer\pyproject.toml) (gitignored). That copy has **no** `cohere_backend.py` and still pins Python `>=3.10,<3.11`.
- Cohere work lives in the sibling [`../whisper-timestamped`](c:\Users\pho\repos\EmotivEpoc\ACTIVE_DEV\whisper-timestamped) (already in the multi-root workspace). Dev fragment already points there: [`templating/pyproject_template_dev.toml_fragment`](c:\Users\pho\repos\EmotivEpoc\ACTIVE_DEV\PhoLogToLabStreamingLayer\templating\pyproject_template_dev.toml_fragment).
- Live mic ([`LiveWhisperTranscriptionAppMixin`](c:\Users\pho\repos\EmotivEpoc\ACTIVE_DEV\whisper-timestamped\whisper_timestamped\mixins\live_whisper_transcription.py) / faster-whisper) **cannot** use Cohere; leave `large-v3` for live. Only batch/offline becomes Cohere-default.

**Chosen defaults:** batch `backend="cohere"`, `model_name="cohere-transcribe-2-nano"`, `cohere_transcript_mode="verbatim"`. Full `cohere-transcribe-2` remains selectable via CLI.

```mermaid
flowchart LR
  phoBatch[process_recordings_with_domain] -->|backend=cohere| wt[whisper-timestamped]
  wt --> cohereBE[cohere_backend]
  phoLive[LoggerApp live mic] -->|faster-whisper| liveFW[LiveConfig large-v3]
```

## 1. Align PhoLog env with Cohere-capable whisper

In [`pyproject.toml`](c:\Users\pho\repos\EmotivEpoc\ACTIVE_DEV\PhoLogToLabStreamingLayer\pyproject.toml):

- Raise `requires-python` from `>=3.10,<3.11` to `>=3.11,<3.13` (match whisper-timestamped / Cohere).
- Point `[tool.uv.sources] whisper-timestamped` to `{ path = "../whisper-timestamped", editable = true }` (same as the `dev` fragment) so PhoLog imports the Cohere backend immediately.
- Depend on the Cohere extra: change the whisper pin to include the optional extra, e.g. `whisper-timestamped[cohere]` (keeps transformers-from-git via whisper’s `cohere` extra without touching PhoLog’s unrelated deps).

No code changes needed in EXTERNAL itself; refreshing EXTERNAL later via `uv-deps-switcher` will pick up Cohere once sibling is synced.

## 2. Make Cohere the batch default (+ CLI overrides)

Update [`scripts/process_recordings_with_domain.py`](c:\Users\pho\repos\EmotivEpoc\ACTIVE_DEV\PhoLogToLabStreamingLayer\scripts\process_recordings_with_domain.py):

- Replace Crisper kwargs with:
  - `backend="cohere"`
  - `model_name="cohere-transcribe-2-nano"`
  - `cohere_transcript_mode="verbatim"`
- Add argparse overrides so Crisper/OpenAI remain usable without editing code:
  - `--backend` (`cohere` | `crisperwhisper` | `openai-whisper` | …)
  - `--model` (default nano; accept `cohere-transcribe-2` / full HF ids)
  - `--cohere_transcript_mode` (`verbatim` | `clean`)
  - keep `--crisper_mode` / `--crisper_runtime` for when backend is Crisper
- Keep domain injection unchanged: `hotwords`, `initial_prompt`, `result_corrector`.

Optional small shared constants module (e.g. `src/phologtolabstreaminglayer/transcription_defaults.py`) with `DEFAULT_BACKEND` / `DEFAULT_MODEL` / `DEFAULT_COHERE_MODE` so logger/docs and the script stay in sync — only if a second call site appears; otherwise keep defaults in the script.

## 3. Live path: leave faster-whisper

Do **not** change [`logger_app.setup_transcription_config`](c:\Users\pho\repos\EmotivEpoc\ACTIVE_DEV\PhoLogToLabStreamingLayer\src\phologtolabstreaminglayer\logger_app.py) model to Cohere. Live remains `large-v3` + domain hotwords/corrector. Document that Cohere is batch-only in a short README note near the domain-transcription section (or script docstring).

## 4. Tests / verification

- Add a focused unit test that `process_recordings_with_domain.main` builds kwargs with Cohere defaults (mock `process_recordings` so no model download).
- Smoke: import `whisper_timestamped.cohere_backend` from the PhoLog env after retargeting the editable path.
- Existing `tests/test_domain_vocabulary.py` should remain green (vocab-only).

## Out of scope

- Implementing Cohere inside live/faster-whisper.
- Copying the whole whisper tree into `EXTERNAL/` (retarget + later switcher refresh is enough).
- Changing GUI defaults inside the whisper-timestamped package (already Cohere-capable; PhoLog batch wrapper is the PhoLog-owned default).