---
id: pid-7j08
status: open
deps: []
links: [pid-usqt]
created: 2026-12-30T01:38:58Z
type: task
priority: 3
parent: pid-4lgq
tags: [limits, owner-observations, core, android]
---
# Let the assistant share a file over 64 MiB with the device share action

The share action refuses a file over 64 MiB: core/schema/device-sources.json declares the path argument with maxBytes 67108864, and shared_file in core/pidroid-core/src/device/mod.rs refuses a longer file ('... at most 67108864 can be shared'). The code shows no resource the number protects: Rust only stats the file (symlink_metadata), and Kotlin (DeviceProvider.buildShareIntent) passes a FileProvider URI to the share sheet, so PiDroid neither copies nor buffers it; the receiving app streams it. The number was picked in docs/superpowers/plans/2026-11-27-pidroid-v2-phase1d-builtins.md. Attachments have no such cap, so a user can attach a file the assistant cannot share back. Audit (docs/superpowers/references/2026-12-29-limits-audit.md): verdict REMOVE. The generated runtime-js/src/generated/device-sources.ts and the tool description in runtime-js/src/builtins/device/index.ts state the limit too.

## Acceptance Criteria

A file over 64 MiB under /files, /workspace or /inbox can be shared, and the tool description states no size limit.

