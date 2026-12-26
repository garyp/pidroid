// The `git` built-in: one tool that runs isomorphic-git (https://isomorphic-git.org/docs/en/alphabetic) on a directory
// of the conversation's file system. `fs.ts` gives isomorphic-git its `fs` over the call's `ExecutionEnv`, `http.ts` its
// `http` over the global `fetch` (so the normal `net` grants and cards apply, and the GitHub token is only ever the
// placeholder egress swaps).
//
// The tool is generic: it works on any directory, and the remote's own rules (branch protection, permissions) decide what
// a push may do. Approvals govern the rest: a call declares `read` and `write` on the files in the directory and the page requests it
// makes to the remote (the ref advertisement and the upload-pack or receive-pack service), so a grant for fetching from a
// repository does not cover pushing to it. A force push or remote delete declares one more request
// (`destructivePushRequest`), which no other grant covers: the user is asked, unless they chose on that card to allow
// such pushes to the remote.
import { defineExtension, defineTool } from "@earendil-works/pi-durable";
import { withoutAbortSignal, type Context } from "@earendil-works/chord/context";
import { obj, opt, str, unknown } from "@earendil-works/pi-schema";
import type { ExecutionEnv, FileError, Result } from "@earendil-works/pi-durable/env";
import git from "isomorphic-git";
import {
  alwaysAsk,
  declareCapabilities,
  declareToolTraits,
  fsFolderRequest,
  fsRequest,
  netRequest,
  type Request,
} from "../../approvals.ts";
import { toolPath } from "../../tool-paths.ts";
import { createPullRequest, isValidationError, openPullRequest, pullRequestUrl, updatePullRequest } from "./pull-request.ts";
import { envFs } from "../../iso-fs.ts";
import { addKeepingSymlinks, undoableFetch } from "./fs.ts";
import { fetchHttp } from "./http.ts";

/** Exports of isomorphic-git that are not commands: walker constructors, the error classes and the module default. */
const NOT_COMMANDS = new Set(["STAGE", "TREE", "WORKDIR", "Errors", "default"]);
/** Whether `op` names a command: a function exported by isomorphic-git's default export. */
function isCommand(op: unknown): op is string {
  return typeof op === "string" && !NOT_COMMANDS.has(op) && Object.hasOwn(git, op) && typeof (git as any)[op] === "function";
}
/** The identity options each commit-making command takes: `author` and `committer`, or `tagger`. */
const IDENTITY: Record<string, readonly string[]> = {
  commit: ["author", "committer"],
  merge: ["author", "committer"],
  pull: ["author", "committer"],
  addNote: ["author", "committer"],
  cherryPick: ["committer"],
  removeNote: ["committer"],
  annotatedTag: ["tagger"],
};
/** Arguments the tool supplies itself; a caller may not. */
const RESERVED = ["fs", "http", "dir", "gitdir", "onAuth", "corsProxy"];
const AGENT = { name: "PiDroid agent", email: "agent@pidroid.invalid" };
/** The tool's one operation that is not an isomorphic-git command. */
const UPDATE_PR = "updatePullRequest";
/** The most result text returned. */
const MAX_OUTPUT_BYTES = 256 * 1024;
const GITHUB_REMOTE = /^https:\/\/github\.com\/([^/]+)\/([^/]+?)(?:\.git)?\/?$/;

class Refused extends Error {}

function failure(text: string) {
  return { output: [{ type: "text" as const, text }], isError: true };
}

function isObject(v: unknown): v is Record<string, unknown> {
  return v !== null && typeof v === "object" && !Array.isArray(v);
}

/** The commands that fetch into the repository, whose fetch is undone if it fails ([`undoableFetch`]). */
const UNDONE = new Set(["fetch", "pull", "fastForward"]);

/** What a lasting allow of [`destructivePushRequest`] reaches, as its card says it. */
const DESTRUCTIVE_COVERS = "force push to, or delete, any branch or tag in this repository";

