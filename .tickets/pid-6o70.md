---
id: pid-6o70
status: closed
deps: []
links: [pid-5sk5]
created: 2026-12-27T19:08:07Z
type: bug
priority: 2
tags: [release-2-5, runtime-js]
---
# A very large git clone can run out of memory by itself

After pid-jm8t, a clone of a very large repository can still exceed the 256 MiB runtime heap: isomorphic-git holds the pack in the agent heap. Clones are depth 1 by default already. See pid-jm8t's notes for measured peaks.


## Notes

**2026-12-28T20:55:51Z**

Fixed by pid-5sk5: the pack goes to storage as it arrives. torvalds/linux clones on an emulator; on the desktop the receive holds at most 52 MiB for it.
