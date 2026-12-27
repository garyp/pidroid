---
id: pid-3l7q
status: closed
deps: []
links: [pid-jgtp]
created: 2026-12-27T02:27:18Z
type: chore
priority: 2
tags: [tooling, docs, upstream]
---
# Review 2.3.0's dependency updates and make the review a release step

Owner (2026-12-27): when updating dependencies, check the release notes for new features that might be useful to integrate into PiDroid or that might allow removing or simplifying PiDroid code that upstream can now handle, especially for core dependencies (Pi Durable, pi-ai, pi-codemode, QuickJS, A2UI). File tickets for what is found and prioritize them with regular work. Do it for PR 266 and add it as a standing step in docs/release/checklist.md.


## Notes

**2026-12-27T02:28:01Z**

Reviewed for PR 266 (2026-12-27). Pi 1.12.0 (still the latest): nothing to adopt. Pi Durable's compaction fix comes with the upgrade; ToolExecutionApi.caller has no PiDroid tool with a costly structuredOutput to skip; fuller bash output and ExecutionError.exited need a shell. pi-ai's preferred-provider order ranks Pi's partners first, and verificationUriComplete is for device-code sign-in, which PiDroid does not run. pi-codemode, pi-mcp and pi-schema list no changes; chord's are in parts PiDroid does not import. Unchanged: rquickjs, rusqlite, reqwest, rustls, gix, flutter_rust_bridge, Flutter, a2ui_core and a2ui_flutter are at their latest. Newer: quickjs-ng (pid-jgtp), @a2ui (pid-4ny3), oxc and rolldown (pid-iwiv), and patch releases of a few Rust crates. Android Gradle libraries were not checked.
