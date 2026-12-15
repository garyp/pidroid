// The NEAR AI built-in against a recorded attestation report and recorded collateral, and a loopback mock gateway.
//
// test/fixtures/near-ai/ holds real responses, recorded from cloud-api.near.ai (the attestation report of
// Qwen/Qwen3.6-35B-A3B-FP8 for a fixed nonce, and the model catalog), from Intel (the TDX collateral) and from NVIDIA
// (the GPU attestation answer and its key set, cut to the one key the answer names). The real SDK verifies the report
// against them as of the recorded time (`verifyAt`: the collateral and NVIDIA's token expire, so the tests fix the clock
// and the nonce rather than read them). The mock gateway holds a model key of its own, because the real model's private
// key is not available: the tests swap that key into the verifier's result, so everything else in the verification (the
// TDX quote chain, the GPU evidence, the nonce and key binding) is the real one. Keys are `test-key`: nothing here
// reaches the network.
import test from "node:test";
import assert from "node:assert/strict";
import crypto from "node:crypto";
import fs from "node:fs";
import http from "node:http";
import os from "node:os";
import path from "node:path";
import { createRequire } from "node:module";
import { pathToFileURL } from "node:url";
import nacl from "tweetnacl";
import ed2curve from "ed2curve";
import { bundleNode } from "../build-plugin.mjs";
import { installFakeHost, useHost } from "./fake-host.mjs";

// The SDK's own copy of @noble/ciphers (its version is the one the gateway's frames are built with).
const { xchacha20poly1305 } = createRequire(path.resolve("node_modules/@nearai/inference-sdk/package.json"))("@noble/ciphers/chacha.js");

const FIXTURES = "test/fixtures/near-ai";
const read = name => fs.readFileSync(path.join(FIXTURES, name), "utf8");
const meta = JSON.parse(read("meta.json"));
const reportText = read("report.json");
const collateral = JSON.parse(read("collateral.json"));
const catalog = JSON.parse(read("models.json"));
const enc = new TextEncoder();

// The runtime defines `self` (tweetnacl picks its random source from it).
globalThis.self = globalThis;
installFakeHost();
useHost({});

// The runtime's `ring` natives, over Node's crypto, counted: the `node:crypto` shim reaches them for every ECDSA check.
const natives = { calls: 0, fail: false };
globalThis.__native = {
  p256PointFromSpki(der) {
    const jwk = crypto.createPublicKey({ key: Buffer.from(der), format: "der", type: "spki" }).export({ format: "jwk" });
    return new Uint8Array(Buffer.concat([Buffer.from([4]), Buffer.from(jwk.x, "base64url"), Buffer.from(jwk.y, "base64url")]));
  },
  p256VerifyDer(point, data, sig) {
    natives.calls++;
    if (natives.fail) return false;
    const key = crypto.createPublicKey({ key: { kty: "EC", crv: "P-256", x: Buffer.from(point.subarray(1, 33)).toString("base64url"), y: Buffer.from(point.subarray(33)).toString("base64url") }, format: "jwk" });
    return crypto.verify("sha256", data, key, sig);
  },
};

const out = path.join(fs.mkdtempSync(path.join(os.tmpdir(), "pidroid-near-")), "out.mjs");
await bundleNode({
  contents:
    'export { createNearAi, nearAi, NearAi } from "./src/builtins/near-ai/index.ts";\n' +
    'export { verifyWithBoth } from "./src/builtins/near-ai/gateway.ts";\n' +
    'export { parseCatalog, carriesModelKey } from "./src/builtins/near-ai/provider.ts";\n' +
    'export { ProviderSet } from "./src/providers.ts";\n' +
    'export { installBuiltin } from "./src/builtins/install.ts";\n' +
    'export { Stamp } from "./src/builtins/stamp/index.ts";\n' +
    'export { bindProviders, bindRegistry } from "./src/extensions.ts";\n' +
    'export { createRegistry } from "@earendil-works/pi-durable";\n' +
    'export { createModels } from "@earendil-works/pi-ai/models";\n',
  out,
  agent: true,
  nodeExternal: true,
});
const bundleText = fs.readFileSync(out, "utf8");
const m = await import(pathToFileURL(out).href);

// ---- the recorded world: Intel's and NVIDIA's answers, served for their hosts; everything else goes to the loopback ----

const realFetch = globalThis.fetch;
/** Every request the process made, as `{ method, url, headers }`. */
const wire = [];
const recorded = new Map(collateral.map(c => [`${c.method} ${c.url}`, c]));
globalThis.fetch = async (input, init) => {
  const request = new Request(input, init);
  const url = new URL(request.url);
  wire.push({ method: request.method, url: request.url, headers: Object.fromEntries(request.headers) });
  if (url.hostname === "127.0.0.1") return realFetch(request);
  const answer = recorded.get(`${request.method} ${request.url}`);
  if (answer === undefined) return new Response("no recording", { status: 599 });
  return new Response(Buffer.from(answer.body, "base64"), { status: answer.status, headers: answer.headers });
};

