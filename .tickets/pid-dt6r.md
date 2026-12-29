---
id: pid-dt6r
status: open
deps: []
links: [pid-8evp]
created: 2026-12-29T08:24:23Z
type: bug
priority: 3
tags: [runtime-js, security, ux]
---
# A conversation title that starts a saved secret shows as redacted to past-conversations

runtime-js/src/builtins/past-conversations/index.ts (scrubTitle) applies the cut-off-key rule to every title: redactSecrets(title, {cut: true}). So a whole, uncut title that happens to be the start of a saved secret (or ends in one) shows as [redacted]. The rule is meant for text that was cut inside a secret (core/pidroid-core/src/ui/export_bug.rs, apply_cut). Decide whether only titles that may have been cut should get it, without leaving part of a key from a truncated title (see pid-8evp).

## Acceptance Criteria

An uncut title is redacted only for what the whole-value rule (or a real cut) requires, with a test

