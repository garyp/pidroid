// What counts as an extension value, and as what an entry module exports: shared by build-plugin.mjs (`checkBuiltins`,
// at build time), src/derived.ts and src/extensions.ts (`installExtension`, at run time), so all find an entry's
// extension the same way.

const isObject = v => v !== null && typeof v === "object";

/** Marks what `definePiDroidExtension` returns, across bundles (not enumerable, so it is not a field of the value). */
export const DEFINED = Symbol.for("pidroid.extension");

/** Whether `v` looks like a Pi Durable extension (`defineExtension`): a named object with tools, hooks, sections, wraps or tasks. */
export function isExtension(v) {
  return isObject(v) && typeof v.name === "string" && [v.tools, v.hooks, v.sections, v.wraps, v.tasks].some(Array.isArray);
}

/** Whether `v` has the shape of a PiDroid object. Its extension needs a name only: its parts may be all it has. */
function isPiDroidExtension(v) {
  return isObject(v) && isObject(v.extension) && typeof v.extension.name === "string";
}

/**
 * What an entry module with `namespace` exports, as one object (`PiDroidExtension`): its default export, a plain Pi
 * Durable extension being one with no PiDroid parts; without a usable default, the one plain extension it exports.
 * `undefined` when it exports none, or several. Throws for a `definePiDroidExtension` result exported by name only,
 * whose parts would otherwise be lost. A named export that only looks like one is the module's own business.
 */
export function extensionObjectOf(namespace) {
  const main = namespace.default;
  if (isPiDroidExtension(main)) return main;
  if (Object.values(namespace).some(v => isObject(v) && v[DEFINED] === true)) {
    throw new Error("export the definePiDroidExtension result as default");
  }
  if (isExtension(main)) return { extension: main };
  const found = [...new Set(Object.values(namespace).filter(isExtension))];
  return found.length === 1 ? { extension: found[0] } : undefined;
}
