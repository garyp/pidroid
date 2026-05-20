import { Channel, invoke } from "@tauri-apps/api/core";
import { ensureFreshToken, OAuthRefreshError } from "../oauth/refresh";
import { getStoredOAuthTokenSet } from "../oauth/refresh";

type LlmEvent =
  | { kind: "headers"; status: number; headers: Record<string, string> }
  | { kind: "chunk"; data: number[] }
  | { kind: "end" }
  | { kind: "error"; message: string };

/**
 * Active provider id for OAuth token injection.
 *
 * Set by `setLlmActiveProvider()` (called from App.tsx on startup and on
 * provider change). The worker reads this to decide whether to inject an
 * OAuth token into the request headers.
 */
let activeProviderId: string | null = null;

/**
 * Track the active provider so the OAuth token injection path knows which
 * Stronghold key to look up.
 *
 * Called from App.tsx alongside `invoke("llm_set_active_provider", ...)`.
 */
export function setLlmActiveProvider(providerId: string | null): void {
  activeProviderId = providerId;
}

export async function llmFetch(
  url: string,
  init: RequestInit = {},
): Promise<Response> {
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
  // This check is generic — the provider id is the only thing that varies.
  // No Google-specific code here; `ensureFreshToken` consults the registry.
  //
  // Failure contract: if the refresh token is revoked (OAuthRefreshError),
  // we rethrow immediately — do NOT fall back to an API key. The user
  // explicitly chose OAuth and must be told to sign in again.
  if (activeProviderId) {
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
      url,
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
