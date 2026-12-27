---
id: pid-jgtp
status: open
deps: []
links: [pid-3l7q]
created: 2026-12-27T02:27:56Z
type: chore
priority: 3
tags: [core, security, upstream, release-2-4]
---
# Move to the next rquickjs release for the rest of quickjs-ng 0.19.0

rquickjs-sys 0.15.0 (latest on 2026-12-27) reports quickjs-ng 0.18.0, but the engine source it vendors is a later snapshot that already holds 0.19.0's memory-safety fixes, among them #1826, #1827, the memory-safety bugs of #1923 and the keyed hash tables of #1931. No security upgrade is needed, and 2.3.0 is not affected.

Checked 2026-12-27 by building the vendored sources with AddressSanitizer on x86_64 and running quickjs-ng 0.19.0's `tests/*.js`: no sanitizer errors (0.18.0 built the same way has several). Four tests fail there and pass on 0.19.0: async-generator-queue and async-generator-reentry (request ordering), bug1248 (async stack traces, a feature) and prepare-stack-trace-leak (a leak). Not run: test262, an Android build.

What the next rquickjs release would add: those fixes, small leak fixes (#1958, #1966) and, from rquickjs's unreleased changelog, scheduler wakeups lost when several futures drive one AsyncRuntime and set_max_stack_size limits above 16 MiB disabling the stack check (check both against core/runtime).

For a later engine bug: containment is in docs/superpowers/specs/2026-11-24-pidroid-v2-architecture-design.md §7, "A memory-safety bug in the C engine" (the engine runs in isolatedProcess children; such a bug gains only the runtime's grants, through the same checks; provisional until the Pixel run, pid-dzh4). The codemode child is checked too: it can call only the tools its script was given (core/pidroid-core/src/codemode.rs, check_caps). To take a fix before rquickjs ships it: a `[patch.crates-io]` copy of rquickjs-sys with the newer quickjs-ng sources in its `quickjs/` folder, then regenerate bindings if `quickjs.h` changed (the Android builds already run bindgen) and run the core tests and emulator journeys. Ask the owner before carrying such a copy.

## Acceptance Criteria

PiDroid is on an rquickjs release whose engine passes the four tests above, or a note records why not.
