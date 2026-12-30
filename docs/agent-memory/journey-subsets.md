---
name: Journey subsets
description: before merging a change to text, layout or approval cards, run the journeys that look for it; a UI_ONLY subset needs its dependencies; handOver restarts
last-checked: 2026-12-30
---

- Journeys run only at release, so a PR that changes what one looks for breaks main unnoticed. Before merging a
  change to user-visible text, widget structure or keys, an approval card, or when something on screen can be tapped,
  search `ui/integration_test/app_test.dart` for the text, widget class, key or card you changed, and for the helpers
  that use it. Run the matching journeys with `UI_ONLY` on an emulator. `scripts/pr-checks.sh` prints a reminder.
- When the change will need an emulator run, run the PR checks as `scripts/pr-checks.sh --apk`: it builds the debug
  APK beside them. Don't start the build by hand beside the checks: their `npm ci` breaks it.
- No host-side search catches this reliably: a new text format behind a regex or predicate (the status row's
  context use) or a change in when a button arms (tall cards) has no string to match. Search by widget and card too.
- The journeys in `ui/integration_test/app_test.dart` share one app install and run in file order, and some read
  what an earlier one left. `new_conversation_isolated` opens the `hello` conversation and waits for the
  `Sign in to your account` surface, which `render_ui_inline_and_pin` makes; without it, it times out after 5 s.
- Before choosing `UI_ONLY=...`, read each chosen journey for text it expects from earlier ones and add those
  journeys (in their file order). `set_key_boots` comes first in every subset.
- A journey that must outlive its process (`export_restore`, `extension_command_dialog`) calls `handOver(<name>,
  state)` before the drive that ends the process, and registers its continuation with `pidroidTest`'s `resumed:`.
  The next start skips the tests before it, runs the continuation (no `ensureKey`) and then the tests after it, so
  later journeys in the same run or shard still run. The continuation reads `state` as `_resumeState`.
