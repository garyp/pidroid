// pi-coding-agent's resizeImage() spawns a Node worker_threads.Worker to run
// Photon off the main thread (see image-resize.js). We never want a *real*
// worker_threads.Worker here:
//   - `@silvia-odwyer/photon-node` is stubbed to `{}` (see vite.config.ts),
//     so Photon-backed resizing is unavailable in this bundle regardless.
//   - Android WebView rejects any worker spawned from inside a worker (see
//     AGENTS.md "Android WebView nested workers fail"), and pi-rpc-server.ts
//     runs resizeImage from inside the agent Web Worker.
// `Worker` throws immediately so resizeImage's internal try/catch falls
// straight through to `resizeImageInProcess`, which returns null once it
// finds Photon unavailable — the existing null-fallback branch in
// pi-rpc-server.ts's prompt handler then forwards the original image
// unresized. This also unblocks the Vite build, which otherwise fails
// trying to statically resolve `new Worker(...)` against the real
// `node:worker_threads` module (externalized to a browser stub with no
// `Worker` export).
export class Worker {
  constructor() {
    throw new Error("node:worker_threads is not available in this environment");
  }
}

export const parentPort = null;

export default { Worker, parentPort };
