// esbuild `inject` (build.mjs): free `Buffer` references in the bundle (pi-mcp `protocol/http-headers.js` L24) resolve
// to the `buffer` package; no global is defined.
export { Buffer } from "buffer";