/** Runs `fn` with `Date` frozen at `at` (the SDK and the quote verifier read the clock themselves). */
async function frozen(at, fn) {
  const Real = Date;
  const t = new Real(at).getTime();
  globalThis.Date = class extends Real {
    constructor(...args) {
      if (args.length === 0) super(t);
      else super(...args);
    }
    static now() {
      return t;
    }
  };
  try {
    return await fn();
  } finally {
    globalThis.Date = Real;
  }
}

/** Runs `fn` with the first 32-byte random request (the SDK's attestation nonce) answered with the recorded nonce. */
async function withRecordedNonce(fn) {
  const web = globalThis.crypto;
  const real = web.getRandomValues.bind(web);
  let armed = true;
  Object.defineProperty(web, "getRandomValues", {
    configurable: true,
    value: array => {
      if (armed && array.length === 32) {
        armed = false;
        array.set(Buffer.from(meta.nonce, "hex"));
        return array;
      }
      return real(array);
    },
  });
  try {
    return await fn();
  } finally {
    delete web.getRandomValues;
  }
}

// ---- the mock gateway: attestation, catalog, E2EE v4 chat, signatures ----

const hex = b => Buffer.from(b).toString("hex");
const sha256hex = b => crypto.createHash("sha256").update(b).digest("hex");
const hkdf = (ikm, salt, info) => new Uint8Array(crypto.hkdfSync("sha256", ikm, salt, info, 32));
const u8 = (...parts) => Buffer.concat(parts.map(p => (typeof p === "number" ? Buffer.from([p]) : Buffer.from(p))));

function padme(len) {
  if (len <= 1) return len;
  const e = Math.floor(Math.log2(len));
  const s = Math.floor(Math.log2(e)) + 1;
  const z = e - s;
  return z <= 0 ? len : Math.ceil(len / 2 ** z) * 2 ** z;
}
const framedLen = len => Math.ceil(Math.max(padme(len), 64) / 64) * 64;

