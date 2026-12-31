// The `git` built-in: one tool that runs isomorphic-git (https://isomorphic-git.org/docs/en/alphabetic) on a directory
// of the conversation's file system. `pidroid:files` gives isomorphic-git its `fs` over the call's `ExecutionEnv`, `http.ts`
// its `http` over the global `fetch` (so the normal `net` grants and cards apply, and the GitHub token is only ever the
// placeholder egress swaps). What isomorphic-git does only for a repository that fits in memory, this folder does itself:
// it reads packs (`objects.ts`) and stores fetched ones (`receive.ts`), checks a clone out (`checkout.ts`), keeps the
// index (`git-index.ts`, `add.ts`) and makes what a push sends (`trees.ts`, `pack-write.ts`).
//
// The tool is generic: it works on any directory, and the remote's own rules (branch protection, permissions) decide what
// a push may do. Approvals govern the rest: a call declares `read` and `write` on the files in the directory and the page requests it
// makes to the remote (the ref advertisement and the upload-pack or receive-pack service), so a grant for fetching from a
// repository does not cover pushing to it. A force push or remote delete declares one more request, for this
// extension's own permission `/ext/git/force-push/<the repository's address>`: no other grant covers it, so the user
// is asked, unless they chose on that card to allow such pushes to the repository. Only this tool's declaration asks:
// code that makes its own requests needs no more than a permission to push.
import { defineExtension, defineTool, hook, ToolTask } from "@earendil-works/pi-durable";
import { withoutAbortSignal, type Context } from "@earendil-works/chord/context";
import { bool, num, obj, opt, str, unknown, type Static } from "@earendil-works/pi-schema";
import type { ExecutionEnv, FileError, Result } from "@earendil-works/pi-durable/env";
import git from "isomorphic-git";
import { extRequest, fsFolderRequest, netRequest, type Declarations, type Request } from "pidroid:permissions";
import { posix } from "node:path";
import { envFs, type NodeFsPromises } from "pidroid:files";
import { addKeepingSymlinks, addPaths, onlyPath, pathInTree } from "./add.ts";
import { checkoutNew, type Skipped } from "./checkout.ts";
import { isStorageFull, must, Pages, TooLarge } from "./files.ts";
import { compareBytes, emptyIndex, Entries, updateIndex } from "./git-index.ts";
import { fetchHttp } from "./http.ts";
import { checkIndex, guardedFs, TooLargeForIso, uploadPackHttp, withIndex, withUser, Writes } from "./iso.ts";
import type { Repo } from "./loose.ts";
import { EMPTY_TREE, ObjectStore, ObjectTooLarge } from "./objects.ts";
import { pack, packObjects } from "./pack-write.ts";
import { fetchTurns, largeJob, Pace, repoTurns, WAITING } from "./pace.ts";
import { receivePack, type Base, type Progress } from "./receive.ts";
import { checkFiles, checkMerged, checkTree, newObjects, pathOf, tooLargeToWrite, treeAt, treeOfIndex } from "./trees.ts";
import { mergeTree, type Advice, type Conflicted, type MergeArgs, type MergeFile } from "./merge.ts";
import { apply, blockedError, plan, type SwitchOptions } from "./switch.ts";
import { Changes, MOVES_LAST } from "./stopped.ts";
import { listPaths, Page, resetPaths, statusRows, type Row } from "./status.ts";
import { stashRefusal } from "./stash.ts";
import { definePiDroidExtension } from "pidroid:extension";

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
/** The most a script gets as `result`, and the most result text a call that is not the model's returns. */
const MAX_OUTPUT_BYTES = 256 * 1024;
/**
 * The most bytes of a result or an error that the model reads, notes included. It protects the model's context, and
 * stands under Pi Durable's cut of a tool's output (`DEFAULT_MAX_BYTES`, 50 KB, which it does not export), which goes
 * back to the last newline: a result is one line behind the untrusted frame's blank one, so over that the model reads
 * none of it. The 2 KiB between are for the frame, of under 200 bytes (`UNTRUSTED_FRAME`), with room to spare.
 */
const MODEL_BYTES = 48 * 1024;
/** How much of the end of an error too long for the model is kept, as the advice is often there. */
const ERROR_END_BYTES = 2 * 1024;
/**
 * The most bytes of a list's entries in one page, as JSON, for the model and for a script: what `MODEL_BYTES` and
 * `MAX_OUTPUT_BYTES` leave after the notes, so that the text never cuts a page and its next one skips nothing. A note
 * names a path, of up to 4,096 bytes, and two to six times that when escaped. So the model's figure is Pi Durable's 50 KB less the
 * 2 KiB for the frame and 10 KiB for the note.
 */
const MODEL_PAGE_BYTES = 38 << 10;
const SCRIPT_PAGE_BYTES = 240 << 10;

class Refused extends Error {}

const utf8Length = (text: string): number => new TextEncoder().encode(text).length;

/** The start of `bytes`, at most `length` of it, without a character cut in two. */
const utf8Start = (bytes: Uint8Array, length: number): string =>
  new TextDecoder().decode(bytes.subarray(0, length), { stream: length < bytes.length });

/** `result`, an error, with the middle of a text that is too long for the model left out. */
function errorForModel<T extends ReturnType<typeof failure>>(result: T): T {
  const bytes = new TextEncoder().encode(result.output.map(o => o.text).join(""));
  if (bytes.length <= MODEL_BYTES) return result;
  const mark = `\n[truncated: the message is ${bytes.length} bytes; its middle is left out.]\n`;
  let end = bytes.length - ERROR_END_BYTES;
  // Past the rest of a character.
  while ((bytes[end]! & 0xc0) === 0x80) end++;
  const text = utf8Start(bytes, MODEL_BYTES - ERROR_END_BYTES - utf8Length(mark)) + mark + new TextDecoder().decode(bytes.subarray(end));
  return { ...result, output: [{ type: "text" as const, text }] };
}

function failure(text: string) {
  return { output: [{ type: "text" as const, text }], isError: true };
}

function isObject(v: unknown): v is Record<string, unknown> {
  return v !== null && typeof v === "object" && !Array.isArray(v);
}

/** The commits `log` gives when no `depth` is asked for, and the most it gives. */
const LOG_COMMITS = 1000;
const LOG_MAX = 10_000;

/** The longest ref a force push or remote delete names. */
const MAX_REF_CHARS = 300;
/** The most characters of the line Settings lists a force-push permission under. */
const MAX_LISTED_CHARS = 200;

/** `text`, cut to what Settings lists with an ellipsis. */
function clipped(text: string): string {
  const chars = [...text];
  return chars.length <= MAX_LISTED_CHARS ? text : `${chars.slice(0, MAX_LISTED_CHARS - 1).join("")}\u2026`;
}

/**
 * The request a push that `force` or `delete` is set for declares besides its ordinary ones: this extension's permission
 * for the repository, on a path of its scheme, host and each segment of its address. Throws on an address no card can
 * name (an empty segment, or one too deep or long).
 */
function destructivePushRequest(args: Record<string, unknown>): Request {
  const at = new URL(args.url as string);
  const repository = at.pathname.replace(/\/+$/, "");
  const address = `${at.protocol}//${at.host}${repository}`;
  const { kind, name } = refName(args.remoteRef as string);
  return extRequest("call", ["force-push", at.protocol.slice(0, -1), at.host, ...repository.split("/").slice(1)], {
    title: "Delete or overwrite branches and tags",
    rows: [
      ["repository", address],
      [`${kind} to ${args.delete ? "delete" : "overwrite"}`, name],
    ],
    covers: "Every force push to, and delete of, any branch or tag in this repository. Such changes may not be reversible.",
    listed: clipped(`Delete or overwrite branches and tags in ${address}`),
  });
}