/**
 * The request a force push or a remote branch delete declares besides its ordinary ones: `call` on the remote's address
 * with `/force-push` added, marked always asked. Nothing is ever requested there; the request exists so
 * the gate asks about the call itself. Only the gate enforces it: the push's own requests are the ordinary ones.
 */
function destructivePushRequest(url: string): Request {
  return alwaysAsk(netRequest("POST", `${url.replace(/\/+$/, "")}/force-push`), DESTRUCTIVE_COVERS);
}

/**
 * What `updatePullRequest` uses: the `PATCH` of the pull request when `args.url` names the repository, else the read of
 * `dir` its address comes from (the `PATCH` is then asked about as it is made). Nothing for arguments the call refuses.
 */
function updateRequests(args: unknown, dir: string): Request[] {
  const a = isObject(args) ? args : {};
  if (typeof a.url !== "string") return fsRequest("read", dir);
  const repo = pullRequestTarget(a.url);
  return repo === undefined || !isNumber(a.number) ? [] : [netRequest("PATCH", pullRequestUrl(repo, a.number))];
}

/** Whether `v` can be a pull request's number. */
function isNumber(v: unknown): v is number {
  return Number.isSafeInteger(v) && (v as number) > 0;
}

/** The card's account of a force push, a remote delete or a pull request update; `undefined` for any other call. */
function says(args: Record<string, unknown>): string | undefined {
  const a = args.args;
  if (!isObject(a)) return undefined;
  if (args.op === UPDATE_PR) {
    if (!isNumber(a.number)) return undefined;
    const repo = typeof a.url === "string" ? pullRequestTarget(a.url) : undefined;
    return `Update pull request #${a.number}${repo === undefined ? "" : ` of ${repo}`}`;
  }
  if (args.op !== "push" || !(a.force || a.delete)) return undefined;
  if (!isFullRef(a.remoteRef)) return undefined;
  const tags = "refs/tags/";
  const named = a.remoteRef.startsWith(tags) ? `tag ${a.remoteRef.slice(tags.length)}` : `branch ${branchName(a.remoteRef)}`;
  return a.delete ? `Delete remote ${named}` : `Force push to ${named}`;
}

/**
 * Whether `v` is the full name of a branch or tag, with none of the characters git bars from a ref name
 * (https://git-scm.com/docs/git-check-ref-format).
 */
