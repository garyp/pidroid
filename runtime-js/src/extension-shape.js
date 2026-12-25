// What counts as an extension value (pi-durable `defineExtension`): shared by build-plugin.mjs (`checkBuiltins`, at
// build time) and src/extensions.ts (`installExtension`, at run time), so both find an entry's extension the same way.

/** Whether `v` looks like an extension (`defineExtension`): a named object with tools, hooks, sections, wraps or tasks. */
export function isExtension(v) {
  return (
    v !== null &&
    typeof v === "object" &&
    typeof v.name === "string" &&
    [v.tools, v.hooks, v.sections, v.wraps, v.tasks].some(Array.isArray)
  );
}
