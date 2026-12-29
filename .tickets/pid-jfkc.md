---
id: pid-jfkc
status: closed
deps: []
links: []
created: 2026-12-27T19:50:56Z
type: bug
priority: 3
tags: [release-2-5, ui]
---
# The composer can keep a sent message while its turn hangs

Seen twice in the 2.4.0 update check: during a hung turn the composer still held the whole sent message, with Stop and Send both shown, and kept it after Stop. A rerun on a small repository cleared it. ui/lib/composer.dart has no change since 2.3.0 apart from a dependency commit. Not explained.


## Notes

**2026-12-28T11:27:55Z**

Fixed on main by pid-97de; added a regression test (core/pidroid-core/tests/conversations.rs) and dropped the wrong 'The turn failed' message. The trigger seen on the emulator was not established; recheck with a large clone in the 2.5.0 update check. Stop and Send showing together is by design.

**2026-12-28T20:55:51Z**

Rechecked 2026-12-28 on run.cloud with clones of torvalds/linux: a message sent during the clone left the composer at once, showed as Waiting with Take back, and was answered when the clone ended. After Stop it went back into the composer and sent normally. Another conversation answered within a second or so meanwhile. The hang did not come back.
