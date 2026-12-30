---
id: pid-vzsn
status: closed
deps: [pid-vx0r]
links: [pid-69u8]
created: 2026-12-29T13:46:06Z
type: feature
priority: 2
tags: [core, ui, ux, security, owner-observations]
---
# Show review diffs of any length, loaded in pieces as you scroll

Owner, 2026-12-29: why do we cut diffs short, is there an inherent limit? Answer: no platform limit. The 3,000-line and 256 KiB caps (core/pidroid-core/src/ext/proposal.rs) are PiDroid's own; the cost they stand in for is that the whole diff is laid out as one Text and waiting cards are resent on every change (not measured). Do: the card fetches the diff in pieces and draws only what is on screen, built on PR 379's shared review card. New UI call, so the whole design goes to the software architect before building. Advice (2026-12-29): do not block approval; once every part can be opened, keep the plain warning and second tap only for anything that truly cannot load (owner decision 36). Another 2.6.0 design (views of own-code commits and diffs in Settings) should reuse the same diff view and fetch. Owner wants it in 2.6.0, after pid-vx0r and pid-3s58.

## Acceptance Criteria

A change of any size the app accepts can be read in full on every review card, in the Inbox and the conversation; scrolling a large diff stays responsive on an emulator.


## Notes

**2026-12-29T23:22:34Z**

Step 1 also removes the card JSON's escaped diff: today 256 KiB of quotes or backslashes can push an extension card past MAX_CARD_BYTES (review of PR 431, not run). The preview keeps it far below; check with a test.

**2026-12-30T00:52:43Z**

Diff screen follow-ups from review: jump-to-file lands on the first line of the file's first chunk, not on the file itself; the remembered chunk heights go stale when the screen is rotated or the text size changes.

**2026-12-30T02:04:59Z**

Limits audit: the paged diff's memory share and its row and chunk sizes are not measured on a phone (architect, PR 438).

**2026-12-30T07:22:34Z**

Closed with pid-jcjc. Own-code cards still cut their diffs: that is pid-c5au. Chunk heights going stale on rotation and the unmeasured sizes are pid-69u8.
