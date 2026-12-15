// The NEAR AI gateway client: verifies the model deployment behind a model id, and encrypts every chat request to the
// key that verification attests (end-to-end encryption, protocol v4).
//
// Upstream: `@nearai/inference-sdk` 0.4.0 (docs.near.ai, "JavaScript SDK" and "E2EE Chat Completions"):
// - `AttestationClient.fetchModelAttestations` asks for a model's reports with a fresh nonce;
// - `verifyModelAttestation` checks a report: the Intel TDX quote against Intel's collateral, the GPU evidence against
//   NVIDIA's attestation service, and that the quote's report data binds the nonce and the model's signing key;
// - `prepareE2eeV4Request` encrypts the whole request body to that key (`X-Encryption-Version: 4`, `X-Model-Pub-Key`,
//   `X-Client-Pub-Key`) and its `decryptResponse` opens `encrypted_response` or each `encrypted_event`, requires the
//   authenticated `encrypted_end` before a stream ends, and refuses any plaintext payload field;
// - `fetchCompletionSignature` and `verifyModelResponse` check the signature the model key made over the exact request
//   and response bytes.
// The provider uses these helpers and not the SDK's `InferenceClient`, which would bring its own OpenAI client.
//
// The rules this file keeps:
// - A request is never sent in the clear: only a chat completions request to the gateway's origin is accepted, and it
//   is encrypted to a verified key, or it fails with "NEAR AI model verification failed: <reason>" and nothing is sent.
// - A verified key is kept per model for the runtime's life (or until the gateway says the key is stale). A failed
//   verification is remembered briefly, so a run of requests does not fetch the reports each time.
// - A reply counts only when it decrypts, a stream ends with `encrypted_end`, and the signature the gateway holds for the
//   completion verifies against the key: otherwise "NEAR AI reply could not be verified: <reason>". A stream's final
//   `[DONE]` is held back until the signature has been checked, so a reply that fails ends in an error, not a success.
// - The TLS connection to the gateway is not bound to the attestation: Rust ends TLS, so the peer certificate is not
//   visible here. The encryption keeps the content from the gateway; the status tool says so.
//
// Every request goes through the tagged fetch it is given (`pidroid:model`'s `providerFetch`). The SDK's own requests to
// NVIDIA and Intel are tagged the same way by the build (fetch.ts).
import type * as Sdk from "@nearai/inference-sdk";

/** The origin of NEAR AI Cloud's API. */
export const NEAR_AI_ORIGIN = "https://cloud-api.near.ai";
/** Intel's collateral service and NVIDIA's attestation endpoints, passed explicitly: the SDK's defaults differ by platform. */
const INTEL_PCCS_URL = "https://api.trustedservices.intel.com";
const NVIDIA_NRAS_URL = "https://nras.attestation.nvidia.com/v3/attest/gpu";
const NVIDIA_JWKS_URL = "https://nras.attestation.nvidia.com/.well-known/jwks.json";
/** The only endpoint the provider uses. */
const CHAT_PATH = "/v1/chat/completions";

export const VERIFICATION_PREFIX = "NEAR AI model verification failed: ";
export const REPLY_PREFIX = "NEAR AI reply could not be verified: ";

/**
 * A failure to verify a model deployment. The message is `NEAR AI model verification failed: <reason>`. It has no
 * `cause`: pi-ai shows the deepest cause of a failed request in place of the message, and the reason is what the user
 * should read.
 */
export class ModelVerificationError extends Error {
  readonly reason: string;
  constructor(reason: string) {
    super(`${VERIFICATION_PREFIX}${reason}`);
    this.name = "ModelVerificationError";
    this.reason = reason;
  }
}

/** A reply that did not decrypt, did not end properly, or whose signature did not verify. Same shape as above. */
export class ReplyVerificationError extends Error {
  readonly reason: string;
  constructor(reason: string) {
    super(`${REPLY_PREFIX}${reason}`);
    this.name = "ReplyVerificationError";
    this.reason = reason;
  }
}

