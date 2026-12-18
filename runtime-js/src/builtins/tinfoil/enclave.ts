// The Tinfoil enclave client: a thin wrapper over `tinfoil`'s `EnclaveHTTPClient` (tinfoil 2.1.0,
// `dist/enclave-client.d.ts`), which verifies the enclave Tinfoil's inference origin runs in, seals every request body
// to the HPKE key that verification attests (EHBP, its `{ kind: "ehbp" }` transport), verifies again when the
// verification expires or the enclave rejects the key, and refuses other origins. The bundle uses the package's
// browser build (`browserBuilds` in build-config.json): the EHBP transport only, with no Node TLS or WebSocket code.
//
// What this wrapper adds:
// - A request body is never sent in the clear. EHBP passes a request without a body through unsealed, so such a
//   request is refused here.
// - Every request the client makes (the attestation fetch, through `fetchAttestation`, and each sealed request,
//   through the transport's `fetch`) goes through the fetch it is given (provider.ts `tinfoilFetch`), so egress
//   attributes all of them to the provider.
// - A failure to establish or keep trust in the enclave reads "Tinfoil enclave verification failed: <reason>", and a
//   plaintext error body, which nothing authenticates, is labelled as Tinfoil's edge speaking.
// - The client is created on first use, and a failed creation is remembered for a short while, so a run of requests
//   does not fetch the attestation document each time.
// - `status()` reports the last verification for the `tinfoil_status` tool.
import type { EnclaveHTTPClient, TinfoilError, Trust, VerificationAttempt } from "tinfoil";

/** The result of a verification as the `tinfoil_status` tool reports it. */
export type Status =
  | { verified: true; measurement: string; release: string; checkedAt: string; repo: string }
  | { verified: false; reason: string };

