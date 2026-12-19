---
id: pid-ogbf
status: open
deps: [pid-3q46]
links: []
created: 2026-12-19T00:00:00Z
type: bug
priority: 2
tags: [phase-8, review, ui, ux]
---
# Keep the typed text when a slash command is refused

ui/lib/composer.dart (around line 196-199): picking a command from the / sheet clears the composer field (_state.text.clear()) before widget.onCommand runs. If the run is refused the user's typed arguments are lost. Clear only after onCommand succeeds, or restore on failure. Source: Phase 8 final review, 2026-12-19 (docs/superpowers specs: extension UI surfaces, epic pid-3q46). (deferred Task 9 minor)

