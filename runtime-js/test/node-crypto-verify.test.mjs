// The `node:crypto` shim's synchronous ECDSA P-256 verify (src/node-shims/crypto.ts). The shim reaches `ring` through
// `globalThis.__native` (core/runtime/src/shims/webcrypto.rs), which only exists in the runtime, so these tests bundle the
// shim as the runtime build does and stand in for the two natives with Node's own crypto. The natives themselves are
// tested against the same vectors in core/pidroid-core/tests/shims.rs.
import test from "node:test";
import assert from "node:assert/strict";
import crypto from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { bundleNode } from "../build-plugin.mjs";

// A key made once, its SPKI, JWK and PEM, a message, and a DER signature valid and with one bit flipped.
const V = {
  spki: "3059301306072a8648ce3d020106082a8648ce3d0301070342000406f4f243b89dffa479c1b7d8be61458185e9f45a9bfd2e6a7c80519c49758fb75bd0e5316fcc4d506581d1d9c35e0808a0066569730e3648fe39a6158e6b9711",
  jwk: { kty: "EC", x: "BvTyQ7id_6R5wbfYvmFFgYXp9Fqb_S5qfIBRnEl1j7c", y: "W9DlMW_MTVBlgdHZw14ICKAGZWlzDjZI_jmmFY5rlxE", crv: "P-256" },
  pem: "-----BEGIN PUBLIC KEY-----\nMFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAEBvTyQ7id/6R5wbfYvmFFgYXp9Fqb\n/S5qfIBRnEl1j7db0OUxb8xNUGWB0dnDXggIoAZlaXMONkj+OaYVjmuXEQ==\n-----END PUBLIC KEY-----\n",
  msg: "706964726f696420656364736120766563746f72",
  sig: "304502210090587e9184c68d122828757a4985555c89047edcff960b4c7d33844f79a1f39b0220672613f2247aaa1cb1cd34b169bfebf90e7f0549b531fecd47d765020ca6f369",
  bad: "304502210090587e9184c68d122828757a4985555c89047edcff960b4c7d33844f79a1f39b0220672613f2247aaa1cb1cd34b169bfebf90e7f0549b531fecd47d765020ca7f369",
  p384: "3076301006072a8648ce3d020106052b81040022036200042423cac682b811c754a992fec8484ef1626c99fc8395a207e3eb8ee2eca47be61a2d1da6561a9ddae52d8f53488a1c9bd3cf0bcfce3a3e1477165f24103cbc2cc8252acaf1ebcf85e57573889a03572da713ad720655adbbc56ce5e3aff224aa",
};
const hex = (s) => new Uint8Array(Buffer.from(s, "hex"));

/** The two natives, over Node's crypto. They refuse what the Rust ones refuse (non-P-256 keys, malformed points). */
function nodeNatives() {
  const keyOf = (point) => {
    if (point.length !== 65 || point[0] !== 4) throw new Error("DataError: expected an uncompressed elliptic curve point");
    const b64u = (b) => Buffer.from(b).toString("base64url");
    return crypto.createPublicKey({ key: { kty: "EC", crv: "P-256", x: b64u(point.subarray(1, 33)), y: b64u(point.subarray(33)) }, format: "jwk" });
  };
  return {
    p256PointFromSpki(der) {
      let jwk;
      try {
        jwk = crypto.createPublicKey({ key: Buffer.from(der), format: "der", type: "spki" }).export({ format: "jwk" });
      } catch {
        throw new Error("DataError: invalid SubjectPublicKeyInfo");
      }
      if (jwk.kty !== "EC" || jwk.crv !== "P-256") throw new Error("DataError: expected an ECDSA P-256 public key");
      return new Uint8Array(Buffer.concat([Buffer.from([4]), Buffer.from(jwk.x, "base64url"), Buffer.from(jwk.y, "base64url")]));
    },
    p256VerifyDer(point, data, sig) {
      return crypto.verify("sha256", data, keyOf(point), sig);
    },
  };
}

let shim;
test.before(async () => {
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "pidroid-crypto-shim-"));
  try {
    const out = path.join(tmp, "probe.mjs");
    await bundleNode({ contents: `export * from "node:crypto"; export { default } from "node:crypto";`, out, agent: true });
    shim = await import(pathToFileURL(out).href);
  } finally {
    fs.rmSync(tmp, { recursive: true, force: true });
  }
  globalThis.__native = nodeNatives();
});
test.after(() => {
  delete globalThis.__native;
});

const throwsPiDroid = (f) => assert.throws(f, /unavailable in PiDroid|invalid P-256|TypeError|not a PEM/);

