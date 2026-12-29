---
id: pid-8evp
status: open
deps: []
links: [pid-dt6r]
created: 2026-12-24T22:18:33Z
type: bug
priority: 3
tags: [security, review]
---
# Redact a key in line-wrapped base64 in bug reports

core/pidroid-core/src/ui/export_bug.rs finds a saved key in base64 only when the encoded text is unbroken. Base64 wrapped at 76 columns (as `base64` prints it in tool output) splits a long key's encoding over lines, stored as \n escapes, so the lines stay in the bug report. Found reviewing pid-cogk; older than that change.

## Acceptance Criteria

A saved key inside line-wrapped base64 in a stored row is redacted, with a test; other text is unchanged.


## Notes

**2026-12-25T09:33:07Z**

2026-12-25, product check of PR #196's own choices: a related gap has no ticket of its own. A key split by a line break in a message keeps its first part in the conversation title (first line only), so that part stays in the bug report. Cover it here: a title that ends in the start of a saved key at a line break is redacted too, with a test.
