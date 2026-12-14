---
name: run.cloud emulator cleanup
description: Where the runcloud CLI lives and how to confirm no emulator is left running
last-checked: 2026-12-14
---

The runcloud CLI is installed in `~/.cache/pidroid-runcloud` (setup in `AGENTS.md` › "run.cloud"). Emulators are
billed while they run: after emulator work, stop every emulator you started and check that
`~/.cache/pidroid-runcloud/node_modules/.bin/runcloud android list --json` prints `[]`.