/** A mock NEAR AI gateway on a loopback port, holding its own Ed25519 model key. */
async function gateway() {
  const signing = nacl.sign.keyPair();
  const x25519Secret = ed2curve.convertSecretKey(signing.secretKey);
  const state = {
    key: hex(signing.publicKey),
    /** Every request: method, path, query, headers, and the raw body. */
    seen: [],
    /** The plaintext inner request of each encrypted chat the gateway opened. */
    opened: [],
    /** The model ids a report is served for with a key (all others get a 503). */
    keyed: new Set([meta.model]),
    /**
     * `normal`, `no_end`, `no_done`, `plaintext_field`, `tamper_event`, `bad_signature`, `other_signer`, `no_signature`,
     * `split` (the reply arrives in 7-byte pieces).
     */
    mode: "normal",
    /** The report body served for a model. */
    reportFor: () => reportText,
    signatures: new Map(),
    /** How many chat requests are answered with 409 before one is served. */
    conflicts: 0,
    /** How many signature lookups were made. */
    signatureLookups: 0,
  };
  const otherSigning = nacl.sign.keyPair();
  const server = http.createServer(async (req, res) => {
    const chunks = [];
    for await (const c of req) chunks.push(c);
    const body = Buffer.concat(chunks);
    const url = new URL(req.url, "http://x");
    state.seen.push({ method: req.method, path: url.pathname, query: url.searchParams, headers: req.headers, body });
    const json = (status, value) => res.writeHead(status, { "content-type": "application/json" }).end(JSON.stringify(value));
    if (url.pathname === "/v1/model/list") return json(200, catalog);
    if (url.pathname === "/v1/attestation/report") {
      const model = url.searchParams.get("model");
      if (!state.keyed.has(model)) return json(503, { error: { message: "no provider" } });
      return res.writeHead(200, { "content-type": "application/json" }).end(state.reportFor(model));
    }
    if (url.pathname.startsWith("/v1/signature/")) {
      state.signatureLookups++;
      const id = decodeURIComponent(url.pathname.slice("/v1/signature/".length));
      const sig = state.signatures.get(id);
      if (state.mode === "no_signature" || sig === undefined) return json(404, { error: { message: "not found" } });
      return json(200, sig);
    }
    if (url.pathname !== "/v1/chat/completions" || req.headers["x-encryption-version"] !== "4") {
      state.seen.at(-1).plain = true;
      return json(400, { error: { message: "not encrypted" } });
    }
    if (state.conflicts > 0) {
      state.conflicts--;
      return json(409, { error: { message: "model key changed" } });
    }
    // Open the request: X25519 against the model key, HKDF, XChaCha20-Poly1305 with the v4 request AAD.
    const outer = JSON.parse(body.toString("utf8"));
    const blob = Buffer.from(outer.encrypted_request, "hex");
    const clientPub = Buffer.from(req.headers["x-client-pub-key"], "hex");
    const shared = nacl.scalarMult(x25519Secret, blob.subarray(0, 32));
    const requestKey = hkdf(shared, Buffer.alloc(0), "ed25519_encryption");
    const aad = u8("nearai-e2ee-request-v4", 2, clientPub, 0, "/v1/chat/completions", 0, outer.model, 0, outer.stream ? 1 : 0);
    const frame = xchacha20poly1305(requestKey, blob.subarray(32, 56), aad).decrypt(blob.subarray(56));
    const innerLen = Buffer.from(frame).readUInt32BE(25);
    const requestNonce = frame.slice(9, 25);
    const inner = Buffer.from(frame.slice(29, 29 + innerLen)).toString("utf8");
    state.opened.push(inner);
    const stream = outer.stream === true;
    const salt = crypto.randomBytes(16);
    const responseKey = hkdf(shared, salt, u8("nearai-e2ee-response-key-v4", 2, clientPub, 0, requestNonce));
    const seal = (text, kind, seq, final) => {
      const payload = Buffer.from(text);
      const frameOut = Buffer.alloc(framedLen(4 + payload.length));
      frameOut.writeUInt32BE(payload.length, 0);
      payload.copy(frameOut, 4);
      const nonce = crypto.randomBytes(24);
      const seqBuf = Buffer.alloc(8);
      seqBuf.writeBigUInt64BE(BigInt(seq));
      const aadOut = u8("nearai-e2ee-response-v4", 2, clientPub, 0, requestNonce, 0, salt, 0, "/v1/chat/completions", 0, stream ? 1 : 0, 0, kind, 0, seqBuf, final ? 1 : 0);
      return hex(u8(salt, nonce, xchacha20poly1305(responseKey, nonce, aadOut).encrypt(frameOut)));
    };
    const id = "chatcmpl-near-1";
    const chunkObjects = [
      { choices: [{ index: 0, delta: { role: "assistant", content: "Hello " }, finish_reason: null }] },
      { choices: [{ index: 0, delta: { content: "from the model" }, finish_reason: null }] },
      { choices: [{ index: 0, delta: {}, finish_reason: "stop" }], usage: { prompt_tokens: 5, completion_tokens: 4, total_tokens: 9 } },
    ].map(o => ({ id, object: "chat.completion.chunk", created: 1, model: outer.model, ...o }));
    let wireBody;
    let contentType;
    if (stream) {
      const records = chunkObjects.map((o, seq) => `data: ${JSON.stringify({ id, object: "chat.completion.chunk", created: 1, model: outer.model, encrypted_event: seal(JSON.stringify(o), 2, seq, false) })}\n\n`);
      if (state.mode === "plaintext_field") records[1] = `data: ${JSON.stringify({ id, choices: [{ delta: { content: "injected in the clear" } }], encrypted_event: seal(JSON.stringify(chunkObjects[1]), 2, 1, false) })}\n\n`;
      if (state.mode !== "no_end") records.push(`data: ${JSON.stringify({ encrypted_end: seal(JSON.stringify({ chunk_count: chunkObjects.length }), 3, chunkObjects.length, true) })}\n\n`);
      if (state.mode === "tamper_event") {
        const at = records[1].indexOf("encrypted_event") + 60;
        records[1] = records[1].slice(0, at) + (records[1][at] === "0" ? "1" : "0") + records[1].slice(at + 1);
      }
      if (state.mode !== "no_done") records.push("data: [DONE]\n\n");
      wireBody = Buffer.from(records.join(""));
      contentType = "text/event-stream";
    } else {
      const completion = { id, object: "chat.completion", created: 1, model: outer.model, choices: [{ index: 0, message: { role: "assistant", content: "Hello from the model" }, finish_reason: "stop" }], usage: { prompt_tokens: 5, completion_tokens: 4, total_tokens: 9 } };
      wireBody = Buffer.from(JSON.stringify({ id, object: "chat.completion", created: 1, model: outer.model, usage: completion.usage, encrypted_response: seal(JSON.stringify(completion), 1, 0, true) }));
      contentType = "application/json";
    }
    // The signature over the exact bytes: `<model>:<sha256 of the request>:<sha256 of the reply>`.
    const text = `${outer.model}:${sha256hex(body)}:${sha256hex(wireBody)}`;
    const signedText = state.mode === "bad_signature" ? `${outer.model}:${sha256hex(body)}:${sha256hex("something else")}` : text;
    const signer = state.mode === "other_signer" ? otherSigning : signing;
    state.signatures.set(id, { text: signedText, signature: hex(nacl.sign.detached(Buffer.from(signedText), signer.secretKey)), signing_address: hex(signer.publicKey), signing_algo: "ed25519", signature_kind: "provider_tee" });
    res.writeHead(200, { "content-type": contentType });
    if (state.mode === "split") {
      for (let at = 0; at < wireBody.length; at += 7) {
        res.write(wireBody.subarray(at, at + 7));
        await new Promise(resolve => setImmediate(resolve));
      }
      res.end();
    } else {
      res.end(wireBody);
    }
  });
  await new Promise(resolve => server.listen(0, "127.0.0.1", resolve));
  state.origin = `http://127.0.0.1:${server.address().port}`;
  state.close = () => server.close();
  state.chats = () => state.seen.filter(r => r.path === "/v1/chat/completions");
  state.reports = () => state.seen.filter(r => r.path === "/v1/attestation/report");
  /** The report requests that carry the recorded nonce: the verifications (the model list's probes use random ones). */
  state.verifications = () => state.reports().filter(r => r.query.get("nonce") === meta.nonce);
  return state;
}

