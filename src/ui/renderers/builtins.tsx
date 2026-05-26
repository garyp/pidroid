/**
 * builtins.tsx — side-effect module that registers built-in custom message
 * renderers into the singleton registry.
 *
 * Import once at app boot (App.tsx) for its side effect. The "checklist"
 * renderer maps the "checklist" customType → <Checklist>.
 */
import { registerMessageRenderer } from "../message-renderer-registry";
import { Checklist, type ChecklistProps } from "./Checklist";

registerMessageRenderer("checklist", (data, entryId) => {
  const d = (data ?? {}) as Omit<ChecklistProps, "entryId">;
  return <Checklist {...d} entryId={entryId} />;
});
