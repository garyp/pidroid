// Pull requests on GitHub for the `git` tool: opening one for a `push` (`args.pullRequest`), finding the open one of a
// branch, and changing one's title and body (`updatePullRequest`). Each is one REST call to the API, as the user's
// token. The token is the user's fine-grained GitHub token, sealed by Rust and bound to `https://api.github.com`
// and `https://github.com` (git) only (Settings → Secrets, `secrets/presets.rs` `github_binding`). This code only ever
// holds egress's placeholder: the request carries `authorization: Bearer pidroid-secret:github-token`, and Rust's egress
// swaps in the token on the wire, for those origins and no other. The request is a plain `fetch` that names the tool call
// (`signal: context.abortSignal`), so the normal `net` grants and cards apply.
import type { Context } from "@earendil-works/chord/context";

const API = "https://api.github.com";
/** What egress swaps for the token (the secret `github-token`, `secrets/presets.rs`). */
const TOKEN_PLACEHOLDER = "pidroid-secret:github-token";
/** The most of a GitHub response read; every answer needed here is far smaller. */
const MAX_RESPONSE_BYTES = 1024 * 1024;
const MAX_ERROR_CHARS = 500;

const NO_TOKEN =
  "PiDroid has no GitHub token to use. Add one in Settings → Secrets: a fine-grained token with Contents and Pull " +
  "requests, read and write, on the repository. Then try again.";

/** A refusal or failure the agent reads (and can pass to the user). */
class Refused extends Error {
  /** The HTTP status, when GitHub answered. */
  constructor(message: string, readonly status?: number) {
    super(message);
  }
}

/** Whether GitHub refused a request as invalid (422), as it does a second pull request for a branch. */
export function isValidationError(e: unknown): boolean {
  return e instanceof Refused && e.status === 422;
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

type Method = "GET" | "POST" | "PATCH";

/** The API address of pull request `number` of `repo` (`owner/name`). */
export function pullRequestUrl(repo: string, number: number): string {
  return `${API}/repos/${repo}/pulls/${number}`;
}

/** One request to the API as the user's token (the placeholder). Returns the status and parsed body. */
async function api(
  context: Context,
  method: Method,
  path: string,
  body?: unknown,
): Promise<{ status: number; json: any }> {
  let res: Response;
  try {
    res = await fetch(`${API}${path}`, {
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
  return { status: res.status, json: await readJson(res) };
}

/** The refusal for an answer that was not a 2xx: what GitHub said, and where the token is if it was refused. */
function answered(method: string, path: string, res: { status: number; json: any }): Refused {
  const said = typeof res.json?.message === "string" ? `: ${cut(res.json.message, MAX_ERROR_CHARS)}` : "";
  const hint =
    res.status === 401 || res.status === 403
      ? " Check the GitHub token in Settings → Secrets: it needs Contents and Pull requests, read and write, on the repository."
      : "";
  return new Refused(`GitHub answered ${res.status} to ${method} ${path.split("?")[0]}${said}.${hint}`, res.status);
}

/** `api`, where anything but a 2xx is a refusal that says what GitHub said. */
async function ok(context: Context, method: Method, path: string, body?: unknown): Promise<any> {
  const res = await api(context, method, path, body);
  if (res.status >= 200 && res.status < 300) return res.json;
  throw answered(method, path, res);
}

/** Opens a pull request on `repo` (`owner/name`) as the user's token; returns GitHub's pull request object. */
export function createPullRequest(
  context: Context,
  repo: string,
  fields: { title: string; head: string; base: string; body?: string },
): Promise<any> {
  return ok(context, "POST", `/repos/${repo}/pulls`, fields);
}

/** The open pull request of `repo`'s own branch `head` into `base`, or `undefined` when there is none. */
export async function openPullRequest(context: Context, repo: string, head: string, base: string): Promise<any> {
  const owner = repo.slice(0, repo.indexOf("/"));
  const query = new URLSearchParams({ head: `${owner}:${head}`, base, state: "open" });
  const found = await ok(context, "GET", `/repos/${repo}/pulls?${query}`);
  return Array.isArray(found) ? found[0] : undefined;
}

/** Changes the title and body of pull request `number`; only the fields given change. */
export function updatePullRequest(
  context: Context,
  repo: string,
  number: number,
  fields: { title?: string; body?: string },
): Promise<any> {
  return ok(context, "PATCH", pullRequestUrl(repo, number).slice(API.length), fields);
}
