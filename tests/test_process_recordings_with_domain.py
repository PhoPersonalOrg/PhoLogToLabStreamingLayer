"""Unit tests for PhoLog batch transcription defaults (Cohere) without model load."""

from __future__ import annotations

import sys
import unittest
from pathlib import Path
from unittest import mock

# Allow `import scripts.process_recordings_with_domain` from repo root.
_REPO_ROOT = Path(__file__).resolve().parents[1]
if str(_REPO_ROOT) not in sys.path:
    sys.path.insert(0, str(_REPO_ROOT))

from scripts.process_recordings_with_domain import (  # noqa: E402
    DEFAULT_BACKEND,
    DEFAULT_COHERE_TRANSCRIPT_MODE,
    DEFAULT_MODEL,
    build_process_recordings_call_kwargs,
    main,
)


class FakeFmt:
    id = "debut"
    label = "Debut"
    default_output_dir = Path("out")
    media_extensions = [".mp4"]

    def process_recordings_kwargs(self, **_kw):
        return {"recordings_dir": Path("rec"), "output_dir": Path("out")}


def _run_main(argv, captured: dict) -> int:
    """Run main() with process_recordings / format modules mocked."""

    def fake_process_recordings(**kwargs):
        captured.clear()
        captured.update(kwargs)
        return {}

    fake_pr = mock.Mock()
    fake_pr.DEFAULT_FORMAT = "debut"
    fake_pr._parse_video_extensions = lambda s: (
        [x.strip() for x in s.split(",")] if s else None
    )
    fake_pr.process_recordings = fake_process_recordings

    fake_rf = mock.Mock()
    fake_rf.get_format = mock.Mock(return_value=FakeFmt())
    fake_rf.list_format_ids = mock.Mock(return_value=["debut"])

    import scripts.process_recordings_with_domain as mod

    with (
        mock.patch.object(
            mod, "_ensure_whisper_scripts_on_path", return_value=Path(".")
        ),
        mock.patch.dict(
            sys.modules,
            {
                "scripts.process_recordings": fake_pr,
                "whisper_timestamped.recording_formats": fake_rf,
            },
        ),
        mock.patch(
            "phologtolabstreaminglayer.domain_vocabulary.get_hotwords",
            return_value=["EEG"],
        ),
        mock.patch(
            "phologtolabstreaminglayer.domain_vocabulary.get_initial_prompt",
            return_value="domain prompt",
        ),
        mock.patch(
            "phologtolabstreaminglayer.domain_vocabulary.apply_domain_corrections_to_result",
            new=lambda r: r,
        ),
    ):
        return main(argv)


class TestCohereBatchDefaults(unittest.TestCase):
    def test_default_constants(self):
        self.assertEqual(DEFAULT_BACKEND, "cohere")
        self.assertEqual(DEFAULT_MODEL, "cohere-transcribe-2-nano")
        self.assertEqual(DEFAULT_COHERE_TRANSCRIPT_MODE, "verbatim")

    def test_build_kwargs_merges_defaults(self):
        out = build_process_recordings_call_kwargs(
            {"filelist_csv": Path("x.csv"), "output_dir": Path("out")},
            hotwords=["EEG"],
            initial_prompt="prompt",
            result_corrector=lambda r: r,
        )
        self.assertEqual(out["backend"], "cohere")
        self.assertEqual(out["model_name"], "cohere-transcribe-2-nano")
        self.assertEqual(out["cohere_transcript_mode"], "verbatim")
        self.assertEqual(out["hotwords"], ["EEG"])
        self.assertEqual(out["filelist_csv"], Path("x.csv"))

    def test_build_kwargs_overrides(self):
        out = build_process_recordings_call_kwargs(
            {},
            backend="crisperwhisper",
            model_name="turbo",
            crisper_mode="intended",
        )
        self.assertEqual(out["backend"], "crisperwhisper")
        self.assertEqual(out["model_name"], "turbo")
        self.assertEqual(out["crisper_mode"], "intended")


class TestMainPassesCohereDefaults(unittest.TestCase):
    def test_main_calls_process_recordings_with_cohere_defaults(self):
        captured: dict = {}
        rc = _run_main([], captured)
        self.assertEqual(rc, 0)
        self.assertEqual(captured.get("backend"), "cohere")
        self.assertEqual(captured.get("model_name"), "cohere-transcribe-2-nano")
        self.assertEqual(captured.get("cohere_transcript_mode"), "verbatim")
        self.assertEqual(captured.get("hotwords"), ["EEG"])
        self.assertEqual(captured.get("initial_prompt"), "domain prompt")

    def test_main_honors_cli_overrides(self):
        captured: dict = {}
        rc = _run_main(
            [
                "--backend",
                "cohere",
                "--model",
                "cohere-transcribe-2",
                "--cohere_transcript_mode",
                "clean",
            ],
            captured,
        )
        self.assertEqual(rc, 0)
        self.assertEqual(captured.get("backend"), "cohere")
        self.assertEqual(captured.get("model_name"), "cohere-transcribe-2")
        self.assertEqual(captured.get("cohere_transcript_mode"), "clean")


if __name__ == "__main__":
    unittest.main()
