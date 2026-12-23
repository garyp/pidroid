---
id: pid-8eqq
status: closed
deps: []
links: []
created: 2026-12-22T16:45:42Z
type: bug
priority: 2
tags: [a2ui, ui, review]
---
# Extension surfaces with hyphenated component ids stop rendering after a2ui_core 0.12

a2ui_core 0.12.0 rejects v1.0 component ids that are not UAX #31 identifiers (lib/src/processing/processor.dart); 0.10.0 (in 2.0.0) accepted them. render_ui output cannot contain such ids (Express identifiers are ASCII), but raw-JSON components from installed extensions (pidroid.toolViews) can, and then show as broken. Also check that install-time validation (web_core) rejects them, so authors get an error. Data-compat rule: decide before the next release.


## Notes

**2026-12-23T16:14:17Z**

2026-12-23: closed without a fix. The owner accepted it: no bundled extension uses a hyphenated component id. Mention it in the next release's notes.
