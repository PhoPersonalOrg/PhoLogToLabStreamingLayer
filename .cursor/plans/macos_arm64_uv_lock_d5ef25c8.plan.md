---
name: "macOS arm64 uv lock"
overview: "Make PhoLogToLabStreamingLayer installable on this Mac (darwin arm64, Python 3.11) by extending the uv lock with an arm64-only environment and a PyPI PyTorch fork, while leaving the existing Windows and Linux CUDA resolutions in place."
todos:
  - id: "pyproject-env"
    content: "Add darwin arm64 uv environment, drop Intel-Mac torch pins, declare cu130 index only for win32/linux"
    status: completed
  - id: "relock"
    content: "uv lock without --upgrade and confirm win/linux cu130 pins are unchanged"
    status: completed
  - id: "sync-import"
    content: "uv sync on this Mac and import phologtolabstreaminglayer, keyboard, pylsl, and torch"
    status: completed
isProject: false
---

# macOS arm64 install without moving other platforms

`uv sync` cannot run here today. [`pyproject.toml`](PhoLogToLabStreamingLayer/pyproject.toml) limits the lock to Windows and Linux:

```47:51:PhoLogToLabStreamingLayer/pyproject.toml
[tool.uv]
environments = [
    "sys_platform == 'win32'",
    "sys_platform == 'linux'",
]
```

[`uv.lock`](PhoLogToLabStreamingLayer/uv.lock) matches that (`supported-markers` is only `win32` and `linux`). Torch is a single pin, `2.11.0+cu130` from `https://download.pytorch.org/whl/cu130`, which publishes no macOS wheels. The sibling [`whisper-timestamped/pyproject.toml`](whisper-timestamped/pyproject.toml) already splits this correctly: cu130 for Windows/Linux, PyPI (Apple Silicon / MPS) otherwise.

App code is already gated for Windows-only APIs (`hide_console.py`, `recording_indicator_icon.py`). Singleton locking in PhoPyLSLhelper uses `fcntl` on macOS. No source changes are required for import.

```mermaid
flowchart LR
  lock[uv.lock]
  lock --> winLinux["win32 and linux: torch 2.11.0+cu130"]
  lock --> mac["darwin arm64: PyPI torch"]
```

## Changes in PhoLog only

In [`pyproject.toml`](PhoLogToLabStreamingLayer/pyproject.toml):

- Add one environment, not all of Darwin: `sys_platform == 'darwin' and platform_machine == 'arm64'`. A bare `sys_platform == 'darwin'` also solves Intel Mac, where this file still asks for `torch>=2.0,<2.1` while whisper-timestamped requires `torch>=2.9.1`. That conflict would fail the whole lock.
- Delete the three Darwin x86_64 `torch` lines (one live pin, one `<2.1` pin, and the commented lines around them). They do not apply to arm64 or to Windows/Linux, and they are what makes a full Darwin environment unsatisfiable.
- Copy the PyTorch index from whisper-timestamped so a re-lock cannot drop CUDA wheels for the other platforms. The parent project does not declare this index today; the cu130 URLs exist only inside the lock.

```toml
[tool.uv.sources]
torch = [{ index = "pytorch-cu130", marker = "sys_platform == 'linux' or sys_platform == 'win32'" }]
torchvision = [{ index = "pytorch-cu130", marker = "sys_platform == 'linux' or sys_platform == 'win32'" }]
torchaudio = [{ index = "pytorch-cu130", marker = "sys_platform == 'linux' or sys_platform == 'win32'" }]

[[tool.uv.index]]
name = "pytorch-cu130"
url = "https://download.pytorch.org/whl/cu130"
explicit = true
```

Leave path sources (`../whisper-timestamped`, `../lab-recorder-python`, `../PhoPyLSLhelper`) and `[tool.pixi] platforms = ["win-64"]` as they are. Pixi stays Windows-only.

## Re-lock without upgrading

Run `uv lock` with no `--upgrade`. Then check the diff:

- Windows and Linux still select `torch==2.11.0+cu130`, `torchaudio==2.11.0+cu130`, and `torchvision==0.26.0+cu130` from the cu130 index.
- Darwin arm64 gets a separate PyPI `torch` / `torchaudio` / `torchvision` (MPS wheels, same pattern as whisper-timestamped’s lock).
- Existing package versions stay. New lines should be macOS wheels for those same versions (for example `pylsl` 1.18.2 already publishes `macosx_11_0_universal2`; it is just omitted from this lock) plus Darwin-only deps such as PyObjC, which `pystray` and `keyboard` need at import time.

If the resolver bumps the CUDA torch pin anyway, add a marker-limited constraint for `sys_platform == 'win32' or sys_platform == 'linux'` at the current cu130 versions and lock again. Do not constrain Darwin.

## Verify on this machine

`.python-version` is `3.11` (`requires-python` is `>=3.11,<3.13`).

- `uv sync`
- `uv run python -c "import phologtolabstreaminglayer, keyboard, pylsl, torch; print(torch.__version__)"`

`import keyboard` is the likely import failure if Quartz is missing; the Darwin lock should pull it via `pystray`. Footer VAD calls `faster_whisper` lazily and already degrades to “unavailable” if that import fails. `faster-whisper` stays Windows-only in whisper-timestamped so Linux CTranslate2 is unchanged. That is enough for the app to build and import; enabling the VAD model on arm64 would be a separate whisper-timestamped marker change.

Do not run [`scripts/build_macOS_app.py`](PhoLogToLabStreamingLayer/scripts/build_macOS_app.py) as part of this. It is a full PyInstaller bundle, and its `--icon` still points at a `.ico` rather than the existing `.icns`.
