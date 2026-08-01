import { Channel, invoke } from "@tauri-apps/api/core";
import { ensureFreshToken, OAuthRefreshError } from "../oauth/refresh";
import { getStoredOAuthTokenSet } from "../oauth/refresh";

type LlmEvent =
  | { kind: "headers"; status: number; headers: Record<string, string> }
  | { kind: "chunk"; data: number[] }
  | { kind: "end" }
  | { kind: "error"; message: string };

/**
 * Active provider id for the legacy OAuth-token bearer shim.
 *
 * This shim exists for providers whose token lives in the old
 * `oauth.<providerId>.*` Stronghold keys (see `credentialKeysForProvider` in
 * `../oauth/types.ts`) — today, only Google. It is set by
 * `setLlmActiveProvider()`, called from the `set_model` / `set_active_provider`
 * Pi RPC handlers in `pi-rpc-server.ts` (not directly from App.tsx — App.tsx's
 * `invoke("llm_set_active_provider", ...)` is the *separate* Rust URL-gate,
 * see below).
 *
 * Anthropic is deliberately excluded from this shim (see the `!== "anthropic"`
 * check in `llmFetch` below): Anthropic OAuth is not in the `oauth.*` registry
 * (`OAUTH_PROVIDERS` in `../oauth/registry.ts` only has `google`) and its
 * credential lives in the separate `CredentialStore` (Stronghold key
 * `auth-storage/json-blob`, see `stronghold-auth-storage.ts`), resolved via
 * `ModelRuntime.getAuth("anthropic")`. The built-in Anthropic SDK turns that
 * into an `Authorization: Bearer sk-ant-oat…` header itself before the
 * request reaches `llmFetch` — this shim must let that header pass through
 * unmodified rather than overwrite it (or attempt a lookup against a store
 * that was never written for Anthropic in the first place).
 */
let activeProviderId: string | null = null;

/**
 * Track the active provider so the legacy OAuth token injection path (Google
 * only — see the doc comment above) knows which Stronghold key to look up.
 */
export function setLlmActiveProvider(providerId: string | null): void {
  activeProviderId = providerId;
}

/**
 * pi-coding-agent's `ModelRuntime` refreshes model-catalog metadata (new
 * models, pricing, context windows) for every configured provider via an
 * unauthenticated GET to this host — see `withRemoteCatalog` in
 * `@earendil-works/pi-coding-agent`. That request reaches this same
 * `globalThis.fetch` shim (it's ordinary library code, not something PiDroid
 * calls directly), but it isn't an LLM inference call: it's not scoped to
 * `activeProviderId`, carries no credential, and always has this exact
 * shape. Routing it to the dedicated `model_catalog_fetch` Rust command
 * (rather than `llm_request`, which is gated per active provider) means
 * Rust builds the URL itself from a provider id — no caller-supplied URL,
 * method, or headers ever reach it, so there's no allowlist to maintain and,
 * in particular, no way for the OAuth-bearer injection below to attach a
 * token meant for a different provider. See
 * `docs/architecture/security.md`'s "Model Catalog Fetch" section.
 */
const MODEL_CATALOG_HOST = "pi.dev";
const MODEL_CATALOG_PATH_PREFIX = "/api/models/providers/";

async function modelCatalogFetch(url: URL): Promise<Response> {
  const providerId = decodeURIComponent(url.pathname.slice(MODEL_CATALOG_PATH_PREFIX.length));
  const result = await invoke<{ status: number; body: string }>("model_catalog_fetch", {
    providerId,
  });
  return new Response(result.body, {
    status: result.status,
    headers: { "content-type": "application/json" },
  });
}

export async function llmFetch(
  url: string | URL,
  init: RequestInit = {},
): Promise<Response> {
  const urlStr = url.toString();
  const parsedUrl = new URL(urlStr);
  if (parsedUrl.host === MODEL_CATALOG_HOST && parsedUrl.pathname.startsWith(MODEL_CATALOG_PATH_PREFIX)) {
    return modelCatalogFetch(parsedUrl);
  }

  const headers: Record<string, string> = {};
  if (init.headers) {
    if (init.headers instanceof Headers) {
      init.headers.forEach((v, k) => { headers[k] = v; });
    } else if (Array.isArray(init.headers)) {
      for (const [k, v] of init.headers) headers[k] = v;
    } else {
      Object.assign(headers, init.headers as Record<string, string>);
    }
  }

  // G2 + G3: If the active provider has an OAuth token stored, inject it as
  // `Authorization: Bearer <token>`, refreshing the token first if it is
  // within 60 seconds of expiry or already expired.
  //
  // This check is generic — the provider id is the only thing that varies —
  // except for Anthropic, which is explicitly excluded. Anthropic's bearer
  // now comes from `ModelRuntime.getAuth` (the built-in Anthropic SDK sets
  // `Authorization` itself); this shim must not touch it. See the doc comment
  // on `activeProviderId` above for the full mapping. `ensureFreshToken`
  // consults the (Google-only) registry for every other provider.
  //
  // Failure contract: if the refresh token is revoked (OAuthRefreshError),
  // we rethrow immediately — do NOT fall back to an API key. The user
  // explicitly chose OAuth and must be told to sign in again.
  if (activeProviderId && activeProviderId !== "anthropic") {
    const tokenSet = await getStoredOAuthTokenSet(activeProviderId);
    if (tokenSet) {
      // Provider has an OAuth token — use it instead of the API key path.
      try {
        const freshToken = await ensureFreshToken(activeProviderId);
        // Inject (or override) the Authorization header with the OAuth token.
        headers["authorization"] = `Bearer ${freshToken}`;
      } catch (err) {
        if (err instanceof OAuthRefreshError) {
          // Refresh token revoked — fail clearly, do not silently fall back.
          throw new Error(
            `OAuth sign-in required: ${err.message} Please go to Settings and sign in again.`,
          );
        }
        throw err;
      }
    }
  }

  let resolveResponse: (resp: Response) => void;
  let rejectResponse: (err: Error) => void;
  const responsePromise = new Promise<Response>((res, rej) => {
    resolveResponse = res;
    rejectResponse = rej;
  });

  let streamController: ReadableStreamDefaultController<Uint8Array> | null = null;
  const body = new ReadableStream<Uint8Array>({
    start(controller) {
      streamController = controller;
    },
  });

  let headersSeen = false;
  const channel = new Channel<LlmEvent>();
  channel.onmessage = (event) => {
    switch (event.kind) {
      case "headers": {
        const h = new Headers(event.headers);
        const resp = new Response(body, { status: event.status, headers: h });
        headersSeen = true;
        resolveResponse(resp);
        break;
      }
      case "chunk":
        if (streamController) streamController.enqueue(Uint8Array.from(event.data));
        break;
      case "end":
        if (streamController) streamController.close();
        break;
      case "error":
        if (!headersSeen) rejectResponse(new Error(event.message));
        else if (streamController) streamController.error(new Error(event.message));
        break;
    }
  };

  // Fire and forget: invoke resolves only after the upstream body ends.
  // Errors surface via the channel; we still await it for cleanup.
  invoke("llm_request", {
    req: {
      url: urlStr,
      method: init.method ?? "GET",
      headers,
      body: typeof init.body === "string" ? init.body : init.body ? String(init.body) : undefined,
    },
    onEvent: channel,
  }).catch((err) => {
    if (!headersSeen) rejectResponse(err instanceof Error ? err : new Error(String(err)));
    else if (streamController) streamController.error(err instanceof Error ? err : new Error(String(err)));
  });

  return responsePromise;
}
