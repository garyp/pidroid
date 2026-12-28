---
id: pid-aq0t
status: open
deps: []
links: []
created: 2026-12-28T08:26:18Z
type: bug
priority: 3
tags: [core]
---
# A send can return text for a stored message if the runtime dies on admission

If the runtime is replaced after the admitSend commit but before Rust gets the reply, submit_composer returns an error and the composer takes the text back although the message is stored (core/pidroid-core/src/agent.rs submit_reporting; found reading for pid-jfkc, not reproduced). Retrying admitSend with the same request id may close it.

