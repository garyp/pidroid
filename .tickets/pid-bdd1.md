---
id: pid-bdd1
status: closed
deps: []
links: [pid-lxgo, pid-ftvn]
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


## Notes

**2026-12-25T09:48:38Z**

Fixed: the live feed keeps the shown conversation's model when its agent closes, and UiLive.loaded tells a model still loading ("Loading model…") from none ("Choose model"). Follow-up seen on the emulator: an inline approval card also vanishes briefly while the agent reopens.
