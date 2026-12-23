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
// - A failure to establish or keep trust in the enclave reads "Tinfoil enclave verification failed: <reason>", a first
//   check that could not be made (the attestation fetch failed) reads "Could not check the Tinfoil enclave: <reason>",
//   and a plaintext error body, which nothing authenticates, is labelled as Tinfoil's edge speaking.
// - The client is created on first use, and a failed creation is remembered for a short while, so a run of requests
//   does not fetch the attestation document each time.
// - `status()` reports the verification requests are bound to for the `tinfoil_status` tool.
import type { EnclaveHTTPClient, TinfoilError, Trust, VerificationAttempt, VerificationReport } from "tinfoil";

/**
 * The result of a verification as the `tinfoil_status` tool reports it. `repo` and `release` name the workload: a GitHub
 * repository and tag, or a config registry project and version. `freshUntil` is when the verification stops counting,
 * `encryption` the key exchange requests are sealed with, and `steps` each verification layer's outcome.
 */
export type Status =
  | { verified: true; measurement: string; release: string; checkedAt: string; repo: string; freshUntil: string; encryption: string; steps: string }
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
/** The prefix of a first check that could not be made, which says nothing about the enclave. */
export const UNCHECKED_PREFIX = "Could not check the Tinfoil enclave: ";

/**
 * A failure to establish or keep trust in the enclave. Its message is `Tinfoil enclave verification failed: <reason>`, or
 * starts with {@link UNCHECKED_PREFIX} when the check could not be made.
 * It has no `cause`: pi-ai shows the deepest cause of a failed request in place of the message, and the reason is
 * what the user should read.
 */
export class EnclaveError extends Error {
  readonly reason: string;
  constructor(reason: string, prefix = FAILURE_PREFIX) {
    super(`${prefix}${reason}`);
    this.name = "EnclaveError";
    this.reason = reason;
  }
}

/**
 * The workload the enclave must run: Tinfoil's model router, from its repository or its config registry project, whichever
 * the enclave's document carries. Upstream's own router pin (tinfoil 2.1.0 `dist/internal/router.js`).
 */
export const TRUST: Trust = {
  kind: "eitherPin",
  repo: "tinfoilsh/confidential-model-router",
  project: "tinfoilsh/confidential-model-router",
};

/**
 * The workload the web-search enclave (`websearch.tinfoil.sh`) must run: Tinfoil's `confidential-websearch` server. Its
 * repository is the one Tinfoil's MCP web-search guide pins (docs.tinfoil.sh/guides/mcp-websearch.md, "Calling from a
 * Tinfoil SDK"). Upstream will drop repository collateral (tinfoil-js MIGRATION.md, "Deprecated in 2.x"), and an enclave
 * run from the registry refuses a repository pin, so the registry project of the same name is accepted too, as
 * docs.tinfoil.sh/containers/move-to-registry.md advises clients. Tinfoil owns the `tinfoilsh` name in both.
 */
export const WEBSEARCH_TRUST: Trust = {
  kind: "eitherPin",
  repo: "tinfoilsh/confidential-websearch",
  project: "tinfoilsh/confidential-websearch",
};

/** How long a failed creation is remembered, so a run of requests does not fetch the document each time. */
const FAILURE_MS = 15_000;
/** The reason of an enclave that has not been verified yet. */
export const NOT_CHECKED = "not checked";
/** The reason of an enclave whose last verification is no longer fresh: the next request verifies it again. */
export const EXPIRED = "the last check has expired";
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

/**
 * The workload of `facts`. For a config registry release `configRepo` and `codeTag` name the CVM image it runs on, and
 * `config.name` (`<org>/<project>@<version>`) the release itself.
 */
function workloadOf(facts: NonNullable<VerificationReport["verifiedFacts"]>): { repo: string; release: string } {
  if (facts.config === undefined) return { repo: facts.configRepo, release: facts.codeTag };
  const { name, digest } = facts.config;
  const at = name.indexOf("@");
  return at < 0 ? { repo: name, release: `sha256:${digest}` } : { repo: name.slice(0, at), release: name.slice(at + 1) };
}

/** `report`, of a verification that passed, as the status tool reports it. */
function statusOf(report: VerificationReport): Status {
  const facts = report.verifiedFacts!;
  const measurement = report.toJSON().verified_facts?.enclave_measurement;
  const { platform, ...registers } = (measurement ?? { platform: "unknown" }) as { platform: string } & Record<string, string | undefined>;
  return {
    verified: true,
    measurement: `${platform}:${Object.values(registers).join(",")}`,
    ...workloadOf(facts),
    checkedAt: report.metadata.verifiedAt.toISOString(),
    freshUntil: facts.freshnessExpiresAt?.toISOString() ?? "",
    // The transport seals to the post-quantum key when there is one. An X25519 key is 32 bytes.
    encryption: (facts.hpkePQPublicKey ?? facts.hpkePublicKey)?.length === 64 ? "X25519" : "MLKEM768-X25519 (post-quantum)",
    steps: report.steps.map(s => `${s.layer} ${s.status.replace("_", " ")}`).join(", "),
  };
}

export class Enclave {
  readonly #env: EnclaveEnv;
  readonly #host: string;
  #client: Promise<EnclaveHTTPClient> | undefined;
  /** The client once its creation succeeded. */
  #created: EnclaveHTTPClient | undefined;
  #failure: { error: EnclaveError; until: number } | undefined;
  #last: VerificationAttempt | undefined;
  /**
   * The signal of the call whose verification is running: it names the call to egress, which asks about the attestation
   * fetch with it. Verifications run one at a time (`#verified`), so each is named after its own call.
   */
  #callSignal: AbortSignal | undefined;
  /** The verification now running or last queued; the next one starts when it settles. */
  #turn: Promise<unknown> = Promise.resolve();

