---
id: pid-k3cf
status: open
deps: []
links: []
created: 2026-12-29T01:44:21Z
type: bug
priority: 3
tags: [test]
---
# Check pidroid-probe in the on-device mock: it reports every string missing

During the pid-qabj emulator check the debug app's mock answered 'Probe missing' to every pidroid-probe: message, including for text certainly in history, on origin/main too. So device checks cannot confirm what the model was sent. See core/test-support/src/mock_provider.rs.

## Acceptance Criteria

pidroid-probe finds text in history on a debug build, or the docs say how to use it.

