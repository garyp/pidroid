// Gives a run.cloud Android emulator a port on its own 127.0.0.1 that reaches a port on this machine.
//
//   node tunnel.mjs <simulator id> <local port>
//
// Prints `TUNNEL <device port>` and stays up until killed. Needs `*.run.cloud` reachable, `@run-cloud/sdk` (install
// it in a scratch dir and name it in RUNCLOUD_SDK) and a chisel 1.11.5 client (name it in CHISEL,
// github.com/jpillora/chisel releases). In a cloud session, chisel does not read HTTPS_PROXY itself, so a wrapper
// passes it.
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";

const [id, localPort] = process.argv.slice(2);
const { RUNCLOUD_SDK, CHISEL, HTTPS_PROXY, RUN_CLOUD_API_KEY } = process.env;
if (!id || !localPort || !RUNCLOUD_SDK || !CHISEL) {
  console.error("usage: RUNCLOUD_SDK=<…/@run-cloud/sdk> CHISEL=<binary> node tunnel.mjs <simulator id> <local port>");
  process.exit(2);
}
const { Client } = await import(pathToFileURL(path.join(RUNCLOUD_SDK, "dist/index.js")));

let chiselPath = path.resolve(CHISEL);
if (HTTPS_PROXY) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "chisel-"));
  const wrapper = path.join(dir, "chisel");
  // The SDK passes `client` first and reads the client's stderr to see it connect.
  fs.writeFileSync(wrapper, `#!/bin/sh\nshift\nexec "${chiselPath}" client --proxy "${HTTPS_PROXY}" "$@"\n`, { mode: 0o700 });
  chiselPath = wrapper;
  process.on("exit", () => fs.rmSync(dir, { recursive: true, force: true }));
}

const tunnel = await new Client({ apiKey: RUN_CLOUD_API_KEY }).android.connectMetroTunnel(id, {
  localPort: Number(localPort),
  chiselPath,
});
console.log("TUNNEL", tunnel.remotePort);
for (const signal of ["SIGINT", "SIGTERM"]) process.on(signal, () => tunnel.close().then(() => process.exit()));
await tunnel.closed;
process.exit(1);
