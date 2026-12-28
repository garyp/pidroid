---
id: pid-btix
status: open
deps: []
links: []
created: 2026-12-28T10:34:21Z
type: task
priority: 2
tags: [core, design, security, release-2-6]
---
# Design one reviewed-change primitive for skills, extensions and source changes

The core has three separate flows where the assistant proposes files and the user reviews them on a trusted screen: skill_propose, ext_propose and source_propose. Design one primitive they share, as part of the thin-kernel work (pid-32cv). It is what skills need from the core to become an ordinary extension (owner, 2026-12-28: "what's preventing all skill functionality (install, discovery, etc) from being implemented as a normal PiDroid extension?"). Source: the owner's questions on the 2.4.0 changelog (2026-12-28) and the software architect's answers, project files architecture/2.4.0-owner-questions-answers.md, section 6.

## Acceptance Criteria

A spec the architect and the owner accept, with build tickets.