/** The kind and short name of `ref`, a full branch or tag name (`refs/heads/x` is the branch `x`). */
function refName(ref: string): { kind: "branch" | "tag"; name: string } {
  const tags = "refs/tags/";
  return ref.startsWith(tags) ? { kind: "tag", name: ref.slice(tags.length) } : { kind: "branch", name: ref.slice("refs/heads/".length) };
}

/** The card's account of a force push or a remote delete; `undefined` for any other call. */
function says(args: Record<string, unknown>): string | undefined {
  const a = args.args;
  if (!isObject(a) || args.op !== "push" || !(a.force || a.delete) || !isFullRef(a.remoteRef)) return undefined;
  const { kind, name } = refName(a.remoteRef);
  const named = `${kind} ${name}`;
  return a.delete ? `Delete remote ${named}` : `Force push to ${named}`;
}

/**
 * Why a call asks for pull request work, which is the `github` tool's, not this one's; `undefined` for any other call.
 * Calls written for PiDroid 2.2.0 ask for it here.
 */
function pullRequestRefusal(op: unknown, args: unknown): string | undefined {
  if (op === "updatePullRequest") {
    return 'Pull requests are the `github` tool\'s: call it with op "updatePullRequest", repository (owner/name), number, and title and/or body.';
  }
  if (isObject(args) && args.pullRequest !== undefined) {
    return (
      "`git` does not open pull requests, so nothing was pushed. Push without args.pullRequest, then call the `github` " +
      'tool with op "openPullRequest", repository (owner/name), head, base, title and body.'
    );
  }
  return undefined;
}

/**
 * Whether `v` is the full name of a branch or tag that a card can name: none of the characters git bars from a ref name
 * (https://git-scm.com/docs/git-check-ref-format), no space of any kind, and not too long.
 */
function isFullRef(v: unknown): v is string {
  return typeof v === "string" && [...v].length <= MAX_REF_CHARS && /^refs\/(heads|tags)\/[^\x00-\x20\x7f\s~^:?*[\\]+$/.test(v);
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
      netRequest("POST", url as string);
    } catch {
      shown = false;
    }
  }
  if (!shown) return "A force push or a remote delete needs args.url, an http(s) address with no user name or password, so the user is asked about it first.";
  if (!isFullRef(remoteRef)) return "A force push or a remote delete needs args.remoteRef, the full name of the remote branch or tag (refs/heads/<name>), so the card names it.";
  try {
    destructivePushRequest(options);
  } catch {
    return "A force push or a remote delete needs args.url, a repository address PiDroid can name on its card: no empty part in its path (//), and not too deep or long.";
  }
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

export const permissions: Declarations = {
  git: {
    untrustedContent: true,
    requests: (args, { cwd }) => {
      if (typeof args.dir !== "string") return [];
      const dir = posix.resolve(cwd, args.dir);
      // A call `execute` refuses raises no card.
      if (pullRequestRefusal(args.op, args.args) !== undefined) return [];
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
            requests.push(destructivePushRequest(a));
          }
        } catch {
          // A URL Rust would refuse is refused again when the call fetches it.
        }
      }
      return requests;
    },
    says,
  },
};

