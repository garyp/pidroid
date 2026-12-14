// The one check of a tool view's components against the A2UI catalog (spec §7.6), shared by the on-device smoke suite
// (`src/smoke.ts`, step `tool_views`) and the Node test helper `collectToolViews` (build-plugin.mjs), so the two cannot
// drift. A view with `components` is checked as a renderer holding `catalog` would check a surface made of them:
// `validatePayload` from `@a2ui/agent` (passed in, so this file imports nothing).

/**
 * The problems of the tool views `views` (`{ "<ext>@<ver>": { "<tool>": view } }`), one text each, in order:
 * `<ext>@<ver> tool <tool>: invalid view components: <why>`. A view without `components` is not checked here (Rust
 * checks its icon, summary and size).
 */
export function toolViewProblems(views, catalog, validatePayload) {
  const problems = [];
  for (const [key, tools] of Object.entries(views ?? {})) {
    for (const [tool, view] of Object.entries(tools ?? {})) {
      if (view === null || typeof view !== "object" || view.components === undefined) continue;
      try {
        validatePayload(
          [catalog],
          [{ version: "1.0", createSurface: { surfaceId: "tool-view", catalogId: catalog.id, components: view.components } }],
        );
      } catch (e) {
        problems.push(`${key} tool ${tool}: invalid view components: ${e instanceof Error ? e.message : String(e)}`);
      }
    }
  }
  return problems;
}
