---
id: pid-jgtp
status: open
deps: []
links: [pid-3l7q]
created: 2026-12-27T02:27:56Z
type: chore
priority: 2
tags: [core, security, upstream]
---
# Take quickjs-ng 0.19.0's memory-safety fixes once rquickjs ships them

rquickjs 0.15.0 (latest on crates.io on 2026-12-27, pinned in core/Cargo.toml) bundles quickjs-ng 0.18.0. quickjs-ng 0.19.0 (2026-12-23, https://github.com/quickjs-ng/quickjs/releases/tag/v0.19.0) has security fixes (#1923, details not listed), an Array.find ownership bug after an interrupt (#1826), a RegExp deletion bytecode lifetime bug (#1827) and hash table fixes (#1931). PiDroid runs model and extension code in QuickJS and interrupts it. Not checked: whether any of these is reachable in PiDroid. rquickjs's unreleased changelog also fixes scheduler wakeups lost when several futures drive one AsyncRuntime, and set_max_stack_size limits above 16 MiB disabling the stack check; check both against core/runtime when upgrading. Recheck at each dependency step; if rquickjs stays behind, decide whether the fixes justify building rquickjs-sys against a newer quickjs-ng.

## Acceptance Criteria

PiDroid ships quickjs-ng 0.19.0 or later, or a note records why not.

