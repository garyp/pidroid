---
id: pid-4ny3
status: closed
deps: []
links: []
created: 2026-12-22T16:45:42Z
type: chore
priority: 2
tags: [a2ui, runtime-js, upstream, release-2-4]
---
# Upgrade @a2ui/web_core to 0.19 and @a2ui/agent to 0.4.1

web_core 0.19.0 (zod 4) was broken on 2026-12-22 (a2ui-project/a2ui#4941); PiDroid is on web_core 0.18.0 and agent 0.4.0. Related: pid-c3pu (zod audit finding).


## Notes

**2026-12-26T21:40:12Z**

2.3.0 dependency check (2026-12-26): upstream fixed a2ui#4941 in web_core 0.19.1 (zod back to ^3.25.76), so the hold's reason is gone; agent 0.4.1 goes with it. Not taken in 2.3.0: web_core 0.19 has breaking changes (parseExpression returns null for the null keyword, MessageProcessor.addCatalog reaches existing surfaces) and aligns the v1.0 wire and basic catalog schemas, with the UAX #31 pattern on ComponentId (compare pid-8eqq), so it needs its own change with a check that surfaces stored by the last release still render.

**2026-12-27T02:27:56Z**

2.3.0 release-note review (pid-3l7q, 2026-12-27): beyond the fix, web_core 0.19.0 hardens what validates model output: it caps expanded component nodes during topology validation (MAX_EXPANDED_NODES, 10,000, configurable) and rejects more ReDoS-prone regex patterns. Worth weighing when this is prioritized. a2ui_core 0.12.0 and a2ui_flutter 0.8.0 are already the latest.

**2026-12-27T03:06:25Z**

Done on claude/project-thread-ti9mpe: web_core 0.19.1, agent 0.4.1. The catalog's new length (arrays) and pluralize wording match what a2ui_core 0.12.0 already does. Upstream examples and a few edge payloads are accepted and rejected alike by 0.18 and 0.19 (only one error message differs); renders_stored_by_2_3_0_rebuild covers stored surfaces.