/** What the client needs from its surroundings. */
export type EnclaveEnv = {
  /** The enclave's origin, `https://<host>`, no trailing slash. */
  origin: string;
  /** The fetch every request goes through (it tags the request with the provider id). */
  fetch: typeof fetch;
  /** The workload the enclave must run; the model router's ({@link TRUST}) when absent. */
  trust?: Trust;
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

/**
 * The workload the enclave must run: Tinfoil's model router, from its repository (v2 collateral) or its config registry
 * project (v3 collateral), whichever the enclave's document carries.
 */
export const TRUST: Trust = {
  kind: "eitherPin",
  repo: "tinfoilsh/confidential-model-router",
  project: "tinfoilsh/confidential-model-router",
};

/**
 * The workload the web-search enclave (`websearch.tinfoil.sh`) must run: Tinfoil's `confidential-websearch` server, pinned
 * to its repository as Tinfoil's MCP web-search guide does (docs.tinfoil.sh/guides/mcp-websearch.md,
 * "Calling from a Tinfoil SDK").
 */
export const WEBSEARCH_TRUST: Trust = { kind: "repoPin", repo: "tinfoilsh/confidential-websearch" };

/** How long a failed creation is remembered, so a run of requests does not fetch the document each time. */
const FAILURE_MS = 15_000;
/** The reason of an enclave that has not been verified yet. */
export const NOT_CHECKED = "not checked";
const ATTESTATION_PATH = "/.well-known/tinfoil-attestation";

/** Loaded on first use: a conversation that never uses Tinfoil does not load it. */
const loadTinfoil = () => import("./tinfoil-client.ts");

function messageOf(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

/** The reason of a client error, without the categories its message starts with (`attestation error: ...`). */
function reasonOf(e: unknown): string {
  return messageOf(e).replace(/^(?:(?:attestation|network|configuration|verification) error: )+/, "");
}

function hex(bytes: Uint8Array): string {
  return Array.from(bytes, b => b.toString(16).padStart(2, "0")).join("");
}

/** Whether `body` is a string or bytes of length zero: EHBP sends such a request unsealed. */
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

/** `attempt` as the status tool reports it. */
function statusOf(attempt: VerificationAttempt): Status {
  if (attempt.error !== undefined) return { verified: false, reason: reasonOf(attempt.error) };
  const report = attempt.report;
  const facts = report.verifiedFacts!;
  const measurement = report.toJSON().verified_facts?.enclave_measurement;
  const { platform, ...registers } = (measurement ?? { platform: "unknown" }) as { platform: string } & Record<string, string | undefined>;
  return {
    verified: true,
    measurement: `${platform}:${Object.values(registers).join(",")}`,
    release: facts.codeTag,
    repo: facts.configRepo,
    checkedAt: report.metadata.verifiedAt.toISOString(),
  };
}

export class Enclave {
  readonly #env: EnclaveEnv;
  readonly #host: string;
  #client: Promise<EnclaveHTTPClient> | undefined;
  #failure: { error: EnclaveError; until: number } | undefined;
  #last: VerificationAttempt | undefined;
  /** The signal of the call now sealing a request: it names the call to egress, so the attestation fetch it may cause is asked about with it. */
  #callSignal: AbortSignal | undefined;

  constructor(env: EnclaveEnv) {
    this.#env = env;
    this.#host = new URL(env.origin).host;
  }

  /** The fetch that seals each request body to the attested key and opens the response. */
  readonly fetch: typeof fetch = (input, init) => this.#sealed(input, init);

  /** The last verification's outcome, without verifying: "not checked" before there has been one. */
  lastStatus(): Status {
    return this.#last === undefined ? { verified: false, reason: NOT_CHECKED } : statusOf(this.#last);
  }

  /** The last verification's outcome, verifying first when there has not been one or it is no longer fresh. */
  async status(): Promise<Status> {
    try {
      await (await this.#ensure()).ensureVerified();
    } catch {
      // `#last` holds the failure.
    }
    return this.#last === undefined ? { verified: false, reason: NOT_CHECKED } : statusOf(this.#last);
  }

  /** The client, created (and the enclave verified) on first use; a failed creation is retried after a while. */
  #ensure(): Promise<EnclaveHTTPClient> {
    if (this.#client !== undefined) return this.#client;
    if (this.#failure !== undefined && Date.now() < this.#failure.until) return Promise.reject(this.#failure.error);
    const created = this.#create().catch((e: unknown) => {
      const error = new EnclaveError(reasonOf(e));
      this.#failure = { error, until: Date.now() + FAILURE_MS };
      this.#client = undefined;
      throw error;
    });
    this.#client = created;
    return created;
  }

  async #create(): Promise<EnclaveHTTPClient> {
    const { EnclaveHTTPClient } = await loadTinfoil();
    const { origin, fetch: send } = this.#env;
    return EnclaveHTTPClient.create(this.#host, this.#env.trust ?? TRUST, {
      transport: { kind: "ehbp", fetch: send },
      fetchAttestation: async (_host, nonce, { signal }) => {
        const named = this.#callSignal === undefined ? signal : signal === undefined ? this.#callSignal : AbortSignal.any([signal, this.#callSignal]);
        const res = await send(`${origin}${ATTESTATION_PATH}?nonce=${hex(nonce)}`, { signal: named });
        if (!res.ok) {
          await res.body?.cancel().catch(() => {});
          throw new Error(`the attestation endpoint answered ${res.status}`);
        }
        return new Uint8Array(await res.arrayBuffer());
      },
      onVerificationAttempt: (_host, attempt) => {
        this.#last = attempt;
      },
    });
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
    this.#callSignal = init?.signal ?? request?.signal;
    const client = await this.#ensure();
    try {
      return await unverifiedErrors(await client.fetch(input, init));
    } catch (e) {
      const { findTinfoilError } = await loadTinfoil();
      const error: TinfoilError | undefined = findTinfoilError(e);
      if (error?.category === "attestation") throw new EnclaveError(reasonOf(error));
      throw e;
    }
  }
}

/** The enclave client of `origin` (running `trust`, the model router by default), with `fetch` for every request. */
export function createEnclave(origin: string, fetchImpl: typeof fetch, trust?: Trust): Enclave {
  return new Enclave({ origin, fetch: fetchImpl, ...(trust !== undefined ? { trust } : {}) });
}
