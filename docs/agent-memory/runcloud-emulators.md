---
name: run.cloud emulator cleanup
description: Where the runcloud CLI lives, confirming no emulator is left running, the debug package name, and pasting text into the composer
last-checked: 2026-12-24
---

The runcloud CLI is installed in `~/.cache/pidroid-runcloud` (setup in `AGENTS.md` › "run.cloud"). Emulators are
billed while they run: after emulator work, stop every emulator you started and check that
`~/.cache/pidroid-runcloud/node_modules/.bin/runcloud android list --json` prints `[]`.

The debug APK's package is `app.pidroid.debug`. `runcloud android terminate-app <id> app.pidroid` prints `ok: true` and
stops nothing, so check a restart with the debug package name.

The MCP `type_text` can lose most of a string typed into PiDroid's composer. Set the text with
`runcloud android set-clipboard <id> <text>` and paste with `press_key` `v` + `control`.
