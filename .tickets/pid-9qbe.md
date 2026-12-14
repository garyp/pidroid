---
id: pid-9qbe
status: open
deps: [pid-9kwg]
links: []
created: 2026-12-07T00:00:00Z
type: epic
priority: 2
tags: [phase-18]
---
# Phase 18: Binary files

Two items (owner, 2026-12-04):

- **`download(url, path)` tool.** Saves a URL's raw response bytes to `/workspace`, through the same network permission card as `web_fetch` (which returns text only). Today nothing can bring a binary file from the network into the agent's files.
- **Codemode with standard JS APIs, binary-capable (needs design).** Scripts should use standard APIs such as `fetch` and an `fs` module, including binary data (`ArrayBuffer`/`Uint8Array`), instead of only the text-only `write` tool (pi-durable `dist/tools/write.js` L8-9). The owner rejected a base64 patch on `write`: PiDroid needs proper binary file support.
  - Constraints: the codemode sandbox holds zero capabilities today (spec §7.8, ocap by construction), so `fetch` and `fs` inside a script must be host functions Rust installs and gates with the same capabilities, grants and cards as the agent's own calls; secrets never enter the sandbox; check upstream pi-codemode first for an API to follow.
  - Until then a binary file reaches a draft only through `edit_extension` or a user-imported skill (Phase 2d ruling).