test("one-shot verify accepts a valid signature and refuses a tampered one, with each key form", () => {
  const keys = {
    spkiDer: hex(V.spki),
    pem: V.pem,
    pemBuffer: Buffer.from(V.pem),
    jwkObject: { key: V.jwk, format: "jwk" },
    derObject: { key: hex(V.spki), format: "der", type: "spki" },
    keyObject: shim.createPublicKey({ key: V.jwk, format: "jwk" }),
    keyObjectSpki: shim.createPublicKey(hex(V.spki)),
    custom: { _isCustomKey: true, _pem: V.pem },
  };
  for (const [name, key] of Object.entries(keys)) {
    assert.equal(shim.verify("sha256", hex(V.msg), key, hex(V.sig)), true, name);
    assert.equal(shim.verify("sha256", hex(V.msg), key, hex(V.bad)), false, `${name} tampered signature`);
    assert.equal(shim.verify("SHA256", hex(V.msg + "00"), key, hex(V.sig)), false, `${name} tampered data`);
  }
});

test("createVerify collects update() calls and verifies like Node", () => {
  const v = shim.createVerify("SHA256");
  const msg = hex(V.msg);
  assert.equal(v.update(msg.subarray(0, 5)), v);
  v.update(msg.subarray(5));
  const key = shim.createPublicKey(V.pem);
  assert.equal(v.verify(key, hex(V.sig)), true);
  // The reference: Node itself agrees on both vectors.
  const ref = crypto.createPublicKey({ key: V.jwk, format: "jwk" });
  assert.equal(crypto.verify("sha256", msg, ref, hex(V.sig)), true);
  assert.equal(crypto.verify("sha256", msg, ref, hex(V.bad)), false);
  assert.equal(shim.createVerify("sha256").update("pidroid ecdsa vector").verify(key, hex(V.bad)), false);
  assert.equal(shim.createVerify("RSA-SHA256").update(msg).verify(key, hex(V.sig)), true);
  assert.equal(shim.createVerify("sha256").update(msg).verify({ key: V.pem }, hex(V.sig)), true);
});

test("createPublicKey describes the key and refuses what it does not take", () => {
  const k = shim.createPublicKey(V.pem);
  assert.equal(k.type, "public");
  assert.equal(k.asymmetricKeyType, "ec");
  assert.equal(k.asymmetricKeyDetails.namedCurve, "prime256v1");
  assert.equal(shim.createPublicKey(k), k);
  assert.throws(() => shim.createPublicKey(hex(V.p384)), /invalid P-256/);
  assert.throws(() => shim.createPublicKey({ key: { ...V.jwk, crv: "P-384" }, format: "jwk" }), /only EC P-256/);
  assert.throws(() => shim.createPublicKey({ key: { ...V.jwk, x: "AAAA" }, format: "jwk" }), /coordinates/);
  assert.throws(() => shim.createPublicKey("-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----"), /CERTIFICATE\) unavailable/);
  assert.throws(() => shim.createPublicKey("not a key"), TypeError);
  assert.throws(() => shim.createPublicKey(new Uint8Array([1, 2, 3])), /invalid P-256/);
  assert.throws(() => shim.createPublicKey(42), TypeError);
});

test("malformed signatures and points are false or errors, never a crash", () => {
  const key = shim.createPublicKey(V.pem);
  for (const sig of [new Uint8Array(0), new Uint8Array([0x30]), hex(V.sig).subarray(0, 40), new Uint8Array(200).fill(0xff)]) {
    assert.equal(shim.verify("sha256", hex(V.msg), key, sig), false);
  }
});

test("other algorithms and options throw", () => {
  const key = shim.createPublicKey(V.pem);
  for (const alg of ["sha1", "sha384", "sha512", "md5", undefined, null]) {
    assert.throws(() => shim.verify(alg, hex(V.msg), key, hex(V.sig)), /unavailable in PiDroid/, String(alg));
    assert.throws(() => shim.createVerify(alg), /unavailable in PiDroid/, String(alg));
  }
  assert.throws(() => shim.verify("sha256", hex(V.msg), { key, dsaEncoding: "ieee-p1363" }, hex(V.sig)), /dsaEncoding/);
  assert.throws(() => shim.verify("sha256", hex(V.msg), { key, padding: 1 }, hex(V.sig)), /RSA options/);
  assert.throws(() => shim.verify("sha256", hex(V.msg), key, "00"), TypeError);
  assert.throws(() => shim.createVerify("sha256").update("ab", "hex"), /unavailable in PiDroid/);
  assert.throws(() => shim.createVerify("sha256").verify(key, "00", "hex"), /unavailable in PiDroid/);
  assert.throws(() => shim.verify("sha256", 5, key, hex(V.sig)), TypeError);
  throwsPiDroid(() => shim.verify("sha256", hex(V.msg), 42, hex(V.sig)));
});

test("without the runtime's natives, verify says so", () => {
  const saved = globalThis.__native;
  delete globalThis.__native;
  try {
    assert.throws(() => shim.createPublicKey(hex(V.spki)), /unavailable in PiDroid/);
    assert.throws(() => shim.verify("sha256", hex(V.msg), { key: V.jwk, format: "jwk" }, hex(V.sig)), /unavailable in PiDroid/);
  } finally {
    globalThis.__native = saved;
  }
});

test("createHash still works beside verify", () => {
  assert.equal(shim.createHash("sha256").update("abc").digest("hex"), crypto.createHash("sha256").update("abc").digest("hex"));
});
