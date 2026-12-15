// The `github` built-in (spec D): `open_pull_request` turns the active overlay generation (the user's
// approved edits to PiDroid's own JavaScript) into a pull request against `main` of garyp/pidroid, with GitHub's REST Git
// Data API: a blob per file, a tree on the base commit's tree, a commit whose parent is the base commit, a branch, and the
// pull request. No git runs on the phone.
//
// The token is the user's fine-grained GitHub token, sealed by Rust and bound to `https://api.github.com` and
// `https://github.com` (git) only (Settings → Secrets, `secrets/presets.rs` `github_binding`). This code only ever holds
// egress's placeholder: every request carries `authorization: Bearer pidroid-secret:github-token`, and Rust's egress swaps
// in the token on the wire, for those origins and no other. Each request is a plain `fetch` that names the tool call (`signal: context.abortSignal`), so the normal `net`
// grants and cards apply: nothing here asks for access in any special way.
//
// Rust's `js_overlay_export` (core/pidroid-core/src/jsbuild/export_overlay.rs) supplies the generation. Only a running
// `open_pull_request` call of this built-in may call it. Rust cannot see GitHub, so this code does the checks that need it:
// the base commit must be a real commit (not `unknown`, not `-dirty`) that is an ancestor of `main`.
import { defineExtension, defineTool } from "@earendil-works/pi-durable";
import type { Context } from "@earendil-works/chord/context";
import { obj, opt, str } from "@earendil-works/pi-schema";
import { callOf } from "../../approvals.ts";
import { hostCall } from "../../host.ts";

export const REPO = "garyp/pidroid";
export const API = "https://api.github.com";
/** Where the overlay's `src/...` lives in the repository. */
export const REPO_PREFIX = "runtime-js/";
/** What egress swaps for the token (the secret `github-token`, `secrets/presets.rs`). */
export const TOKEN_PLACEHOLDER = "pidroid-secret:github-token";
const MAX_TITLE_CHARS = 200;
/** The most of a GitHub response read; every answer this tool needs is far smaller. */
const MAX_RESPONSE_BYTES = 1024 * 1024;
const MAX_ERROR_CHARS = 500;
/** Each smoke step's detail in the PR body, and the author's own text: GitHub refuses a body over 65,536 characters, after the branch exists. */
const MAX_DETAIL_CHARS = 300;
const MAX_AUTHOR_CHARS = 20_000;

type ExportedFile = { path: string; content: string | null };
type SmokeStep = { name: string; passed: boolean; detail?: string };
type Exported = { generation: number; baseCommit: string; buildCommit: string; files: ExportedFile[]; smoke: SmokeStep[] };

const NO_TOKEN =
  "PiDroid has no GitHub token to use. Add one in Settings → Secrets: a fine-grained token with Contents and Pull " +
  "requests, read and write, on the repository. Then try again.";

/** A refusal or failure the agent reads (and can pass to the user). */
class Refused extends Error {}

