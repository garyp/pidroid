---
id: pid-sfgm
status: in_progress
deps: []
links: []
created: 2026-12-29T17:08:17Z
type: feature
priority: 2
external-ref: gh-386
tags: [release-2-7, core, runtime-js]
---
# A pull request from the app is based on current upstream main, not on the installed release's source

Found reviewing PR 386 (gh-386), the pull request made by PiDroid's own assistant on the owner's phone from the 2.4.0 release, 2026-12-29. The assistant worked on the 2.4.0 source and opened the pull request from it without fetching current main, so the reviewer had to rebase it over later changes. When the network is there and the user asks for a pull request, fetch upstream main, rebase the change onto it (the same rebase process as an app update, with a clear notice when it does not apply) and open the pull request from that. Self-modification itself stays fully offline on the installed source (owner decision 34); this is only for the optional push upstream. Needed by the Create pull request button (pid-ye08).

## Acceptance Criteria

A pull request made from an older release contains only the user's change on top of current main; when the rebase fails the user is told and nothing is pushed.


## Notes

**2026-12-29T17:30:16Z**

Source folders from 2.4.0 where the user committed on top of the build's 'Uncommitted changes in this build' commit (mise.lock only, author PiDroid build) still carry it in their history; the rebase onto upstream main should drop it (pid-rypn).

**2026-12-31T17:43:59Z**

The assistant path (spec 5.9) is done, and Rust's rebase onto a fetched tip is built (jsbuild/publish.rs) but nothing calls it yet. The Create pull request button (pid-ye08, plan PRs 4 and 5) remains. Checked with the git tool in Node against git http-backend; not on an emulator.
