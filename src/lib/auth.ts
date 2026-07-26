/**
 * Stronghold-backed credential storage for **OAuth tokens** and other
 * Tauri-main-thread-scoped data (session tokens, refresh tokens, user
 * identity fields).
 *
 * **Do NOT use this module for LLM provider API keys.**
 * API keys must be stored via the Pi RPC command `set_provider_api_key`, which
 * calls `credentialStore.modify(provider, ...)` on the pi-coding-agent
 * `CredentialStore` instance. That is the slot `ModelRuntime` reads from
 * (`hasConfiguredAuth`, `getApiKeyAndHeaders`). Keys written here
 * (slot `credentials/<provider>`) are invisible to the ModelRuntime and will
 * not enable model inference.
 *
 * Current callers of this module:
 *   - OAuth callback handler (`src/oauth/*.ts`) — stores access/refresh tokens
 *   - Test seam (`src/test-seam.ts`) — OAuth test helpers only
 *   - `src/ui/LocalModelSection.tsx` — stores the Hugging Face access token
 *     (provider id `"huggingface"`) used as a gated-download `Authorization`
 *     header, not an LLM-provider API key; this is the same
 *     `credentials/<provider>` slot the "do NOT use for LLM provider API
 *     keys" warning above is about, but "huggingface" is not a `ModelRuntime`
 *     provider so there is no `set_provider_api_key` slot for it to collide
 *     with.
 */
import { Client, Stronghold, type Store } from "@tauri-apps/plugin-stronghold";
import { appDataDir, join } from "@tauri-apps/api/path";

// Deterministic plaintext password. The Rust-side plugin re-hashes this with
// the per-install salt via Argon2 before unlocking the vault, so the secret
// material on disk is unique per install. See spec deviation #1.
const VAULT_PASSWORD = "PIDROID_VAULT_v1";
const CLIENT_NAME = "pidroid-vault";
const INDEX_KEY = "__provider_index__";

// Single-flight Promise cache — concurrent callers share the same init
// Promise so only one Stronghold.load() + loadClient/createClient sequence
// ever runs. Cleared on rejection so a transient failure (vault lock race,
// cold-start timing, etc.) doesn't poison the cache forever; the next
// caller will retry from scratch.
let openStorePromise: Promise<{ stronghold: Stronghold; store: Store }> | null = null;

async function vaultPath(): Promise<string> {
  const dir = await appDataDir();
  return await join(dir, ".stronghold", "vault.hold");
}

async function openStore(): Promise<{ stronghold: Stronghold; store: Store }> {
  if (!openStorePromise) {
    const p = (async () => {
      const stronghold = await Stronghold.load(await vaultPath(), VAULT_PASSWORD);
      let client: Client;
      try {
        client = await stronghold.loadClient(CLIENT_NAME);
      } catch {
        client = await stronghold.createClient(CLIENT_NAME);
      }
      return { stronghold, store: client.getStore() };
    })();
    p.catch(() => {
      if (openStorePromise === p) openStorePromise = null;
    });
    openStorePromise = p;
  }
  return openStorePromise;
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
