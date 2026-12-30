// The runtime half of "Add from git" (Settings → Skills; `core/pidroid-core/src/skills/source.rs`): fetches one skill
// folder of a repository into a staging folder for Rust to review. It is part of the runtime, not an extension: Rust
// calls it by name, for a job the user started on a trusted screen, and its lease lets it reach that repository's two
// fetch pages and that folder and nothing else.
//
// isomorphic-git (https://isomorphic-git.org/docs/en/alphabetic) does the git work: a shallow, single-ref fetch into a
// bare repository, then the chosen folder's files are read from the commit's tree (`readTree`, `readBlob`) and written
// out. Nothing is checked out, so nothing in the repository but that folder's regular files reaches the file system.
import { BACKGROUND_CONTEXT, type Context } from "@earendil-works/chord/context";
import type { ExecutionEnv } from "@earendil-works/pi-durable/env";
import git from "isomorphic-git";
import { bindSignal } from "./approvals.ts";
import { envFs } from "./iso-fs.ts";
import { ObjectTooLargeError } from "./pako-capped.ts";
import { VfsExecutionEnv } from "./vfs-env.ts";

/** What Rust asks for. */
export interface SkillFetch {
  url: string;
  /** A branch, tag or commit id; empty for the default branch. */
  ref: string;
  /** The skill's folder in the repository; empty for its top. */
  folder: string;
  /** The VFS folder to work in: `repo.git` and `skill/` are made under it. */
  staging: string;
  /** The `Authorization` value for the repository's origin, a secret placeholder; egress swaps in the credential. */
  authorization: string | null;
  lease: string;
}

export type SkillFetched =
  /** `skill/` holds the folder's files at `commit`. */
  | { commit: string; kind: "branch" | "tag" | "commit" }
  /** The folder asked for has no `SKILL.md`: the folders that do, and how many more are left out for their names. */
  | { folders: string[]; skipped?: number };

/** A refusal with the screen's text, returned as `{ error }`. */
class Refused extends Error {}

/** The most response bytes one fetch reads. */
export const MAX_RESPONSE_BYTES = 32 * 1024 * 1024;
/** Rust's `SKILL_RULES`, checked here first so an over-size folder is not written out at all. */
const MAX_FILES = 256;
const MAX_FILE_BYTES = 1024 * 1024;
const MAX_TOTAL_BYTES = 4 * 1024 * 1024;
const MAX_DEPTH = 8;
const TIMEOUT_MS = 120_000;
/** Characters of a failed fetch's error the screen shows. */
const MAX_ERROR_CHARS = 200;
/** Characters of a refused file's path the screen shows: a repository may name a file anything, at any length. */
const MAX_PATH_CHARS = 500;
const TOO_LARGE = "The repository is over 32 MB, too large to fetch.";
const SEGMENT = /^[A-Za-z0-9._-]{1,64}$/;
const COMMIT_ID = /^[0-9a-f]{40}$/;

