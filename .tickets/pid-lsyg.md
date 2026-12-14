---
id: pid-lsyg
status: open
deps: []
links: [pid-dk3l]
created: 2026-12-03T00:00:00Z
type: feature
priority: 4
tags: [a2ui, upstream]
---
# A2UI: extension macros

Extension macros (v1's Widget idea, in upstream's form). Extensions declare reusable components (e.g. `TaskList(...)`) built only from standard catalog components. The model sees each macro's signature and calls it in Express; PiDroid expands the call into standard components before storing, rebuilding history or `surface_apply`, so Rust and Flutter don't change.

- Upstream: a2ui.org guides/macros.md (`@macro`, `MacroExpander`) is Python-only so far; the TypeScript SDK (`@a2ui/agent` 0.3.0) has none. Upstream's conformance suite `conformance/agent/macros/macros.yaml` is the spec to match.
- Revisit when upstream ships TypeScript macros or an extension needs one.
- Expanded renders are larger, so fewer fit under the 128 KiB render-history cap.
- v1 reference: `origin/main` `src/agent/widgets/` (Widget, Surface, tree builder).
- Source: owner, 2026-12-03 (A2UI features survey). Unplaced; the Phase 8 design ticket (pid-dk3l) decides whether it joins that phase.
