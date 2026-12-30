---
id: pid-u2z3
status: closed
deps: [pid-98fe, pid-brni, pid-qabj]
links: []
created: 2026-12-28T12:56:21Z
type: task
priority: 2
parent: pid-8far
tags: [core, security, release-2-6]
---
# Package store: shipped layer, checked download and capped unpack

The core store of whole packages by integrity hash, in a read-only shipped layer and a downloaded layer; fetch from registry.npmjs.org as a user job over the lock's exact addresses; sha512 over the compressed file; unpack in the converter and check what comes back; a mock registry for tests. Design: docs/superpowers/specs/2026-12-28-packages-on-the-phone-design.md, sections 3, 4.1, 5.2 and 5.3.

## Acceptance Criteria

Hostile and wrong packages are refused in tests, and nothing is half stored.


## Notes

**2026-12-28T14:23:07Z**

From the spike (pid-98fe): packages need their own unpacker, canonical tarball addresses and name checks (design section 5.2). Architect, 2026-12-28: of pid-btix only its build step 1 (the shared review and the extension kind) is needed.

**2026-12-29T00:17:05Z**

Applying a review holds the agent slot for its whole duration, so a long apply blocks shutdown. Extension installs are short; a package install kind must not hold the slot that long (found in code review of pid-qabj).

**2026-12-29T13:49:26Z**

2026-12-29, owner decision 40: no fixed cap on download or unpack. Stream to storage; the limit is free storage with a reserve, and the lock's hash stops a wrong download. See the note of this date on pid-8far and wait for the architect's changed design text.

**2026-12-29T18:37:58Z**

Tasks 7 to 9 are on claude/project-thread-1nvyk3; Task 10 (emulator run of add) is next. Open: ENTRY_BYTES (4096, core/pidroid-core/src/staged.rs) is an estimate, the amendment asks for it to be measured on a phone's file system; streamed unpack has not run on Android; a Stop while the converter is silent ends the unpack thread only at its next output or after 60 s (the store gains nothing meanwhile). disk_space.rs is the file of 3a293025 (claude/project-thread-ho193m).

**2026-12-29T21:00:00Z**

On claude/project-thread-1nvyk3: the converter's memory limit (amendment item 3) and Task 10. A build's converter limits its data to availMem less the threshold; Converter::bundle_to_file streams a build to a file with no size cap. On a 2.4 GiB emulator, `scripts/emulator-selftest.sh packages` passed 9 of 9: add of yaml 2.9.1 and isomorphic-git 1.46.0 from registry.npmjs.org, the stored yaml bundled, a set too large failing only the converter. Not held: the size caps stay on Converter::bundle (the app holds tree, tar and build whole); the low-memory killer still took other apps' cached processes in two of three over-limit runs; PiDroid's own build needs between 384 and 448 MiB of the limit, so a phone with less than about 470 MB free now fails to build it. ENTRY_BYTES is still unmeasured; no phone measured. Still to do before a PR: fresh review.

**2026-12-30T00:50:00Z**

Rebased onto main (b97be290). On 11097660 scripts/pr-checks.sh passed (rustfmt, rust, rust-affected, flutter, kotlin), the package integration tests passed (62 of 62) and `scripts/emulator-selftest.sh packages` passed 9 of 9 on a run.cloud x86_64 emulator. PR opened against main; it merges after the 2.5.0 release, once the architect has answered on the New surface. Close this ticket with the merge. disk_space.rs matches 862c5f2e (pid-ruzu, not yet on main).

**2026-12-30T01:03:22Z**

Closed with the merge of PR 435. v2.5.0 is published; the branch is rebased on 1845474f, where main has no disk_space.rs of its own.