/** `bytes` as `{ text }` when it is valid UTF-8, else `{ base64 }`; only the start of what is too long to show. */
function bytesJson(bytes: Uint8Array): { text: string } | { base64: string } {
  const shown = bytes.subarray(0, MAX_OUTPUT_BYTES);
  try {
    // A character cut in two at the end is left out.
    return { text: new TextDecoder("utf-8", { fatal: true }).decode(shown, { stream: shown.length < bytes.length }) };
  } catch {
    let binary = "";
    for (let i = 0; i < shown.length; i += 0x8000) binary += String.fromCharCode(...shown.subarray(i, i + 0x8000));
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

/** The size of the longest `Uint8Array` in `value`, itself or one level down (`readBlob`'s `blob`). */
function longestBytes(value: unknown): number {
  if (value instanceof Uint8Array) return value.length;
  return isObject(value) ? Math.max(0, ...Object.values(value).map(v => (v instanceof Uint8Array ? v.length : 0))) : 0;
}

/** How to call again for a result under the cap, by command. */
const NARROW = new Map([
  ["log", "Pass a smaller `depth`, or `filepath`."],
  ["readTree", "Pass `filepath` to list a folder inside it."],
  ["listServerRefs", "Pass `prefix`."],
  ["listRefs", "Pass a longer `filepath`."],
  ["listTags", "Call listRefs with a longer `filepath`, such as refs/tags/v2."],
  ["listBranches", "Call listRefs with a longer `filepath`, such as refs/heads/feature."],
  ["getRemoteInfo", "Call listServerRefs with a `prefix`."],
  ["getRemoteInfo2", "Call listServerRefs with a `prefix`."],
  ["readBlob", "For a file of the work tree, read it in parts with `read` or search it with `grep`."],
  ["readObject", "For a file of the work tree, read it in parts with `read` or search it with `grep`."],
]);

/**
 * `value` as JSON for a caller. `json` is what a script gets as `result`, absent when over `MAX_OUTPUT_BYTES`. `text` is
 * whole when it is at most `most` bytes, else a note and its start, together at most `most` for the model. `absent` says
 * why there is no `json`.
 */
function render(op: string, value: unknown, forModel: boolean, before: number): { text: string; json?: unknown; absent?: string } {
  const text = JSON.stringify(jsonSafe(value)) ?? "null";
  // Read back from the text, so it is plain JSON: a number JSON lacks (a malformed commit's NaN timestamp) is null.
  const json: unknown = JSON.parse(text);
  const bytes = new TextEncoder().encode(text);
  const file = longestBytes(value);
  const fits = bytes.length <= MAX_OUTPUT_BYTES && file <= MAX_OUTPUT_BYTES;
  // A file over `MAX_OUTPUT_BYTES` is cut before it is encoded, so only its own size is known.
  const whole =
    file > MAX_OUTPUT_BYTES ? `the file is ${file} bytes` : `the result is ${bytes.length} bytes${file > 0 ? ` (the file is ${file})` : ""}`;
  const narrow = NARROW.get(op) ?? "Call with arguments that return less.";
  const absent = fits ? {} : { absent: `\`result\` is absent: ${whole}, and \`result\` holds at most ${MAX_OUTPUT_BYTES}. ${narrow}` };
  const result = fits ? { json } : absent;
  const most = forModel ? MODEL_BYTES - before : MAX_OUTPUT_BYTES;
  if (bytes.length <= most && file <= MAX_OUTPUT_BYTES) return { text, ...result };
  const cut = (shown: number): string => `[truncated: ${whole}; only the first ${shown} bytes of the result are shown. ${narrow}] `;
  // The note counts against the model's limit. Its number has no more digits than `most`.
  const shown = forModel ? most - utf8Length(cut(most)) : most;
  return { text: cut(shown) + utf8Start(bytes, shown), ...result };
}

const resultSchema = obj({
  result: opt(unknown({ description: "The command's return value (bytes as {text} or {base64}; null when it returns nothing). Absent when over 256 KiB." })),
  truncated: bool({ description: "Something is left out: `result` as a whole, or all but some entries of a list in it. Narrow the request, or ask for the next page where the command has pages." }),
  note: opt(str({ description: "Why `result` is absent: its size, and how to ask for less." })),
  total: opt(num({ description: "statusMatrix and listFiles: how many entries the whole list has. For the next page pass `after`, the path of the last entry here." })),
  checked: opt(num({ description: "statusMatrix: how many files were checked. Those that did not change are not listed." })),
});

/**
 * A successful call's result: the model reads `value` as JSON text, after `note`, and a script gets it as `result`.
 * `capped` says that `value` already holds only part of a list.
 */
function success(op: string, forModel: boolean, value: unknown, { note, capped = false, counts }: { note?: string; capped?: boolean; counts?: { total: number; checked?: number } } = {}) {
  const before = note === undefined ? "" : `${note} `;
  const { text, json, absent } = render(op, value, forModel, utf8Length(before));
  const structuredOutput: Static<typeof resultSchema> & { result?: any } =
    absent === undefined ? { result: json, truncated: capped, ...counts } : { truncated: true, note: absent };
  return {
    // The note first, and no newline after it, as the JSON is one line.
    output: [...(before === "" ? [] : [{ type: "text" as const, text: before }]), { type: "text" as const, text }],
    structuredOutput,
    ...(json === undefined || json === null ? {} : { details: json as any }),
  };
}

/** The longest isomorphic-git runs between pauses ([`progressTo`]). */
const PAUSE_EVERY_MS = 100;
/** How often progress is told, but for a new phase. */
const REPORT_EVERY_MS = 200;

/** The phases of git and its server that the call's row words differently. */
const PLAIN_PHASES = new Map([
  ["Enumerating objects", "Preparing"],
  ["Counting objects", "Preparing"],
  ["Compressing objects", "Preparing"],
  ["Writing objects", "Sending"],
  ["Receiving objects", "Receiving"],
  ["Linking deltas", "Sorting"],
  ["Resolving deltas", "Unpacking"],
  ["Writing the index", "Saving"],
  ["Analyzing workdir", "Finding files"],
  ["Updating workdir", "Writing files"],
]);

/** The depth that asks a server for all of the history a shallow repository lacks: what git's `--unshallow` sends. */
const WHOLE_HISTORY = 2147483647;

/** From this many on, a percent can take half a minute, so the count is shown too. */
const COUNTED = 1_000_000;

/** Progress as it follows the folder on the call's row: "· Receiving 45%", or "· Receiving 45% (5,412,007 of 12,026,791)". */
export function said(phase: string, loaded: number, total: number | undefined): string {
  const words = `· ${PLAIN_PHASES.get(phase) ?? phase}`;
  if (!total) return words;
  const n = Math.min(loaded, total);
  const counted = (count: number): string => String(count).replace(/\B(?=(\d{3})+$)/g, ",");
  return `${words} ${Math.floor((100 * n) / total)}%${total < COUNTED ? "" : ` (${counted(n)} of ${counted(total)})`}`;
}

/**
 * Progress for the tool call's details: `tell` for the tool's own work, `onProgress` for isomorphic-git's. isomorphic-git
 * awaits its callback between steps of a checkout, so a timer's promise there now and then lets the runtime do other
 * work, which stops JavaScript that runs for more than a couple of seconds of CPU without returning to it.
 */
function progressTo(report: (value: { phase: string; loaded: number; total?: number; progress: string }) => Promise<void>) {
  let last = 0;
  let paused = 0;
  let phase = "";
  const tell: Progress = (now, loaded, total) => {
    const time = Date.now();
    if (now === phase && time - last < REPORT_EVERY_MS) return;
    phase = now;
    last = time;
    report({ phase, loaded, ...(total === undefined ? {} : { total }), progress: said(phase, loaded, total) }).catch(() => {});
  };
  const onProgress = (e: { phase: string; loaded: number; total?: number }): Promise<void> | undefined => {
    tell(e.phase, e.loaded, e.total);
    const time = Date.now();
    if (time - paused < PAUSE_EVERY_MS) return undefined;
    paused = time;
    return new Promise(resolve => setTimeout(resolve, 0));
  };
  return { tell, onProgress };
}

/**
 * The git folder of the work tree `dir`: `.git`, or the folder a `.git` file names in a submodule or a linked work tree
 * (https://git-scm.com/docs/gitrepository-layout).
 */
async function gitFolder(env: ExecutionEnv, context: Context, dir: string): Promise<string> {
  const path = `${dir}/.git`;
  const info = await env.fileInfo(path, context);
  if (!info.ok || info.value.kind !== "file") return path;
  const named = /^gitdir: (.*?)\s*$/.exec(must(await env.readTextFile(path, context)))?.[1];
  return named === undefined ? path : posix.resolve(dir, named);
}

/** The file in the git folder that is there until the clone is complete. */
const UNFINISHED = "pidroid-clone";

/** Whether `gitdir` is of a clone that did not finish. */
async function isUnfinished(env: ExecutionEnv, context: Context, gitdir: string): Promise<boolean> {
  return must(await env.exists(`${gitdir}/${UNFINISHED}`, context));
}

/**
 * Runs `clone` in the folder `dir`, which is new, empty or has a clone that did not finish. When it fails or is stopped,
 * what it made is removed: the folder if it was new, else what is in it.
 */
async function intoNewFolder<T>(env: ExecutionEnv, context: Context, dir: string, clone: () => Promise<T>): Promise<T> {
  const mark = `${dir}/.git/${UNFINISHED}`;
  const existing = must(await env.exists(dir, context));
  if (existing) {
    if (must(await env.fileInfo(dir, context)).kind !== "directory") throw new Refused(`${dir} exists and is not a folder; clone into an empty or new folder.`);
    if (must(await env.listDir(dir, context)).length > 0) {
      if (!must(await env.exists(mark, context))) throw new Refused(`${dir} already has files; clone into an empty or new folder.`);
      must(await emptyDir(env, dir, context));
    }
  }
  try {
    // Made here with its missing parents, which isomorphic-git would make one by one outside the folder the call asked
    // for.
    must(await env.createDir(dir, { recursive: true }, context));
    must(await env.writeFile(mark, "", context));
    const result = await clone();
    must(await env.remove(mark, { force: true }, context));
    return result;
  } catch (e) {
    const cleanup = withoutAbortSignal(context);
    const cleaned = existing ? await emptyDir(env, dir, cleanup) : await env.remove(dir, { recursive: true, force: true }, cleanup);
    if (!cleaned.ok) {
      const why = e instanceof Error ? e.message : String(e);
      throw new Refused(`${why} The partial clone in ${dir} could not be removed: ${cleaned.error.message}`);
    }
    throw e;
  }
}

/** The commands that write the files of a commit into the work tree. */
const WRITES_FILES = new Set(["checkout", "stash"]);

/** `e` with the path of the file it is about, looked for in the commits that a command with `options` may write. */
async function named(e: ObjectTooLarge, fs: { promises: NodeFsPromises; objects: ObjectStore }, dir: string, options: Record<string, any>, pace: Pace): Promise<Error> {
  const roots: string[] = [];
  const branch = options.ref ?? (await git.currentBranch({ fs, dir }).catch(() => undefined));
  for (const ref of ["HEAD", "FETCH_HEAD", options.ours, options.oid, options.theirs, branch && `refs/remotes/${options.remote ?? "origin"}/${branch}`, options.ref]) {
    if (typeof ref !== "string") continue;
    try {
      const oid = await git.expandOid({ fs, dir, oid: ref }).catch(() => git.resolveRef({ fs, dir, ref }));
      roots.push((await git.readCommit({ fs, dir, oid })).commit.tree);
    } catch {
      // Not every one of them exists.
    }
  }
  const path = await pathOf(fs.objects, roots, e.oid, pace);
  return path === undefined ? e : tooLargeToWrite(path);
}

/** The commits in the git folder whose parents were left out of a fetch. */
async function shallowCommits(env: ExecutionEnv, context: Context, gitdir: string): Promise<Set<string>> {
  const text = await env.readTextFile(`${gitdir}/shallow`, context);
  if (!text.ok && text.error.code === "not_found") return new Set();
  return new Set(must(text).split("\n").filter(line => line !== ""));
}

/** The tree of the commit that `ref` names; `undefined` when there is none. */
async function treeOf(fs: IsoBase["fs"], dir: string, ref: string): Promise<string | undefined> {
  try {
    return await treeAt(fs.objects, await git.resolveRef({ fs, dir, ref }));
  } catch (e) {
    if (e instanceof git.Errors.NotFoundError) return undefined;
    throw e;
  }
}

/**
 * Refuses a command that is isomorphic-git's when it would not have memory for the files it loads: those of the index and
 * of the last commit, which stand for the work tree too, and those it goes to.
 */
async function checkLoaded(repo: Repo, fs: IsoBase["fs"], op: string, options: Record<string, any>): Promise<void> {
  const { dir } = repo;
  if (op === "updateIndex" || (op === "checkout" && options.noCheckout)) return;
  const only = options.filepaths === undefined || op === "stash" ? undefined : pathsInTree(dir, options.filepaths);
  const ref = String(options.ref || options.commit || "HEAD");
  const to = (await treeOf(fs, dir, ref)) ?? (op === "checkout" ? await treeOf(fs, dir, `refs/remotes/${options.remote ?? "origin"}/${ref}`) : undefined);
  await checkForIso(repo, fs, to, only, op !== "statusMatrix");
}

/**
 * The `filepaths` to give isomorphic-git's checkout of `ref`. It removes what is under them and not in the commit, which
 * git does not: when the index has such a file, these are the commit's own files under them.
 */
async function restorable(fs: IsoBase["fs"], dir: string, ref: string, remote: string, filepaths: unknown): Promise<string[]> {
  const paths = pathsInTree(dir, filepaths);
  const tree = (await treeOf(fs, dir, ref)) ?? (await treeOf(fs, dir, `refs/remotes/${remote}/${ref}`));
  // isomorphic-git says what is missing.
  if (tree === undefined) return paths;
  const under = (file: string): boolean => paths.some(p => p === "" || file === p || file.startsWith(`${p}/`));
  const committed = await git.listFiles({ fs, dir, ref: tree });
  const there = new Set(committed);
  const index = await git.listFiles({ fs, dir });
  return index.every(file => there.has(file) || !under(file)) ? paths : committed.filter(under);
}

/** The bytes of the file at `path`, in pieces. */
async function* fileBytes(env: ExecutionEnv, context: Context, path: string): AsyncGenerator<Uint8Array> {
  const piece = 256 << 10;
  const pages = await Pages.open(env, path, context, piece, 1);
  try {
    for (let at = 0; at < pages.size; at += piece) yield await pages.read(at, at + piece);
  } finally {
    await pages.close();
  }
}

const commands = defineTool({
  name: "git",
  subject: ({ op, dir }) => ({ op, dir }),
  description:
    "Run a git operation with isomorphic-git (https://isomorphic-git.org/docs/en/alphabetic) on the repository in `dir`, a " +
    "folder of the file system (relative paths are from the working directory). `op` is the name of any isomorphic-git " +
    "command, for example clone, fetch, pull, merge, cherryPick, commit, add, remove, status, statusMatrix, branch, checkout, " +
    "push, log, listBranches, resolveRef, readBlob, init, tag. `args` are that command's options as JSON, for example " +
    "{url, ref} for clone or {message} for commit; options that are functions (`walk`, `filter`, callbacks) cannot be " +
    "passed. `fs`, `http`, `dir`, `gitdir`, `onAuth` and `corsProxy` are supplied by the tool and refused if given. The result is the " +
    "command's return value as JSON (file contents as {text} or {base64}). Outside code mode you read at most 48 KiB: a longer result shows its start after a `[truncated: ...]` note that says how to ask for less. In code mode, no `result` with `truncated: true` means it was too big: ask for less. `result` holds up to 256 KiB, and a `note` says why it is absent. `log` gives the newest 1,000 " +
    "commits unless `depth` asks for more, up to 10,000. `statusMatrix` lists only the files that changed, not every file: one it leaves out is " +
    "unchanged. `statusMatrix` and `listFiles` give a long list in pages: pass `after`, the last path you got, for the next. `clone` needs `url`, " +
    "refuses a folder that already has files, and defaults to one branch and depth 1. `depth: 0` clones the whole history: for a large repository that takes far longer and " +
    "far more storage, up to hours, and starts again from nothing when it is interrupted, so ask for it only when the history is needed. `fetch` with `depth: 0` gets the rest of the history of a shallow clone, at the same cost. `merge`, `pull` and `cherryPick` also change the files and the index, before the " +
    "branch moves, and one that was stopped can be run again; with `abortOnConflict: false` `merge` and `cherryPick` write conflicts out, " +
    "and `abortMerge` undoes that. When such a call was stopped, `abortMerge` leaves files the merge had already written: run the same call again first, then `abortMerge`. `stash` works up to 10,000 files. Commits are by " +
    "\"PiDroid agent\" unless `args.author` is given. Credentials: a github.com remote is signed in with the user's " +
    "GitHub token (Settings → Secrets); other hosts get none. Pass `args.url` to commands that reach a remote so the " +
    "user is asked about that host up front. Before pushing a new branch from PiDroid's own source folder, `fetch` " +
    "as its own-code guide says, or the whole tree is uploaded. `push` may be forced with `args.force: true` or may delete a remote branch " +
    "with `args.delete: true`; both need `url` and `remoteRef` (the full name, refs/heads/<branch>), the user is " +
    "asked about such a call whatever other access they have given, unless they allowed these for that repository, and the remote's branch protection still applies. Pull requests are not this tool's: use `github`. " +
    "To rebase: check the new base out on a new branch " +
    "(`fetch` it first only when it is not in the repository yet), `cherryPick` each local commit onto it (oldest " +
    "first), then move the branch there.",
  parameters: obj({
    op: str({ description: "An isomorphic-git command, such as clone, commit or push." }),
    dir: str({ description: "The repository's folder." }),
    args: opt(unknown({ description: "The operation's options, an object." })),
  }),
  structuredOutputSchema: resultSchema,
  deferred: true,
  replay: "unsafe",
  execute: async (input, api, context: Context) => {
    const op = input.op;
    const forModel = api.caller === "model";
    const pageBytes = forModel ? MODEL_PAGE_BYTES : SCRIPT_PAGE_BYTES;
    const elsewhere = pullRequestRefusal(op, input.args);
    if (elsewhere !== undefined) return failure(elsewhere);
    if (!isCommand(op)) return failure(`${JSON.stringify(op)} is not an isomorphic-git command. Use a function from https://isomorphic-git.org/docs/en/alphabetic.`);
    const raw: unknown = input.args ?? {};
    if (!isObject(raw)) return failure("args must be an object.");
    for (const key of RESERVED) {
      if (Object.hasOwn(raw, key)) return failure(`args.${key} is supplied by the tool and cannot be given.`);
    }
    const given = api.env;
    if (given === undefined) return failure("No execution environment is configured.");
    let env = given;
    const signal = context.abortSignal ?? new AbortController().signal;
    let pushesToGitHub = false;
    let store: ObjectStore | undefined;
    let ended = (): void => {};
    const changes = MOVES_LAST.has(op) ? new Changes() : undefined;
    try {
      // The same folder the approval declaration names.
      const abs = await env.absolutePath(input.dir, context);
      if (!abs.ok) return failure(abs.error.message);
      const dir = abs.value;
      const options: Record<string, any> = { ...raw };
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
      const { tell, onProgress } = progressTo(v => api.details(v, context));
      const gitdir = await gitFolder(env, context, dir);
      if (changes !== undefined) env = changes.watch(env, dir, gitdir);
      const pace = new Pace(signal);
      const writes = new Writes();
      const objects = (store = await ObjectStore.open(env, context, gitdir, pace, () => writes.room()));
      const fs = { promises: guardedFs(envFs(env, context).promises, env, context, gitdir, writes), objects };
      const stored: Base = async (oid, start) => {
        if (!(await objects.has(oid))) return false;
        await objects.stream(oid, start);
        return true;
      };
      const receive = (pack: AsyncIterator<Uint8Array>) => receivePack(env, context, gitdir, pack, stored, pace, tell);
      const http = uploadPackHttp(fetchHttp(signal), receive, tell, signal);
      // An empty `corsProxy` also stops isomorphic-git reading `http.corsProxy` from the repository's config, which would
      // send the requests to a host no card names.
      const base = { fs, http, dir, cache: {}, onProgress, corsProxy: "" };
      const identity = IDENTITY[op] ?? [];
      const author = options.author ?? AGENT;
      for (const key of identity) options[key] ??= key === "committer" || key === "author" ? author : AGENT;
      const waiting = () => tell(WAITING, 0);
      if (op === "fetch" && options.depth === 0) options.depth = WHOLE_HISTORY;
      if (op === "clone") {
        if (typeof options.url !== "string") return failure("clone needs args.url.");
        options.singleBranch ??= true;
        options.depth ??= 1;
        if (options.depth === 0) delete options.depth;
        const clone = async (): Promise<unknown> => {
          tell("Connecting", 0);
          await git.clone({ ...base, ...options, noCheckout: true } as any);
          if (options.noCheckout) return null;
          const head = await git.resolveRef({ fs, dir, ref: "HEAD" }).catch(e => {
            // The remote has no commit yet.
            if (e instanceof git.Errors.NotFoundError) return undefined;
            throw e;
          });
          if (head === undefined) return null;
          const { commit } = await git.readCommit({ fs, dir, oid: head });
          return leftOut(await largeJob(signal, () => checkoutNew(env, context, objects, dir, gitdir, commit.tree, pace, tell), waiting)) ?? null;
        };
        const result = await repoTurns.run(gitdir, signal, () => intoNewFolder(env, context, dir, clone));
        return success(op, forModel, result, { capped: isCapped(result) });
      }
      if (await isUnfinished(env, context, gitdir)) {
        // One that is still under way ends first.
        await repoTurns.run(gitdir, signal, async () => {});
        if (await isUnfinished(env, context, gitdir)) return failure(`The clone in ${dir} did not finish. Clone it again.`);
      }
      if (op === "push") pushesToGitHub = isGitHub(await remoteUrl(fs, dir, options));
      const own = LEAVES_LINE_ENDINGS.has(op) && (await convertsLines(fs, dir)) ? undefined : OWN.get(op);
      const repo: Repo = { env, context, dir, gitdir, store: objects, pace, changes };
      if (own !== undefined) {
        const result = await repoTurns.run(gitdir, signal, () => own(repo, base, options, tell, pageBytes));
        return result instanceof Listed ? listed(op, forModel, result) : success(op, forModel, result, { capped: isCapped(result) });
      }
      if (LOADS_INDEX.has(op)) await checkLoaded(repo, fs, op, options);
      if (op === "indexPack") {
        if (typeof options.filepath !== "string") return failure("indexPack needs args.filepath, the pack's path in the folder.");
        const pack = fileBytes(env, context, posix.resolve(dir, options.filepath));
        const made = await largeJob(signal, () => receive(pack).finally(() => pack.return(undefined)), waiting);
        const result = { packfile: made === undefined ? null : `${made.path.slice(gitdir.length + 1)}.pack`, objects: made?.objects ?? 0 };
        return success(op, forModel, result);
      }
      if (op === "packObjects") {
        if (!Array.isArray(options.oids)) return failure("packObjects needs args.oids, a list of object ids.");
        const saving: Progress = (phase, loaded, total) => tell(phase === "Writing objects" ? "Compressing objects" : phase, loaded, total);
        return success(op, forModel, await packObjects(env, context, gitdir, pack(objects, options.oids.map(String), pace, saving), options.write === true));
      }
      let note: string | undefined;
      let result: unknown;
      if (op === "log") {
        const most = typeof options.depth === "number" && options.depth > 0 ? Math.min(options.depth, LOG_MAX) : LOG_COMMITS;
        const commits = await git.log({ ...base, ...options, depth: most + 1 } as any);
        if (commits.length > most && most !== options.depth) {
          note = most < LOG_MAX ? "Only the newest 1,000 commits are shown. Pass `depth` for more." : "Only the newest 10,000 commits are shown.";
        }
        result = commits.slice(0, most);
      } else {
        let files: unknown = fs;
        const reads = {
          read: (oid: string) => objects.read(oid),
          has: (oid: string) => objects.has(oid),
          expand: (prefix: string) => objects.expand(prefix),
        };
        if (op === "push") {
          /** Waits for the turn of a large job, and keeps it until this call ends. */
          const enlarge = () => new Promise<void>((go, fail) => {
            const end = new Promise<void>(resolve => (ended = resolve));
            largeJob(signal, () => (go(), end), waiting).catch(fail);
          });
          files = {
            ...fs,
            objects: {
              ...reads,
              newObjects: async (commits: Set<string>, known: string[]) => newObjects(objects, commits, known, await shallowCommits(env, context, gitdir), pace, enlarge),
              // One part of the request's body, which `http.ts` opens when it sends it.
              pack: (oids: string[]) => [pack(objects, oids, pace, tell)],
            },
          };
        }
        // stash takes who it is by from the config only, which in a clone names nobody.
        if (op === "stash" && (await git.getConfig({ fs, dir, path: "user.name" })) === undefined) {
          const email = await git.getConfig({ fs, dir, path: "user.email" });
          files = { ...fs, promises: withUser(fs.promises, gitdir, email === undefined ? AGENT : { name: AGENT.name }) };
        }
        const run = async () => {
          // isomorphic-git looks `args.op` up as a property name, which `["pop"]` is too.
          if (op === "stash" && options.op !== undefined && typeof options.op !== "string") throw new Refused("args.op must be a string.");
          if (op === "stash" && (options.op === "pop" || options.op === "apply")) {
            const why = await stashRefusal(repo, fs, options.op, options.refIdx);
            if (why !== undefined) throw new Refused(why);
          }
          if (op === "checkout" && options.filepaths) {
            // As with git, a checkout that names files leaves HEAD where it is.
            options.noUpdateHead = true;
            // Restoring from the index, which is without a ref, removes nothing.
            if (!options.noCheckout && options.ref !== undefined) {
              options.filepaths = await restorable(fs, dir, String(options.ref || "HEAD"), options.remote ?? "origin", options.filepaths);
            }
          }
          return (git as any)[op]({ ...base, ...options, fs: files });
        };
        const inTurn = LOADS_INDEX.has(op) ? repoTurns.run(gitdir, signal, run) : op === "fetch" ? fetchTurns.run(gitdir, signal, run, waiting) : run();
        result = await inTurn.catch(async (e: any) => {
          // Several files at once fail in one error of isomorphic-git's.
          const large = [e, ...(e?.errors ?? [])].find((x: unknown) => x instanceof ObjectTooLarge);
          throw large !== undefined && WRITES_FILES.has(op) ? await named(large, fs, dir, options, pace) : e;
        });
      }
      if (op === "statusMatrix") {
        // As PiDroid's own gives it.
        const rows = result as Row[];
        const page = new Page<Row>(options.after, pageBytes);
        const changed = rows.filter(([, ...has]) => has.some(n => n !== 1)).map(row => ({ row, path: new TextEncoder().encode(row[0]) }));
        for (const { row, path } of changed.sort((a, b) => compareBytes(a.path, 0, a.path.length, b.path))) page.add(path, () => row);
        return listed(op, forModel, statusList(page, rows.length));
      }
      // A note here always says that the list in `result` is capped.
      return success(op, forModel, result, { note, capped: note !== undefined });
    } catch (e) {
      if (signal.aborted) throw e;
      // Several files at once fail in one error of isomorphic-git's.
      const full = [e, ...((e as { errors?: unknown[] })?.errors ?? [])].find(isStorageFull) as Error | undefined;
      // The file that did not fit is often a temporary one, so it is not named.
      if (full !== undefined) return failure(storageFull(full, "Free up some space, then run the same command again."));
      const why = `${e instanceof Error ? e.message : String(e)}${e instanceof TooLargeForIso ? ` ${refusedFor(op)}` : ""}`;
      return failure(pushesToGitHub && /HTTP Error: (401|403)\b/.test(why) ? `${why} ${NEEDS_TOKEN}` : why);
    } finally {
      ended();
      if (changes !== undefined && signal.aborted) stopped.set(String(api.taskId), changes.said);
      await store?.close().catch(() => {});
    }
  },
});

const tool: typeof commands = {
  ...commands,
  execute: async (input, api, context) => {
    const result = await commands.execute(input, api, context);
    return api.caller === "model" && "isError" in result && result.isError ? errorForModel(result as ReturnType<typeof failure>) : result;
  },
};

/** What isomorphic-git's commands are given. */
interface IsoBase {
  fs: { promises: NodeFsPromises; objects: ObjectStore };
  [option: string]: unknown;
}

const list = (v: unknown): unknown[] => (Array.isArray(v) ? v : [v]);

/** A command's list, of which `page` has as much as fits; `says` goes before it. */
class Listed {
  constructor(
    readonly page: Page<unknown>,
    readonly says?: string,
    readonly checked?: number,
  ) {}
}

/** The successful result of a call that gives a list. */
function listed(op: string, forModel: boolean, { page, says, checked }: Listed) {
  const note = [says, page.next].filter(Boolean).join(" ") || undefined;
  return success(op, forModel, page.entries, { note, capped: page.next !== undefined, counts: { total: page.total, ...(checked === undefined ? {} : { checked }) } });
}

const statusList = (page: Page<Row>, checked: number): Listed =>
  new Listed(page, `${grouped(checked)} files checked, ${page.total === 0 ? "none" : grouped(page.total)} changed.`, checked);

/** Whether git's settings have it rewrite the line endings of files (`core.autocrlf`). */
async function convertsLines(fs: IsoBase["fs"], dir: string): Promise<boolean> {
  const value = await git.getConfig({ fs, dir, path: "core.autocrlf" });
  return value !== undefined && String(value) !== "false";
}

/** The commands below that compare files as they are, and so are isomorphic-git's where line endings are rewritten. */
const LEAVES_LINE_ENDINGS = new Set(["statusMatrix", "checkout", "abortMerge"]);

/** The tree of the commit `ref`; `undefined` for a `HEAD` that has no commit yet. */
async function treeFor(fs: IsoBase["fs"], dir: string, ref: unknown): Promise<string | undefined> {
  const tree = await treeOf(fs, dir, ref === undefined ? "HEAD" : String(ref));
  if (tree === undefined && ref !== undefined && ref !== "HEAD") throw new git.Errors.NotFoundError(String(ref));
  return tree;
}

/** `v`, one path or a list of them, from the top of the work tree; without those in a git folder. */
const pathsInTree = (dir: string, v: unknown): string[] => list(v).map(p => pathInTree(dir, p)).filter(p => p !== undefined);

const grouped = (n: number): string => String(n).replace(/\B(?=(\d{3})+$)/g, ",");

/** The commands on an index of any size, in place of isomorphic-git's or around it. Each runs in a turn on the repository. */
const OWN = new Map<string, (repo: Repo, base: IsoBase, options: Record<string, any>, report: Progress, pageBytes: number) => Promise<unknown>>([
  ["add", async (repo, base, options, report) => {
    if (await convertsLines(base.fs, repo.dir)) return addKeepingSymlinks(git, { ...base, ...options, parallel: false });
    await addPaths(repo, base.fs.promises, list(options.filepath), { force: options.force === true }, report);
  }],
  ["remove", async ({ env, context, dir, gitdir, pace }, _base, options) => {
    const paths = pathsInTree(dir, options.filepath);
    await updateIndex(env, context, gitdir, pace, new Entries(), { files: paths, folders: paths });
  }],
  ["status", async (repo, base, options) => {
    const { dir, gitdir } = repo;
    const filepath = pathInTree(dir, options.filepath);
    if (!filepath) throw new Error("status needs args.filepath, a file in the repository.");
    const { index, changed } = await onlyPath(repo, filepath);
    const status = await git.status({ ...base, ...options, filepath, fs: { ...base.fs, promises: withIndex(base.fs.promises, gitdir, index) }, refresh: false } as any);
    // "*": the work tree has what is not staged.
    return changed ? `*${status}` : status;
  }],
  ["statusMatrix", async (repo, { fs }, options, report, pageBytes) => {
    const { page, checked } = await statusRows(repo, fs.promises, await treeFor(fs, repo.dir, options.ref), {
      filepaths: options.filepaths && pathsInTree(repo.dir, options.filepaths),
      ignored: options.ignored === true,
      refresh: options.refresh !== false,
      after: options.after,
      pageBytes,
    }, report);
    return statusList(page, checked);
  }],
  ["listFiles", async (repo, { fs }, options, _report, pageBytes) =>
    new Listed(await listPaths(repo, options.ref === undefined ? undefined : (await treeFor(fs, repo.dir, options.ref)) ?? EMPTY_TREE, options.after, pageBytes))],
  ["checkout", async (repo, base, options, report) => {
    const { fs } = base;
    const { dir } = repo;
    // As with git, a checkout that names files leaves HEAD where it is.
    const noUpdateHead = options.filepaths ? true : options.noUpdateHead ?? options.ref === undefined;
    const move = () => git.checkout({ ...base, ...options, filepaths: undefined, noCheckout: true, noUpdateHead } as any);
    if (options.noCheckout) return move();
    const ref = String(options.ref || "HEAD");
    const tree = (await treeOf(fs, dir, ref)) ?? (await treeOf(fs, dir, `refs/remotes/${options.remote ?? "origin"}/${ref}`));
    // It says what is missing.
    if (tree === undefined) return move();
    const filepaths = options.filepaths && pathsInTree(dir, options.filepaths);
    const restores = options.ref === undefined && filepaths?.length > 0;
    // With the last commit's tree, a change of branch keeps what is staged. Files that are named are to be replaced, as by
    // git, and without an index nothing is staged and every file is to be written, also those the last commit has.
    const staged = !filepaths && must(await repo.env.exists(`${repo.gitdir}/index`, repo.context));
    const head = staged ? (await headTree(fs, dir)) ?? EMPTY_TREE : undefined;
    // `force` reaches every file the checkout goes through, which is more than the ones a refusal names.
    const reach = filepaths
      ? "restores everything in filepaths, not only the files named here, and discards the changes it writes over."
      : "discards all uncommitted changes to tracked and added files, not only to those named here.";
    const advice = `Add and commit, or stash, your changes first. force: true ${reach}`;
    // As with git, a restore of named paths from a commit keeps the files the commit lacks.
    const kind = restores ? "restore" : filepaths ? "overlay" : "switch";
    const how: SwitchOptions = { force: options.force === true, filepaths, kind, head, advice };
    const left = await switchFiles(repo, fs, tree, how, report, options.dryRun === true);
    if (options.dryRun !== true && !options.filepaths) await move();
    return left;
  }],
  ["pull", (repo, base, options, report) => pull(repo, base, options, report)],
  ["fastForward", (repo, base, options, report) => pull(repo, base, { ...options, fastForward: true, fastForwardOnly: true, author: AGENT, committer: AGENT }, report)],
  ["merge", async (repo, base, options, report) => {
    const { fs } = base;
    const { dir } = repo;
    const current = (await git.currentBranch({ fs, dir, fullname: true })) || undefined;
    const ours = options.ours === undefined ? current : await git.expandRef({ fs, dir, ref: options.ours });
    const { made, left } = await commitMerged("merge", repo, base, options, ours === current ? ours : undefined, given => git.merge(given as any), r => (r.alreadyMerged ? undefined : r.oid), report);
    return left === undefined ? made : { ...made, ...left };
  }],
  ["cherryPick", async (repo, base, options, report) => {
    const { fs } = base;
    const { dir } = repo;
    const ref = (await git.currentBranch({ fs, dir, fullname: true })) || "HEAD";
    const { made, left } = await commitMerged("cherryPick", repo, base, options, ref, given => git.cherryPick(given as any), oid => oid, report);
    return left === undefined ? made : { oid: made, ...left };
  }],
  ["abortMerge", async (repo, { fs }, options, report) => {
    const tree = await treeFor(fs, repo.dir, options.commit);
    const how: SwitchOptions = { kind: "abort" };
    const planned = await plan(repo, tree, how, report);
    if (planned.blockingCount > 0) throw new git.Errors.IndexResetError(planned.blocking[0]);
    return leftOut(await apply(repo, tree, planned, how, report));
  }],
  ["resetIndex", async (repo, { fs }, options) => {
    await resetPaths(repo, await treeFor(fs, repo.dir, options.ref), pathsInTree(repo.dir, options.filepath));
  }],
  ["commit", async (repo, base, options) => {
    await checkMerged(repo);
    const fs = { ...base.fs, promises: withIndex(base.fs.promises, repo.gitdir, emptyIndex()) };
    let { tree } = options;
    if (tree === undefined) {
      const head = await git.resolveRef({ fs, dir: repo.dir, ref: "HEAD" }).then(oid => git.readCommit({ fs, dir: repo.dir, oid })).catch(() => undefined);
      tree = await treeOfIndex(repo, head?.commit.tree, options.dryRun === true);
    }
    return git.commit({ ...base, ...options, fs, tree } as any);
  }],
]);

/** Whether `dir` has an index, or files beside its git folder. */
async function hasFiles({ env, context, dir, gitdir }: Repo): Promise<boolean> {
  return must(await env.exists(`${gitdir}/index`, context)) || must(await env.listDir(dir, context)).some(e => e.name !== ".git");
}

/**
 * Makes the files and the index those of `tree`, or throws before anything changes when a file is in the way. Gives the
 * files whose names storage does not take, if there are any. With `dryRun` it only looks.
 */
async function switchFiles(repo: Repo, fs: IsoBase["fs"], tree: string, options: SwitchOptions, report: Progress, dryRun = false): Promise<ReturnType<typeof leftOut>> {
  const { env, context, dir, gitdir, store, pace } = repo;
  let left: Skipped;
  if (options.filepaths === undefined && options.conflicts === undefined && !dryRun && !(await hasFiles(repo))) {
    left = await largeJob(pace.signal, () => checkoutNew(env, context, store, dir, gitdir, tree, pace, report), () => report(WAITING, 0));
  } else {
    const planned = await plan(repo, tree, options, report);
    if (planned.blockingCount > 0) throw blockedError(planned, options.advice);
    if (dryRun) return undefined;
    left = await apply(repo, tree, planned, options, report);
  }
  return leftOut(left);
}

/** What a result says of the files whose names storage does not take: `count` is there when only some are named. */
const leftOut = ({ skipped, count }: Skipped): { skipped: string[]; count?: number } | undefined =>
  count === 0 ? undefined : count > skipped.length ? { skipped, count } : { skipped };

const isCapped = (result: unknown): boolean => isObject(result) && Array.isArray(result.skipped) && result.count !== undefined;

/** The tree of the commit the work tree is at. */
const headTree = (fs: IsoBase["fs"], dir: string): Promise<string | undefined> => treeOf(fs, dir, "HEAD");

/** isomorphic-git's file system for a command that must not load the index, which can be too large for it. */
const withoutIndex = (fs: IsoBase["fs"], gitdir: string, objects: object = fs.objects) => ({ promises: withIndex(fs.promises, gitdir, emptyIndex()), objects });

/**
 * Makes the files and the index those of the commit `oid`, and then moves the branch `ref` to it, which is the one checked
 * out or is checked out by this. A stop before that leaves a command that can be run again, and a file in the way stops
 * it before anything has changed.
 */
async function moveTo(repo: Repo, { fs, ...base }: IsoBase, ref: string, oid: string, converts: boolean, report: Progress): Promise<ReturnType<typeof leftOut>> {
  const { dir, store } = repo;
  const tree = (await treeAt(store, oid)) as string;
  let left: ReturnType<typeof leftOut>;
  if (converts) {
    await checkForIso(repo, fs, tree);
    // Its own cache, as the one before has the index of `withoutIndex`.
    await git.checkout({ ...base, fs, dir, cache: {}, ref: oid, noUpdateHead: true } as any);
  } else left = await switchFiles(repo, fs, tree, { head: (await headTree(fs, dir)) ?? EMPTY_TREE }, report);
  await git.writeRef({ fs, dir, ref, value: oid, force: true });
  return left;
}

/** isomorphic-git's `pull`, but that the branch moves last. */
async function pull(repo: Repo, base: IsoBase, options: Record<string, any>, report: Progress): Promise<unknown> {
  const { fs } = base;
  const { dir, gitdir } = repo;
  const converts = await convertsLines(fs, dir);
  if (converts) await checkForIso(repo, fs, undefined);
  await checkMerged(repo);
  const ref: string | void = options.ref || (await git.currentBranch({ fs, dir }));
  if (!ref) throw new git.Errors.MissingParameterError("ref");
  const { url, remote, remoteRef, singleBranch, headers, prune, pruneTags, fastForward, fastForwardOnly, author, committer, signingKey } = options;
  const fetch = () => git.fetch({ ...base, ref, url, remote, remoteRef, singleBranch, headers, prune, pruneTags } as any);
  const { fetchHead, fetchHeadDescription } = await fetchTurns.run(gitdir, repo.pace.signal, fetch, () => report(WAITING, 0));
  const away = options.ref && options.ref !== (await git.currentBranch({ fs, dir })) ? `check out ${ref}, then ` : "";
  const { hook } = merging(repo, false, notWritten(theirs =>
    converts ? NO_WRITING : `To write the conflicts out, ${away}run merge {theirs: "${theirs}", abortOnConflict: false}.`));
  const merged = await git.merge({
    ...base,
    fs: withoutIndex(fs, gitdir, hook(fs)),
    ours: ref, theirs: fetchHead, message: `Merge ${fetchHeadDescription}`, fastForward, fastForwardOnly, author, committer, signingKey, noUpdateBranch: true,
  } as any);
  const left = await moveTo(repo, base, await git.expandRef({ fs, dir, ref }), merged.oid as string, converts, report);
  await git.checkout({ ...base, ref, noCheckout: true } as any);
  return left;
}

const NO_WRITING = "Here abortOnConflict: false cannot write the conflicts out, as the repository's git settings have core.autocrlf.";

/** The advice of a merge that wrote nothing: `next` says how to have the conflicts written. */
const notWritten = (next: (theirs: string) => string): Advice => theirs =>
  `Their version of each is in ${theirs} (readBlob {oid, filepath}). Nothing was changed. ${next(theirs)}`;

/** The advice of a merge whose conflicts are written out, where a file not merged as text holds our version. */
const written = (op: "merge" | "cherryPick"): Advice => theirs =>
  `Their version of each is in ${theirs}: readBlob {oid, filepath} reads it, and checkout {ref: oid, filepaths, force: true, noUpdateHead: true} ` +
  "puts it in place of ours, which discards our changes to that file." +
  (op === "cherryPick" ? " Their whole file also holds their changes that this cherryPick did not pick." : "") +
  " Take in what you want of theirs before add and commit.";

/**
 * The hook for `mergeTree`, and what it says of a merge with conflicts that is to be written out, as with `writes`.
 * isomorphic-git is not told of that, as it would write them itself.
 */
function merging(repo: Repo, writes: boolean, advice: Advice): { hook(fs: IsoBase["fs"]): object; conflicted: Conflicted | undefined } {
  const of = {
    conflicted: undefined as Conflicted | undefined,
    hook: ({ objects }: IsoBase["fs"]) => ({
      read: (oid: string) => objects.read(oid),
      has: (oid: string) => objects.has(oid),
      expand: (prefix: string) => objects.expand(prefix),
      mergeTree: (args: MergeArgs, mergeFile: MergeFile) => mergeTree(repo, { ...args, abortOnConflict: !writes }, mergeFile, advice, merge => (of.conflicted = merge)),
    }),
  };
  return of;
}

/** What `make` commits becomes the last commit, and its files those of the work tree; one with conflicts is written out. */
async function commitMerged<T>(
  op: "merge" | "cherryPick", repo: Repo, base: IsoBase, options: Record<string, any>, ref: string | undefined, make: (given: Record<string, unknown>) => Promise<T>, oidOf: (made: T) => string | undefined, report: Progress,
): Promise<{ made: T; left?: ReturnType<typeof leftOut> }> {
  const { fs } = base;
  const { dir, gitdir } = repo;
  const converts = ref !== undefined && (await convertsLines(fs, dir));
  if (converts) await checkForIso(repo, fs, undefined);
  await checkMerged(repo);
  // Of a branch that is not checked out, the conflicts have no place to go.
  const writes = options.abortOnConflict === false && ref !== undefined && !options.dryRun;
  if (writes && converts) throw new Error("args.abortOnConflict: false does not work in a repository whose git settings have core.autocrlf.");
  const again = `${ref === undefined ? `check out ${options.ours}, then ` : ""}run this ${op} again ${options.dryRun ? "without dryRun and " : ""}with abortOnConflict: false`;
  const of = merging(repo, writes, writes ? written(op) : notWritten(() => (converts ? NO_WRITING : `To write the conflicts out, ${again}.`)));
  let made: T;
  try {
    made = await make({ ...base, ...options, fs: withoutIndex(fs, gitdir, of.hook(fs)), abortOnConflict: true, ...(ref === undefined ? {} : { noUpdateBranch: true }) });
  } catch (e) {
    if (of.conflicted === undefined) throw e;
    const { tree, conflicts } = of.conflicted;
    if (repo.changes !== undefined) repo.changes.conflicts = true;
    await switchFiles(repo, fs, tree, { head: (await headTree(fs, dir)) ?? EMPTY_TREE, conflicts }, report).catch((why: unknown) => {
      if (!(why instanceof Error) || why instanceof git.Errors.CheckoutConflictError) throw why;
      // `abortMerge` goes by the index, which still has nothing of the merge.
      const written = `Some files of the ${op} may be written already. To undo them,`;
      why.message = isStorageFull(why)
        ? storageFull(why, `${written} free up some space, run the same ${op} again and then abortMerge.`)
        : `${written} run the same ${op} again and then abortMerge. ${why.message}`;
      throw why;
    });
    throw e;
  }
  const oid = oidOf(made);
  if (ref === undefined || options.dryRun || options.noUpdateBranch || oid === undefined) return { made };
  return { made, left: await moveTo(repo, base, ref, oid, converts, report) };
}

/**
 * Refuses what isomorphic-git's checkout of `tree`, and its reading of the index and the files of the last commit, would
 * not have memory for.
 */
async function checkForIso(repo: Repo, fs: IsoBase["fs"], tree: string | undefined, filepaths?: string[] | undefined, writes = true): Promise<void> {
  const { env, context, gitdir, store, pace, dir } = repo;
  await checkIndex(env, context, gitdir);
  const head = await headTree(fs, dir);
  if (head !== undefined) await checkTree(store, head, pace, filepaths);
  if (tree === undefined || tree === head) return;
  await checkTree(store, tree, pace, filepaths);
  if (filepaths === undefined && writes) await checkFiles(store, tree, head, pace);
}

/**
 * The commands that load the index with isomorphic-git, `ALWAYS` or where line endings are rewritten. They take turns with
 * the ones above.
 */
const ALWAYS = new Set(["stash", "updateIndex"]);
const LOADS_INDEX = new Set([...ALWAYS, ...LEAVES_LINE_ENDINGS]);

/** What there is to know when `op` is refused as too large for isomorphic-git. */
const refusedFor = (op: string): string =>
  ALWAYS.has(op)
    ? `That is too large for git ${op} in PiDroid. Other git commands still work.`
    : `That is too large for git ${op} in a repository whose git settings have core.autocrlf. Without that setting it works.`;

/** What a refused push to github.com needs. */
const NEEDS_TOKEN =
  "GitHub refused the push. Save a GitHub token with Contents read and write access to this repository in Settings → Secrets " +
  "(save it again if it was saved in an earlier version of PiDroid), then try again.";

/** What a call says when `e` found storage full; `next` is what there is to do. */
function storageFull(e: Error, next: string): string {
  // A file in /shared that may be damaged: the message says where its new content is. It goes before `next`, so that
  // what is said does not end as the error did and is not taken for it again.
  const damaged = e.message.includes(": it may be damaged,") ? `${e.message.replace(/^Your phone's storage is full\. /, "")}. ` : "";
  return `Your phone's storage is full. ${damaged}${next}`;
}

/** The address `options` pushes to or fetches from: `options.url`, else the configured remote's. */
async function remoteUrl(fs: { promises: NodeFsPromises }, dir: string, options: Record<string, any>): Promise<string | undefined> {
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

/** What the results of stopped calls have to say, by the call's task. */
const stopped = new Map<string, string>();

/**
 * Adds it to the result, which Durable writes. The result of a script ends up saying it for the calls it made: of those the
 * model sees nothing else.
 */
const tellStopped = hook(ToolTask, {
  afterTool: (call, result, api) => {
    const task = String(api.taskId);
    const said = stopped.get(task);
    if (said === undefined) return undefined;
    stopped.delete(task);
    if (call.parent !== undefined) {
      const parent = String(call.parent.taskId);
      const others = stopped.get(parent);
      stopped.set(parent, others === undefined ? said : `${others}\n${said}`);
    }
    return { ...result, output: [...(result.output ?? []), { type: "text", text: said }] };
  },
});

export const Git = defineExtension({ name: "git", tools: [tool], hooks: [tellStopped] });

export default definePiDroidExtension({ ...Git, permissions });