/** The provider against `mock`: the recorded clock and nonce, the real verifier, the mock's key swapped in. */
function nearFor(mock, overrides = {}) {
  return m.createNearAi({
    origin: mock.origin,
    now: () => new Date(meta.verifyAt),
    fetchReports: (client, model) => withRecordedNonce(() => client.fetchModelAttestations({ model, signingAlgo: "ed25519" })),
    verifyReport: (sdk, report, binding) =>
      frozen(meta.verifyAt, async () => {
        const result = await m.verifyWithBoth(sdk, report, binding);
        return { ...result, signingPublicKey: mock.key, signer: { ...result.signer, signingAddress: mock.key } };
      }),
    ...overrides,
  });
}

function modelsWith(provider, key = "test-key") {
  const credentials = {
    read: async () => ({ type: "api_key", key }),
    list: async () => [{ providerId: "ext-near-ai", type: "api_key" }],
    modify: async () => { throw new Error("read-only"); },
    delete: async () => { throw new Error("read-only"); },
  };
  const models = m.createModels({ credentials, authContext: { env: async () => undefined, fileExists: async () => false } });
  models.setProvider(provider);
  return models;
}

const ask = async (models, text = "What is the capital of France? (plaintext marker)", id = meta.model) => {
  if (!models.getModel("ext-near-ai", id)) await models.refresh({ providers: ["ext-near-ai"] });
  return models.complete(models.getModel("ext-near-ai", id), { messages: [{ role: "user", content: text, timestamp: 1 }] });
};
const textOf = message => message.content.filter(c => c.type === "text").map(c => c.text).join("");

test("e2ee_v4_round_trip", async () => {
  const mock = await gateway();
  try {
    const { provider } = nearFor(mock);
    const models = modelsWith(provider);
    const before = natives.calls;
    const reply = await ask(models);
    assert.equal(reply.stopReason, "stop", reply.errorMessage);
    assert.equal(textOf(reply), "Hello from the model");
    // The report was fetched without a key, then the chat was encrypted: the gateway opened it and saw the prompt only there.
    const chat = mock.chats()[0];
    assert.equal(chat.headers["x-encryption-version"], "4");
    assert.equal(chat.headers["x-model-pub-key"], mock.key);
    assert.match(chat.headers["x-client-pub-key"], /^[0-9a-f]{64}$/);
    assert.equal(chat.headers["x-signing-algo"], "ed25519");
    assert.equal(chat.headers.authorization, "Bearer test-key");
    assert.equal(chat.plain, undefined);
    assert.equal(chat.body.includes("plaintext marker"), false);
    assert.equal(chat.body.includes("capital of France"), false);
    assert.deepEqual(Object.keys(JSON.parse(chat.body)).sort(), ["encrypted_request", "model", "stream"]);
    assert.match(mock.opened[0], /plaintext marker/);
    assert.equal(JSON.parse(mock.opened[0]).model, meta.model);
    assert.equal(mock.reports()[0].headers.authorization, undefined);
    assert.equal(mock.reports()[0].query.get("signing_algo"), "ed25519");
    // The reply's signature was fetched with the key and checked.
    const signature = mock.seen.find(r => r.path.startsWith("/v1/signature/"));
    assert.equal(signature.headers.authorization, "Bearer test-key");
    // The quote's ECDSA checks went through the node:crypto shim (34 per report).
    assert.equal(natives.calls - before, 34);
    // A second request does not verify again, and carries a new client key.
    await ask(models, "second");
    assert.equal(mock.verifications().length, 1);
    assert.equal(mock.chats().length, 2);
    assert.notEqual(mock.chats()[1].headers["x-client-pub-key"], chat.headers["x-client-pub-key"]);
    // Every report request carries a nonce of its own (the verification's is the recorded one only because of the seam).
    const nonces = mock.reports().map(r => r.query.get("nonce"));
    assert.equal(new Set(nonces).size, nonces.length);
    assert.equal(nonces.every(n => /^[0-9a-f]{64}$/.test(n)), true);
  } finally {
    mock.close();
  }
});

