---
name: Reaching a server on the dev machine from a run.cloud emulator
description: scripts/emulator/tunnel.mjs puts a local port on the emulator's 127.0.0.1; mock-github.mjs stands in for GitHub
last-checked: 2026-12-29
---

- `scripts/emulator/tunnel.mjs <simulator id> <port>` (its header lists what it needs) uses `@run-cloud/sdk`'s
  `connectMetroTunnel`; checked with SDK 0.86.0 and chisel 1.11.5. It carries any HTTP traffic, git included.
- The cloud environment must allow `*.run.cloud`: each emulator has its own `android-prod-NN-chisel.run.cloud` host.
- Open one tunnel per emulator: a second one on the same session failed authentication; start a new emulator instead.
- For GitHub: run `scripts/emulator/mock-github.mjs`, open `pidroid-debug://github-mock?port=<TUNNEL port>`, restart
  the debug app, and save `dummy-token` under Settings → Secrets (type it: Control+V did not paste into that field).
- The GitHub tools are only reachable from a script: `pidroid-call:codemode` with `await tools.git(...)`.
- The tunnel runs over adb, and a large upload through it (8 MB) sometimes drops the adb transport: the app reports
  "connection closed before message completed" and logcat has "adbd: ... connection terminated: write failed" just
  before it. It is not the app. Keep uploads small: a push from the seeded working copy sends the whole tree (8 MB)
  until a `fetch` has set `origin/HEAD`, which `share_own_change` does first (2026-12-27).
  A push of 64 files of 900 kB in one streamed request went through at the first try, in 34 s (2026-12-29): try a large one
  before ruling it out.
- `RUNCLOUD_SDK` has to be the SDK of its own in `~/.cache/pidroid-runcloud/sdk`: the one beside the CLI has no
  `connectMetroTunnel` (2026-12-29).
