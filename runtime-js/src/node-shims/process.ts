import { unavailable } from "./_u.ts";
// For pi-mcp's `StdioTransport` imports (`dist/transports/stdio.js` L2, L10), which esbuild must resolve although the
// class is dropped (build.mjs checks that stdio.js is not bundled).
export default { platform: "android", env: {}, once: () => {}, kill: unavailable("process") };
