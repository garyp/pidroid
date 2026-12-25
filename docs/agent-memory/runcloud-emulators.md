---
name: run.cloud emulator cleanup
description: Where the runcloud CLI lives, confirming no emulator is left running, the debug package name, pasting text into the composer, and a stuck state save
last-checked: 2026-12-25
---

The runcloud CLI is installed in `~/.cache/pidroid-runcloud` (setup in `AGENTS.md` › "run.cloud"). Emulators are
billed while they run: after emulator work, stop every emulator you started and check that
`~/.cache/pidroid-runcloud/node_modules/.bin/runcloud android list --json` prints `[]`.

The debug APK's package is `app.pidroid.debug`. `runcloud android terminate-app <id> app.pidroid` prints `ok: true` and
stops nothing, so check a restart with the debug package name.

The MCP `type_text` can lose most of a string typed into PiDroid's composer. Set the text with
`runcloud android set-clipboard <id> <text>` and paste with `press_key` `v` + `control`.

`android delete --save-state --wait` can fail with `state_wait_timeout` and leave the state `pending`
(`runcloud states get <id>`): the session is released already, so run the whole test again (2026-12-25).

A v2.1.0 build never enables Install on a source card taller than the screen (fixed by pid-bip3), so an upgrade test
that needs an installed code edit cannot use it as is. Rebuild only its Dart with that fix cherry-picked
(`flutter build bundle --debug`), put the new `kernel_blob.bin` into the APK, `zipalign` and sign with the debug key.
A new install starts no agent, and seeds no source folder, until a key is saved (2026-12-25).
