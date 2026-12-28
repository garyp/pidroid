// `pidroid:git`: what git needs done on disk, in Rust, so that a repository's size does not matter to the runtime
// (docs/superpowers/plans/2026-12-28-large-git-clones.md). An extension speaks git's protocol itself and gives
// `receive` the server's answer; refs, commits and merges are its own to write. The host functions are in
// `core/pidroid-core/src/git_store/mod.rs`.
import type { Context } from "@earendil-works/chord/context";
import { callOf } from "../approvals.ts";
import { hostCall, takeBody } from "../host.ts";

export type GitObjectType = "blob" | "commit" | "tag" | "tree";

/** How far a call has come. */
export interface GitProgress {
  /** `Receiving objects`, `Resolving deltas`, `Indexing objects`, `Hashing`, `Storing`, `Analyzing workdir` or
   * `Updating workdir`; empty before the first. */
  phase: string;
  /** What `loaded` and `total` count: `bytes`, `objects` or `files`. */
  unit: string;
  loaded: number;
  total?: number;
  /** The last line the server sent for the user. */
  message?: string;
}

export interface CheckoutOptions {
  /** Overwrite the user's changes, and untracked files where the commit has something. Other untracked files stay,
   * unless `filepaths` names one. */
  force?: boolean;
  /** Only these paths, relative to the work folder, and what is below them. */
  filepaths?: string[];
  /** Change nothing: find out whether the checkout would fail. */
  dryRun?: boolean;
}

/** What the calls reject with, besides the abort reason of their Context. */
export interface GitError extends Error {
  /**
   * `missing` (`oid`), `too_large` (`size`, in bytes), `conflict` (`paths`, whose changes a checkout would overwrite),
   * `storage_full` (`free` and, when known, `needed`, in bytes), `bad_data` (a damaged pack or repository), `remote`
   * (the server's own error), `network`, `permission_denied`, `not_found`, `not_supported` (a folder of `/shared`),
   * `invalid`, `io_error` or `unknown`.
   */
  code: string;
  oid?: string;
  size?: number;
  paths?: string[];
  free?: number;
  needed?: number;
}

type Reply<T> = { ok: true; value: T } | { ok: false; error: { code: string; message: string } & Record<string, unknown> };

/** How often `progress` hears from a running call. */
const PROGRESS_MS = 500;

/**
 * One host call for the tool call `context` belongs to. Its cancellation ends the work in Rust, and the call rejects
 * only once that has ended, so that what the caller then cleans up is no longer written to.
 */
async function run<T>(
  name: string,
  args: Record<string, unknown>,
  context: Context | undefined,
  progress?: (p: GitProgress) => void,
): Promise<T> {
  const signal = context?.abortSignal;
  const abortId = crypto.randomUUID();
  const onAbort = () => void hostCall("broker_abort", { id: abortId }).catch(() => undefined);
  let timer: ReturnType<typeof setTimeout> | undefined;
  let done = false;
  const poll = async () => {
    const now = await hostCall<Reply<GitProgress | null>>("git_progress", { id: abortId }).catch(() => undefined);
    if (done) return;
    timer = setTimeout(poll, PROGRESS_MS);
    try {
      if (now?.ok && now.value !== null) progress?.(now.value);
    } catch {
      // Showing progress does not decide whether the work goes on.
    }
  };
  const call = context === undefined ? undefined : callOf(context);
  const running = hostCall<Reply<T>>(name, { ...args, abortId, ...(call === undefined ? {} : { call }) });
  signal?.addEventListener("abort", onAbort, { once: true });
  if (progress !== undefined) timer = setTimeout(poll, PROGRESS_MS);
  try {
    const reply = await running;
    if (reply.ok) return reply.value;
    signal?.throwIfAborted();
    throw Object.assign(new Error(reply.error.message), reply.error) as GitError;
  } finally {
    done = true;
    clearTimeout(timer);
    signal?.removeEventListener("abort", onAbort);
  }
}

export function bind(ext: string): {
  /** The extension this instance is bound to. */
  readonly ext: string;
  /**
   * Reads the answer of a `git-upload-pack` request from `response` and keeps the pack in it in `gitdir`, with its
   * index. `response` must come from `fetch` with its body unread, and counts as read afterwards. `preamble` is what
   * came before the pack, as it came (the `shallow` and `ACK` lines). `pack` is the pack's name, absent when the
   * server sent no objects. A pack that is damaged, or does not fit, leaves nothing behind.
   */
  receive(
    response: Response,
    gitdir: string,
    context?: Context,
    progress?: (p: GitProgress) => void,
  ): Promise<{ preamble: Uint8Array; pack?: string }>;
  /** An object of at most 16 MiB. A larger one is refused with its `size`, and can still be checked out. */
  readObject(gitdir: string, oid: string, context?: Context): Promise<{ type: GitObjectType; object: Uint8Array }>;
  hasObject(gitdir: string, oid: string, context?: Context): Promise<boolean>;
  /** The ids of the objects whose id begins with `prefix`. */
  expandOid(gitdir: string, prefix: string, context?: Context): Promise<string[]>;
  /** The size in bytes of each of `oids`, at most 10,000. */
  objectSizes(gitdir: string, oids: readonly string[], context?: Context): Promise<number[]>;
  /** The id of the file `path` as a blob, which it also becomes in the repository `storeIn`. */
  hashFile(path: string, options?: { storeIn?: string }, context?: Context): Promise<string>;
  /**
   * Makes the work folder `dir` and the index of `gitdir` what `commit` (its full id) holds, and moves no ref. Without
   * `force`, changes of the user's that it would overwrite reject with `conflict` and nothing is changed. `skipped`
   * names what is in the index only, since the storage or PiDroid cannot hold a file of its name. A symbolic link
   * becomes a file with its target as text, and a submodule an empty folder.
   */
  checkout(
    dir: string,
    gitdir: string,
    commit: string,
    options?: CheckoutOptions,
    context?: Context,
    progress?: (p: GitProgress) => void,
  ): Promise<{ skipped: string[] }>;
} {
  return {
    ext,
    async receive(response, gitdir, context, progress) {
      context?.abortSignal?.throwIfAborted();
      const body = takeBody(response);
      if (body === undefined) {
        throw Object.assign(new Error("receive needs a response of fetch whose body nobody has read"), { code: "invalid" });
      }
      return run("git_receive", { body, gitdir }, context, progress);
    },
    async readObject(gitdir, oid, context) {
      context?.abortSignal?.throwIfAborted();
      return run("git_read", { gitdir, oid }, context);
    },
    async hasObject(gitdir, oid, context) {
      context?.abortSignal?.throwIfAborted();
      return run("git_has", { gitdir, oid }, context);
    },
    async expandOid(gitdir, prefix, context) {
      context?.abortSignal?.throwIfAborted();
      return run("git_expand", { gitdir, prefix }, context);
    },
    async objectSizes(gitdir, oids, context) {
      context?.abortSignal?.throwIfAborted();
      return run("git_sizes", { gitdir, oids }, context);
    },
    async hashFile(path, options, context) {
      context?.abortSignal?.throwIfAborted();
      return run("git_hash", { path, ...(options?.storeIn === undefined ? {} : { storeIn: options.storeIn }) }, context);
    },
    async checkout(dir, gitdir, commit, options, context, progress) {
      context?.abortSignal?.throwIfAborted();
      const { force = false, filepaths, dryRun = false } = options ?? {};
      return run("git_checkout", { dir, gitdir, commit, force, dryRun, ...(filepaths === undefined ? {} : { filepaths }) }, context, progress);
    },
  };
}
