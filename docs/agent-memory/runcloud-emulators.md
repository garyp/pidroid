---
name: run.cloud emulator cleanup
description: Where the runcloud CLI lives, confirming no emulator is left running, the debug package name, the launch on install and ui-go, pasting text into the composer, a stuck state save, the "isn't responding" freeze, launching the dev variant, airplane mode, the cooldown notice that hides notification actions, and reinstalling an asset
last-checked: 2026-12-31
---

The runcloud CLI is installed in `~/.cache/pidroid-runcloud` (setup in `AGENTS.md` › "run.cloud"). Emulators are
billed while they run: after emulator work, stop every emulator you started and check that
`~/.cache/pidroid-runcloud/node_modules/.bin/runcloud android list --json` prints `[]`.

The debug APK's package is `app.pidroid.debug`. `runcloud android terminate-app <id> app.pidroid` prints `ok: true` and
stops nothing, so check a restart with the debug package name.

run.cloud opens the app when it installs it (`android create --install-asset`), and there is no option not to. The UI
test APK runs nothing in that start: open `pidroid-debug://ui-go`, wait for `UI journeys may start`, terminate and
launch (`scripts/emulator-selftest.sh` does; do the same when driving that APK by hand) (2026-12-27).

The MCP `type_text` can lose most of a string typed into PiDroid's composer. Set the text with
`runcloud android set-clipboard <id> <text>` and paste with `press_key` `v` + `control`.

`android delete --save-state --wait` can fail with `state_wait_timeout` and leave the state `pending`
(`runcloud states get <id>`): the session is released already, so run the whole test again (2026-12-25).

On a v2.1.0 build, a source card taller than the screen does not enable Install at the bottom of its scroll
(pid-bip3). Scroll until the card fills the screen, wait a few seconds, then scroll down to the end; no patched build
is needed (2026-12-25).
A new install starts the agent with no key; before pid-82bs (2.4.0 and earlier) it waited for one (2026-12-27).

PiDroid sometimes freezes with "PiDroid debug isn't responding" (RenderThread spinning in the kernel), most likely the
emulator's graphics. Terminate and relaunch the app on the same emulator, then carry on; don't treat it as your change's
bug without other evidence. Details and traces: ticket pid-2vpx (2026-12-26).

`launch-app` answered "could not launch the app" for the dev variant (`app.pidroid.dev`): press home, swipe up and tap
"PiDroid dev" in the app drawer. To take the network away, swipe down twice from the top and tap Airplane mode in Quick
Settings; the session keeps working, since run.cloud's control does not use the emulator's network (2026-12-28).

The accessibility tree sometimes holds only one `content` node, for minutes at a time, while the app works normally.
Read it again a few times, then fall back to a screenshot and taps by coordinates. On Settings → Secrets it is always
so (2026-12-28).

To update an app in place (an upgrade check), keep the session and call the run.cloud MCP `install_app` with the new
APK's asset id, both APKs signed with one throwaway key, then terminate and launch (2026-12-28). It is quicker than
saving and restoring a state, and `android delete --save-state --wait` can end without giving a state id.
`install_app` of an asset that was already installed once in the session reports success and installs nothing: upload
the APK again as a new asset (2026-12-31).

To test what happens after a day or more (a schedule's hold window), move the clock in Android's Settings (search "date
time", turn off Automatic date and time, pick a later date): the RTC alarm fires at once (2026-12-28). The debug mock
answers in airplane mode, so a run that must fail offline needs an extension's provider such as Tinfoil.

A fresh emulator can show Android's one-time notice "Notification cooldown is now on" above PiDroid's notification, which
Android then draws collapsed, without its actions: a drive's `press Allow once` fails with "no node", and the next
notification journeys fail after it. It is not the app; rerun (ticket pid-zsnn, 2026-12-29).

To get an extension proposal blocked by an update, give its test a deadline (`expect(Date.now() < <ms>).toBe(true)`; the
sandbox's `expect` has no `toBeLessThan`) and update to a second APK after it whose `Extensions::outdated`
(`ext/review.rs`) is patched to return true, not committed. A changed API stamp format in Rust does not force the
re-test: the stamp comes from the APK's prefilled base cache (2026-12-30).
