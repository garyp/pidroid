---
id: pid-97de
status: open
deps: []
links: [pid-wweb]
created: 2026-12-23T16:14:17Z
type: feature
priority: 2
tags: [ui, core, runtime-js, ux, release-2-5]
---
# Stop returns the queued messages to the composer

pi-durable 1.11's Conversation.abort() returns the queued inputs it withdrew; Stop could put them back in the composer. Split from pid-i7k7; owner asked for it 2026-12-23.


## Notes

**2026-12-23T16:15:12Z**

2026-12-23: the composer shows only Stop while its own send runs, so a typed message is queued only when sent during a turn the composer did not start (scheduled, extension or surface turn). Design with the owner before building.

**2026-12-23T16:20:21Z**

2026-12-23: the owner prefers letting the user queue messages: Send stays during a reply, the queued message shows as waiting, and Stop returns it to the composer. Bigger feature; skipped for now, to be done with pid-wweb (Stop is global).

**2026-12-27T02:38:15Z**

2026-12-27: planned for 2.5.0 (epic pid-brni), because the ticket asks for a design with the owner first.
