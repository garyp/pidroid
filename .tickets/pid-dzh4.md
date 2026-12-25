---
id: pid-dzh4
status: open
deps: []
links: [pid-4881]
created: 2026-12-22T12:59:18Z
type: task
priority: 2
tags: [release-ci, android, owner, tests]
---
# Run Pixel items 38, 39, 39a and 40 on the 2.1.0 release

The owner installs the released 2.1.0 APK over 2.0.0 (data is kept: the policy.db and surfaces.db migrations run on a real phone) and runs ui/android/README.md items 38, 39, 39a and 40 (docs/release/checklist.md section 3).


## Notes

**2026-12-24T22:34:59Z**

2.1.0 is out. Back up from 2.0.0 first. Confirm the released APK opens (nothing here runs the arm64 file), and press Back with the keyboard open several times (run.cloud emulators froze there). Paste docs/release/known-limits.md into the release notes (a session may not edit releases).

**2026-12-25T08:22:53Z**

Owner, 2026-12-25: 2.0.0 opened on the phone with no problem, and so did 2.1.0. The other checks (Back with the keyboard open, items 38, 39, 39a and 40, the known limits in the release notes) stay open.

**2026-12-25T08:23:46Z**

Owner, 2026-12-25: known limits need not be added to each release's notes, so that step is dropped from this ticket.

**2026-12-25T08:26:31Z**

Owner, 2026-12-25: tried the back gesture several times with the composer open in a chat on the phone, and it worked fine. Items 38, 39, 39a and 40 stay open.

**2026-12-25T09:20:45Z**

Owner, 2026-12-25, on 2.1.0: the item 40 check (old history, a reply with the saved key, a write allowed once) worked fine. 39a: no overlay app installed, so not run yet; an app opened as a bubble stayed visible over the shielded screens, which is expected (System UI draws bubbles, setHideOverlayWindows does not hide them, and a tap on one goes to the bubble, not through it). Items 38, 39 and 39a stay open.
