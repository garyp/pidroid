---
id: pid-x36w
status: open
deps: []
links: []
created: 2026-12-30T04:35:56Z
type: feature
priority: 3
tags: [runtime-js, design, owner-observations, release-2-7]
---
# Codemode scripts know the phone's time zone

Codemode scripts run in UTC with no Intl (upstream's deterministic mode), so a script that works out today or 9 this evening differs from an extension doing the same. Product manager, 2026-12-30: give scripts the phone's zone. Replay must stay deterministic, and the determinism layer (core/codemode/src/layer.js) and its fingerprint change. Today the model is only told to write local time into the script.

## Acceptance Criteria

A script's Date gives the phone's local time, and a replay gives what the first run gave.