test("non_streaming_reply_round_trip", async () => {
  const mock = await gateway();
  try {
    const { gateway: client } = nearFor(mock);
    const response = await client.fetch(`${mock.origin}/v1/chat/completions`, {
      method: "POST",
      headers: { "content-type": "application/json", authorization: "Bearer test-key" },
      body: JSON.stringify({ model: meta.model, stream: false, messages: [{ role: "user", content: "hi" }] }),
    });
    assert.equal(response.status, 200);
    const body = await response.json();
    assert.equal(body.choices[0].message.content, "Hello from the model");
    assert.equal(mock.chats()[0].plain, undefined);
  } finally {
    mock.close();
  }
});

test("missing_encrypted_end_fails", async () => {
  const mock = await gateway();
  try {
    mock.mode = "no_end";
    const reply = await ask(modelsWith(nearFor(mock).provider));
    assert.equal(reply.stopReason, "error");
    assert.match(reply.errorMessage, /^NEAR AI reply could not be verified: .*encrypted_end/);
  } finally {
    mock.close();
  }
});

test("plaintext_field_rejected", async () => {
  const mock = await gateway();
  try {
    mock.mode = "plaintext_field";
    const reply = await ask(modelsWith(nearFor(mock).provider));
    assert.equal(reply.stopReason, "error");
    assert.match(reply.errorMessage, /^NEAR AI reply could not be verified: /);
    assert.equal(textOf(reply).includes("injected in the clear"), false);
  } finally {
    mock.close();
  }
});

test("bad_signature_fails_generation", async () => {
  const mock = await gateway();
  try {
    mock.mode = "bad_signature";
    const reply = await ask(modelsWith(nearFor(mock).provider));
    assert.equal(reply.stopReason, "error");
    assert.match(reply.errorMessage, /^NEAR AI reply could not be verified: signature\.payload_mismatch/);
  } finally {
    mock.close();
  }
});

test("missing_signature_fails_generation", async () => {
  const mock = await gateway();
  try {
    mock.mode = "no_signature";
    const reply = await ask(modelsWith(nearFor(mock).provider));
    assert.equal(reply.stopReason, "error");
    assert.match(reply.errorMessage, /^NEAR AI reply could not be verified: /);
  } finally {
    mock.close();
  }
});

test("reply_split_across_chunks_round_trips", async () => {
  const mock = await gateway();
  try {
    mock.mode = "split";
    const reply = await ask(modelsWith(nearFor(mock).provider));
    assert.equal(reply.stopReason, "stop", reply.errorMessage);
    assert.equal(textOf(reply), "Hello from the model");
    assert.equal(mock.signatureLookups, 1);
  } finally {
    mock.close();
  }
});

test("stream_ending_before_done_fails", async () => {
  // The SDK refuses a stream that ends without its terminator; the wrapper never turns that into a completed reply.
  const mock = await gateway();
  try {
    mock.mode = "no_done";
    const reply = await ask(modelsWith(nearFor(mock).provider));
    assert.equal(reply.stopReason, "error");
    assert.match(reply.errorMessage, /^NEAR AI reply could not be verified: /);
  } finally {
    mock.close();
  }
});

test("flipped_byte_in_encrypted_event_fails", async () => {
  const mock = await gateway();
  try {
    mock.mode = "tamper_event";
    const reply = await ask(modelsWith(nearFor(mock).provider));
    assert.equal(reply.stopReason, "error");
    assert.match(reply.errorMessage, /^NEAR AI reply could not be verified: /);
    assert.equal(textOf(reply).includes("from the model"), false);
  } finally {
    mock.close();
  }
});

test("valid_signature_from_another_key_fails", async () => {
  const mock = await gateway();
  try {
    mock.mode = "other_signer";
    const reply = await ask(modelsWith(nearFor(mock).provider));
    assert.equal(reply.stopReason, "error");
    assert.match(reply.errorMessage, /^NEAR AI reply could not be verified: /);
  } finally {
    mock.close();
  }
});

