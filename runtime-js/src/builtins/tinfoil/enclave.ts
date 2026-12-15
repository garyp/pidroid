// The Tinfoil enclave client: verifies the enclave Tinfoil's inference origin runs in, and seals every request body to
// the HPKE key that verification attests (EHBP, Tinfoil's Encrypted HTTP Body Protocol).
//
// Upstream: `@tinfoilsh/verifier` 2.1.0 (`Verifier.verifyV3At`, README "verifyV3") appraises an attestation document
// (`/.well-known/tinfoil-attestation?nonce=<hex>`) against a pin, with the AMD/Intel and Sigstore collateral inline in
// the document, so the verifier opens no connection. `ehbp` 0.8.0 (`Identity.fromPublicKeyHex`, `Transport`) seals the
// body to that key and opens the streamed response. Tinfoil's own `tinfoil` package (`dist/internal/transport/ehbp.js`,
// `sealingKey`) picks the post-quantum `hpke-pq` key when the document has one, then the `hpke` key, and so does this.
//
// The rules this file keeps:
// - A request body is never sent in the clear: a request with no body, or to another origin, is refused.
// - The enclave is verified before the first request, and again when its attested key changes (the enclave answers a
//   sealed request with a key-configuration problem) or the verification's freshness runs out. A failed verification
//   fails the request with "Tinfoil enclave verification failed: <reason>"; nothing is sent.
// - A passed verification is kept for the runtime's life, until one of those two events. A failed one is not kept: the
//   next request tries again.
//
// Every request this client makes itself (the attestation fetch) goes through the fetch it is given (provider.ts
// `tinfoilFetch`: tagged with the provider's id, and carrying its key's placeholder while a key is stored), and so does
// each sealed request, so egress attributes all of them to the provider.
import type { Identity, Transport } from "ehbp";

/** What a passed verification established that the client uses and reports. */
export type Attested = {
  /** The HPKE public key (hex) the enclave attested; request bodies are sealed to it. */
  key: string;
  /** The enclave's code release, e.g. `v0.0.187`. */
  release: string;
  /** The repository the attested code is built from. */
  repo: string;
  /** The enclave's launch measurement, as `<platform>:<registers>`. */
  measurement: string;
  /** When the verification's freshness runs out (ms since the epoch); absent when the document names none. */
  expiresAt?: number;
};

/** The result of a verification as the `tinfoil_status` tool reports it. */
export type Status =
  | { verified: true; measurement: string; release: string; checkedAt: string; repo: string }
  | { verified: false; reason: string };

/** What the client needs from its surroundings; tests replace the clock, the nonce and the verifier. */
export type EnclaveEnv = {
  /** The enclave's origin, no trailing slash. */
  origin: string;
  /** The fetch every request goes through (it tags the request with the provider id). */
  fetch: typeof fetch;
  /** The current time, for the verifier's time-bound checks and the freshness test. */
  now: () => Date;
  /** A fresh attestation challenge (`NONCE_SIZE` random bytes). */
  nonce: () => Promise<Uint8Array>;
  /** Appraises an attestation document. Throws {@link EnclaveError} when it does not pass. */
  verify: (document: Uint8Array, nonce: Uint8Array, at: Date) => Promise<Attested>;
};

/** The prefix of every failure about the enclave's identity or its responses. */
export const FAILURE_PREFIX = "Tinfoil enclave verification failed: ";

/**
 * A failure to establish or keep trust in the enclave. Its message is `Tinfoil enclave verification failed: <reason>`.
 * It has no `cause`: pi-ai shows the deepest cause of a failed request in place of the message, and the reason is
 * what the user should read.
 */
export class EnclaveError extends Error {
  readonly reason: string;
  constructor(reason: string) {
    super(`${FAILURE_PREFIX}${reason}`);
    this.name = "EnclaveError";
    this.reason = reason;
  }
}

/** The workload the enclave must run: Tinfoil's model router, in either namespace its collateral may name. */
type Pin = { repo: string; project: string };
const PIN: Pin = { repo: "tinfoilsh/confidential-model-router", project: "tinfoilsh/confidential-model-router" };
/** The hybrid post-quantum KEM (MLKEM768-X25519) and plain X25519, as `ehbp` names them (`Identity.kemId`). */
const KEM_MLKEM768_X25519 = 0x647a;
const KEM_X25519 = 0x0020;

/** Both libraries are loaded on first use: a conversation that never uses Tinfoil does not load them. */
const loadVerifier = () => import("@tinfoilsh/verifier");
const loadEhbp = () => import("ehbp");

let verifier: Promise<import("@tinfoilsh/verifier").Verifier> | undefined;

