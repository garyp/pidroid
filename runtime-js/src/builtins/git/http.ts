// The `http` client isomorphic-git runs on (https://isomorphic-git.org/docs/en/http), over the global `fetch`.
//
// The request body is collected into one `Uint8Array` before `fetch` because the runtime's `fetch` takes a whole
// body. The response body is exposed as an async iterable of `Uint8Array` read from the response stream.
//
// Credentials never pass through here. For `https://github.com` the adapter sends the placeholder
// `Basic pidroid-secret:github-token`, which the egress layer swaps for the real credential; for any other origin it
// sends no `authorization` header and drops one isomorphic-git set, so a token cannot leak to a non-GitHub host.
//
// Egress refuses the placeholder (`PlaceholderMisuse`, before any byte is sent) when no GitHub token is saved, or when
// the saved one has no `Basic` slot. The request is then sent once more without `authorization`, so a public
// repository can be read without a token; GitHub's own 401 answers a push.
//
// Egress ends a request whose answer does not start within a minute, and says so; it does not count the time the user
// takes to answer a card. An answer that starts and then goes silent is ended here.

const GITHUB_ORIGIN = "https://github.com";
const GITHUB_TOKEN = "pidroid-secret:github-token";
const GITHUB_AUTHORIZATION = `Basic ${GITHUB_TOKEN}`;

/** How long a server may send nothing in the middle of its answer. */
export const IDLE_MS = 60_000;

/** The server took the request and then sent nothing. */
function silent(): Error {
  return new Error("The server stopped sending. Try again.");
}

/** `wait`, or a failure once it has taken `ms`. */
function within<T>(wait: Promise<T>, ms: number): Promise<T> {
  return new Promise<T>((resolve, reject) => {
    const timer = setTimeout(() => reject(silent()), ms);
    wait.then(resolve, reject).finally(() => clearTimeout(timer));
  });
}

/** Whether `e` is egress refusing the GitHub token placeholder because no binding covers it. */
function isUnboundToken(e: unknown): boolean {
  const text = e instanceof Error ? e.message : String(e);
  return text.includes("PlaceholderMisuse") && text.includes(GITHUB_TOKEN);
}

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

/** The pieces of `body`, ending with an error when the next takes longer than `idleMs`. */
async function* readBody(body: ReadableStream<Uint8Array> | null, idleMs: number): AsyncGenerator<Uint8Array> {
  if (!body) return;
  const reader = body.getReader();
  let finished = false;
  try {
    for (;;) {
      const { done, value } = await within(reader.read(), idleMs);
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

/** `fetch`, saying in plain words that egress saw no answer. */
async function answered(url: string, init: RequestInit): Promise<Response> {
  try {
    return await fetch(url, init);
  } catch (e) {
    if (e instanceof Error && e.message.includes("response headers timed out")) throw silent();
    throw e;
  }
}

/** An isomorphic-git `http` client whose requests are cancelled by `signal`. */
export function fetchHttp(signal: AbortSignal, idleMs = IDLE_MS): { request(req: GitHttpRequest): Promise<GitHttpResponse> } {
  return {
    async request({ url, method = "GET", headers = {}, body }) {
      signal.throwIfAborted();
      const sent: Record<string, string> = {};
      for (const [name, value] of Object.entries(headers)) {
        if (name.toLowerCase() !== "authorization") sent[name.toLowerCase()] = value;
      }
      const payload = await collect(body);
      let res: Response;
      if (new URL(url).origin === GITHUB_ORIGIN) {
        try {
          res = await answered(url, { method, headers: { ...sent, authorization: GITHUB_AUTHORIZATION }, body: payload, signal });
        } catch (e) {
          if (signal.aborted || !isUnboundToken(e)) throw e;
          res = await answered(url, { method, headers: sent, body: payload, signal });
        }
      } else {
        res = await answered(url, { method, headers: sent, body: payload, signal });
      }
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
        body: readBody(res.body, idleMs),
      };
    },
  };
}
