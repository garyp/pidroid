---
id: pid-cogk
status: open
deps: []
links: []
created: 2026-12-11T20:34:20Z
type: bug
priority: 2
tags: [review, security]
---
# Bug-report export: redaction review minors

From 6e511d9 and 930268b: a key straddling the title cut leaves an unredacted prefix in the title and conversations.jsonl; base64 of a secret inside a larger blob (e.g. Basic user:key) is caught only at a 3-byte-aligned offset; -dirty is stale for unstaged edits; an Android property over 91 bytes reads as bionic's placeholder (use __system_property_read_callback); dedup_by leaves non-adjacent duplicate needles; a secret that is a common word redacts unrelated text.

