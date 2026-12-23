---
id: pid-nopw
status: closed
deps: []
links: []
created: 2026-12-17T19:19:57Z
type: chore
priority: 2
tags: [a2ui, ui, runtime-js, upstream]
---
# Upgrade A2UI libraries: a2ui_core 0.11, a2ui_flutter 0.7, @a2ui/agent 0.4, @a2ui/web_core 0.18

Pins are behind the latest published releases (checked 2026-12-17): ui/pubspec.yaml a2ui_core 0.10.0 -> 0.11.0 and a2ui_flutter 0.6.0 -> 0.7.0 (both 2026-12-14); runtime-js/package.json @a2ui/agent 0.3.0 -> 0.4.0 (2026-12-12) and @a2ui/web_core 0.17.0 -> 0.18.0. PiDroid already speaks protocol 1.0; this is the library upgrade only. Kept out of Phase 8 at the owner's agreement (2026-12-17).

Breaking changes to handle (from the packages' changelogs):
- a2ui_flutter 0.7.0 needs a2ui_core ^0.11.0 and Flutter >= 3.47, and moves from package:flutter/material.dart to the standalone material_ui ^1.0.0 package; the basic catalog's Text renders simple Markdown (check against safe_markdown.dart).
- a2ui_core 0.11.0 needs Dart >= 3.13; v1.0 createSurface drops theme (strict mode rejects it); the email check message and code changed; ExpressionParser enforces UAX #31 names; numeric/format functions accept numeric strings, blank strings invalid.
- @a2ui/agent 0.4.0: {"@call":"@index"} outside a list template is rejected; new RendererState options (assumeUnknownSurfaces, surfaceCatalogIds, commit) and an exported ExpressCompiler.
- web_core 0.18.0: same expression and function changes; ChoicePicker no longer takes the full width.
Also new and possibly useful: A2uiFallbacks (a2ui_flutter 0.7.0) for pending/unknown/cyclic components. Check again for newer releases when starting.

## Acceptance Criteria

All four packages on the latest release; npm notices regenerated; affected Flutter, JS and Rust tests pass; one emulator journey with surfaces passes.


## Notes

**2026-12-22T16:45:42Z**

2026-12-22: upgraded a2ui_core 0.12.0, a2ui_flutter 0.8.0, @a2ui/agent 0.4.0, web_core 0.18.0. web_core 0.19.0 (needs zod 4) was broken upstream (a2ui-project/a2ui#4941). a2ui_core 0.12 rejects non-UAX#31 component ids, see the follow-up tickets. Emulator journey with surfaces not yet run.

**2026-12-23T16:14:16Z**

2026-12-23: done in #164 (a2ui_core 0.12.0, a2ui_flutter 0.8.0, agent 0.4.0, web_core 0.18.0); the emulator journeys passed. web_core 0.19 is pid-4ny3.
