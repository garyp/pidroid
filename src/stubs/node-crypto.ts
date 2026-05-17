export function createHash(_algorithm: string): never {
  throw new Error("node:crypto.createHash is not available in the browser");
}

export function randomBytes(size: number): Uint8Array {
  const bytes = new Uint8Array(size);
  globalThis.crypto.getRandomValues(bytes);
  return bytes;
}

export function randomUUID(): string {
  return globalThis.crypto.randomUUID();
}

export const webcrypto = globalThis.crypto;

export default { createHash, randomBytes, randomUUID, webcrypto };
