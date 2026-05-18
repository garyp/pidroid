/**
 * StrongholdAuthStorageBackend: an AuthStorageBackend that persists the
 * AuthStorage JSON blob to Tauri Stronghold via src/lib/auth.ts.
 *
 * Design rationale:
 *
 * pi-coding-agent's AuthStorage is a concrete class with a private constructor.
 * It cannot be subclassed or directly implemented. Instead, AuthStorage exposes
 * a static factory `AuthStorage.fromStorage(backend: AuthStorageBackend)` that
 * accepts a custom backend.
 *
 * AuthStorageBackend has two methods:
 *   - withLock<T>(fn): T  — synchronous
 *   - withLockAsync<T>(fn): Promise<T>  — asynchronous
 *
 * Both methods receive the current serialised JSON string (or undefined on
 * first use), call fn with it, and persist any returned `next` string.
 *
 * Stronghold operations are async only. To satisfy the synchronous withLock
 * requirement we maintain an in-memory JSON string cache, and additionally
 * fire-and-forget an async Stronghold persist after every mutation. The async
 * path (withLockAsync) also updates the in-memory value and awaits the
 * Stronghold persist.
 *
 * Key used in Stronghold: `auth-storage/json-blob` — a single string slot
 * holding the entire AuthStorage JSON payload. This keeps the contract simple:
 * one read to load, one write to save.
 *
 * Seeding: on construction the caller may provide an initial JSON string (loaded
 * from Stronghold before the backend is created). This avoids a redundant write
 * back to Stronghold for data that was just read from there.
 */

import { getCredential, setCredential, removeCredential } from "../lib/auth";
import type { AuthStorageBackend } from "@earendil-works/pi-coding-agent";
import { AuthStorage } from "@earendil-works/pi-coding-agent";

const STRONGHOLD_KEY = "auth-storage/json-blob";

type LockResult<T> = {
  result: T;
  next?: string;
};

type LockFn<T> = (current: string | undefined) => LockResult<T>;
type LockFnAsync<T> = (current: string | undefined) => Promise<LockResult<T>>;

/**
 * AuthStorageBackend that keeps an in-memory JSON cache and asynchronously
 * persists mutations to Tauri Stronghold.
 *
 * The `initialJson` constructor argument seeds the in-memory cache with
 * existing Stronghold data without triggering a write-back.
 *
 * All persist calls — both from the synchronous `withLock` path and the async
 * `withLockAsync` path — are serialized through `persistChain` so that
 * back-to-back writes always land in submission order, and the async caller
 * correctly awaits its own write before returning.
 */
class StrongholdAuthStorageBackend implements AuthStorageBackend {
  private value: string | undefined;
  private persistChain: Promise<void> = Promise.resolve();

  constructor(
    initialJson: string | undefined,
    private readonly onPersistError?: (err: unknown) => void,
  ) {
    this.value = initialJson;
  }

  withLock<T>(fn: LockFn<T>): T {
    const { result, next } = fn(this.value);
    if (next !== undefined) {
      this.value = next;
      // Fire-and-forget: caller can't await, but the chain ensures ordering.
      this.schedulePersist(next);
    }
    return result;
  }

  async withLockAsync<T>(fn: LockFnAsync<T>): Promise<T> {
    const { result, next } = await fn(this.value);
    if (next !== undefined) {
      this.value = next;
      // Route through the same chain so sync and async writes are ordered,
      // and await so the caller knows the write completed (or failed).
      await this.schedulePersist(next);
    }
    return result;
  }

  /**
   * Enqueue a Stronghold write onto the serial persist chain and return the
   * chain promise. Sync callers ignore the return value; async callers await it.
   *
   * On failure: logs the error, invokes `onPersistError` if provided, and
   * swallows the rejection so subsequent writes are not blocked.
   */
  private schedulePersist(json: string): Promise<void> {
    this.persistChain = this.persistChain
      .then(() => setCredential(STRONGHOLD_KEY, json))
      .catch((err: unknown) => {
        console.error("[StrongholdAuthStorageBackend] failed to persist to Stronghold:", err);
        try {
          this.onPersistError?.(err);
        } catch {}
      });
    return this.persistChain;
  }
}

/**
 * Create an AuthStorage instance backed by Tauri Stronghold.
 *
 * Loads any previously persisted credentials from Stronghold before returning,
 * so the returned AuthStorage is immediately populated with stored credentials.
 *
 * @param options.onPersistError - Optional callback invoked when a Stronghold
 *   write fails. Use this to surface a UI toast or prompt the user to restart.
 *   The in-memory cache will report the write as successful, but the disk blob
 *   has not been updated — informing the user allows them to take action before
 *   the stale-on-disk state causes credential loss on next restart.
 *
 * @throws If Stronghold contains data at the auth-storage key that is not
 *   valid JSON. This prevents silently handing malformed data to AuthStorage,
 *   which would set loadError=true and disable all subsequent writes.
 *   Use `clearStrongholdAuthStorage()` to reset a corrupted vault entry.
 *
 * Usage:
 *   const authStorage = await createStrongholdAuthStorage({
 *     onPersistError: (err) => showToast("Failed to save credentials"),
 *   });
 *   await createAgentSessionFromServices({ authStorage, ... });
 */
export async function createStrongholdAuthStorage(
  options?: { onPersistError?: (err: unknown) => void },
): Promise<AuthStorage> {
  const existingJson = await getCredential(STRONGHOLD_KEY);
  if (existingJson != null) {
    // Validate format before handing to AuthStorage — if malformed, upstream's
    // reload() will set loadError=true and silently disable all writes.
    try {
      JSON.parse(existingJson);
    } catch (err) {
      throw new Error(
        `Stronghold contains malformed AuthStorage JSON at "${STRONGHOLD_KEY}". ` +
          `Use clearStrongholdAuthStorage() to reset.`,
        { cause: err as Error },
      );
    }
  }
  const backend = new StrongholdAuthStorageBackend(
    existingJson ?? undefined,
    options?.onPersistError,
  );
  return AuthStorage.fromStorage(backend);
}

/**
 * Remove the entire persisted AuthStorage blob from Stronghold.
 * Useful for testing and credential reset flows.
 */
export async function clearStrongholdAuthStorage(): Promise<void> {
  await removeCredential(STRONGHOLD_KEY);
}