test("conflict_drops_the_key_and_the_retry_verifies_again", async () => {
  const mock = await gateway();
  try {
    const built = nearFor(mock);
    const models = modelsWith(built.provider);
    mock.conflicts = 1;
    const first = await ask(models);
    assert.equal(first.stopReason, "error");
    assert.equal(mock.verifications().length, 1);
    const second = await ask(models);
    assert.equal(second.stopReason, "stop", second.errorMessage);
    assert.equal(mock.verifications().length, 2, "the 409 dropped the key, so the retry verified the model again");
  } finally {
    mock.close();
  }
});

test("tcb_status_other_than_up_to_date_fails_verification", async () => {
  const mock = await gateway();
  try {
    const built = nearFor(mock, {
      verifyReport: async (sdk, report, binding) => {
        const result = await frozen(meta.verifyAt, () => m.verifyWithBoth(sdk, report, binding));
        return { ...result, tcbStatus: "SWHardeningNeeded", signingPublicKey: mock.key };
      },
    });
    const reply = await ask(modelsWith(built.provider));
    assert.equal(reply.stopReason, "error");
    assert.match(reply.errorMessage, /^NEAR AI model verification failed: .*SWHardeningNeeded/);
    assert.equal(mock.chats().length, 0);

    // The SDK is asked to accept only UpToDate.
    let policy;
    await m.verifyWithBoth({ verifyModelAttestation: async p => { policy = p.policy; return {}; }, createTdxQuoteVerifier: () => ({}), createGpuEvidenceVerifier: () => ({}) }, {}, {});
    assert.deepEqual(policy.acceptedTcbStatuses, ["UpToDate"]);
  } finally {
    mock.close();
  }
});

test("verified_key_expires_after_an_hour", async () => {
  const mock = await gateway();
  try {
    let at = new Date(meta.verifyAt).getTime();
    const built = nearFor(mock, { now: () => new Date(at) });
    const models = modelsWith(built.provider);
    assert.equal((await ask(models)).stopReason, "stop");
    at += 59 * 60 * 1000;
    assert.equal((await ask(models)).stopReason, "stop");
    assert.equal(mock.verifications().length, 1, "still trusted within the hour");
    at += 2 * 60 * 1000;
    assert.equal((await ask(models)).stopReason, "stop");
    assert.equal(mock.verifications().length, 2, "verified again after the hour");
  } finally {
    mock.close();
  }
});

test("models_without_key_not_offered", async () => {
  // The catalog parser keeps the text chat models NEAR AI can attest, and not the embedding, rerank, speech or image ones.
  const parsed = m.parseCatalog(catalog);
  assert.deepEqual(
    parsed.map(x => x.id).sort(),
    ["Qwen/Qwen3-VL-30B-A3B-Instruct", "Qwen/Qwen3.6-35B-A3B-FP8", "Qwen/Qwen3.8-27B", "Qwen/Qwen3.8-27B-abliterated", "deepseek-ai/DeepSeek-V4.1-Flash-1017", "deepseek-ai/DeepSeek-V4.1-Flash-1017-abliterated", "z-ai/glm-5.3-flash"],
  );
  const qwen = parsed.find(x => x.id === meta.model);
  assert.equal(qwen.contextWindow, 262144);
  assert.equal(qwen.image, false);
  assert.equal(qwen.input, 0.17);
  assert.equal(qwen.output, 1.1);
  assert.equal(parsed.find(x => x.id === "z-ai/glm-5.3-flash").image, true);
  assert.throws(() => m.parseCatalog({ error: "x" }), /no `models` array/);

  // A report carries a key only with an Ed25519 key of 32 bytes.
  assert.equal(m.carriesModelKey(JSON.parse(reportText)), true);
  assert.equal(m.carriesModelKey({ model_attestations: [{ signing_algo: "ecdsa", signing_public_key: "04" + "ab".repeat(64) }] }), false);
  assert.equal(m.carriesModelKey({ model_attestations: [{ signing_algo: "ed25519" }] }), false);
  assert.equal(m.carriesModelKey({ error: {} }), false);

  // The provider lists only the models whose reports carry a key; the others (a 503, or a report without one) are left out.
  const mock = await gateway();
  try {
    const noKey = JSON.parse(reportText);
    for (const a of noKey.model_attestations) delete a.signing_public_key;
    mock.keyed = new Set([meta.model, "Qwen/Qwen3.8-27B", "z-ai/glm-5.3-flash", "Qwen/Qwen3-VL-30B-A3B-Instruct"]);
    // Qwen3.8 answers with a report that has no key; the VL model has no report at all.
    mock.reportFor = model => (model === "Qwen/Qwen3.8-27B" ? JSON.stringify(noKey) : reportText);
    mock.keyed.delete("Qwen/Qwen3-VL-30B-A3B-Instruct");
    const models = modelsWith(nearFor(mock).provider);
    await models.refresh({ providers: ["ext-near-ai"] });
    assert.deepEqual(models.getModels("ext-near-ai").map(x => x.id).sort(), ["Qwen/Qwen3.6-35B-A3B-FP8", "z-ai/glm-5.3-flash"]);
    // The catalog and every probe are keyless GETs.
    assert.equal(mock.seen.every(r => r.method === "GET" && r.headers.authorization === undefined), true);
  } finally {
    mock.close();
  }
});