/** `message` of `e`, whatever it is. */
function messageOf(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

/**
 * Appraises `document` with `@tinfoilsh/verifier` against {@link PIN}, as of `at`, and returns what the client needs.
 * Throws {@link EnclaveError} naming the failing layer when the document does not pass.
 */
export async function verifyAttestation(document: Uint8Array, nonce: Uint8Array, at: Date, pin: Pin = PIN): Promise<Attested> {
  const lib = await loadVerifier();
  verifier ??= lib.Verifier.create();
  try {
    const report = await (await verifier).verifyV3At(document, nonce, pin, at);
    const facts = report.verifiedFacts;
    if (facts === undefined) throw new EnclaveError("the verification established no facts");
    const classic = facts.hpkePublicKey;
    if (classic === undefined) throw new EnclaveError("the attestation endorses no HPKE key");
    const pq = facts.hpkePQPublicKey;
    if (pq === undefined && facts.hpkePublicKeyFormat !== lib.KEY_X25519_HPKE_V1_FORMAT) {
      throw new EnclaveError(`the attested HPKE key has an unknown format: ${facts.hpkePublicKeyFormat}`);
    }
    const measurement = report.toJSON().verified_facts?.enclave_measurement;
    if (measurement === undefined) throw new EnclaveError("the verification reported no measurement");
    const { platform, ...registers } = measurement as { platform: string } & Record<string, string | undefined>;
    return {
      key: pq ?? classic,
      release: facts.codeTag,
      repo: facts.configRepo,
      measurement: `${platform}:${Object.values(registers).join(",")}`,
      ...(facts.freshnessExpiresAt === undefined ? {} : { expiresAt: facts.freshnessExpiresAt.getTime() }),
    };
  } catch (e) {
    if (e instanceof EnclaveError) throw e;
    if (e instanceof lib.VerificationError) throw new EnclaveError(e.message.startsWith(`${e.layer}:`) ? e.message : `${e.layer}: ${e.message}`);
    throw new EnclaveError(messageOf(e));
  }
}

/** A random attestation challenge. */
async function randomNonce(): Promise<Uint8Array> {
  return (await loadVerifier()).randomNonce();
}

/** A verification that passed and the transport sealing to its key. */
type Session = { attested: Attested; checkedAt: Date; transport: Transport; expiresAt: number };

/** How long a verification without a freshness deadline of its own is kept. */
const MAX_SESSION_MS = 24 * 60 * 60 * 1000;
/** How long a failed verification is remembered, so a run of requests does not fetch the document each time. */
const FAILURE_MS = 15_000;

/**
 * `ehbp` failures that mean a response did not come from the key that was attested (a nonce that is missing, invalid
 * or repeated, a frame that does not open, a body cut short, or a redirect): the response is not trusted.
 */
const UNAUTHENTICATED = [
  "MISSING_RESPONSE_NONCE",
  "INVALID_RESPONSE_NONCE",
  "DUPLICATE_RESPONSE_NONCE",
  "AEAD_DECRYPT_FAILED",
  "CHUNK_TOO_LARGE",
  "SEQUENCE_OVERFLOW",
  "FRAMING_TRUNCATED",
  "UNEXPECTED_REDIRECT",
] as const;

/** Whether a request's body can be sent again (a key rejection happens before the enclave reads the body). */
function replayable(input: Parameters<typeof fetch>[0], init: RequestInit | undefined): boolean {
  if (typeof Request !== "undefined" && input instanceof Request) return false;
  const body = init?.body;
  return typeof body === "string" || body instanceof Uint8Array || body instanceof ArrayBuffer;
}

/** Whether `body` is a string or bytes of length zero: `ehbp` sends such a request unsealed. */
function emptyBody(body: RequestInit["body"]): boolean {
  if (typeof body === "string") return body.length === 0;
  if (body instanceof Uint8Array || body instanceof ArrayBuffer) return body.byteLength === 0;
  return false;
}

/**
 * `response`, with a plaintext error body labelled. EHBP lets an error status through without a response nonce, and
 * then nothing authenticates the body: it is shown as what Tinfoil's edge said, not as the enclave's answer.
 */
async function unverifiedErrors(response: Response): Promise<Response> {
  if (response.ok || response.headers.has("ehbp-response-nonce")) return response;
  const body = (await response.text()).slice(0, 2000);
  const message = `Tinfoil returned an unverified error (status ${response.status}): ${body}`;
  return new Response(JSON.stringify({ error: { message } }), {
    status: response.status,
    headers: { "content-type": "application/json" },
  });
}

export class Enclave {
  readonly #env: EnclaveEnv;
  #session: Session | undefined;
  #pending: Promise<Session> | undefined;
  #last: Status | undefined;
  #failure: { error: EnclaveError; until: number } | undefined;

  constructor(env: EnclaveEnv) {
    this.#env = env;
  }

  /** The fetch that seals each request body to the attested key and opens the response. */
  readonly fetch: typeof fetch = (input, init) => this.#sealed(input, init);

  /** The last verification's outcome, verifying first when there has not been one or it is no longer fresh. */
  async status(): Promise<Status> {
    try {
      await this.#ensure();
    } catch {
      // `#last` holds the failure.
    }
    return this.#last ?? { verified: false, reason: "not checked" };
  }

  /** The verification kept for the runtime's life, or a new one when there is none or its freshness has run out. */
  async #ensure(): Promise<Session> {
    const kept = this.#session;
    const now = this.#env.now().getTime();
    if (kept !== undefined && now < kept.expiresAt) return kept;
    this.#session = undefined;
    if (this.#failure !== undefined && now < this.#failure.until) throw this.#failure.error;
    // Concurrent requests share one verification.
    this.#pending ??= this.#verify().finally(() => {
      this.#pending = undefined;
    });
    return this.#pending;
  }

  /** One attestation fetch and verification; keeps the session on success and records the outcome either way. */
  async #verify(): Promise<Session> {
    const at = this.#env.now();
    try {
      const nonce = await this.#env.nonce();
      const { toHex } = await loadVerifier();
      const res = await this.#env.fetch(`${this.#env.origin}/.well-known/tinfoil-attestation?nonce=${toHex(nonce)}`);
      if (!res.ok) {
        await res.body?.cancel().catch(() => {});
        throw new EnclaveError(`the attestation endpoint answered ${res.status}`);
      }
      const document = new Uint8Array(await res.arrayBuffer());
      const attested = await this.#env.verify(document, nonce, at);
      const { Identity, Transport } = await loadEhbp();
      let identity: Identity;
      try {
        // `ehbp` checks a hybrid key's ML-KEM part here, before anything is sealed to it.
        identity = await Identity.fromPublicKeyHex(attested.key);
      } catch (e) {
        throw new EnclaveError(`the attested HPKE key is not usable: ${messageOf(e)}`);
      }
      if (identity.kemId !== KEM_MLKEM768_X25519 && identity.kemId !== KEM_X25519) {
        throw new EnclaveError("the attested HPKE key uses an unsupported KEM");
      }
      const session = {
        attested,
        checkedAt: at,
        transport: new Transport(identity, this.#env.origin, { fetch: this.#env.fetch }),
        expiresAt: Math.min(attested.expiresAt ?? Infinity, at.getTime() + MAX_SESSION_MS),
      };
      this.#session = session;
      this.#failure = undefined;
      this.#last = { verified: true, measurement: attested.measurement, release: attested.release, repo: attested.repo, checkedAt: at.toISOString() };
      return session;
    } catch (e) {
      const error = e instanceof EnclaveError ? e : new EnclaveError(messageOf(e));
      this.#last = { verified: false, reason: error.reason };
      this.#failure = { error, until: this.#env.now().getTime() + FAILURE_MS };
      throw error;
    }
  }

  /** Drops `session` when it is still the kept one, so the next request verifies again. */
  #drop(session: Session): void {
    if (this.#session === session) this.#session = undefined;
  }

  async #sealed(input: Parameters<typeof fetch>[0], init?: RequestInit): Promise<Response> {
    const request = typeof Request !== "undefined" && input instanceof Request ? input : undefined;
    const method = (init?.method ?? request?.method ?? "GET").toUpperCase();
    const hasBody = init?.body !== undefined ? init.body !== null : request !== undefined && request.body !== null;
    if (method === "GET" || method === "HEAD" || !hasBody || emptyBody(init?.body)) {
      throw new EnclaveError("refusing to send a request without a body, which cannot be encrypted");
    }
    const url = new URL(request?.url ?? String(input));
    if (url.origin !== this.#env.origin) throw new EnclaveError(`refusing to send a request to ${url.origin}`);
    const ehbp = await loadEhbp();
    for (let attempt = 0; ; attempt++) {
      const session = await this.#ensure();
      try {
        return unverifiedErrors(await session.transport.request(input, init));
      } catch (e) {
        if (e instanceof ehbp.KeyConfigMismatchError) {
          // The enclave no longer holds the key that was attested: attest again, and send once more when the body can be.
          this.#drop(session);
          if (attempt === 0 && replayable(input, init)) continue;
          throw new EnclaveError("the enclave's key changed during the request");
        }
        const code = ehbp.codeOf(e);
        if (code !== undefined && (UNAUTHENTICATED as readonly string[]).includes(code)) {
          throw new EnclaveError(`the response did not authenticate: ${messageOf(e)}`);
        }
        throw e;
      }
    }
  }
}

/** The enclave client of `origin` with the real verifier, clock and challenge, and `fetch` for every request. */
export function createEnclave(origin: string, fetchImpl: typeof fetch, overrides: Partial<EnclaveEnv> = {}): Enclave {
  return new Enclave({
    origin,
    fetch: fetchImpl,
    now: () => new Date(),
    nonce: randomNonce,
    verify: verifyAttestation,
    ...overrides,
  });
}
