---
name: run.cloud emulator cleanup
description: Where the runcloud CLI lives, confirming no emulator is left running, the debug package name, the launch on install, pasting text into the composer, a stuck state save and the "isn't responding" freeze
last-checked: 2026-12-27
---

The runcloud CLI is installed in `~/.cache/pidroid-runcloud` (setup in `AGENTS.md` › "run.cloud"). Emulators are
billed while they run: after emulator work, stop every emulator you started and check that
`~/.cache/pidroid-runcloud/node_modules/.bin/runcloud android list --json` prints `[]`.

The debug APK's package is `app.pidroid.debug`. `runcloud android terminate-app <id> app.pidroid` prints `ok: true` and
stops nothing, so check a restart with the debug package name.

run.cloud opens the app when it installs it (`android create --install-asset`), so a UI test APK starts its journeys
before the script launches it, and a later kill and relaunch reruns them on the same data (pid-j4o5, 2026-12-27).

The MCP `type_text` can lose most of a string typed into PiDroid's composer. Set the text with
`runcloud android set-clipboard <id> <text>` and paste with `press_key` `v` + `control`.

`android delete --save-state --wait` can fail with `state_wait_timeout` and leave the state `pending`
(`runcloud states get <id>`): the session is released already, so run the whole test again (2026-12-25).

On a v2.1.0 build, a source card taller than the screen does not enable Install at the bottom of its scroll
(pid-bip3). Scroll until the card fills the screen, wait a few seconds, then scroll down to the end; no patched build
is needed (2026-12-25).
A new install starts no agent, and seeds no source folder, until a key is saved (2026-12-25).

PiDroid sometimes freezes with "PiDroid debug isn't responding" (RenderThread spinning in the kernel), most likely the
emulator's graphics. Terminate and relaunch the app on the same emulator, then carry on; don't treat it as your change's
bug without other evidence. Details and traces: ticket pid-2vpx (2026-12-26).
