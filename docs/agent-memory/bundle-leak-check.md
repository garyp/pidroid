---
name: Bundle-leak check false positives
description: Why the release check's base-archive windows must be high-information bytes
last-checked: 2026-12-14
---

The release check looks for 64-byte windows of the base archive in the native libraries. A window of low-information
bytes (a table the core library also holds) gives a false positive. `windows()` in `scripts/base-archive.mjs` picks
high-information windows and throws if it finds none; if the check flags a library, look at the matched bytes
before assuming a leak.