test("verified_report_without_key_refuses", async () => {
  const mock = await gateway();
  try {
    const noKey = JSON.parse(reportText);
    for (const a of noKey.model_attestations) delete a.signing_public_key;
    mock.reportFor = () => JSON.stringify(noKey);
    const { gateway: client } = nearFor(mock);
    await assert.rejects(
      client.fetch(`${mock.origin}/v1/chat/completions`, { method: "POST", body: JSON.stringify({ model: meta.model, stream: true, messages: [] }) }),
      /^ModelVerificationError: NEAR AI model verification failed: the model's attestation carries no Ed25519 model key/,
    );
    // Nothing but the report fetch reached the gateway: no chat, encrypted or not.
    assert.equal(mock.chats().length, 0);
    assert.equal(mock.seen.every(r => r.path === "/v1/attestation/report"), true);
  } finally {
    mock.close();
  }
});

test("unverifiable_report_refuses_and_sends_nothing", async () => {
  const mock = await gateway();
  try {
    // A flipped byte of the quote: Intel's chain no longer verifies.
    const bad = JSON.parse(reportText);
    for (const a of bad.model_attestations) {
      const quote = Buffer.from(a.intel_quote, "hex");
      quote[600] ^= 1;
      a.intel_quote = quote.toString("hex");
    }
    mock.reportFor = () => JSON.stringify(bad);
    const reply = await ask(modelsWith(nearFor(mock).provider));
    assert.equal(reply.stopReason, "error");
    assert.match(reply.errorMessage, /^NEAR AI model verification failed: /);
    assert.equal(mock.chats().length, 0);
  } finally {
    mock.close();
  }
});

test("quote_ecdsa_checks_take_the_node_crypto_shim", async () => {
  // The bundle holds no `elliptic`: `@phala/dcap-qvl`'s pure-JS ECDSA is not in it, the patched copy calls `node:crypto`.
  assert.equal(/elliptic/i.test(bundleText), false);
  const mock = await gateway();
  try {
    const { gateway: client } = nearFor(mock);
    natives.fail = false;
    const before = natives.calls;
    await client.verified(meta.model);
    assert.equal(natives.calls - before, 34);
    // A shim that cannot verify fails closed: the same report no longer passes.
    const failing = await gateway();
    try {
      natives.fail = true;
      await assert.rejects(nearFor(failing).gateway.verified(meta.model), /NEAR AI model verification failed: /);
    } finally {
      natives.fail = false;
      failing.close();
    }
  } finally {
    mock.close();
  }
});

test("verification_time_is_reported", async () => {
  // Not an assertion on speed: the time one report takes here (Node, `node:crypto` shim over Node's own ECDSA), printed so
  // the figure for the device runtime (core/pidroid-core/tests/shims.rs) has a reference.
  const mock = await gateway();
  try {
    const { gateway: client } = nearFor(mock);
    const t0 = performance.now();
    await client.verified(meta.model);
    console.log(`# NEAR AI report verification under Node: ${Math.round(performance.now() - t0)} ms`);
  } finally {
    mock.close();
  }
});

