// node:module stub. Provides a `createRequire` whose return value resolves a
// few common Node built-ins so that transitive deps doing `var fs = require("fs")`
// at top level can load without crashing. Unknown specifiers throw.

import * as nodeFs from "./node-fs";
import * as nodeFsPromises from "./node-fs-promises";
import * as nodeOs from "./node-os";
import * as nodeStream from "./node-stream";

const known: Record<string, unknown> = {
  fs: nodeFs,
  "node:fs": nodeFs,
  "fs/promises": nodeFsPromises,
  "node:fs/promises": nodeFsPromises,
  os: nodeOs,
  "node:os": nodeOs,
  stream: nodeStream,
  "node:stream": nodeStream,
  // path-browserify is itself a Vite alias for "path"/"node:path"; importing it
  // here would create a cycle. Callers that `require("path")` will throw — they
  // should use ESM `import` instead.
};

function stubRequire(specifier: string): unknown {
  if (specifier in known) return known[specifier];
  throw new Error(
    `node:module require("${specifier}") is not available in PiDroid's WebView runtime`,
  );
}

export function createRequire(_url: string | URL): (id: string) => unknown {
  return stubRequire;
}

export default { createRequire };