  constructor(env: EnclaveEnv) {
    this.#env = env;
    this.#host = new URL(env.origin).host;
  }

  /** The fetch that seals each request body to the attested key and opens the response. */
  readonly fetch: typeof fetch = (input, init) => this.#sealed(input, init);

  /**
   * The verification requests are bound to now, without verifying; without one, why the last attempt failed, "not checked"
   * before there has been one, or {@link EXPIRED}.
   */
  lastStatus(): Status {
    const current = this.#created?.currentVerification();
    if (current !== undefined) return statusOf(current);
    if (this.#last === undefined) return { verified: false, reason: NOT_CHECKED };
    return { verified: false, reason: this.#last.error !== undefined ? reasonOf(this.#last.error) : EXPIRED };
  }

  /**
   * As {@link lastStatus}, verifying first when there has been no verification or it is no longer fresh. `signal` is the
   * calling tool's: it names the call to egress, which asks about the attestation fetch of a tool origin.
   */
  async status(signal?: AbortSignal): Promise<Status> {
    let failure: string | undefined;
    try {
      await this.#verified(signal);
    } catch (e) {
      // `#last` holds a verification's failure; a client that could not even be created (the user refused the attestation
      // fetch, the call was cancelled) left none, so its own message is the reason.
      failure = messageOf(e);
    }
    const status = this.lastStatus();
    return !status.verified && status.reason === NOT_CHECKED && failure !== undefined ? { verified: false, reason: failure } : status;
  }

  /**
   * The client, verified now (created and verified on first use, verified again once the verification expired), after
   * every verification queued before it. The verification runs under `signal`, the calling tool's, so an attestation
   * fetch is named after the call that needs it and ends with it, whatever other calls are doing.
   */
  #verified(signal: AbortSignal | undefined): Promise<EnclaveHTTPClient> {
    const run = async (): Promise<EnclaveHTTPClient> => {
      signal?.throwIfAborted();
      this.#callSignal = signal;
      try {
        const client = await this.#ensure();
        await client.ensureVerified();
        return client;
      } finally {
        if (this.#callSignal === signal) this.#callSignal = undefined;
      }
    };
    const next = this.#turn.then(run);
    this.#turn = next.catch(() => undefined);
    return signal === undefined ? next : leaveOnAbort(next, signal);
  }

  /** The client, created (and the enclave verified) on first use; a failed creation is retried after a while. */
  #ensure(): Promise<EnclaveHTTPClient> {
    if (this.#client !== undefined) return this.#client;
    if (this.#failure !== undefined && Date.now() < this.#failure.until) return Promise.reject(this.#failure.error);
    const created = this.#create().catch(async (e: unknown) => {
      const { findTinfoilError } = await loadTinfoil();
      const network = findTinfoilError(e)?.category === "network";
      const error = new EnclaveError(reasonOf(e), network ? UNCHECKED_PREFIX : FAILURE_PREFIX);
      // A call that was cancelled says nothing about the enclave: the next call tries again at once.
      if (this.#callSignal?.aborted !== true) this.#failure = { error, until: Date.now() + FAILURE_MS };
      this.#client = undefined;
      throw error;
    });
    this.#client = created;
    return created;
  }

  async #create(): Promise<EnclaveHTTPClient> {
    const { EnclaveHTTPClient } = await loadTinfoil();
    const { origin, fetch: send } = this.#env;
    this.#created = await EnclaveHTTPClient.create(this.#host, this.#env.trust ?? TRUST, {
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
    return this.#created;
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
    const signal = init?.signal ?? request?.signal ?? undefined;
    try {
      const client = await this.#verified(signal);
      // A verification the request itself causes (the key was rejected, or the check expired since) is named after this
      // call too, when no other call's name is set. Two requests that both cause one at once name only the first.
      const free = this.#callSignal === undefined;
      if (free) this.#callSignal = signal;
      try {
        return await unverifiedErrors(await client.fetch(input, init));
      } finally {
        if (free && this.#callSignal === signal) this.#callSignal = undefined;
      }
    } catch (e) {
      const { findTinfoilError } = await loadTinfoil();
      const error: TinfoilError | undefined = findTinfoilError(e);
      if (error?.category === "attestation") throw new EnclaveError(reasonOf(error));
      throw e;
    }
  }
}

/** `promise`, or a rejection with the reason as soon as `signal` aborts, so a call waiting its turn can leave. */
function leaveOnAbort<T>(promise: Promise<T>, signal: AbortSignal): Promise<T> {
  if (signal.aborted) return Promise.reject(signal.reason);
  return new Promise<T>((resolve, reject) => {
    const onAbort = () => reject(signal.reason);
    signal.addEventListener("abort", onAbort, { once: true });
    promise.then(resolve, reject).finally(() => signal.removeEventListener("abort", onAbort));
  });
}

/** The enclave client of `origin` (running `trust`, the model router by default), with `fetch` for every request. */
export function createEnclave(origin: string, fetchImpl: typeof fetch, trust?: Trust): Enclave {
  return new Enclave({ origin, fetch: fetchImpl, ...(trust !== undefined ? { trust } : {}) });
}
