---
id: pid-1l8y
status: closed
deps: [pid-u2z3]
links: [pid-ntft, pid-9lxn]
created: 2026-12-28T12:56:21Z
type: feature
priority: 2
parent: pid-8far
tags: [core, runtime-js, ui, security, release-2-6]
---
# Build an extension from its lock and show its packages on the card

Bundle a version that has a lock; keep shared packages out with PiDroid's Rolldown plugin; warn on a version mismatch; the Packages section on the install and update cards; locks stored per version and packages carried in backups; old versions with unused dependencies keep loading. Design: docs/superpowers/specs/2026-12-28-packages-on-the-phone-design.md, sections 4.2, 5.1 and 5.6. Ships together with the resolver.

## Acceptance Criteria

An extension with a dependency installs from a lock, runs on an emulator, and turns back on and restores offline.


## Notes

**2026-12-29T17:06:44Z**

Bundling memory measured on a 2.4 GiB emulator (docs/superpowers/spikes/2026-12-29-bundle-memory.md). Converter: about 48 bytes of RSS per byte of dense generated JS (about 20 for the base tree); 28 MiB of added code bundled, 32 MiB got the converter killed, within the 64 MiB input cap; the 32 MiB output cap is hit first, between 16 and 20 MiB added. Streaming leaves the app process flat. In front and during a turn only converters were killed (after dozens of other apps' cached processes); with no foreground service the runtime process was killed too. RLIMIT_AS and RLIMIT_DATA can be set in the isolated process and fail a too-large set without low-memory kills. A streamed converter on Android gives no reason when it fails: check sizes before calling. MAX_COMPILE_MODULES unaffected (37 outputs at every size). Not measured: a real phone, real package code.

**2026-12-29T21:00:00Z**

From pid-u2z3 (amendment item 3):
- A bundle that starts from a user's Install must run under the foreground service, so that leaving the app does not expose the runtime to the low-memory killer. Not done there.
- Build a set of packages with Converter::bundle_to_file (stream in from the store's files, output to a file, no size caps) and state the packages' bytes as BundleInput::set_bytes. Producing the input tar from the store without holding it, and reading the output file without holding it, are this ticket's; Converter::bundle keeps the 64 MiB and 32 MiB caps.
- BundleError::Memory carries what was needed and what was free; the card's message should use it.

**2026-12-30T03:14:45Z**

Plan Tasks 1 to 5 built on claude/npm-loader (lock reader, card summary, extension build in the converter, streamed output and stop). Tasks 6 to 14 remain; no PR yet.

**2026-12-30T09:05:00Z**

2026-12-30: the converter's memory on a real phone has no phone visit to ride on (the trusted-process trial is dropped, see pid-alfp). Architect's ask: each build's figures (input size, peak memory, the limit chosen) go into Diagnostics and the bug report in 2.6.0, so the owner's first real install gives the reading. Check them on the emulator.

**2026-12-30T10:00:00Z**

Plan Tasks 6 to 13 built on claude/npm-loader. Left: Task 14 (docs, emulator run, fresh review, PR). The card gives no download size for packages not yet stored until pid-vdfw's look-up.

**2026-12-30T12:33:54Z**

2026-12-30: record of each limited build added (Diagnostics and bug report), docs written, rebased, scripts/pr-checks.sh green at be4f2168. Emulator run with real registry packages: install, progress, Stop, tools run, memory refusal, update from stored packages, older version on offline, backup, clear storage and offline restore with both tools running. Screenshots in the project files under pid-1l8y/. Left: fresh review, product acceptance, PR.

**2026-12-30T16:55:17Z**

2026-12-30, architect and product notes: the estimate that refuses a build is 28 bytes per input byte, down from 48 per package byte (real packages grew the converter's resident memory by 10 to 13 per input byte on the emulator; spike, Real packages). The card's memory refusal says what to do, with GB above 1,024 MB; a refused propose_extension gives the assistant both numbers to pass on; the opened package list takes the place of the line under the named packages. Emulator screenshots 30 to 35 in the project files under pid-1l8y/. pid-9lxn (try anyway) and pid-4lxn (Release 2.6.0, waits on pid-vdfw) filed.

**2026-12-30T18:41:30Z**

Closed with PR #466. The limits audit lists the build memory estimate. The resolver (pid-vdfw) is not in this PR; release 2.6.0 (pid-4lxn) waits on it.
