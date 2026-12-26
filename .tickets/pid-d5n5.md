---
id: pid-d5n5
status: open
deps: []
links: []
created: 2026-12-26T17:09:52Z
type: chore
priority: 3
tags: [tests]
---
# Keep share_own_change's mock GitHub setup from running the UI tests early

In scripts/emulator-selftest.sh, start_github_mock opens pidroid-debug://github-mock after install and terminates the app 3 s later. The ui APK runs its tests as soon as it starts, so that first process can save the key, and set_key_boots then fails in the real run (no missing_key in Chat). Seen 2026-12-26 with UI_ONLY=set_key_boots,...,share_own_change (the other five passed; set_key_boots passed in runs without share_own_change). The cause is inferred, not confirmed from the first process's log. The default 3-shard full run puts the two tests on different shards. Until fixed, don't put set_key_boots and share_own_change in one UI_ONLY run.