/** What a passed verification established. */
export type VerifiedModel = {
  model: string;
  /** The model's Ed25519 public key (hex): requests are encrypted to it and replies are signed by it. */
  key: string;
  /** Intel's TCB status of the model's platform. */
  tcbStatus: string;
  /** Intel security advisories that apply to the platform at that TCB status. */
  advisoryIds: string[];
  /** The deployment's image measurements, when the report carries them. */
  osImageHash?: string;
  composeHash?: string;
  /** When it was checked (ISO) and how long the check took (ms). */
  checkedAt: string;
  elapsedMs: number;
  /** The SDK's result, which `verifyModelResponse` needs to match a signature to this deployment. */
  attestation: Sdk.VerifiedModelAttestation;
};

/** What the client needs from its surroundings; tests replace the clock and the report source. */
export type GatewayEnv = {
  /** The gateway's origin, no trailing slash. */
  origin: string;
  /** The fetch every request goes through (it tags the request with the provider id). */
  fetch: typeof fetch;
  now: () => Date;
  /** Fetches a model's report candidates with a fresh nonce; the SDK's client by default. */
  fetchReports?: (client: Sdk.AttestationClient, model: string) => Promise<Sdk.FetchedModelAttestations>;
  /** Verifies one report; the SDK's check with both verifiers by default. */
  verifyReport?: (sdk: typeof Sdk, report: Sdk.ModelAttestation, binding: Sdk.ModelClientBinding) => Promise<Sdk.VerifiedModelAttestation>;
};

/** The SDK is loaded on first use: a conversation that never uses NEAR AI does not load it. */
const loadSdk = () => import("@nearai/inference-sdk");

/** How long a failed verification is remembered, so a run of requests does not fetch the reports each time. */
const FAILURE_MS = 15_000;
/** Tries to fetch a completion's signature: the gateway may take a moment to store it. */
const SIGNATURE_ATTEMPTS = 4;
const SIGNATURE_RETRY_MS = 500;

