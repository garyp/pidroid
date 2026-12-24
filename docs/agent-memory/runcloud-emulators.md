---
name: run.cloud emulator cleanup
description: Where the runcloud CLI lives and how to confirm no emulator is left running; the debug package is app.pidroid.debug
last-checked: 2026-12-24
---

The runcloud CLI is installed in `~/.cache/pidroid-runcloud` (setup in `AGENTS.md` › "run.cloud"). Emulators are
billed while they run: after emulator work, stop every emulator you started and check that
`~/.cache/pidroid-runcloud/node_modules/.bin/runcloud android list --json` prints `[]`.

The debug APK's package is `app.pidroid.debug`. `runcloud android terminate-app <id> app.pidroid` prints `ok: true` and
stops nothing, so check a restart with the debug package name.
