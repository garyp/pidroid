---
id: pid-hkmk
status: open
deps: []
links: []
created: 2026-12-30T07:50:17Z
type: bug
priority: 3
tags: [tooling, tests]
---
# Stop error messages in the test scripts from running the commands they name

Messages such as echo "FAIL: cargo-deny is missing: run `mise install`" in scripts/test.sh and scripts/emulator-selftest.sh have unescaped backticks inside double quotes, so the failure path runs 'mise install' (and 'mise exec --') and prints the message without the command's name. Escape them, as scripts/emulator-release.sh does. Found while testing pid-vjg8.