function failure(text: string) {
  return { output: [{ type: "text" as const, text }], isError: true };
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

/** One request to the API as the user's token (the placeholder). Returns the status and parsed body. */
async function api(
  context: Context,
  method: "GET" | "POST",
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
  return new Refused(`GitHub answered ${res.status} to ${method} ${path.split("?")[0]}${said}.${hint}`);
}

/** `api`, where anything but a 2xx is a refusal that says what GitHub said. */
async function ok(context: Context, method: "GET" | "POST", path: string, body?: unknown): Promise<any> {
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

/** Why `commit` cannot be the parent of a pull request, or `undefined`. */
function unusableCommit(commit: string): string | undefined {
  if (commit === "unknown") return "this build of PiDroid does not record which commit it was built from";
  if (commit.endsWith("-dirty")) return `this build was made from ${commit.slice(0, -"-dirty".length)} with uncommitted changes`;
  if (!/^[0-9a-f]{40}$/.test(commit)) return "this build's commit is not a full commit id";
  return undefined;
}

/** The pull request body: the author's words, then where the change came from. */
function bodyOf(text: string | undefined, e: Exported): string {
  const smoke = e.smoke.length === 0 ? ["- (none recorded)"] : e.smoke.map(s => `- ${s.name}: ${s.passed ? "passed" : "failed"}${s.detail ? ` (${cut(s.detail, MAX_DETAIL_CHARS)})` : ""}`);
  return [
    ...(text === undefined || text.trim() === "" ? [] : [cut(text.trim(), MAX_AUTHOR_CHARS), ""]),
    "---",
    "Opened by PiDroid from edits made on the phone.",
    "",
    `- Overlay generation ${e.generation}`,
    `- Base commit: ${e.baseCommit}`,
    `- Build commit: ${e.buildCommit}`,
    "",
    "Smoke results:",
    ...smoke,
  ].join("\n");
}

const openTool = defineTool({
  name: "open_pull_request",
  description:
    "Open a pull request on garyp/pidroid with the edits to PiDroid's own source that the user has approved and that are " +
    "installed now (the active generation of changes made with edit_source and propose_source_change). It makes a branch " +
    "from the commit this PiDroid was built from, with those files, and a pull request against main; it returns the " +
    "pull request's address. It needs the user's GitHub token (Settings → Secrets) and, as any web request does, the " +
    "user's approval of the requests to api.github.com, which is asked in the chat while the call waits. Refused when " +
    "no change is installed, when this PiDroid was built from an unknown or uncommitted state, or when its commit is not on main.",
  parameters: obj({
    title: str({ description: `The pull request's title (at most ${MAX_TITLE_CHARS} characters).` }),
    body: opt(str({ description: "What the change does and why. The generation, commits and smoke results are added." })),
  }),
  replay: "unsafe",
  execute: async (args, _api, context: Context) => {
    const title = args.title.trim();
    if (title === "" || title.length > MAX_TITLE_CHARS) return failure(`The title must be 1 to ${MAX_TITLE_CHARS} characters.`);
    try {
      const call = callOf(context);
      const e = await hostCall<Exported>("js_overlay_export", { ext: "github", ...(call === undefined ? {} : { call }) });
      if (!Array.isArray(e.files) || e.files.length === 0) {
        throw new Refused("There are no edits to send: no change to PiDroid's own source is installed.");
      }
      const unusable = unusableCommit(e.baseCommit);
      if (unusable !== undefined) {
        throw new Refused(`The installed edits cannot be sent as a pull request: ${unusable}. Edits can only be sent from a build of a commit that is on main.`);
      }
      // The base commit must be on main. Compare main...base (the base commit as head): the answer is `behind` (main has
      // moved on) or `identical` exactly when the base is an ancestor of main, and then it lists no commits and no files,
      // so it stays small however far main has moved (comparing base...main would carry every file main changed, over
      // `MAX_RESPONSE_BYTES`). `ahead` and `diverged` mean the base has commits main lacks.
      const comparing = `/repos/${REPO}/compare/main...${e.baseCommit}?per_page=1`;
      const cmp = await api(context, "GET", comparing);
      if (cmp.status === 404 || (cmp.status === 200 && cmp.json?.status !== "behind" && cmp.json?.status !== "identical")) {
        throw new Refused(
          `The installed edits cannot be sent as a pull request: commit ${e.baseCommit.slice(0, 12)} is not on main of ${REPO}, ` +
            "so the pull request could not be based on it.",
        );
      }
      if (cmp.status < 200 || cmp.status >= 300) throw answered("GET", comparing, cmp);
      // The base commit's tree, from the commit itself (a small answer).
      const baseCommit = await ok(context, "GET", `/repos/${REPO}/git/commits/${e.baseCommit}`);
      const baseTree = baseCommit?.tree?.sha;
      if (typeof baseTree !== "string") throw new Refused("GitHub's answer did not name the base commit's tree.");
      const entries: { path: string; mode: "100644"; type: "blob"; sha: string | null }[] = [];
      for (const f of e.files) {
        const path = `${REPO_PREFIX}${f.path}`;
        if (f.content === null) {
          entries.push({ path, mode: "100644", type: "blob", sha: null });
        } else {
          const blob = await ok(context, "POST", `/repos/${REPO}/git/blobs`, { content: f.content, encoding: "base64" });
          entries.push({ path, mode: "100644", type: "blob", sha: String(blob.sha) });
        }
      }
      const tree = await ok(context, "POST", `/repos/${REPO}/git/trees`, { base_tree: baseTree, tree: entries });
      const commit = await ok(context, "POST", `/repos/${REPO}/git/commits`, { message: title, tree: tree.sha, parents: [e.baseCommit] });
      const branch = `pidroid/edit-${e.generation}-${Date.now()}`;
      await ok(context, "POST", `/repos/${REPO}/git/refs`, { ref: `refs/heads/${branch}`, sha: commit.sha });
      let pr: any;
      try {
        pr = await createPullRequest(context, REPO, { title, head: branch, base: "main", body: bodyOf(args.body, e) });
      } catch (err) {
        if (context.abortSignal?.aborted) throw err;
        // The branch exists now: say so, or neither the user nor the agent can clean it up, and a retry makes another.
        const why = err instanceof Error ? err.message : String(err);
        throw new Refused(`${why} Branch \`${branch}\` was created on ${REPO} and has no pull request; open one from it or delete it.`);
      }
      const url = String(pr.html_url);
      return {
        output: [{ type: "text", text: `Opened ${url} from branch ${branch}: generation ${e.generation}, ${e.files.length} file${e.files.length === 1 ? "" : "s"}.` }],
        details: { url, branch, generation: e.generation },
      };
    } catch (err) {
      if (context.abortSignal?.aborted) throw err;
      return failure(cut(err instanceof Error ? err.message : String(err), 1024));
    }
  },
});

export const Github = defineExtension({ name: "github", tools: [openTool] });
