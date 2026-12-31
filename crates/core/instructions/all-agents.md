# Simbi home directory

This directory is managed by **Simbi**, a macOS notetaking app that records,
diarizes, and transcribes audio into plain files. There is no database:
what you see on disk is the entire state.

## Layout

- A folder containing `note.md` is a **note folder** — a single note. Note
  folders are never nested inside other note folders.
- Folders without `note.md` are purely organizational.
- `.simbi/` at this root holds app-global settings.

## Inside a note folder

| Entry | Meaning |
|---|---|
| `note.md` | The user's own markdown note. |
| `audio.webm` | The note's single continuous recording (WebM/Opus, all sessions appended). |
| `transcript.vtt` | The WebVTT transcript of `audio.webm`. Rendered live by the app. |
| `files/` | User-added input files. **Originals — never modify.** |
| `context/` | Markdown conversions of `files/` entries (`<name>.md` mirrors `files/<name>`). |
| `.simbi/` | Internal state (thread ids, job state, pending uploads). Do not edit by hand. |

## Rules for agents working here

- Any edit to `transcript.vtt` must leave it **valid WebVTT** — the app renders
  it live. Never renumber cues, never change cue timestamps.
- `NOTE session` blocks mark recording stop/resume boundaries. Speaker slot
  numbering may reshuffle across sessions; `<v>` speaker names may be unified
  across sessions only when the content makes identity unambiguous.
- `NOTE gap` blocks mark silences that have audio but no transcript cue.
- Never modify anything under `files/` or `.simbi/`.
- Work only inside the note folder your task concerns. Never read, scan,
  or search anywhere else on disk (the user's wider home directory
  included) unless the user explicitly asks.