---
id: pid-jgtp
status: open
deps: []
links: [pid-3l7q]
created: 2026-12-27T02:27:56Z
type: chore
priority: 3
tags: [core, security, upstream, release-2-5]
---
# Move to the next rquickjs release for the rest of quickjs-ng 0.19.0

rquickjs-sys 0.15.0 (latest on 2026-12-27) reports quickjs-ng 0.18.0, but the engine source it vendors is a later snapshot that already holds 0.19.0's memory-safety fixes, among them #1826, #1827, the memory-safety bugs of #1923 and the keyed hash tables of #1931. No security upgrade is needed, and 2.3.0 is not affected.

Checked 2026-12-27 by building the vendored sources with AddressSanitizer on x86_64 and running quickjs-ng 0.19.0's `tests/*.js`, with assertions on as in PiDroid's build: no sanitizer errors (0.18.0 has several). Upstream behaviour that differs from 0.19.0: two engine leaks that fail a debug assertion when a runtime is freed (at worst the isolated child aborts; bug858 and prepare-stack-trace-leak), an async generator request-ordering bug that can give a wrong value (async-generator-queue and async-generator-reentry), and newer features (stack traces, proxy toString). Not run: test262, an Android build.

What the next rquickjs release would add: those fixes and, from rquickjs's unreleased changelog, scheduler wakeups lost when several futures drive one AsyncRuntime and set_max_stack_size limits above 16 MiB disabling the stack check (check both against core/runtime).

For a later engine bug: containment is in docs/superpowers/specs/2026-11-24-pidroid-v2-architecture-design.md §7, "A memory-safety bug in the C engine" (the engine runs in isolatedProcess children; such a bug gains only the runtime's grants, through the same checks; provisional until the Pixel run, pid-dzh4). The codemode child is checked too: its calls are limited to the script's tools, globals and pending tool namespaces (core/pidroid-core/src/codemode.rs, check_caps). To take a fix before rquickjs ships it: a `[patch.crates-io]` copy of rquickjs-sys with the newer quickjs-ng sources in its `quickjs/` folder, add any new source file to the copy's `build.rs` list, regenerate the bundled bindings if `quickjs.h` changed (Android builds run bindgen), and change the engine version that keys the bytecode cache (`core/pidroid-core/build.rs`, `core/codemode/src/vm.rs`, `jsbuild/cache.rs`), since the copy keeps version 0.15.0 and quickjs-ng 0.19.0 changes the bytecode format. Then run the core tests and emulator journeys. Ask the owner before carrying such a copy.

## Acceptance Criteria

PiDroid is on an rquickjs release whose engine passes quickjs-ng 0.19.0's tests, or a note records why not.

## Notes

**2026-12-27T15:18:01Z**

Product, 2026-12-27: moved to 2.5.0 when 2.4.0 was closed off. Not needed for the 2.4.0 release.

**2026-12-27T19:45:23Z**

2026-12-27: no newer release exists yet. crates.io's latest rquickjs and rquickjs-sys are both 0.15.0 (published 2026-11-27), so there is nothing to move to and no code changes. Of the two unreleased rquickjs fixes: neither stack limit PiDroid uses is above 16 MiB (the runtime sets none, the codemode VM 1 MiB); the lost scheduler wakeups are already worked around by Engine::flush (core/runtime/src/runtime/quickjs.rs), which the upstream fix may let us simplify. Waits on upstream.
