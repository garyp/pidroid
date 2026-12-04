import { sha256 } from "@noble/hashes/sha2.js";
import { bytesToHex } from "@noble/hashes/utils.js";
import { unavailable } from "./_u.ts";
const u = unavailable("crypto");
export const randomUUID = u;

const utf8 = new TextEncoder();

/**
 * `createHash("sha256").update(...).digest("hex")` only, for pi-mcp's `createMcpToolName` (`naming.js` L19), which hashes
 * long tool names synchronously. Anything else throws, as the other shims do.
 */
export function createHash(algorithm: "sha256"): { update(data: string | Uint8Array): ReturnType<typeof createHash>; digest(encoding: "hex"): string } {
  if (algorithm !== "sha256") throw new Error(`node:crypto createHash(${algorithm}) unavailable in PiDroid`);
  const hash = sha256.create();
  const h = {
    update(data: string | Uint8Array) {
      hash.update(typeof data === "string" ? utf8.encode(data) : data);
      return h;
    },
    digest(encoding: "hex") {
      if (encoding !== "hex") throw new Error(`node:crypto createHash(${encoding}) unavailable in PiDroid`);
      return bytesToHex(hash.digest());
    },
  };
  return h;
}

export default { randomUUID, createHash };
