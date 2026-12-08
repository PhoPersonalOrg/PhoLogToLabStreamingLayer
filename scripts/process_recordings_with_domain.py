"""Batch-transcribe recordings with PhoLog private domain vocabulary injected.

Thin wrapper around whisper-timestamped ``scripts.process_recordings`` that always
passes hotwords, initial_prompt, and result_corrector from
``phologtolabstreaminglayer.domain_vocabulary``.

Default backend is **Cohere Transcribe 2 Nano** (local transformers). Live mic
in LoggerApp defaults to faster-whisper but can also use Crisper/Cohere via
Transcription Settings.
"""

from __future__ import annotations

import argparse
import sys
from pathlib import Path

# Batch defaults (live mic is separate — see LiveWhisperTranscriptionAppMixin).
DEFAULT_BACKEND = "cohere"
DEFAULT_MODEL = "cohere-transcribe-2-nano"
DEFAULT_COHERE_TRANSCRIPT_MODE = "verbatim"
DEFAULT_CRISPER_MODE = "verbatim"
DEFAULT_CRISPER_RUNTIME = "auto"

_BACKEND_CHOICES = (
    "cohere",
    "cohere-transcribe",
    "crisperwhisper",
    "openai-whisper",
    "transformers",
)


def _ensure_whisper_scripts_on_path() -> Path:
    """Put the whisper-timestamped repo root on sys.path so ``scripts.*`` imports work."""
    import whisper_timestamped

    root = Path(whisper_timestamped.__file__).resolve().parent.parent
    root_str = str(root)
    if root_str not in sys.path:
        sys.path.insert(0, root_str)
    return root


def build_process_recordings_call_kwargs(
    process_recordings_kwargs: dict,
    *,
    backend: str = DEFAULT_BACKEND,
    model_name: str = DEFAULT_MODEL,
    cohere_transcript_mode: str = DEFAULT_COHERE_TRANSCRIPT_MODE,
    crisper_mode: str = DEFAULT_CRISPER_MODE,
    crisper_runtime: str = DEFAULT_CRISPER_RUNTIME,
    hotwords=None,
    initial_prompt=None,
    result_corrector=None,
) -> dict:
    """Merge format/path kwargs with PhoLog transcription + domain settings."""
    return {
        **process_recordings_kwargs,
        "backend": backend,
        "model_name": model_name,
        "cohere_transcript_mode": cohere_transcript_mode,
        "crisper_mode": crisper_mode,
        "crisper_runtime": crisper_runtime,
        "hotwords": hotwords,
        "initial_prompt": initial_prompt,
        "result_corrector": result_corrector,
    }


def main(argv: list[str] | None = None) -> int:
    _ensure_whisper_scripts_on_path()

    from scripts.process_recordings import (  # type: ignore[import-not-found]
        DEFAULT_FORMAT,
        _parse_video_extensions,
        process_recordings,
    )
    from whisper_timestamped.recording_formats import get_format, list_format_ids

    from phologtolabstreaminglayer.domain_vocabulary import (
        apply_domain_corrections_to_result,
        get_hotwords,
        get_initial_prompt,
    )

    known_formats = ", ".join(list_format_ids())
    parser = argparse.ArgumentParser(
        description=(
            "Batch-transcribe recordings with PhoLog domain phrase boosting. "
            "Default backend is Cohere Transcribe 2 Nano (batch/offline only; "
            "live mic uses faster-whisper). "
            "Provide at most one of --filelist or --recordings_dir; "
            "when neither is set, uses the format's default input mode."
        )
    )
    parser.add_argument(
        "--format",
        "-f",
        dest="format_id",
        default=DEFAULT_FORMAT,
        choices=list_format_ids(),
        help=f"Recordings format id (known: {known_formats}; default: {DEFAULT_FORMAT})",
    )
    parser.add_argument(
        "--filelist",
        type=Path,
        default=None,
        help="Filelist CSV path (sets filelist_csv; mutually exclusive with --recordings_dir)",
    )
    parser.add_argument(
        "--recordings_dir",
        type=Path,
        default=None,
        help="Directory of media to glob (mutually exclusive with --filelist)",
    )
    parser.add_argument(
        "--output_dir",
        type=Path,
        default=None,
        help="Transcript output directory (default: format's default_output_dir)",
    )
    parser.add_argument(
        "--video_extensions",
        type=_parse_video_extensions,
        default=None,
        help="Comma-separated media extensions for directory mode (e.g. .m4a,.caf)",
    )
    parser.add_argument(
        "--backend",
        default=DEFAULT_BACKEND,
        choices=list(_BACKEND_CHOICES),
        help=f"ASR backend (default: {DEFAULT_BACKEND})",
    )
    parser.add_argument(
        "--model",
        dest="model_name",
        default=DEFAULT_MODEL,
        help=(
            "Model name or HF id (default: cohere-transcribe-2-nano; "
            "also cohere-transcribe-2, turbo, medium.en, …)"
        ),
    )
    parser.add_argument(
        "--cohere_transcript_mode",
        default=DEFAULT_COHERE_TRANSCRIPT_MODE,
        choices=["verbatim", "clean"],
        help="Cohere verbatim vs clean transcript (backend=cohere only)",
    )
    parser.add_argument(
        "--crisper_mode",
        default=DEFAULT_CRISPER_MODE,
        choices=["verbatim", "intended"],
        help="CrisperWhisper mode (backend=crisperwhisper only)",
    )
    parser.add_argument(
        "--crisper_runtime",
        default=DEFAULT_CRISPER_RUNTIME,
        choices=["auto", "ct2", "transformers"],
        help="CrisperWhisper runtime (backend=crisperwhisper only)",
    )
    args = parser.parse_args(argv)

    if args.filelist is not None and args.recordings_dir is not None:
        parser.error("provide at most one of --filelist and --recordings_dir")

    fmt = get_format(args.format_id)
    if args.filelist is not None:
        process_recordings_kwargs = {
            "filelist_csv": args.filelist,
            "output_dir": (
                args.output_dir
                if args.output_dir is not None
                else fmt.default_output_dir
            ),
        }
    elif args.recordings_dir is not None:
        process_recordings_kwargs = {
            "recordings_dir": args.recordings_dir,
            "output_dir": (
                args.output_dir
                if args.output_dir is not None
                else fmt.default_output_dir
            ),
            "video_extensions": (
                args.video_extensions
                if args.video_extensions is not None
                else list(fmt.media_extensions)
            ),
        }
    else:
        process_recordings_kwargs = fmt.process_recordings_kwargs(
            output_dir=args.output_dir,
            video_extensions=args.video_extensions,
        )

    call_kwargs = build_process_recordings_call_kwargs(
        process_recordings_kwargs,
        backend=args.backend,
        model_name=args.model_name,
        cohere_transcript_mode=args.cohere_transcript_mode,
        crisper_mode=args.crisper_mode,
        crisper_runtime=args.crisper_runtime,
        hotwords=get_hotwords(),
        initial_prompt=get_initial_prompt(),
        result_corrector=apply_domain_corrections_to_result,
    )

    print(
        f"Active recordings format: {fmt.id} ({fmt.label}) -> "
        f"backend={call_kwargs['backend']!r} model={call_kwargs['model_name']!r} "
        f"paths={process_recordings_kwargs} (with PhoLog domain vocabulary)"
    )

    try:
        output_files = process_recordings(**call_kwargs)
    except KeyboardInterrupt:
        print("\nInterrupted.", file=sys.stderr)
        return 130

    print(f"All processing complete! output_files: {output_files}\n\ndone.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
