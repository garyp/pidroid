// One REST call to GitHub's API as the user's token. The token is the user's fine-grained GitHub token, sealed by Rust
// and bound to `https://api.github.com` and `https://github.com` only (Settings → Secrets; `pidroid.secrets` in
// package.json). This code only ever holds egress's placeholder: the request carries
// `authorization: Bearer pidroid-secret:github-token`, and Rust's egress swaps in the token on the wire, for those
// origins and no other. The request is a plain `fetch` that names the tool call (`signal: context.abortSignal`), so the
// normal `net` grants and cards apply.
import type { Context } from "@earendil-works/chord/context";

export const API = "https://api.github.com";
/** What egress swaps for the token (the secret `github-token`, declared in package.json). */
const TOKEN_PLACEHOLDER = "pidroid-secret:github-token";
/** The most of a GitHub response read; every answer needed here is far smaller. */
const MAX_RESPONSE_BYTES = 1024 * 1024;
const MAX_ERROR_CHARS = 500;

const NO_TOKEN =
  "PiDroid has no GitHub token to use. Add one in Settings → Secrets: a fine-grained token with Contents and Pull " +
  "requests, read and write, on the repository. Then try again.";

/** A refusal or failure the agent reads (and can pass to the user). */
export class Refused extends Error {
  /** The HTTP status, when GitHub answered. */
  constructor(message: string, readonly status?: number) {
    super(message);
  }
}

/** `text` cut to `max` characters. */
function cut(text: string, max: number): string {
  return text.length <= max ? text : `${text.slice(0, max)}…`;
}

/** The body of `res` as JSON, reading at most `MAX_RESPONSE_BYTES`; `undefined` when it is not JSON. */
async function readJson(res: Response): Promise<any> {
  const chunks: Uint8Array[] = [];
  let bytes = 0;
  if (res.body !== null) {
    const reader = res.body.getReader();
    for (;;) {
      const { done, value } = await reader.read();
      if (done) break;
      bytes += value.length;
      if (bytes > MAX_RESPONSE_BYTES) {
        await reader.cancel().catch(() => {});
        throw new Refused("GitHub's answer was larger than expected, so it was not read.");
      }
      chunks.push(value);
    }
  }
  const all = new Uint8Array(bytes);
  let at = 0;
  for (const c of chunks) {
    all.set(c, at);
    at += c.length;
  }
  try {
    return JSON.parse(new TextDecoder().decode(all));
  } catch {
    return undefined;
  }
}

/** What GitHub's error answer says: its `message`, then each of its `errors`. */
function said(json: any): string {
  const errors: unknown[] = Array.isArray(json?.errors) ? json.errors : [];
  const details = errors.map(e => {
    const { message, field, code } = (e ?? {}) as Record<string, unknown>;
    // A validation error may give only which field it refused, and how.
    return typeof message === "string" ? message : [field, code].filter(p => typeof p === "string").join(" ");
  });
  const text = [json?.message, ...details].filter(p => typeof p === "string" && p !== "").join(" ");
  return text === "" ? "" : `: ${cut(text, MAX_ERROR_CHARS)}`;
}

/**
 * Sends a request (with `body`, if any) to `url` on the API; returns the parsed 2xx answer, with whether GitHub named a
 * further page of it, and refuses anything else with what GitHub said.
 */
export async function send(
  context: Context,
  method: "GET" | "POST" | "PATCH",
  url: string,
  body?: unknown,
): Promise<{ json: any; nextPage: boolean }> {
  let res: Response;
  try {
    res = await fetch(url, {
      method,
      headers: {
        authorization: `Bearer ${TOKEN_PLACEHOLDER}`,
        accept: "application/vnd.github+json",
        "x-github-api-version": "2022-11-28",
        // GitHub refuses a request with none.
        "user-agent": "PiDroid",
        ...(body === undefined ? {} : { "content-type": "application/json" }),
      },
      ...(body === undefined ? {} : { body: JSON.stringify(body) }),
      signal: context.abortSignal,
    });
  } catch (e) {
    if (context.abortSignal?.aborted) throw e;
    const text = e instanceof Error ? e.message : String(e);
    // With no token saved, egress refuses the placeholder as misuse before any byte is sent.
    if (text.includes("PlaceholderMisuse") && text.includes(TOKEN_PLACEHOLDER)) throw new Refused(NO_TOKEN);
    throw new Refused(cut(text, MAX_ERROR_CHARS));
  }
  const json = await readJson(res);
  if (res.status >= 200 && res.status < 300) return { json, nextPage: /\brel="next"/.test(res.headers.get("link") ?? "") };
  const hint =
    res.status === 401 || res.status === 403
      ? " Check the GitHub token in Settings → Secrets: it needs Contents and Pull requests, read and write, on the repository."
      : "";
  throw new Refused(`GitHub answered ${res.status} to ${method} ${url.slice(API.length).split("?")[0]}${said(json)}.${hint}`, res.status);
}
