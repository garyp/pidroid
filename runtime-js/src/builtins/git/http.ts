// The `http` client isomorphic-git runs on (https://isomorphic-git.org/docs/en/http), over the global `fetch`.
//
// A request body is sent whole, unless a part of it is a function that makes a pack (`pack-write.ts`) and the body is
// over 1 MiB: that is sent as it is made, so a push of any size takes little memory. git draws the same line
// (`http.postBuffer`, https://git-scm.com/docs/git-config): not every server takes a body with no length given, and a
// body sent as it is made cannot be sent again after a redirect. The response body is exposed as an async iterable of `Uint8Array` read from the response stream.
//
// Credentials never pass through here. For `https://github.com` the adapter sends the placeholder
// `Basic pidroid-secret:github-token`, which the egress layer swaps for the real credential; for any other origin it
// sends no `authorization` header and drops one isomorphic-git set, so a token cannot leak to a non-GitHub host.
//
// Egress refuses the placeholder (`PlaceholderMisuse`, before any byte is sent) when no GitHub token is saved, or when
// the saved one has no `Basic` slot. The request is then sent once more without `authorization`, so a public
// repository can be read without a token; GitHub's own 401 answers a push. A pack is made again for it.
//
// Egress ends a request when the server takes no more of its body for a minute, or does not start its answer within a
// minute after it, and says so; it does not count the time the user takes to answer a card. An answer that starts and then goes silent is ended here.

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
  body?: AsyncIterable<BodyPart> | Iterable<BodyPart>;
}

/** Bytes, or what makes them each time the request is sent. */
export type BodyPart = Uint8Array | (() => AsyncGenerator<Uint8Array>);

export interface GitHttpResponse {
  url: string;
  method?: string;
  statusCode: number;
  statusMessage: string;
  headers: Record<string, string>;
  body: AsyncIterableIterator<Uint8Array>;
}

/** The most bytes of a body that is sent whole though it could be sent as it is made. */
const WHOLE = 1 << 20;

/** `parts` in one piece. */
function joined(parts: Uint8Array[]): Uint8Array {
  const out = new Uint8Array(parts.reduce((n, part) => n + part.length, 0));
  let at = 0;
  for (const part of parts) {
    out.set(part, at);
    at += part.length;
  }
  return out;
}

async function* bytesOf(parts: BodyPart[]): AsyncGenerator<Uint8Array> {
  for (const part of parts) {
    if (typeof part === "function") yield* part();
    else yield part;
  }
}

/** The start of a body that is over `WHOLE`, and the rest of it. */
interface Opened {
  start: Uint8Array;
  rest: AsyncGenerator<Uint8Array>;
}

/** Makes the body of `parts`: all of it, or as much as shows that it is not to be sent whole. */
async function open(parts: BodyPart[]): Promise<Uint8Array | Opened> {
  const most = parts.some(part => typeof part === "function") ? WHOLE : Infinity;
  const rest = bytesOf(parts);
  const start: Uint8Array[] = [];
  let size = 0;
  for (;;) {
    const { done, value } = await rest.next();
    if (done) return joined(start);
    start.push(value);
    size += value.length;
    if (size > most) return { start: joined(start), rest };
  }
}

/** How `fetch` is given a body. What the pack cannot be made for is what `fetch` fails with. */
function sending(body: Uint8Array | Opened | undefined): RequestInit {
  if (body === undefined || body instanceof Uint8Array) return { body: body as Uint8Array<ArrayBuffer> | undefined };
  const { start, rest } = body;
  let begun = false;
  const stream = new ReadableStream<Uint8Array>({
    async pull(c) {
      const next = begun ? await rest.next() : { done: false, value: start };
      begun = true;
      if (next.done) c.close();
      else c.enqueue(next.value as Uint8Array);
    },
    cancel: async () => void (await rest.return(undefined)),
  }, { highWaterMark: 0 });
  return { body: stream, duplex: "half" } as RequestInit;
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

/** `fetch`, saying in plain words what egress saw go wrong with the connection. */
async function answered(url: string, init: RequestInit): Promise<Response> {
  try {
    return await fetch(url, init);
  } catch (e) {
    const why = e instanceof Error ? e.message : "";
    if (why.includes("response headers timed out")) throw silent();
    if (why.includes("request body timed out")) throw new Error("The server stopped receiving. Try again.");
    if (why.includes("answered with a redirect")) throw new Error("The repository has moved, so nothing was pushed. Push to its new address.");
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
      const parts: BodyPart[] = [];
      for await (const part of (body ?? []) as AsyncIterable<BodyPart>) parts.push(part);
      const make = async () => (body ? await open(parts) : undefined);
      const payload = await make();
      let res: Response;
      if (new URL(url).origin === GITHUB_ORIGIN) {
        try {
          res = await answered(url, { method, headers: { ...sent, authorization: GITHUB_AUTHORIZATION }, ...sending(payload), signal });
        } catch (e) {
          if (signal.aborted || !isUnboundToken(e)) throw e;
          // A body that was sent as it was made is gone, though egress let none of it out.
          const again = payload === undefined || payload instanceof Uint8Array ? payload : await make();
          res = await answered(url, { method, headers: sent, ...sending(again), signal });
        }
      } else {
        res = await answered(url, { method, headers: sent, ...sending(payload), signal });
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
