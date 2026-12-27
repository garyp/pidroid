---
id: pid-82bs
status: in_progress
deps: []
links: [pid-vl6x]
created: 2026-12-27T04:24:43Z
type: task
priority: 2
tags: [core, ui, release-2-5]
---
# Let the runtime start without a model provider (adding a skill from git needs one today)

Add from git and Check for update run the fetch in the agent's runtime, which does not start before a model provider has a key, although fetching uses no model. The screen says to add one. A surprising limit: look at whether the fetch can run without a provider. For the software architect. Found on the emulator check of pid-vl6x (2026-12-27); Product manager asked for this ticket.

## Acceptance Criteria

A skill can be added and checked for updates with no model provider set up, or the architect records why not.


## Notes

**2026-12-27T05:57:14Z**

Architect's ruling, 2026-12-27: accept this limit for 2.4.0. The proper fix is to let the runtime start without a model provider, which offline self-modification (owner decision 34) also wants. It is not a reason to move the fetch into Rust. Product: P2 for 2.5.0, because the same fix serves decision 34; the message on the Skills page is enough until then.
