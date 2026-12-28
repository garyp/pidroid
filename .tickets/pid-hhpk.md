---
id: pid-hhpk
status: closed
deps: []
links: []
created: 2026-12-18T14:59:49Z
type: feature
priority: 3
tags: [ui, ux, owner-observations, release-2-5]
---
# Syntax-highlight and colour the diff on the extension install card

Owner request (2026-12-18): "when the install extension approval card shows, I want the diff to be syntax highlighted and colorized."

Today the install card shows its diff as one monospace Text (ui/lib/trusted/extension_card.dart, key extension-diff), first 40 lines until Show all, with no token colours and no added/removed line tint. The source-change card already tints lines by kind (ui/lib/trusted/source_card.dart); the skill card's diff is plain like the extension card's.

Wanted: a syntax-highlighted, colourised diff on the extension install card, and preferably on the skill and source cards too so the proposal cards look alike. It must stay readable in light and dark, selectable and left-to-right, must not render Markdown or links from the agent's text, and must not block the card's first frame on a large diff.

Pointer: ui/pubspec.yaml has no highlighting package; check the latest upstream option per AGENTS.md and note the APK-size cost. If Rust can supply per-file paths and line kinds (as it does for source changes) that may help, but it is not required.

Acceptance: a TypeScript diff on the install card shows coloured keywords, strings and comments plus added/removed tints, in both themes, with Show all and the cut-lines Install flow unchanged, and no link or Markdown rendering in the diff.


## Notes

**2026-12-23T16:14:16Z**

2026-12-23: similar 3.3.0 (in the tree since #164) adds indent_heuristic, which may make the card's diff easier to read.

**2026-12-23T23:03:25Z**

2026-12-23: the owner will choose when this is picked up: (1) line tints only, no new package; (2) tints plus re_highlight (lesser-known, last release early 2024); (3) tints plus syntax_highlight (supports TypeScript, but depends on the native super_clipboard plugin).

**2026-12-28T00:59:14Z**

2026-12-28: coordinator chose line tints only, no new package (the thread's recommendation). Syntax colours are a later option: re_highlight or syntax_highlight, each needs the owner's OK as a lesser-known package.

**2026-12-28T01:36:11Z**

2026-12-28: done with added and removed line tints on the install, skill and source cards, no new package.
