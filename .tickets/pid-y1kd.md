---
id: pid-y1kd
status: open
deps: []
links: []
created: 2026-11-28T11:18:28Z
type: chore
priority: 3
tags: [owner, android]
---
# Check large AVIF images on a phone

AVIF images over about 2000 px a side get no bitmap from the emulator's AV1 decoder through `MediaMetadataRetriever`. Check on a phone (the owner's Pixel list, item 33) whether the real decoder does.

- `MediaMetadataRetriever` does not decode JPEG, PNG, WebP or GIF (plan 1d probe), so the Rust converter stays for those. HEIC/AVIF conversion on Android uses it (commit 041caf8, owner option 1).

## Notes

**2026-12-25T09:20:45Z**

Owner, 2026-12-25: may not have a large AVIF to hand and will look later. Still open.
