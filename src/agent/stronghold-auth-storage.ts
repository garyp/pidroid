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

  async modify(
    providerId: string,
    fn: (current: Credential | undefined) => Promise<Credential | undefined>,
  ): Promise<Credential | undefined> {
    const next = await fn(this.map.get(providerId));
    if (next === undefined) {
      this.map.delete(providerId);
    } else {
      this.map.set(providerId, next);
    }
    await this.persist();
    return next;
  }

  async delete(providerId: string): Promise<void> {
    this.map.delete(providerId);
    await this.persist();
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
    try {
      parsed = JSON.parse(existing) as Record<string, unknown>;
    } catch (err) {
      throw new Error(
        `Stronghold contains malformed credential JSON at "${STRONGHOLD_KEY}". ` +
          `Use clearStrongholdAuthStorage() to reset.`,
        { cause: err as Error },
      );
    }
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
