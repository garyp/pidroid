// Stands in for `ethers` in `@nearai/inference-sdk`'s bundle. The SDK uses `ethers` for the Ed25519 path only to hash
// (`sha256`) and to convert bytes and hex (`hexlify`, `getBytes`); everything else it needs `ethers` for belongs to the
// ECDSA signing algorithm, which the provider never selects (every request asks for `ed25519`), and throws here.
import { sha256 as nobleSha256 } from "@noble/hashes/sha2.js";

const hex = (b: Uint8Array): string => "0x" + Array.from(b, x => x.toString(16).padStart(2, "0")).join("");

function getBytes(v: string | ArrayLike<number>): Uint8Array {
  if (typeof v !== "string") return Uint8Array.from(v);
  const h = v.startsWith("0x") ? v.slice(2) : v;
  if (h.length % 2 !== 0 || /[^0-9a-fA-F]/.test(h)) throw new Error("ethers stand-in: invalid hex");
  const out = new Uint8Array(h.length / 2);
  for (let i = 0; i < out.length; i++) out[i] = parseInt(h.slice(i * 2, i * 2 + 2), 16);
  return out;
}

const unsupported = (what: string) => (): never => {
  throw new Error(`ECDSA is not available in PiDroid (${what})`);
};

export const ethers = {
  sha256: (data: string | ArrayLike<number>): string => hex(nobleSha256(getBytes(data))),
  hexlify: (data: string | ArrayLike<number>): string => hex(getBytes(data)),
  getBytes,
  verifyMessage: unsupported("verifyMessage"),
  SigningKey: class {
    constructor() {
      unsupported("SigningKey")();
    }
  },
};
export const computeAddress = unsupported("computeAddress");