function isFullRef(v: unknown): v is string {
  return typeof v === "string" && /^refs\/(heads|tags)\/[^\x00-\x20\x7f~^:?*[\\]+$/.test(v);
}

/**
 * Why a force push or remote delete with `options` is refused; `undefined` when what its card shows is what it does.
 * Left to itself, isomorphic-git takes a missing or empty `url` or `remoteRef` from the repository's config, and drops
 * credentials written in a `url`, so the card could name another remote or branch, or not be raised at all.
 */
function destructiveRefusal(options: Record<string, unknown>): string | undefined {
  const { url, remoteRef } = options;
  let shown = typeof url === "string" && /^https?:\/\//i.test(url);
  if (shown) {
    try {
      destructivePushRequest(url as string);
    } catch {
      shown = false;
    }
  }
  if (!shown) return "A force push or a remote delete needs args.url, an http(s) address with no user name or password, so the user is asked about it first.";
  if (!isFullRef(remoteRef)) return "A force push or a remote delete needs args.remoteRef, the full name of the remote branch or tag (refs/heads/<name>), so the card names it.";
  return undefined;
}

/** The commands that fetch from a remote (in the sense of git's upload-pack service). */
const FETCH_OPS = new Set(["clone", "fetch", "pull", "getRemoteInfo", "getRemoteInfo2", "listServerRefs"]);

/**
 * The page requests a command makes to the remote at `url`: the ref advertisement (`GET <url>/info/refs`) and the
 * service it then calls (`POST <url>/git-upload-pack` to fetch, `POST <url>/git-receive-pack` to push). None for a
 * command that does not reach the remote.
 */
function remoteRequests(op: unknown, url: string): Request[] {
  const base = url.replace(/\/+$/, "");
  if (op === "push") {
    return [netRequest("GET", `${base}/info/refs?service=git-receive-pack`), netRequest("POST", `${base}/git-receive-pack`)];
  }
  if (typeof op === "string" && FETCH_OPS.has(op)) {
    return [netRequest("GET", `${base}/info/refs?service=git-upload-pack`), netRequest("POST", `${base}/git-upload-pack`)];
  }
  return [];
}

declareToolTraits("git", { untrustedContent: true });

declareCapabilities("git", (args, cwd) => {
  if (typeof args.dir !== "string") return [];
  const dir = toolPath(args.dir, cwd);
  if (args.op === UPDATE_PR) return updateRequests(args.args, dir);
  // The files a command writes are not known before it runs, so it asks for the folder.
  const command = isCommand(args.op) ? args.op : undefined;
  const requests: Request[] = [...fsFolderRequest("read", dir, command), ...fsFolderRequest("write", dir, command)];
  const a = isObject(args.args) ? args.args : {};
  // The remote is known up front only when the call names it; a remote read from the repository's config is reached
  // by a request that the net gate asks about as it is made.
  if (typeof a.url === "string") {
    try {
      requests.push(...remoteRequests(args.op, a.url));
      // A call `execute` refuses raises no card for it.
      if (args.op === "push" && (a.force || a.delete) && destructiveRefusal(a) === undefined) {
        requests.push(destructivePushRequest(a.url));
      }
      const pr = pullRequestTarget(a.url);
      if (args.op === "push" && isObject(a.pullRequest) && pr !== undefined) {
        requests.push(netRequest("POST", `https://api.github.com/repos/${pr}/pulls`));
      }
    } catch {
      // A URL Rust would refuse is refused again when the call fetches it.
    }
  }
  return requests;
}, says);

/** `owner/name` when `url` is a github.com repository address. */
function pullRequestTarget(url: string): string | undefined {
  const m = GITHUB_REMOTE.exec(url);
  return m === null ? undefined : `${m[1]}/${m[2]}`;
}

/** `bytes` as `{ text }` when it is valid UTF-8, else `{ base64 }`. */
function bytesJson(bytes: Uint8Array): { text: string } | { base64: string } {
  try {
    return { text: new TextDecoder("utf-8", { fatal: true }).decode(bytes) };
  } catch {
    let binary = "";
    for (let i = 0; i < bytes.length; i += 0x8000) binary += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
    return { base64: btoa(binary) };
  }
}

/** `value` with every `Uint8Array` made JSON-safe. */
function jsonSafe(value: unknown): unknown {
  if (value instanceof Uint8Array) return bytesJson(value);
  if (Array.isArray(value)) return value.map(jsonSafe);
  if (isObject(value)) return Object.fromEntries(Object.entries(value).map(([k, v]) => [k, jsonSafe(v)]));
  return value === undefined ? null : value;
}

/** The text of `value` as JSON, cut with a note past `MAX_OUTPUT_BYTES`. */
function render(value: unknown): { text: string; truncated: boolean } {
  const text = JSON.stringify(jsonSafe(value)) ?? "null";
  const bytes = new TextEncoder().encode(text);
  if (bytes.length <= MAX_OUTPUT_BYTES) return { text, truncated: false };
  const head = new TextDecoder().decode(bytes.subarray(0, MAX_OUTPUT_BYTES)).replace(/�$/, "");
  return { text: `${head}\n[truncated: the result is ${bytes.length} bytes; only the first ${MAX_OUTPUT_BYTES} are shown]`, truncated: true };
}

/** The longest isomorphic-git runs between pauses ([`progressTo`]). */
const PAUSE_EVERY_MS = 100;
/** The progress phases of indexing a pack, which isomorphic-git does itself and waits for the callback of. */
const INDEXING = new Set(["Receiving objects", "Resolving deltas"]);

/**
 * A progress callback that reports to the tool call's details, at most about every 200 ms, and lets the runtime
 * pause. isomorphic-git indexes a fetched pack in pure JavaScript with no I/O, and the runtime stops JavaScript that
 * runs for more than a couple of seconds of CPU without returning to it. isomorphic-git awaits this callback between
 * steps of that work, so returning a timer's promise there keeps each run short. A cancelled call stops indexing there too. Nothing is thrown
 * for other phases: they include the server's messages, whose callbacks isomorphic-git does not wait for.
 */
function progressTo(report: (value: { phase: string; loaded: number; total?: number }) => Promise<void>, signal: AbortSignal) {
  let last = 0;
  let paused = 0;
  return (e: { phase: string; loaded: number; total?: number }): Promise<void> | undefined => {
    if (INDEXING.has(e.phase)) signal.throwIfAborted();
    const now = Date.now();
    if (now - last >= 200) {
      last = now;
      report({ phase: e.phase, loaded: e.loaded, ...(e.total === undefined ? {} : { total: e.total }) }).catch(() => {});
    }
    if (now - paused < PAUSE_EVERY_MS) return undefined;
    paused = now;
    return new Promise(resolve => setTimeout(resolve, 0));
  };
}

const tool = defineTool({
  name: "git",
  subject: ({ op, dir }) => ({ op, dir }),
  description:
    "Run a git operation with isomorphic-git (https://isomorphic-git.org/docs/en/alphabetic) on the repository in `dir`, a " +
    "folder of the file system (relative paths are from the working directory). `op` is the name of any isomorphic-git " +
    "command, for example clone, fetch, pull, merge, cherryPick, commit, add, remove, status, statusMatrix, branch, checkout, " +
    "push, log, listBranches, resolveRef, readBlob, init, tag. `args` are that command's options as JSON, for example " +
    "{url, ref} for clone or {message} for commit; options that are functions (`walk`, `filter`, callbacks) cannot be " +
    "passed. `fs`, `http`, `dir`, `gitdir`, `onAuth` and `corsProxy` are supplied by the tool and refused if given. The result is the " +
    "command's return value as JSON (file contents as {text} or {base64}), cut at 256 KiB. `clone` needs `url`, " +
    "refuses a folder that already has files, and defaults to one branch and depth 1. Commits are by " +
    "\"PiDroid agent\" unless `args.author` is given. Credentials: a github.com remote is signed in with the user's " +
    "GitHub token (Settings → Secrets); other hosts get none. Pass `args.url` to commands that reach a remote so the " +
    "user is asked about that host up front. `push` may be forced with `args.force: true` or may delete a remote branch " +
    "with `args.delete: true`; both need `url` and `remoteRef` (the full name, refs/heads/<branch>), the user is " +
    "asked about such a call whatever other access they have given, unless they allowed these for that repository, and the remote's branch protection still applies. `push` with `args.pullRequest: {title, body?}` also opens a pull request from the pushed branch to " +
    "the repository's default branch (github.com remotes only); when the branch already has an open pull request, the " +
    "push still happens and the result gives its URL. `op: \"updatePullRequest\"` with " +
    "`args: {number, title?, body?, url?}` changes an open pull request's title or description (`url` is the " +
    "repository's, `origin`'s when left out). To rebase: check the new base out on a new branch " +
    "(`fetch` it first only when it is not in the repository yet), `cherryPick` each local commit onto it (oldest " +
    "first), then move the branch there.",
  parameters: obj({
    op: str({ description: "An isomorphic-git command, such as clone, commit or push, or updatePullRequest." }),
    dir: str({ description: "The repository's folder." }),
    args: opt(unknown({ description: "The operation's options, an object." })),
  }),
  deferred: true,
  replay: "unsafe",
  execute: async (input, api, context: Context) => {
    const op = input.op;
    if (op !== UPDATE_PR && !isCommand(op)) return failure(`${JSON.stringify(op)} is not an isomorphic-git command. Use a function from https://isomorphic-git.org/docs/en/alphabetic.`);
    const raw: unknown = input.args ?? {};
    if (!isObject(raw)) return failure("args must be an object.");
    for (const key of RESERVED) {
      if (Object.hasOwn(raw, key)) return failure(`args.${key} is supplied by the tool and cannot be given.`);
    }
    const env = api.env;
    if (env === undefined) return failure("No execution environment is configured.");
    const signal = context.abortSignal ?? new AbortController().signal;
    let pushesToGitHub = false;
    try {
      // The same folder the approval declaration names.
      const abs = await env.absolutePath(input.dir, context);
      if (!abs.ok) return failure(abs.error.message);
      const dir = abs.value;
      const options: Record<string, any> = { ...raw };
      if (op === UPDATE_PR) return await updateTitleAndBody(context, envFs(env, context), dir, options);
      if (op === "push" && (options.force || options.delete)) {
        const why = destructiveRefusal(options);
        if (why !== undefined) return failure(why);
        // isomorphic-git also looks `remoteRef` up under `refs/`, `refs/heads/` and so on when the remote lacks it, so
        // the ref it resolves is checked before anything is sent.
        const named = options.remoteRef;
        options.onPrePush = ({ remoteRef }: { remoteRef: { ref: string } }) => {
          if (remoteRef.ref === named) return true;
          throw new Refused(`The remote has no ${named}; the name matches ${remoteRef.ref}, so nothing was pushed.`);
        };
      }
      const pullRequest = options.pullRequest;
      delete options.pullRequest;
      if (pullRequest !== undefined && op !== "push") return failure("pullRequest applies to push only.");
      if (pullRequest !== undefined && (!isObject(pullRequest) || typeof pullRequest.title !== "string" || pullRequest.title.trim() === "")) {
        return failure("pullRequest needs a title: {title, body?}.");
      }
      const fs = envFs(env, context);
      const http = fetchHttp(signal);
      const report = progressTo(v => api.details(v, context), signal);
      // An empty `corsProxy` also stops isomorphic-git reading `http.corsProxy` from the repository's config, which would
      // send the requests to a host no card names.
      const base = { fs, http, dir, cache: {}, onProgress: report, corsProxy: "" };
      const identity = IDENTITY[op] ?? [];
      const author = options.author ?? AGENT;
      for (const key of identity) options[key] ??= key === "committer" || key === "author" ? author : AGENT;
      if (op === "clone") {
        if (typeof options.url !== "string") return failure("clone needs args.url.");
        options.singleBranch ??= true;
        options.depth ??= 1;
        const existing = await env.exists(dir, context);
        if (!existing.ok) return failure(existing.error.message);
        if (existing.value) {
          const info = await env.fileInfo(dir, context);
          if (!info.ok) return failure(info.error.message);
          if (info.value.kind !== "directory") return failure(`${dir} exists and is not a folder; clone into an empty or new folder.`);
          const entries = await env.listDir(dir, context);
          if (!entries.ok) return failure(entries.error.message);
          if (entries.value.length > 0) return failure(`${dir} already has files; clone into an empty or new folder.`);
        }
        // Made here with its missing parents, which isomorphic-git would make one by one outside the folder the
        // call asked for.
        const made = await env.createDir(dir, { recursive: true }, context);
        if (!made.ok) return failure(made.error.message);
        try {
          await git.clone({ ...base, ...options } as any);
        } catch (e) {
          // Only what the clone made is removed: the folder if it was new, else the contents of the empty folder.
          const cleanup = withoutAbortSignal(context);
          const cleaned = existing.value ? await emptyDir(env, dir, cleanup) : await env.remove(dir, { recursive: true, force: true }, cleanup);
          if (!cleaned.ok) {
            const why = e instanceof Error ? e.message : String(e);
            throw new Refused(`${why} The partial clone in ${dir} could not be removed: ${cleaned.error.message}`);
          }
          throw e;
        }
        const out = render(null);
        return { output: [{ type: "text", text: out.text }] };
      }
      // Everything a pull request needs is checked before the push, so a refusal leaves the remote untouched.
      const plan = pullRequest === undefined ? undefined : await planPullRequest(http, dir, fs, options);
      if (op === "push") pushesToGitHub = isGitHub(await remoteUrl(fs, dir, options));
      const run = async () => {
        if (op === "add") return addKeepingSymlinks(git as any, { ...base, ...options });
        if (!UNDONE.has(op)) return (git as any)[op]({ ...base, ...options });
        const fetched = undoableFetch(fs.promises, `${dir}/.git`);
        try {
          return await (git as any)[op]({ ...base, ...options, fs: { promises: fetched.promises } });
        } catch (e) {
          await fetched.undo(envFs(env, withoutAbortSignal(context)).promises).catch(failed => {
            const why = e instanceof Error ? e.message : String(e);
            throw new Refused(`${why} What the fetch had written could not be undone: ${failed instanceof Error ? failed.message : failed}`);
          });
          throw e;
        }
      };
      const result = await run();
      let shown = result;
      if (plan !== undefined) {
        try {
          const made = await createPullRequest(context, plan.target, {
            title: (pullRequest as any).title.trim(),
            head: plan.head,
            base: plan.base,
            ...((pullRequest as any).body === undefined ? {} : { body: (pullRequest as any).body }),
          });
          shown = { push: result, pullRequest: { url: String(made.html_url), base: plan.base, head: plan.head } };
        } catch (e) {
          if (signal.aborted) throw e;
          // GitHub refuses a second pull request for a branch with a validation error that does not name the first.
          const open = isValidationError(e)
            ? await openPullRequest(context, plan.target, plan.head, plan.base).catch(() => undefined)
            : undefined;
          if (signal.aborted) throw e;
          if (open === undefined) {
            const why = e instanceof Error ? e.message : String(e);
            const out = render({ push: result });
            return failure(`The push succeeded but the pull request was not opened: ${why}\nPush result: ${out.text}`);
          }
          const url = String(open.html_url);
          shown = { push: result, pullRequest: { url, number: open.number, alreadyOpen: true, note: ALREADY_OPEN } };
        }
      }
      const out = render(shown);
      return { output: [{ type: "text", text: out.text }], ...(out.truncated ? {} : { details: jsonSafe(shown) as any }) };
    } catch (e) {
      if (signal.aborted) throw e;
      const why = e instanceof Error ? e.message : String(e);
      return failure(pushesToGitHub && /HTTP Error: (401|403)\b/.test(why) ? `${why} ${NEEDS_TOKEN}` : why);
    }
  },
});

/** What a push that names a pull request says when its branch already has one. */
const ALREADY_OPEN =
  "This branch already has an open pull request, so none was opened and its title and description are unchanged. " +
  "Use updatePullRequest to change them.";

/** The arguments `updatePullRequest` takes. */
const UPDATE_ARGS = ["url", "remote", "number", "title", "body"];

/** The `updatePullRequest` operation: sets the title, the body or both of an open pull request. */
async function updateTitleAndBody(context: Context, fs: ReturnType<typeof envFs>, dir: string, options: Record<string, any>) {
  const unknownArg = Object.keys(options).find(k => !UPDATE_ARGS.includes(k));
  if (unknownArg !== undefined) return failure(`updatePullRequest takes ${UPDATE_ARGS.join(", ")}, not ${unknownArg}.`);
  const { number, title, body } = options;
  if (!isNumber(number)) return failure("updatePullRequest needs args.number, the pull request's number.");
  if (title === undefined && body === undefined) return failure("updatePullRequest needs args.title or args.body.");
  if (title !== undefined && (typeof title !== "string" || title.trim() === "")) return failure("A title must be text.");
  if (body !== undefined && typeof body !== "string") return failure("A body must be text.");
  const url = await remoteUrl(fs, dir, options);
  const repo = url === undefined ? undefined : pullRequestTarget(url);
  if (repo === undefined) return failure("Pull requests are on github.com only (https://github.com/<owner>/<repo>).");
  const made = await updatePullRequest(context, repo, number, {
    ...(title === undefined ? {} : { title: title.trim() }),
    ...(body === undefined ? {} : { body }),
  });
  const shown = { pullRequest: { url: String(made.html_url), number: made.number, title: made.title } };
  return { output: [{ type: "text" as const, text: render(shown).text }], details: jsonSafe(shown) as any };
}

/** What a refused push to github.com needs. */
const NEEDS_TOKEN =
  "GitHub refused the push. Save a GitHub token with Contents read and write access to this repository in Settings → Secrets " +
  "(save it again if it was saved in an earlier version of PiDroid), then try again.";

/** The address `options` pushes to or fetches from: `options.url`, else the configured remote's. */
async function remoteUrl(fs: ReturnType<typeof envFs>, dir: string, options: Record<string, any>): Promise<string | undefined> {
  if (typeof options.url === "string") return options.url;
  const remote: string = options.remote ?? "origin";
  return (await git.getConfig({ fs, dir, path: `remote.${remote}.url` })) ?? undefined;
}

/** Whether `url` is on github.com. */
function isGitHub(url: string | undefined): boolean {
  try {
    return url !== undefined && new URL(url).origin === "https://github.com";
  } catch {
    return false;
  }
}

/** Removes everything inside `dir`, keeping `dir`. */
async function emptyDir(env: ExecutionEnv, dir: string, context: Context): Promise<Result<void, FileError>> {
  const entries = await env.listDir(dir, context);
  if (!entries.ok) return entries;
  for (const e of entries.value) {
    const gone = await env.remove(e.path, { recursive: true, force: true }, context);
    if (!gone.ok) return gone;
  }
  return { ok: true, value: undefined } as Result<void, FileError>;
}

/** The short name of branch `ref` (`refs/heads/x` is `x`). */
function branchName(ref: string): string {
  return ref.startsWith("refs/heads/") ? ref.slice("refs/heads/".length) : ref;
}

/**
 * What a pull request for a push needs, found before the push: the repository, the branch the push puts on the remote
 * and the remote's default branch (its HEAD symref, `main` if it does not say).
 */
async function planPullRequest(
  http: ReturnType<typeof fetchHttp>,
  dir: string,
  fs: ReturnType<typeof envFs>,
  options: Record<string, any>,
): Promise<{ target: string; head: string; base: string }> {
  if (options.delete) throw new Refused("A pull request cannot be opened for a delete.");
  const url = await remoteUrl(fs, dir, options);
  const target = url === undefined ? undefined : pullRequestTarget(url);
  if (url === undefined || target === undefined) throw new Refused("A pull request can only be opened for a github.com remote (https://github.com/<owner>/<repo>).");
  const local: string | undefined = options.ref || (await git.currentBranch({ fs, dir, fullname: false })) || undefined;
  // As isomorphic-git picks the remote ref: `remoteRef`, else the branch's configured upstream name, else its own.
  const upstream = local === undefined ? undefined : await git.getConfig({ fs, dir, path: `branch.${local}.merge` });
  const named: string | undefined = options.remoteRef || upstream || local;
  if (named === undefined) throw new Refused("There is no branch to open a pull request from.");
  const head = branchName(named);
  let base = "main";
  try {
    const info = await git.getRemoteInfo({ http, url });
    const symref = info.HEAD;
    if (typeof symref === "string" && symref.startsWith("refs/heads/")) base = symref.slice("refs/heads/".length);
  } catch {
    // The remote did not say; `main` is the usual default.
  }
  return { target, head, base };
}

export const Git = defineExtension({ name: "git", tools: [tool] });
