---
id: pid-ogbf
status: in_progress
deps: [pid-3q46, pid-pviu]
links: []
created: 2026-12-19T00:00:00Z
type: bug
priority: 2
parent: pid-40lr
tags: [phase-8, review, ui, ux, daily-reliability]
---
# Keep the typed text when a slash command is refused

**Problem:** picking a command from the `/` sheet clears the composer field before the command runs: `ui/lib/composer.dart:196-199` calls `_state.text.clear()` and then `await widget.onCommand?.call(id, args.trim())`. If the run is refused, the arguments the user typed are lost.

**To see it:** type `/review some text`, pick the command while its extension is turned off or its route has expired; the field is empty afterwards.

**Fix:** clear only after `onCommand` succeeds, or restore the text on failure.

## Acceptance Criteria

A widget test: when `onCommand` fails, the typed text is still in the field; when it succeeds, the field is cleared.

## Notes

**2026-12-24T21:50:00Z**

Picked for 2.2.0 (product, 2026-12-24), done by whoever does pid-lk8i, since both change the composer drafts. Build it on PR 185. `_runCommand` in ui/lib/shell.dart catches every error, so the composer never learns that a command was refused; it has to pass that back. The text goes back to the conversation it was typed in, and never replaces something typed since. A run refused later, at its gate, is pid-hmlh.
