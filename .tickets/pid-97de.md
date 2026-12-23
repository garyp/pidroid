---
id: pid-97de
status: in_progress
deps: []
links: []
created: 2026-12-23T16:14:17Z
type: feature
priority: 2
tags: [ui, core, runtime-js, ux]
---
# Stop returns the queued messages to the composer

pi-durable 1.11's Conversation.abort() returns the queued inputs it withdrew; Stop could put them back in the composer. Split from pid-i7k7; owner asked for it 2026-12-23.


## Notes

**2026-12-23T16:15:12Z**

2026-12-23: the composer shows only Stop while its own send runs, so a typed message is queued only when sent during a turn the composer did not start (scheduled, extension or surface turn). Design with the owner before building.
