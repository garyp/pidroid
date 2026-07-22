import { existsSync, primeSyncHandle, readdirSync } from "../stubs/node-fs";
import { pathParts } from "../stubs/opfs-paths";

/**
 * Prime the OPFS sync handles for every persisted session JSONL file in
 * `sessionDir`, so SessionManager.continueRecent()/list() — which read each
 * file's header synchronously via upstream `readSessionHeader` (openSync +
 * readSync) — find a pooled handle for files written in a PREVIOUS session.
 *
 * The boot walk no longer pre-opens handles (see the handle-priming-separation
 * design doc), so without this an un-primed prior-session file throws
 * "OPFS handle not primed" inside `readSessionHeader`; upstream swallows the
 * throw and returns null, dropping the session. `continueRecent` then falls back
 * to `create()`, producing a fresh session ID on every worker restart — the
 * Bug-4 regression class (message history + session ID must survive restart).
 *
 * Must be awaited BEFORE `SessionManager.continueRecent()` (and before the boot
 * prune sweep's `SessionManager.list()`). Enumerates via `readdirSync` over the
 * shadow tree — the exact set `findMostRecentSession` itself iterates — so it
 * primes precisely the files that will be read and performs no read of its own.
 *
 * See docs/superpowers/specs/2026-07-21-opfs-handle-priming-separation-design.md.
 */
export async function primeSessionHandles(sessionDir: string): Promise<void> {
  if (!existsSync(sessionDir)) return;
  for (const entry of readdirSync(sessionDir)) {
    if (!entry.endsWith(".jsonl")) continue;
    await primeSyncHandle(pathParts(`${sessionDir}/${entry}`));
  }
}
