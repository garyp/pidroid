---
id: pid-3s58
status: closed
deps: [pid-vx0r]
links: []
created: 2026-12-29T13:18:09Z
type: feature
priority: 2
tags: [ui, ux, owner-observations, release-2-6]
---
# Highlight the changed words in review diffs

Owner request 2026-12-29: highlight the words that changed within a line, like other tools' word diffs. Product requirements: paired removed/added lines get a stronger shade of their own colour on differing words, plus an underline (not colour alone, readable in both themes); units are words and punctuation; a spaces-only change is shown; no highlighting when lines cannot be paired or more than about half the words differ; emphasis only, never hides, reorders or shortens text; one diff view (ui/lib/trusted/diff_text.dart) for all cards; very large diffs may skip it, with the limit documented.

## Acceptance Criteria

Screenshots in both themes: a long changed line fully readable, a pair with one word changed, a heavily rewritten line.

