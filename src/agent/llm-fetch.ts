import { Channel, invoke } from "@tauri-apps/api/core";

type LlmEvent =
  | { kind: "headers"; status: number; headers: Record<string, string> }
  | { kind: "chunk"; data: number[] }
  | { kind: "end" }
  | { kind: "error"; message: string };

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
