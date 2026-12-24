---
id: pid-ogbf
status: in_progress
deps: [pid-3q46]
links: []
created: 2026-12-19T00:00:00Z
type: bug
priority: 2
tags: [phase-8, review, ui, ux]
---
# Keep the typed text when a slash command is refused

**Problem:** picking a command from the `/` sheet clears the composer field before the command runs: `ui/lib/composer.dart:196-199` calls `_state.text.clear()` and then `await widget.onCommand?.call(id, args.trim())`. If the run is refused, the arguments the user typed are lost.

**To see it:** type `/review some text`, pick the command while its extension is turned off or its route has expired; the field is empty afterwards.

**Fix:** clear only after `onCommand` succeeds, or restore the text on failure.

## Acceptance Criteria

A widget test: when `onCommand` fails, the typed text is still in the field; when it succeeds, the field is cleared.
