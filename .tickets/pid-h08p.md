---
id: pid-h08p
status: open
deps: [pid-3q46]
links: []
created: 2026-12-19T00:00:00Z
type: task
priority: 2
tags: [phase-8, review, owner, ux, security]
---
# Owner: mark sendUserMessage bubbles so they do not look typed by the user

ctx.sendUserMessage (runtime-js/agent-docs/docs/extension-ui.md:64) adds a message to the conversation that renders like one the user typed. It is spec-mandated and within the trust model, but an origin marker (extension name on the bubble) is an owner decision about trust and copy. Source: Phase 8 final review, 2026-12-19 (docs/superpowers specs: extension UI surfaces, epic pid-3q46). (deferred Task 9 minor)

