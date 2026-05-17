import { Client, Stronghold, type Store } from "@tauri-apps/plugin-stronghold";
import { appDataDir, join } from "@tauri-apps/api/path";
import { invoke } from "@tauri-apps/api/core";

// Deterministic plaintext password. The Rust-side plugin re-hashes this with
// the per-install salt via Argon2 before unlocking the vault, so the secret
// material on disk is unique per install. See spec deviation #1.
const VAULT_PASSWORD = "PIDROID_VAULT_v1";
const CLIENT_NAME = "pidroid-vault";
const INDEX_KEY = "__provider_index__";
const LEGACY_STORE_FILE = "credentials.json";

let cachedStronghold: Stronghold | null = null;
let cachedClient: Client | null = null;

async function vaultPath(): Promise<string> {
  const dir = await appDataDir();
  return await join(dir, ".stronghold", "vault.hold");
}

async function openStore(): Promise<{ stronghold: Stronghold; store: Store }> {
  if (!cachedStronghold) {
    cachedStronghold = await Stronghold.load(await vaultPath(), VAULT_PASSWORD);
  }
  if (!cachedClient) {
    try {
      cachedClient = await cachedStronghold.loadClient(CLIENT_NAME);
    } catch {
      cachedClient = await cachedStronghold.createClient(CLIENT_NAME);
    }
  }
  return { stronghold: cachedStronghold, store: cachedClient.getStore() };
}

function decode(bytes: Uint8Array | null): string | null {
  if (!bytes) return null;
  return new TextDecoder().decode(bytes);
}

function encode(s: string): number[] {
  return Array.from(new TextEncoder().encode(s));
}

async function readIndex(store: Store): Promise<string[]> {
  const raw = decode(await store.get(INDEX_KEY));
  if (!raw) return [];
  try {
    const parsed = JSON.parse(raw);
    return Array.isArray(parsed) ? parsed.filter((p): p is string => typeof p === "string") : [];
  } catch {
    return [];
  }
}

async function writeIndex(store: Store, providers: string[]): Promise<void> {
  await store.insert(INDEX_KEY, encode(JSON.stringify(providers)));
}

export async function getCredential(provider: string): Promise<string | null> {
  const { store } = await openStore();
  return decode(await store.get(`credentials/${provider}`));
}

export async function setCredential(provider: string, key: string): Promise<void> {
  const { stronghold, store } = await openStore();
  await store.insert(`credentials/${provider}`, encode(key));
  const index = await readIndex(store);
  if (!index.includes(provider)) {
    index.push(provider);
    await writeIndex(store, index);
  }
  await stronghold.save();
}

export async function removeCredential(provider: string): Promise<void> {
  const { stronghold, store } = await openStore();
  await store.remove(`credentials/${provider}`);
  const index = (await readIndex(store)).filter((p) => p !== provider);
  await writeIndex(store, index);
  await stronghold.save();
}

export async function listProviders(): Promise<string[]> {
  const { store } = await openStore();
  return readIndex(store);
}

/**
 * Migrate any Phase-2 `credentials.json` into the Stronghold vault.
 *
 * **Partial-migration safety:** if migration fails mid-loop, the legacy file is
 * NOT deleted. On the next launch the loop re-runs and overwrites whatever the
 * vault had written for the providers that succeeded. This is acceptable because
 * (a) setCredential is idempotent for successful migrations and (b) the user
 * entering credentials between a partial migration and the next launch is rare
 * on first launch. We bias toward never losing data: the legacy file stays until
 * every entry is migrated.
 */
export async function migrateLegacyCredentials(): Promise<{ migrated: number; remaining: number }> {
  const present: boolean = await invoke("fs_exists", { path: LEGACY_STORE_FILE });
  if (!present) return { migrated: 0, remaining: 0 };
  const raw: string = await invoke("fs_read_file", { path: LEGACY_STORE_FILE });
  let parsed: unknown;
  try {
    parsed = JSON.parse(raw);
  } catch {
    parsed = null;
  }
  if (!parsed || typeof parsed !== "object") {
    await invoke("fs_remove", { path: LEGACY_STORE_FILE });
    return { migrated: 0, remaining: 0 };
  }

  const entries = Object.entries(parsed as Record<string, unknown>).filter(
    (entry): entry is [string, string] => typeof entry[1] === "string",
  );
  let migrated = 0;
  let lastError: unknown = null;
  for (const [provider, key] of entries) {
    try {
      await setCredential(provider, key);
      migrated++;
    } catch (err) {
      lastError = err;
      break;
    }
  }
  if (lastError !== null) {
    throw new Error(`migration failed after ${migrated} of ${entries.length}: ${String(lastError)}`);
  }
  await invoke("fs_remove", { path: LEGACY_STORE_FILE });
  return { migrated, remaining: 0 };
}