function messageOf(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

/** `e` as one line for the user: the SDK's message with its code, or the plain message. */
function reasonOf(sdk: typeof Sdk, e: unknown): string {
  if (sdk.isVerificationError(e) || sdk.isApiError(e)) {
    const failure = (e as { failure: { code: string; details?: Record<string, unknown> } }).failure;
    const detail = failure.details === undefined ? "" : ` ${JSON.stringify(failure.details)}`;
    const cause = (e as { cause?: unknown }).cause;
    return `${failure.code}${detail}${cause instanceof Error ? `: ${cause.message}` : ""}`;
  }
  return messageOf(e);
}

const sleep = (ms: number) => new Promise<void>(resolve => setTimeout(resolve, ms));

/** The only Intel TCB status a model's platform may report; any other status fails verification. */
const ACCEPTED_TCB_STATUS = "UpToDate";

/** How long a verified model key is trusted before the model is verified again (the SDK's own default lifetime). */
export const KEY_TTL_MS = 60 * 60 * 1000;

/** The default report check: both verifiers named, so the SDK never falls back to NEAR's proxy. */
export async function verifyWithBoth(sdk: typeof Sdk, report: Sdk.ModelAttestation, binding: Sdk.ModelClientBinding) {
  return sdk.verifyModelAttestation({
    attestation: report,
    clientBinding: binding,
    policy: { gpuEvidence: "required", acceptedTcbStatuses: [ACCEPTED_TCB_STATUS] },
    verifiers: {
      tdxQuote: sdk.createTdxQuoteVerifier({ pccsUrl: INTEL_PCCS_URL }),
      gpuEvidence: sdk.createGpuEvidenceVerifier({ nrasUrl: NVIDIA_NRAS_URL, jwksUrl: NVIDIA_JWKS_URL }),
    },
  });
}

/** The pieces of one request that the reply check needs. */
type Exchange = { model: string; stream: boolean; authorization: string | null };

export class Gateway {
  readonly #env: GatewayEnv;
  readonly #verified = new Map<string, VerifiedModel>();
  readonly #pending = new Map<string, Promise<VerifiedModel>>();
  readonly #failures = new Map<string, { error: ModelVerificationError; until: number }>();
  #last: VerifiedModel | ModelVerificationError | undefined;

  constructor(env: GatewayEnv) {
    this.#env = env;
  }

  /** The fetch that encrypts each chat request to the verified key and opens the reply. */
  readonly fetch: typeof fetch = (input, init) => this.#send(input, init);

  /** The models verified so far, and the last failure when the latest verification failed. */
  snapshot(): { models: VerifiedModel[]; failure?: string } {
    const failure = this.#last instanceof ModelVerificationError ? this.#last.reason : undefined;
    return { models: [...this.#verified.values()], ...(failure === undefined ? {} : { failure }) };
  }

  /** The verified deployment of `model`, verifying first when it has not been (or the last attempt failed long enough ago). */
  async verified(model: string): Promise<VerifiedModel> {
    const kept = this.#verified.get(model);
    if (kept !== undefined) {
      if (this.#env.now().getTime() - Date.parse(kept.checkedAt) < KEY_TTL_MS) return kept;
      this.#verified.delete(model);
    }
    const failed = this.#failures.get(model);
    if (failed !== undefined) {
      if (this.#env.now().getTime() < failed.until) throw failed.error;
      this.#failures.delete(model);
    }
    let pending = this.#pending.get(model);
    if (pending === undefined) {
      pending = this.#verify(model).finally(() => this.#pending.delete(model));
      this.#pending.set(model, pending);
    }
    return pending;
  }

  /** One verification: the reports with a fresh nonce, then the first candidate that carries an Ed25519 key and verifies. */
  async #verify(model: string): Promise<VerifiedModel> {
    const started = this.#env.now();
    try {
      const sdk = await loadSdk();
      const client = new sdk.AttestationClient({ baseUrl: `${this.#env.origin}/v1`, fetch: this.#env.fetch });
      let fetched: Sdk.FetchedModelAttestations;
      try {
        fetched = await (this.#env.fetchReports ?? ((c, m) => c.fetchModelAttestations({ model: m, signingAlgo: "ed25519" })))(client, model);
      } catch (e) {
        throw new ModelVerificationError(`the attestation reports could not be fetched: ${reasonOf(sdk, e)}`);
      }
      const candidates = fetched.attestations.filter(a => a.signer.signingAlgo === "ed25519" && a.signingPublicKey !== undefined);
      if (candidates.length === 0) throw new ModelVerificationError("the model's attestation carries no Ed25519 model key");
      let firstFailure: string | undefined;
      for (const report of candidates) {
        try {
          const result = await (this.#env.verifyReport ?? verifyWithBoth)(sdk, report, fetched.clientBinding);
          if (result.signer.signingAlgo !== "ed25519" || result.signingPublicKey === undefined) {
            throw new ModelVerificationError("the verified attestation carries no Ed25519 model key");
          }
          if (result.tcbStatus !== ACCEPTED_TCB_STATUS) {
            throw new ModelVerificationError(`the platform's Intel TCB status is ${result.tcbStatus}, not ${ACCEPTED_TCB_STATUS}`);
          }
          const checked = this.#env.now();
          const verified: VerifiedModel = {
            model,
            key: result.signingPublicKey,
            tcbStatus: result.tcbStatus,
            advisoryIds: [...result.advisoryIds],
            ...(result.deployment.runtimeMeasurements.osImageHash === undefined ? {} : { osImageHash: result.deployment.runtimeMeasurements.osImageHash }),
            ...(result.deployment.runtimeMeasurements.composeHash === undefined ? {} : { composeHash: result.deployment.runtimeMeasurements.composeHash }),
            checkedAt: checked.toISOString(),
            elapsedMs: checked.getTime() - started.getTime(),
            attestation: result,
          };
          this.#verified.set(model, verified);
          this.#failures.delete(model);
          this.#last = verified;
          return verified;
        } catch (e) {
          firstFailure ??= e instanceof ModelVerificationError ? e.reason : reasonOf(sdk, e);
        }
      }
      throw new ModelVerificationError(firstFailure ?? "no report verified");
    } catch (e) {
      const error = e instanceof ModelVerificationError ? e : new ModelVerificationError(messageOf(e));
      this.#last = error;
      this.#failures.set(model, { error, until: this.#env.now().getTime() + FAILURE_MS });
      throw error;
    }
  }

  async #send(input: Parameters<typeof fetch>[0], init?: RequestInit): Promise<Response> {
    const request = new Request(input, init);
    const url = new URL(request.url);
    if (request.method !== "POST" || url.origin !== this.#env.origin || url.pathname !== CHAT_PATH) {
      throw new ModelVerificationError(`refusing to send ${request.method} ${url.origin}${url.pathname}, which cannot be encrypted`);
    }
    let body: { model?: unknown; stream?: unknown };
    try {
      body = JSON.parse(await request.clone().text());
    } catch {
      throw new ModelVerificationError("refusing to send a request whose body is not JSON");
    }
    if (typeof body.model !== "string" || body.model === "") throw new ModelVerificationError("refusing to send a request without a model");
    const exchange: Exchange = { model: body.model, stream: body.stream === true, authorization: request.headers.get("authorization") };
    const verified = await this.verified(exchange.model);
    const sdk = await loadSdk();
    const prepared = await sdk.prepareE2eeV4Request({
      request,
      modelKey: { signingAlgo: "ed25519", publicKey: verified.key },
      endpointPath: CHAT_PATH,
    });
    const requestBytes = new Uint8Array(await prepared.request.clone().arrayBuffer());
    const response = await this.#env.fetch(prepared.request);
    if (!response.ok) {
      // The gateway names a key that is no longer current: verify again on the next request.
      if (response.status === 409 && this.#verified.get(exchange.model) === verified) this.#verified.delete(exchange.model);
      return response;
    }
    return this.#open({ sdk, verified, exchange, prepared, requestBytes, response });
  }

  /** Decrypts a successful reply and checks its signature; a stream's `[DONE]` waits for the check. */
  async #open(r: {
    sdk: typeof Sdk;
    verified: VerifiedModel;
    exchange: Exchange;
    prepared: Awaited<ReturnType<typeof Sdk.prepareE2eeV4Request>>;
    requestBytes: Uint8Array;
    response: Response;
  }): Promise<Response> {
    const { sdk, response } = r;
    const wrap = (e: unknown): unknown => (sdk.isVerificationError(e) || sdk.isApiError(e) ? new ReplyVerificationError(reasonOf(sdk, e)) : e);
    const check = (id: string | undefined, wire: Uint8Array) => this.#checkSignature(r, id, wire);

    if (!r.exchange.stream) {
      const wire = new Uint8Array(await response.arrayBuffer());
      let decrypted: Response;
      try {
        decrypted = await r.prepared.decryptResponse(new Response(wire, { status: response.status, headers: response.headers }));
      } catch (e) {
        throw wrap(e);
      }
      const id = (JSON.parse(await decrypted.clone().text()) as { id?: unknown }).id;
      await check(typeof id === "string" ? id : undefined, wire);
      return decrypted;
    }

    // Streaming: the wire bytes are kept as they pass (the signature covers them), the SDK's transform decrypts and
    // authenticates them, and this stream relays the decrypted events.
    const chunks: Uint8Array[] = [];
    const wireTap = response.body!.pipeThrough(
      new TransformStream<Uint8Array, Uint8Array>({
        transform(chunk, controller) {
          chunks.push(chunk.slice());
          controller.enqueue(chunk);
        },
      }),
    );
    let decrypted: Response;
    try {
      decrypted = await r.prepared.decryptResponse(new Response(wireTap, { status: response.status, headers: response.headers }));
    } catch (e) {
      throw wrap(e);
    }
    const reader = decrypted.body!.getReader();
    const text = new TextDecoder();
    const done = "data: [DONE]\n\n";
    let id: string | undefined;
    const body = new ReadableStream<Uint8Array>({
      async pull(controller) {
        try {
          const { done: finished, value } = await reader.read();
          if (finished) {
            controller.close();
            return;
          }
          const record = text.decode(value, { stream: true });
          if (record === done) {
            // The SDK sends it only after `encrypted_end` authenticated; the signature is the remaining check.
            let wire = 0;
            for (const c of chunks) wire += c.length;
            const all = new Uint8Array(wire);
            let at = 0;
            for (const c of chunks) {
              all.set(c, at);
              at += c.length;
            }
            await check(id, all);
          } else if (id === undefined) {
            id = idOf(record);
          }
          controller.enqueue(value);
        } catch (e) {
          controller.error(wrap(e));
        }
      },
      cancel: reason => reader.cancel(reason),
    });
    return new Response(body, { status: response.status, headers: decrypted.headers });
  }

  /** Fetches the completion's signature and verifies it against the exact request and reply bytes and the attested key. */
  async #checkSignature(
    r: { sdk: typeof Sdk; verified: VerifiedModel; exchange: Exchange; requestBytes: Uint8Array },
    id: string | undefined,
    wire: Uint8Array,
  ): Promise<void> {
    const { sdk } = r;
    if (id === undefined) throw new ReplyVerificationError("the reply carries no completion id");
    const headers: Record<string, string> = r.exchange.authorization === null ? {} : { authorization: r.exchange.authorization };
    const client = new sdk.AttestationClient({ baseUrl: `${this.#env.origin}/v1`, fetch: this.#env.fetch, headers });
    try {
      let signature: Sdk.CompletionSignature | undefined;
      for (let attempt = 1; signature === undefined; attempt++) {
        try {
          signature = await client.fetchCompletionSignature({ completionId: id, signingAlgo: "ed25519" });
        } catch (e) {
          const unavailable = sdk.isApiError(e) && ["api.completion_signature_unavailable", "api.completion_not_found"].includes((e as { failure: { code: string } }).failure.code);
          if (!unavailable || attempt >= SIGNATURE_ATTEMPTS) throw e;
          await sleep(SIGNATURE_RETRY_MS * attempt);
        }
      }
      if (signature.kind !== "provider_tee") throw new ReplyVerificationError(`the signature is not the model's (kind ${signature.kind})`);
      sdk.verifyModelResponse({ requestBody: r.requestBytes, responseBody: wire, signature, attestation: r.verified.attestation });
    } catch (e) {
      throw e instanceof ReplyVerificationError ? e : new ReplyVerificationError(reasonOf(sdk, e));
    }
  }
}

/** The `id` of the JSON in an SSE record (`data: {...}`), if it has one. */
function idOf(record: string): string | undefined {
  const data = record
    .split("\n")
    .filter(line => line.startsWith("data:"))
    .map(line => line.slice(5).replace(/^ /, ""))
    .join("\n");
  try {
    const id = (JSON.parse(data) as { id?: unknown }).id;
    return typeof id === "string" && id !== "" ? id : undefined;
  } catch {
    return undefined;
  }
}

/** The gateway client of `origin` with the real clock and report source, and `fetch` for every request. */
export function createGateway(origin: string, fetchImpl: typeof fetch, overrides: Partial<GatewayEnv> = {}): Gateway {
  return new Gateway({ origin, fetch: fetchImpl, now: () => new Date(), ...overrides });
}
