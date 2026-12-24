---
id: pid-8evp
status: open
deps: []
links: []
created: 2026-12-24T22:18:33Z
type: bug
priority: 3
tags: [security, review]
---
# Redact a key in line-wrapped base64 in bug reports

core/pidroid-core/src/ui/export_bug.rs finds a saved key in base64 only when the encoded text is unbroken. Base64 wrapped at 76 columns (as `base64` prints it in tool output) splits a long key's encoding over lines, stored as \n escapes, so the lines stay in the bug report. Found reviewing pid-cogk; older than that change.

## Acceptance Criteria

A saved key inside line-wrapped base64 in a stored row is redacted, with a test; other text is unchanged.

