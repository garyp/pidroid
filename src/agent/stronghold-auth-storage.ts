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
 */
class StrongholdAuthStorageBackend implements AuthStorageBackend {
  private value: string | undefined;

  constructor(initialJson?: string) {
    this.value = initialJson;
  }

  withLock<T>(fn: LockFn<T>): T {
    const { result, next } = fn(this.value);
    if (next !== undefined) {
      this.value = next;
      this.schedulePersist(next);
    }
    return result;
  }

  async withLockAsync<T>(fn: LockFnAsync<T>): Promise<T> {
    const { result, next } = await fn(this.value);
    if (next !== undefined) {
      this.value = next;
      await setCredential(STRONGHOLD_KEY, next);
    }
    return result;
  }

  /** Persist the current JSON blob to Stronghold in the background. */
  private schedulePersist(json: string): void {
    setCredential(STRONGHOLD_KEY, json).catch((err: unknown) => {
      console.error("[StrongholdAuthStorageBackend] failed to persist to Stronghold:", err);
    });
  }
}

/**
 * Create an AuthStorage instance backed by Tauri Stronghold.
 *
 * Loads any previously persisted credentials from Stronghold before returning,
 * so the returned AuthStorage is immediately populated with stored credentials.
 *
 * Usage:
 *   const authStorage = await createStrongholdAuthStorage();
 *   await createAgentSessionFromServices({ authStorage, ... });
 */
export async function createStrongholdAuthStorage(): Promise<AuthStorage> {
  const existingJson = await getCredential(STRONGHOLD_KEY);
  const backend = new StrongholdAuthStorageBackend(existingJson ?? undefined);
  return AuthStorage.fromStorage(backend);
}

/**
 * Remove the entire persisted AuthStorage blob from Stronghold.
 * Useful for testing and credential reset flows.
 */
export async function clearStrongholdAuthStorage(): Promise<void> {
  await removeCredential(STRONGHOLD_KEY);
}
