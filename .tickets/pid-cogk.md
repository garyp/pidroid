---
id: pid-cogk
status: closed
deps: []
links: [pid-4nks]
created: 2026-12-11T20:34:20Z
type: bug
priority: 2
parent: pid-40lr
tags: [review, security, daily-reliability]
---
# Bug-report export: redact cut and base64-wrapped keys

A bug report is a file the user shares, and two forms of a saved key can still be in it. From the review of 6e511d9 and 930268b:

- A key that straddles the cut of a conversation title (200 bytes, MAX_TITLE_BYTES in core/pidroid-core/src/ui/conversation.rs) leaves its first part in the title, and so in conversations.jsonl, the manifest, the file name and the share subject.
- A key inside a larger base64 value (such as the `user:key` of a Basic header) is found only when it starts at a 3-byte boundary.

The search is in core/pidroid-core/src/ui/export_bug.rs (`forms`, `Redactor`), which also leaves duplicate search texts that are not next to each other (`dedup_by`). The review's other minors, which leak nothing, are in pid-4nks.

## Acceptance Criteria

- No piece of 8 or more characters of a saved key is left at the end of a cut title, in any of the places above.
- A saved key inside a longer base64 value is redacted at all three alignments, in the standard and the URL-safe alphabet.
- Text that holds no key is unchanged, and the manifest still lists what was redacted by name only.
- Tests for each, beside no_secret_enters_the_zip and nested_escaped_and_encoded_forms_are_redacted. One bug report is exported on a run.cloud emulator with a dummy key.

## Notes

**2026-12-24T21:50:00Z**

Picked for 2.2.0 and narrowed to the two leaks (product, 2026-12-24). Nothing stored changes, and no open pull request touches these files.

**2026-12-24T23:01:56Z**

Found while fixing: titles made from the first message are cut at 60 characters in runtime-js, not only at 200 bytes. Durable conversation rows hold no title, so conversations.jsonl never held a cut one. Line-wrapped base64 is in pid-8evp.
