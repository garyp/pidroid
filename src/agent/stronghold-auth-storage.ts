/**
 * StrongholdCredentialStore: a pi-ai CredentialStore that persists a flat
 * Record<providerId, Credential> JSON blob to Tauri Stronghold via src/lib/auth.ts.
 *
 * The new CredentialStore interface is fully async, so the old synchronous
 * AuthStorageBackend withLock/withLockAsync dance is gone. We keep an in-memory
 * map hydrated from Stronghold at construction and await a serialized persist
 * chain on every mutation.
 *
 * Stronghold key: `auth-storage/json-blob` — unchanged from the 0.75.4
 * AuthStorage backend, and the flat-map format is byte-compatible, so blobs
 * written by 0.75.4 load here without transformation.
 */
import { getCredential, setCredential, removeCredential } from "../lib/auth";
import type { CredentialStore, Credential, CredentialInfo } from "@earendil-works/pi-ai";

const STRONGHOLD_KEY = "auth-storage/json-blob";

function isCredential(v: unknown): v is Credential {
  if (typeof v !== "object" || v === null) return false;
  const t = (v as { type?: unknown }).type;
  return t === "api_key" || t === "oauth";
}

export class StrongholdCredentialStore implements CredentialStore {
  private map: Map<string, Credential>;
  private persistChain: Promise<void> = Promise.resolve();
  /** Per-providerId promise chains serializing modify()/delete() read-modify-write, mirroring pi-ai's InMemoryCredentialStore. */
  private chains: Map<string, Promise<unknown>> = new Map();

  constructor(
    initial: Record<string, Credential>,
    private readonly onPersistError?: (err: unknown) => void,
  ) {
    this.map = new Map(Object.entries(initial));
  }

  async read(providerId: string): Promise<Credential | undefined> {
    return this.map.get(providerId);
  }

  async list(): Promise<readonly CredentialInfo[]> {
    return [...this.map.entries()].map(([providerId, c]) => ({ providerId, type: c.type }));
  }

  /** Serialize a task against the current chain for providerId. */
  private enqueue<T>(providerId: string, task: () => Promise<T>): Promise<T> {
    const previous = this.chains.get(providerId) ?? Promise.resolve();
    const next = (async () => {
      await previous.catch(() => {});
      return task();
    })();
    this.chains.set(
      providerId,
      next.catch(() => {}),
    );
    return next;
  }

  async modify(
    providerId: string,
    fn: (current: Credential | undefined) => Promise<Credential | undefined>,
  ): Promise<Credential | undefined> {
    return this.enqueue(providerId, async () => {
      const current = this.map.get(providerId);
      const next = await fn(current);
      // undefined means "leave the entry unchanged" (e.g. the OAuth-refresh
      // double-checked-lock path). Only mutate + persist when fn returns a
      // defined credential; deletion is the job of delete().
      if (next !== undefined) {
        this.map.set(providerId, next);
        await this.persist();
      }
      return next ?? current;
    });
  }

  async delete(providerId: string): Promise<void> {
    await this.enqueue(providerId, async () => {
      this.map.delete(providerId);
      await this.persist();
    });
  }

  private persist(): Promise<void> {
    const blob = JSON.stringify(Object.fromEntries(this.map));
    this.persistChain = this.persistChain
      .then(() => setCredential(STRONGHOLD_KEY, blob))
      .catch((err: unknown) => {
        console.error("[StrongholdCredentialStore] failed to persist to Stronghold:", err);
        try {
          this.onPersistError?.(err);
        } catch {
          // onPersistError itself threw; nothing more we can do here.
        }
      });
    return this.persistChain;
  }
}

/**
 * Create a CredentialStore backed by Tauri Stronghold.
 *
 * Loads any previously persisted credentials from Stronghold before returning,
 * so the returned store is immediately populated with stored credentials.
 *
 * @param options.onPersistError - Optional callback invoked when a Stronghold
 *   write fails. Use this to surface a UI toast or prompt the user to restart.
 *   The in-memory map will report the write as successful, but the disk blob
 *   has not been updated — informing the user allows them to take action before
 *   the stale-on-disk state causes credential loss on next restart.
 *
 * @throws If Stronghold contains data at the auth-storage key that is not
 *   valid JSON. This prevents silently handing malformed data to the store.
 *   Use `clearStrongholdAuthStorage()` to reset a corrupted vault entry.
 */
export async function createStrongholdCredentialStore(options?: {
  onPersistError?: (err: unknown) => void;
}): Promise<StrongholdCredentialStore> {
  const existing = await getCredential(STRONGHOLD_KEY);
  let parsed: Record<string, unknown> = {};
  if (existing != null) {
    let candidate: unknown;
    try {
      candidate = JSON.parse(existing);
    } catch (err) {
      throw new Error(
        `Stronghold contains malformed credential JSON at "${STRONGHOLD_KEY}". ` +
          `Use clearStrongholdAuthStorage() to reset.`,
        { cause: err as Error },
      );
    }
    if (typeof candidate !== "object" || candidate === null || Array.isArray(candidate)) {
      throw new Error(
        `Stronghold contains malformed credential JSON at "${STRONGHOLD_KEY}". ` +
          `Use clearStrongholdAuthStorage() to reset.`,
      );
    }
    parsed = candidate as Record<string, unknown>;
  }
  const valid: Record<string, Credential> = {};
  for (const [provider, cred] of Object.entries(parsed)) {
    if (isCredential(cred)) valid[provider] = cred;
    else console.warn(`[StrongholdCredentialStore] dropping invalid credential for "${provider}"`);
  }
  return new StrongholdCredentialStore(valid, options?.onPersistError);
}

/**
 * Remove the entire persisted credential blob from Stronghold.
 * Useful for testing and credential reset flows.
 */
export async function clearStrongholdAuthStorage(): Promise<void> {
  await removeCredential(STRONGHOLD_KEY);
}