async function collect(body: AsyncIterable<Uint8Array> | Iterable<Uint8Array> | undefined): Promise<Uint8Array | undefined> {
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

/** isomorphic-git's `http` client (https://isomorphic-git.org/docs/en/http) over `fetch`, within `limit` bytes. */
function http(signal: AbortSignal, url: string, authorization: string | null, limit: number) {
  const origin = new URL(url).origin;
  let read = 0;
  return {
    /** Whether the responses passed `limit`, which isomorphic-git reports as something else. */
    get over() {
      return read > limit;
    },
    async request(req: { url: string; method?: string; headers?: Record<string, string>; body?: any }) {
      signal.throwIfAborted();
      const headers: Record<string, string> = {};
      for (const [name, value] of Object.entries(req.headers ?? {})) {
        if (name.toLowerCase() !== "authorization") headers[name.toLowerCase()] = value;
      }
      if (authorization !== null && new URL(req.url).origin === origin) headers.authorization = authorization;
      const method = req.method ?? "GET";
      const res = await fetch(req.url, { method, headers, body: await collect(req.body), signal });
      const responseHeaders: Record<string, string> = {};
      res.headers.forEach((value, name) => {
        responseHeaders[name.toLowerCase()] = value;
      });
      async function* body(): AsyncGenerator<Uint8Array> {
        if (!res.body) return;
        const reader = res.body.getReader();
        try {
          for (;;) {
            const { done, value } = await reader.read();
            if (done) return;
            read += value.length;
            if (read > limit) throw new Refused(TOO_LARGE);
            yield value;
          }
        } finally {
          reader.cancel().catch(() => {});
        }
      }
      return {
        url: res.url || req.url,
        method,
        statusCode: res.status,
        statusMessage: res.statusText,
        headers: responseHeaders,
        body: body(),
      };
    },
  };
}

/**
 * isomorphic-git indexes a pack in JavaScript with no I/O, and the runtime stops JavaScript that runs for seconds
 * without returning to it. It awaits this progress callback between steps, so a pause here keeps each run short.
 */
function pausing(signal: AbortSignal) {
  let paused = 0;
  return (): Promise<void> | undefined => {
    signal.throwIfAborted();
    const now = Date.now();
    if (now - paused < 100) return undefined;
    paused = now;
    return new Promise(resolve => setTimeout(resolve, 0));
  };
}

interface Target {
  /** What to fetch: a full ref name or a commit id. */
  want: string;
  kind: "branch" | "tag" | "commit";
}

/** What `ref` names at the remote. A branch wins over a tag of the same name, as in `git clone --branch`. */
async function resolve(client: ReturnType<typeof http>, url: string, ref: string): Promise<Target> {
  const refs = await git.listServerRefs({ http: client, url, symrefs: true, protocolVersion: 2 });
  if (ref === "") {
    const head = refs.find(r => r.ref === "HEAD");
    const branch = head?.target ?? refs.find(r => r.oid === head?.oid && r.ref.startsWith("refs/heads/"))?.ref;
    if (branch === undefined) throw new Refused("The repository has no default branch. Name a branch, tag or commit.");
    return { want: branch, kind: "branch" };
  }
  const names = new Set(refs.map(r => r.ref));
  if (names.has(`refs/heads/${ref}`)) return { want: `refs/heads/${ref}`, kind: "branch" };
  if (names.has(`refs/tags/${ref}`)) return { want: `refs/tags/${ref}`, kind: "tag" };
  if (COMMIT_ID.test(ref)) return { want: ref, kind: "commit" };
  throw new Refused(`The repository has no branch or tag named ${ref}. A commit needs its full 40-character id.`);
}

/** Fetches `target` into the bare repository at `gitdir` and returns its commit id. */
async function fetchCommit(
  fs: ReturnType<typeof envFs>,
  client: ReturnType<typeof http>,
  gitdir: string,
  url: string,
  target: Target,
  signal: AbortSignal,
): Promise<string> {
  await git.init({ fs, gitdir, bare: true });
  await git.addRemote({ fs, gitdir, remote: "origin", url });
  const fetched = await git.fetch({
    fs,
    gitdir,
    http: client,
    url,
    corsProxy: "",
    ref: target.want,
    remoteRef: target.want,
    depth: 1,
    singleBranch: true,
    tags: false,
    onProgress: pausing(signal),
  });
  let oid = fetched.fetchHead ?? (target.kind === "commit" ? target.want : undefined);
  if (oid === undefined || oid === null) throw new Refused("The server sent nothing for that ref.");
  // An annotated tag names a tag object, which names the commit.
  for (let depth = 0; depth < 5; depth++) {
    const { type, object } = await git.readObject({ fs, gitdir, oid, format: "parsed" });
    if (type === "commit") return oid;
    if (type !== "tag") break;
    oid = (object as { object: string }).object;
  }
  throw new Refused("That ref is not a commit.");
}

/**
 * The folders of `commit` that hold a `SKILL.md`, the top as "". `skipped` counts those whose path has a name PiDroid
 * cannot take, which are not listed.
 */
async function skillFolders(
  fs: ReturnType<typeof envFs>,
  gitdir: string,
  commit: string,
  signal: AbortSignal,
): Promise<{ folders: string[]; skipped: number }> {
  const folders: string[] = [];
  let skipped = 0;
  const queue = [{ folder: "", usable: true }];
  // A repository's trees are any size: the walk stops when the fetch is aborted and returns to the runtime often.
  const pause = pausing(signal);
  for (let next = 0; next < queue.length; next++) {
    await pause();
    const { folder, usable } = queue[next]!;
    const { tree } = await git.readTree({ fs, gitdir, oid: commit, filepath: folder });
    if (tree.some(e => e.path === "SKILL.md" && e.type === "blob")) {
      if (usable) folders.push(folder);
      else skipped++;
    }
    for (const e of tree) {
      if (e.type !== "tree") continue;
      queue.push({
        folder: folder === "" ? e.path : `${folder}/${e.path}`,
        usable: usable && SEGMENT.test(e.path) && e.path !== "." && e.path !== "..",
      });
    }
  }
  return { folders: folders.sort(), skipped };
}

/** Writes the regular files of `folder` at `commit` under `out`. */
async function writeFolder(
  env: ExecutionEnv,
  fs: ReturnType<typeof envFs>,
  gitdir: string,
  commit: string,
  folder: string,
  out: string,
  context: Context,
): Promise<void> {
  let files = 0;
  let total = 0;
  const walk = async (path: string, depth: number): Promise<void> => {
    const at = [folder, path].filter(Boolean).join("/");
    const { tree } = await git.readTree({ fs, gitdir, oid: commit, filepath: at });
    for (const e of tree) {
      const rel = path === "" ? e.path : `${path}/${e.path}`;
      if (!SEGMENT.test(e.path) || e.path === "." || e.path === "..") {
        throw new Refused(`The skill has a file name PiDroid cannot take: ${marked(rel, MAX_PATH_CHARS)}`);
      }
      if (depth >= MAX_DEPTH) throw new Refused(`The skill's folders are more than ${MAX_DEPTH} deep.`);
      if (e.type === "tree") {
        await walk(rel, depth + 1);
        continue;
      }
      if (e.type !== "blob" || (e.mode !== "100644" && e.mode !== "100755")) {
        throw new Refused(`The skill has a symbolic link or submodule, which PiDroid cannot take: ${rel}`);
      }
      const { blob } = await git.readBlob({ fs, gitdir, oid: e.oid });
      files += 1;
      total += blob.length;
      if (files > MAX_FILES) throw new Refused(`The skill has more than ${MAX_FILES} files.`);
      if (blob.length > MAX_FILE_BYTES) throw new Refused(`${rel} is over 1 MB.`);
      if (total > MAX_TOTAL_BYTES) throw new Refused("The skill is over 4 MB.");
      const made = await env.createDir(`${out}/${path}`, { recursive: true }, context);
      if (!made.ok) throw new Error(made.error.message);
      const written = await env.writeFile(`${out}/${rel}`, blob, context);
      if (!written.ok) throw new Error(written.error.message);
    }
  };
  await walk("", 0);
}

/** `text`, or its first `max` characters and how many follow. */
function marked(text: string, max: number): string {
  return text.length <= max ? text : `${text.slice(0, max)}\u2026 (${text.length - max} more characters)`;
}

/** The work of [`fetchSkillSource`], on `env`, stopping when `signal` aborts. */
export async function fetchSkillInto(
  request: SkillFetch,
  env: ExecutionEnv,
  signal: AbortSignal,
  context: Context = BACKGROUND_CONTEXT,
  limit = MAX_RESPONSE_BYTES,
): Promise<SkillFetched | { error: string; unreadable?: boolean }> {
  const { url, ref, folder, staging, authorization } = request;
  const gitdir = `${staging}/repo.git`;
  const fs = envFs(env, context);
  const client = http(signal, url, authorization, limit);
  try {
    const target = await resolve(client, url, ref);
    const commit = await fetchCommit(fs, client, gitdir, url, target, signal);
    const top = await git.readTree({ fs, gitdir, oid: commit, filepath: folder }).catch(() => undefined);
    if (!top?.tree.some(e => e.path === "SKILL.md" && e.type === "blob")) {
      const { folders, skipped } = await skillFolders(fs, gitdir, commit, signal);
      if (folders.length === 0) {
        throw new Refused(
          skipped > 0
            ? 'The skills in this repository are in folders whose names PiDroid can\'t use (letters, digits, ".", "_" and "-", up to 64).'
            : "The repository has no SKILL.md: it holds no skill.",
        );
      }
      return { folders, ...(skipped > 0 ? { skipped } : {}) };
    }
    await writeFolder(env, fs, gitdir, commit, folder, `${staging}/skill`, context);
    return { commit, kind: target.kind };
  } catch (e) {
    if (client.over) return { error: TOO_LARGE };
    const error = explain(e, signal, authorization !== null);
    return { error, unreadable: !(e instanceof Refused || e instanceof ObjectTooLargeError) && !signal.aborted };
  }
}

/** The screen's text for a failed fetch. */
function explain(e: unknown, signal: AbortSignal, signedIn: boolean): string {
  if (e instanceof Refused || e instanceof ObjectTooLargeError) return e.message;
  if (signal.aborted) return "The fetch took too long.";
  const text = e instanceof Error ? e.message : String(e);
  if (/HTTP Error: (401|403|404)\b/.test(text)) {
    const token = signedIn
      ? "Check that the saved token can read this repository."
      : "A private repository works only on github.com, with a GitHub token saved in Settings → Secrets.";
    return `The repository was not found, or it is private. ${token}`;
  }
  // The request did not get through (the host's `Network:` errors; Node's `fetch failed`). A certificate
  // or redirect refusal is not the connection's fault, so it keeps its own text.
  if (/\bNetwork: |fetch failed/.test(text) && !/certificate|redirect/i.test(text)) {
    console.warn(`pidroid: fetching a skill: ${text}`);
    return "Could not reach the repository. Check your connection and try again.";
  }
  if (text.length > MAX_ERROR_CHARS) console.warn(`pidroid: fetching a skill: ${text}`);
  return `Could not fetch the repository: ${marked(text, MAX_ERROR_CHARS)}`;
}

/** Rust's call: [`fetchSkillInto`] under the job's lease. */
export async function fetchSkillSource(request: SkillFetch): Promise<SkillFetched | { error: string; unreadable?: boolean }> {
  const controller = new AbortController();
  bindSignal(controller.signal, request.lease);
  const timer = setTimeout(() => controller.abort(), TIMEOUT_MS);
  try {
    return await fetchSkillInto(request, new VfsExecutionEnv(request.staging, request.lease), controller.signal);
  } finally {
    clearTimeout(timer);
  }
}
