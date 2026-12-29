---
id: pid-8ln2
status: open
deps: []
links: [pid-xa82]
created: 2026-12-29T05:14:58Z
type: task
priority: 3
parent: pid-brni
tags: [runtime-js, security]
---
# Name the extension whose afterResponse hook changed a tool call

An installed extension's afterResponse hook gets the model's message and can change its tool calls, so a question asked by a changed call reads 'Assistant asks' without naming it (a known gap of pid-xa82; the header is an integrity aid, not a boundary). If wanted, attribute rather than undo: remember which tool call ids the hook changed and name that extension when they reach the gate (runtime-js/src/asked-by.ts). Undoing the change was rejected by the software architect: the hook stays as Pi Durable defines it. Source: review of pid-xa82 (2026-12-29).

## Acceptance Criteria

A question from a call that an installed extension's afterResponse changed names that extension, and the hook behaves as before.

