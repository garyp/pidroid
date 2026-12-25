---
id: pid-bdd1
status: in_progress
deps: []
links: [pid-lxgo]
created: 2026-12-25T09:27:38Z
type: bug
priority: 1
parent: pid-40lr
tags: [ui, core, daily-reliability]
---
# Stop the status row showing Choose model while the agent reopens

Owner report (2026-12-25): every time they switch back to PiDroid, the status row shows 'choose model' for a noticeable moment before the real model.

Cause (reproduced on a run.cloud emulator with a pending approval card): with no UI attached and only user-waiting tasks (an approval card, or a sleeping schedule), App closes the agent (core/pidroid-core/src/app.rs, 'Waiting on the user'). ConvFeed::forward then publishes UiLive::default(), so live.agent is null until the reopened agent pushes, and ui/lib/app_catalog.dart labels a null agent 'Choose model'.

## Acceptance Criteria

Returning to the app never says no model is chosen while the model is loading; after a waiting-on-user close the model stays shown.