test("requests_carry_tag_or_placeholder", async () => {
  const mock = await gateway();
  try {
    // Through the runtime's own pieces: the built-in installed as the harness installs it, Rust's list naming it.
    const registry = m.createRegistry();
    registry.install(m.Stamp);
    m.bindRegistry(registry, m.Stamp);
    const set = new m.ProviderSet();
    m.bindProviders(set);
    const built = nearFor(mock);
    const pkg = JSON.parse(fs.readFileSync("src/builtins/near-ai/package.json", "utf8"));
    m.installBuiltin(registry, "near-ai", pkg, built.extension, { nearAi: built.provider });
    const placeholder = "pidroid-secret:provider-ext-near-ai";
    set.apply([{ id: "ext-near-ai", kind: "extension", ext: "near-ai", name: "NEAR AI", placeholder }]);
    await set.refreshSettled("ext-near-ai", 5000);
    wire.length = 0;
    mock.seen.length = 0;
    const reply = await ask(set.models);
    assert.equal(reply.stopReason, "stop", reply.errorMessage);

    // Every request, the gateway's and Intel's and NVIDIA's (the SDK and the quote verifier call the global `fetch`),
    // carries the provider tag; the keyed ones also carry the placeholder, and the keyless ones no key.
    const hosts = new Set(wire.map(r => new URL(r.url).hostname));
    for (const h of ["nras.attestation.nvidia.com", "api.trustedservices.intel.com", "certificates.trustedservices.intel.com", "127.0.0.1"]) assert.equal(hosts.has(h), true, h);
    for (const r of wire) assert.equal(r.headers["x-pidroid-provider"], "ext-near-ai", r.url);
    for (const r of wire) {
      const keyed = new URL(r.url).pathname === "/v1/chat/completions" || new URL(r.url).pathname.startsWith("/v1/signature/");
      assert.equal(r.headers.authorization, keyed ? `Bearer ${placeholder}` : undefined, r.url);
    }
    // Only the declared origins (the loopback stands for cloud-api.near.ai).
    const declared = new Set(Object.values(pkg.pidroid.providers)[0].origins.map(o => new URL(o.origin).hostname).concat("127.0.0.1"));
    for (const h of hosts) assert.equal(declared.has(h), true, h);
    // Methods: NVIDIA's key set is a GET and its attestation a POST; Intel's collateral are GETs.
    const methodsOf = host => new Set(wire.filter(r => new URL(r.url).hostname === host).map(r => r.method));
    assert.deepEqual([...methodsOf("nras.attestation.nvidia.com")].sort(), ["GET", "POST"]);
    assert.deepEqual([...methodsOf("api.trustedservices.intel.com")], ["GET"]);
    assert.deepEqual([...methodsOf("certificates.trustedservices.intel.com")], ["GET"]);
  } finally {
    mock.close();
  }
});

test("only_encrypted_chat_requests_to_the_origin", async () => {
  const mock = await gateway();
  try {
    const { gateway: client } = nearFor(mock);
    const refusals = [
      [`${mock.origin}/v1/models`, { method: "POST", body: "{}" }],
      [`${mock.origin}/v1/chat/completions`, { method: "GET" }],
      ["https://elsewhere.example/v1/chat/completions", { method: "POST", body: JSON.stringify({ model: "x" }) }],
      [`${mock.origin}/v1/chat/completions`, { method: "POST", body: "not json" }],
      [`${mock.origin}/v1/chat/completions`, { method: "POST", body: JSON.stringify({ stream: true }) }],
    ];
    for (const [url, init] of refusals) {
      await assert.rejects(client.fetch(url, init), /NEAR AI model verification failed: refusing/);
    }
    assert.equal(mock.seen.length, 0);
  } finally {
    mock.close();
  }
});

test("status_tool_reports", async () => {
  const mock = await gateway();
  try {
    const built = nearFor(mock);
    const tool = built.extension.tools.find(t => t.name === "near_status");
    const none = await tool.execute({}, {}, {});
    assert.equal(none.details.verified, false);
    assert.match(none.output[0].text, /Gateway TLS binding is not checked/);
    await ask(modelsWith(built.provider));
    const result = await tool.execute({}, {}, {});
    assert.equal(result.details.verified, true);
    assert.equal(result.details.models, meta.model);
    assert.equal(result.details.keys, mock.key);
    assert.equal(result.details.tcbStatus, "UpToDate");
    assert.equal(result.details.checkedAt, meta.verifyAt);
    assert.equal(result.details.tlsBinding, "not checked");
    assert.match(result.output[0].text, /Gateway TLS binding is not checked/);
    assert.match(result.output[0].text, new RegExp(meta.model));
  } finally {
    mock.close();
  }
});

test("builtin_exports_its_declared_provider", () => {
  const pkg = JSON.parse(fs.readFileSync("src/builtins/near-ai/package.json", "utf8"));
  assert.deepEqual(Object.keys(pkg.pidroid.providers), ["ext-near-ai"]);
  assert.equal(pkg.name, "near-ai");
  const decl = pkg.pidroid.providers["ext-near-ai"];
  assert.equal(decl.name, "NEAR AI");
  assert.deepEqual(decl.key, { origins: ["https://cloud-api.near.ai"], header: "authorization", prefix: "Bearer " });
  assert.deepEqual(
    decl.origins.map(o => [o.origin, o.methods ?? null]),
    [
      ["https://cloud-api.near.ai", null],
      ["https://nras.attestation.nvidia.com", ["GET", "POST"]],
      ["https://api.trustedservices.intel.com", ["GET"]],
      ["https://certificates.trustedservices.intel.com", ["GET"]],
    ],
  );
  assert.equal(m.nearAi.id, "ext-near-ai");
  assert.equal(m.NearAi.name, "near-ai");
  const adapter = fs.readFileSync("src/harness-adapter.ts", "utf8");
  assert.match(adapter, /installBuiltin\(registry, "near-ai", nearAiPkg, nearAiNs\.NearAi, nearAiNs\)/);
});
