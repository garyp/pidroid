// The `http` client isomorphic-git runs on (https://isomorphic-git.org/docs/en/http), over the global `fetch`.
//
// The request body is collected into one `Uint8Array` before `fetch` because the runtime's `fetch` takes a whole
// body. The response body is exposed as an async iterable of `Uint8Array` read from the response stream.
//
// Credentials never pass through here. For `https://github.com` the adapter sends the placeholder
// `Basic pidroid-secret:github-token`, which the egress layer swaps for the real credential; for any other origin it
// sends no `authorization` header and drops one isomorphic-git set, so a token cannot leak to a non-GitHub host.

const GITHUB_ORIGIN = "https://github.com";
const GITHUB_AUTHORIZATION = "Basic pidroid-secret:github-token";

export interface GitHttpRequest {
  url: string;
  method?: string;
  headers?: Record<string, string>;
  body?: AsyncIterable<Uint8Array> | Iterable<Uint8Array>;
}

export interface GitHttpResponse {
  url: string;
  method?: string;
  statusCode: number;
  statusMessage: string;
  headers: Record<string, string>;
  body: AsyncIterableIterator<Uint8Array>;
}

async function collect(body: GitHttpRequest["body"]): Promise<Uint8Array | undefined> {
  if (!body) return undefined;
  const parts: Uint8Array[] = [];
  let length = 0;
  for await (const part of body as AsyncIterable<Uint8Array>) {
    parts.push(part);
    length += part.length;
  }
  const out = new Uint8Array(length);
  let offset = 0;
  for (const part of parts) {
    out.set(part, offset);
    offset += part.length;
  }
  return out;
}

async function* readBody(body: ReadableStream<Uint8Array> | null): AsyncGenerator<Uint8Array> {
  if (!body) return;
  const reader = body.getReader();
  let finished = false;
  try {
    for (;;) {
      const { done, value } = await reader.read();
      if (done) {
        finished = true;
        return;
      }
      if (value) yield value;
    }
  } finally {
    // A consumer that stops early must not leave the response stream open.
    if (!finished) await reader.cancel().catch(() => {});
    reader.releaseLock();
  }
}

/** An isomorphic-git `http` client whose requests are cancelled by `signal`. */
export function fetchHttp(signal: AbortSignal): { request(req: GitHttpRequest): Promise<GitHttpResponse> } {
  return {
    async request({ url, method = "GET", headers = {}, body }) {
      signal.throwIfAborted();
      const sent: Record<string, string> = {};
      for (const [name, value] of Object.entries(headers)) {
        if (name.toLowerCase() !== "authorization") sent[name.toLowerCase()] = value;
      }
      if (new URL(url).origin === GITHUB_ORIGIN) sent.authorization = GITHUB_AUTHORIZATION;
      const res = await fetch(url, { method, headers: sent, body: await collect(body), signal });
      const responseHeaders: Record<string, string> = {};
      res.headers.forEach((value, name) => {
        responseHeaders[name.toLowerCase()] = value;
      });
      return {
        url: res.url || url,
        method,
        statusCode: res.status,
        statusMessage: res.statusText,
        headers: responseHeaders,
        body: readBody(res.body),
      };
    },
  };
}
