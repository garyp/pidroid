/**
 * builtins.tsx — side-effect module that registers built-in custom message
 * renderers into the singleton registry.
 *
 * Import once at app boot (App.tsx) for its side effect. All A2UI-backed
 * custom types (checklist, progress, imgtest) map to <A2uiSurfaceContainer>
 * so that React no longer knows the details — all rendering is driven by the
 * A2UI surface ops emitted from the worker.
 */
import { registerMessageRenderer } from "../message-renderer-registry";
import { surfaceIdForEntry } from "../a2ui/protocol";
import { A2uiSurfaceContainer } from "./A2uiSurfaceContainer";
import { CacheMissNotice } from "./CacheMissNotice";

registerMessageRenderer("checklist", (_data, entryId) => (
  <A2uiSurfaceContainer surfaceId={surfaceIdForEntry(entryId)} />
));

registerMessageRenderer("progress", (_data, entryId) => (
  <A2uiSurfaceContainer surfaceId={surfaceIdForEntry(entryId)} />
));

// TODO: Remove imgtest renderer once Image e2e can be driven via a real
// extension command (not test scaffolding). Tracks sample-progress.ts TODO.
registerMessageRenderer("imgtest", (_data, entryId) => (
  <A2uiSurfaceContainer surfaceId={surfaceIdForEntry(entryId)} />
));

registerMessageRenderer("form", (_data, entryId) => (
  <A2uiSurfaceContainer surfaceId={surfaceIdForEntry(entryId)} />
));

registerMessageRenderer("formatting", (_data, entryId) => (
  <A2uiSurfaceContainer surfaceId={surfaceIdForEntry(entryId)} />
));

registerMessageRenderer("cache_miss_notice", (data, _entryId) => <CacheMissNotice data={data} />);
