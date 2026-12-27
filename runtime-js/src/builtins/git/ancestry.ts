// Proof that a push only adds commits. Rust egress asks the user about any push it cannot tell from a forced one, and
// a push's own bytes do not show it when the remote already has the commits (a branch pushed, then merged and pushed
// as `main`). So the push carries the chain of commits from the new tip back to the old one: their ids are hashes of
// their content, so Rust checks the chain without trusting this code (`core/pidroid-core/src/egress/push.rs`).
import type git from "isomorphic-git";

/** The request header the proof goes in; egress reads it and never sends it (Rust `egress::push::ANCESTRY`). */
export const ANCESTRY_HEADER = "x-pidroid-git-ancestry";

/** The most bytes of commits given; a longer chain is not, so the push is asked about. */
const MAX_BYTES = 4 * 1024 * 1024;
/** The most commits looked at for a chain; a push whose old tip lies further back is asked about. */
const MAX_COMMITS = 10_000;

const ZERO = /^0+$/;

/** The parents a commit's text names: the `parent` lines right after its `tree` line. */
function parentsOf(commit: Uint8Array): string[] {
  const lines = new TextDecoder().decode(commit).split("\n");
  const parents: string[] = [];
  for (let i = 1; lines[i]?.startsWith("parent "); i++) parents.push(lines[i].slice("parent ".length));
  return parents;
}

/** `parts` one after another, as base64. */
function base64(parts: Uint8Array[]): string {
  let binary = "";
  for (const bytes of parts) {
    for (let i = 0; i < bytes.length; i += 0x8000) binary += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  }
  return btoa(binary);
}

/**
 * The header's value for an update of a ref from commit `from` to commit `to`: a shortest chain of commits between
 * them, each as git stores it. `undefined` when there is none to give: the ref is new or unchanged, the repository does
 * not hold a chain, it is too long, or it was not found among the newest `limit` commits.
 */
export async function ancestry(
  g: typeof git,
  repo: { fs: any; dir: string; cache: object },
  from: string,
  to: string,
  limit = MAX_COMMITS,
): Promise<string | undefined> {
  if (from === to || ZERO.test(from) || ZERO.test(to)) return undefined;
  /** Each commit read, and the one it was reached from. */
  const commits = new Map<string, Uint8Array>();
  const child = new Map<string, string>();
  const queue = [to];
  for (let i = 0; i < Math.min(queue.length, limit); i++) {
    const oid = queue[i];
    let object: Uint8Array;
    try {
      const read = await g.readObject({ ...repo, oid, format: "content" });
      if (read.type !== "commit") continue;
      object = read.object as Uint8Array;
    } catch {
      // Past the end of a shallow clone.
      continue;
    }
    commits.set(oid, object);
    for (const parent of parentsOf(object)) {
      if (parent === from) return chain(oid, commits, child);
      if (parent === to || child.has(parent)) continue;
      child.set(parent, oid);
      queue.push(parent);
    }
  }
  return undefined;
}

/** The commits from `last` up to the new tip, encoded. */
function chain(last: string, commits: Map<string, Uint8Array>, child: Map<string, string>): string | undefined {
  const parts: Uint8Array[] = [];
  let length = 0;
  for (let oid: string | undefined = last; oid !== undefined; oid = child.get(oid)) {
    const content = commits.get(oid)!;
    const head = new TextEncoder().encode(`commit ${content.length}\0`);
    length += head.length + content.length;
    if (length > MAX_BYTES) return undefined;
    parts.push(head, content);
  }
  return base64(parts);
}
