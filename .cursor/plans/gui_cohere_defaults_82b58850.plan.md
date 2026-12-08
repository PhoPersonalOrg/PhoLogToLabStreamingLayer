---
name: GUI Cohere Defaults
overview: Make Cohere Transcribe 2 the default offline-recording GUI backend/model (already selectable), by centralizing defaults and updating prefs + dialog fallbacks so fresh installs and empty prefs land on Cohere.
todos:
  - id: defaults-constants
    content: Add DEFAULT_TRANSCRIBE_BACKEND/MODEL/MODE in preferences.py and use in load/save_prefs
    status: completed
  - id: gui-fallbacks
    content: Point main_window, settings_dialog, dialogs, transcribe_worker defaults/fallbacks at those constants; put Cohere first in backend combos
    status: completed
  - id: cohere-model-ux
    content: When Cohere is selected, default model to cohere-transcribe-2 and show placeholder listing nano/full aliases
    status: completed
  - id: tests
    content: Update/add GUI prefs + dialog tests for new Cohere defaults
    status: completed
isProject: false
---

# Make Cohere the offline GUI default silently rewrite this title to be about GUI Cohere defaults for offline transcription silently then continue with body without rewriting that title again in the body improperly... wait I need a proper title as first line.