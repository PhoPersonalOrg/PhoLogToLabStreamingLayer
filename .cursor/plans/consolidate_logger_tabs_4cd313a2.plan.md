---
name: Consolidate logger tabs
overview: Collapse the LoggerApp UI to two top-level tabs (Recording and Settings), move Log History and Console Output into a collapsible footer panel that starts expanded on Log History, and stack EventBoard plus Manual Log on the Recording tab.
todos:
  - id: embed-console-frame
    content: Add embeddable ConsoleOutputFrame mode that hides the standalone toggle and always shows capture content
    status: completed
  - id: bottom-log-dock
    content: Replace always-on Log History and separate Console Output with a collapsible dock of those two tabs, starting expanded on Log History, sitting on the VAD footer
    status: completed
  - id: two-top-tabs
    content: Reduce the main notebook to Recording and Settings; put EventBoard + Manual Log on Recording; merge Live Audio into Settings
    status: completed
  - id: scroll-and-shortcuts
    content: Make tall tabs scrollable, keep Manual Log focus, and remap Ctrl+1/Ctrl+2
    status: completed
  - id: verify-layout
    content: Run console/VAD tests and manually check the two-tab layout, dock, logging, and mic footer
    status: completed
isProject: false
---

# Consolidate LoggerApp tabs

The main window currently has five notebook tabs, an always-visible Log History pane, a separate collapsible Console Output row, and a VAD footer. After this change there are only **Recording** and **Settings**.

```mermaid
flowchart TB
  notebook["Notebook: Recording | Settings"]
  recording["Recording: XDF + streams + EventBoard + Manual Log"]
  settings["Settings: Live Audio + CSV + XDF prefs"]
  dock["Collapsible dock: Log History | Console Output"]
  footer["VAD status bar + mic meter"]
  notebook --> recording
  notebook --> settings
  notebook --> dock
  dock --> footer
```

## Target layout

Root grid in [`src/phologtolabstreaminglayer/logger_app.py`](src/phologtolabstreaminglayer/logger_app.py) `setup_gui()`:

- Row 0: notebook, weight 1
- Row 1: collapsible log dock, weight 1 while expanded, 0 while collapsed
- Row 2: existing VAD footer from [`src/phologtolabstreaminglayer/features/vad_status.py`](src/phologtolabstreaminglayer/features/vad_status.py)

**Recording tab** (top to bottom):

1. LSL status, XDF controls, stream monitor (unchanged)
2. EventBoard (`setup_eventboard_gui`)
3. Manual Log entry, Log button, and `Ready` status line

**Settings tab** (top to bottom):

1. Live Audio Transcription group from `setup_gui_LiveWhisperTranscriptionAppMixin`, including the raw-audio status line
2. Live Log CSV
3. XDF Recording preferences

Shift the hardcoded rows in `setup_live_log_csv_settings_gui` (row 0) and `setup_recording_settings_gui` (row 1) so Live Audio occupies row 0.

## Bottom collapsible dock

Replace the current always-on Log History frame and the separate Console Output toggle with one dock attached to the status bar:

- Header stays visible: collapse/expand control plus a two-tab notebook labeled **Log History** and **Console Output**
- Starts **expanded**, with **Log History** selected (confirmed)
- Collapsing hides both tab contents; the VAD footer stays visible
- Log History keeps `self.log_display`, auto-scroll, Clear Log Display, `update_log_display()`, and live CSV mirroring
- Console Output keeps stdout/stderr capture, Clear, Auto-scroll, 8pt font, and shutdown `restore_streams()`

Implementation: add an embeddable mode on [`ConsoleOutputFrame`](src/phologtolabstreaminglayer/features/console_output_tk.py) that hides its own toggle and always shows capture content, then host that frame as the Console Output tab. Keep `self.console_output_frame` so [`on_closing`](src/phologtolabstreaminglayer/logger_app.py) still detaches streams before stop work. Existing [`tests/test_console_output_shutdown.py`](tests/test_console_output_shutdown.py) should keep passing with the default standalone toggle.

Do not persist dock collapse/tab selection in this pass.

## Recording tab fit

Default window is `900x720`. Recording will be taller once EventBoard and Manual Log move onto it. Make the Recording tab (and Settings if needed) a vertically scrollable canvas so the EventBoard and Manual Log stay reachable when the dock is expanded. Keep focusing `self.text_entry` at startup.

## Other wiring

- Top-level tabs: only `Recording` and `Settings`; shortcuts become Ctrl+1 and Ctrl+2
- Remove the old Live Audio / EventBoard / Manual Log notebook pages
- Keep mic combo bind, VAD device following, transcription Start/Stop, and all recording/LSL behavior
- Light comment/docstring updates that still say “Live Audio tab”; README only if it names those tabs

## Verification

- `uv run python -m unittest tests.test_console_output_shutdown tests.test_vad_status -v`
- Launch `uv run logger_app` from PowerShell and check:
  - Only Recording and Settings tabs
  - EventBoard then Manual Log on Recording; Enter still logs
  - Live Audio controls on Settings; mic change still updates the footer meter
  - Dock starts expanded on Log History; collapsing leaves the VAD bar
  - Console Output still captures prints after expanding that tab
