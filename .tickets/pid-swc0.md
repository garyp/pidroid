---
id: pid-swc0
status: closed
deps: []
links: []
created: 2026-12-17T19:46:18Z
type: chore
priority: 3
parent: pid-0bg8
tags: [ext-providers, tinfoil, tests, ui]
---
# Journey: web_search asks before sending, on a device (keyless, mock model)

Add a ui/integration_test/app_test.dart journey that needs no Tinfoil account: store a throwaway Tinfoil key in Settings (any text; nothing is sent), send 'pidroid-call:web_search {"query":"tide times"}' (the mock model scripts any tool call, core/test-support/src/mock_provider.rs CALL_MARKER), expect an ApprovalCard naming websearch.tinfoil.sh with the line 'Search the web (results) for: tide times', tap Deny, expect the tool row to show it was denied. Also check web_search is not offered before a key is stored and is after. Not written in pid-jlkp's session: no Flutter or Android SDK there to run or analyze Dart. Desktop coverage of the same flow: core/pidroid-core/tests/tinfoil_web_tools.rs. Add the test to ui/integration_test/shards.txt. Check first whether storing the key triggers a model-list fetch to inference.tinfoil.sh that the emulator's network policy refuses, and that this does not fail the journey.

## Acceptance Criteria

The journey passes on an emulator without network access to Tinfoil.


## Notes

**2026-12-17T20:06:58Z**

Journey web_search_asks_first written (ui/integration_test/app_test.dart, shards.txt, flutter analyze clean). Not yet run on an emulator: the Android build needs the Maven Central mirror init script (docs/agent-memory/cloud-toolchain.md), which auto mode blocks until the owner approves. Run: UI_ONLY=web_search_asks_first scripts/emulator-selftest.sh ui. Close this ticket when it passes.
