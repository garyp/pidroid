---
id: pid-dzh4
status: open
deps: []
links: [pid-4881, pid-tfxo]
created: 2026-12-22T12:59:18Z
type: task
priority: 2
tags: [release-ci, android, owner, tests]
---
# Check the 2.3.0 release on the phone

The owner checks the published 2.3.0 APK on the Pixel (`docs/release/checklist.md` section 4, "On the Pixel"; owner, 2026-12-27: "I published 2.3.0. I'll do the tests on the published version."). Install it over 2.2.0, without uninstalling, so the data is kept.

- The update over 2.2.0: the app opens, with conversations, saved keys and lasting answers still there, and a message gets a reply.
- `ui/android/README.md` items 38, 39, 39a and 40. Item 40 installs over the installed release, keeping the data; do not uninstall first.
- Ask PiDroid to clone https://github.com/garyp/pidroid into a new folder, show the last commit, commit a small change and push it to a throwaway branch (the emulator checks use a mock GitHub).
- With a real Tinfoil key: an answer-mode web_search without page opening, one with page opening, and the fetch card (details in pid-tfxo).
- A "source folder is behind" Inbox item left by 2.2.0 goes away once the folder is current.

## Notes

**2026-12-24T22:34:59Z**

2.1.0 is out. Back up from 2.0.0 first. Confirm the released APK opens (nothing here runs the arm64 file), and press Back with the keyboard open several times (run.cloud emulators froze there).

**2026-12-25T08:22:53Z**

Owner, 2026-12-25: 2.0.0 opened on the phone with no problem, and so did 2.1.0. The other checks (Back with the keyboard open, items 38, 39, 39a and 40, the known limits in the release notes) stay open.

**2026-12-25T08:23:46Z**

Owner, 2026-12-25: known limits need not be added to each release's notes, so that step is dropped from this ticket.

**2026-12-25T08:26:31Z**

Owner, 2026-12-25: tried the back gesture several times with the composer open in a chat on the phone, and it worked fine. Items 38, 39, 39a and 40 stay open.

**2026-12-25T09:20:45Z**

Owner, 2026-12-25, on 2.1.0: the item 40 check (old history, a reply with the saved key, a write allowed once) worked fine. 39a: no overlay app installed, so not run yet; an app opened as a bubble stayed visible over the shielded screens, which is expected (System UI draws bubbles, setHideOverlayWindows does not hide them, and a tap on one goes to the bubble, not through it). Items 38, 39 and 39a stay open.

**2026-12-27T11:25:57Z**

2026-12-27: retitled from the 2.1.0 Pixel check to 2.3.0 (published 2026-12-27). Carried over: items 38, 39 and 39a have not been run on any release; item 40's check passed on 2.1.0 (2026-12-25) and is run again for each release.

**2026-12-28T07:56:33Z**

Product manager, 2026-12-28, to keep the owner's phone checks few (agreed with the coordinator; the owner may object): item 38 is off the per-release list (pid-cijl), item 39 moves to an emulator check (pid-rwgz) and item 39a to an emulator check with a test overlay app (pid-g15b). What stays for the owner on each release: install over the last release, open, one message answered, one approval card answered (item 40), and with a Tinfoil key one search and one fetch (pid-tfxo). 2.4.0 is the release to check now.
