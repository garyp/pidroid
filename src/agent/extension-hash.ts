// src/agent/extension-hash.ts
//
// SHA-256 over UTF-8 bytes → lowercase hex. The single hashing util shared by
// the write-time pin recorder and the load-time verifier, so the two hashes are
// always computed identically. Web Crypto is available in the main thread and
// Web Workers.
export async function sha256Hex(content: string): Promise<string> {
  const encoded = new TextEncoder().encode(content);
  const hashBuffer = await crypto.subtle.digest("SHA-256", encoded);
  return Array.from(new Uint8Array(hashBuffer))
    .map((b) => b.toString(16).padStart(2, "0"))
    .join("");
}
