---
id: pid-jhg4
status: open
deps: []
links: []
created: 2026-12-26T20:47:59Z
type: bug
priority: 3
tags: [tests]
---
# set_key_boots sometimes times out waiting for missing_key on the emulator

Failed twice on run.cloud on 2026-12-26 (as the first journey, UI_ONLY with share_own_change): 'not found within 0:00:20: text containing missing_key', the app showing Chat. The same selection passed in other runs. No adb transport drop in the logcat, so not pid-er1p's cause. Not diagnosed.


## Notes

**2026-12-27T20:23:24Z**

pid-82bs: set_key_boots waits for Chat's "Add a model provider to start chatting." text instead of missing_key. Whether the timeout recurs is not yet known.
