/**
 * builtins.tsx — side-effect module that registers built-in custom message
 * renderers into the singleton registry.
 *
 * Import once at app boot (App.tsx) for its side effect. The "checklist"
 * renderer maps the "checklist" customType → <A2uiSurfaceContainer> so that
 * React no longer knows what a checklist is — all rendering is driven by the
 * A2UI surface ops emitted from the worker.
 */
import { registerMessageRenderer } from "../message-renderer-registry";
import { A2uiSurfaceContainer } from "./A2uiSurfaceContainer";

registerMessageRenderer("checklist", (_data, entryId) => (
  <A2uiSurfaceContainer entryId={entryId} />
));
