---
id: pid-wsio
status: closed
deps: []
links: []
created: 2026-12-25T00:34:19Z
type: bug
priority: 1
parent: pid-40lr
tags: [core, daily-reliability]
---
# A full disk never sets the user's code edit aside

A failed bytecode cache write no longer fails the start (pid-prs1), but other writes on the start path still can. Found by reading the code, not reproduced: SurfaceStore::open and the harness boot's harness.db writes are fatal; BytecodeCache::open writes js/cache/version after a cache layout change. Also when the cache write fails, old entries are not evicted, so every start rebuilds even if they are what fills the space. With an edited-code overlay, two full-disk boot failures would count against the overlay and fall back to the original code.

## Acceptance Criteria

- With storage full, PiDroid tries to start. If that fails, it says plainly that storage is full and asks the user to free some space, with a way to try again. It never refuses to start only because space is low, and never shows a raw database error for this.
- A start that fails while storage is full never leads to the user's code edit being set aside, whether or not the edited code is cached, and even if the count can't be written. After space is freed, the same edit runs again.
- A restart that fails while storage is full, right after a change is approved or a version is turned on in Settings, never sets that version aside. PiDroid goes back to what ran before and says storage is full. After space is freed, the user can turn the version on in Settings without a new proposal.
- With enough space, a broken edit is still set aside as today: after two failed starts, or one failed restart after approval.
- Tests cover each of these on a filesystem that is really full, including the restart after approval.
- On the emulator, a normal start and a start with storage full are enough.
- Out of scope: putting back edits that 2.1.0 already set aside (pid-prjd).

## Notes

**2026-12-25T00:35:27Z**

Product (2026-12-25): in 2.2.0 as P2; do it if ready in time, it does not hold the release. Keep it narrow and start by filling the storage on a run.cloud emulator to see what really fails. Required results: (1) PiDroid starts, or says plainly that storage is full and asks the user to free space; a raw database error is not enough, and not every startup write has to become optional. (2) A start that fails because storage is full never counts towards setting the user's own code changes aside; this matters most, because a set-aside version cannot be turned on again. From reading agent.rs, a SurfaceStore::open failure looks already uncounted (the count is taken back when 'counted' drops) unless that write fails too; the risk is failures after the runtime has the code, such as harness.db, which can also happen with the edited code already cached. Test both cases.

**2026-12-25 findings**

On a 300 MB tmpfs, before the fix: with 8 KB free or less a start failed on policy storage, with 64 KB on harness.db ("disk I/O error"), and from 256 KB it started. With an approved edit and 64 KB free, two starts set it aside, also with space freed afterwards (2.1.0 too). Low storage is under 8 MB free (disk_space.rs). The full-disk tests are ignored by default: mount a small tmpfs and set PIDROID_FULL_FS_DIR.

The Inbox notice after an approval cannot be written on a full disk, so it is retried every 5 s and appears once there is room. A change approved while the disk is too full to write the version is not installed and has to be proposed again.

**2026-12-25T11:38:45Z**

Fixed by PR 205, merged 2026-12-25.
