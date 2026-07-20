import { it, expect, beforeEach, vi } from "vitest";

// In-memory Stronghold slot backing src/lib/auth.
const slots = new Map<string, string>();
vi.mock("../src/lib/auth", () => ({
  getCredential: vi.fn(async (k: string) => slots.get(k) ?? null),
  setCredential: vi.fn(async (k: string, v: string) => {
    slots.set(k, v);
  }),
  removeCredential: vi.fn(async (k: string) => {
    slots.delete(k);
  }),
}));

import { createStrongholdCredentialStore, clearStrongholdAuthStorage } from "../src/agent/stronghold-auth-storage";
import type { Credential } from "@earendil-works/pi-ai";

const KEY = "auth-storage/json-blob";

beforeEach(() => {
  slots.clear();
  vi.clearAllMocks();
});

it("stores and reads an api_key credential", async () => {
  const store = await createStrongholdCredentialStore();
  await store.modify("anthropic", async () => ({ type: "api_key", key: "sk-test" }));
  expect(await store.read("anthropic")).toEqual({ type: "api_key", key: "sk-test" });
  // persisted as a flat blob under the existing key
  expect(JSON.parse(slots.get(KEY)!)).toEqual({ anthropic: { type: "api_key", key: "sk-test" } });
});

it("list() returns provider ids and types", async () => {
  const store = await createStrongholdCredentialStore();
  await store.modify("anthropic", async () => ({ type: "api_key", key: "sk" }));
  await store.modify("openai", async () => ({ type: "oauth", refresh: "r", access: "a", expires: 1 }));
  expect(await store.list()).toEqual(
    expect.arrayContaining([
      { providerId: "anthropic", type: "api_key" },
      { providerId: "openai", type: "oauth" },
    ]),
  );
});

it("delete() removes a credential and persists", async () => {
  const store = await createStrongholdCredentialStore();
  await store.modify("anthropic", async () => ({ type: "api_key", key: "sk" }));
  await store.delete("anthropic");
  expect(await store.read("anthropic")).toBeUndefined();
  expect(JSON.parse(slots.get(KEY)!)).toEqual({});
});

it("loads a 0.75.4-format blob unchanged (migration compatibility)", async () => {
  // Old AuthStorage persisted a flat provider->credential map at the same key.
  slots.set(
    KEY,
    JSON.stringify({
      anthropic: { type: "oauth", refresh: "r", access: "a", expires: 1750000000000 },
      openai: { type: "api_key", key: "sk-old" },
    }),
  );
  const store = await createStrongholdCredentialStore();
  expect(await store.read("openai")).toEqual({ type: "api_key", key: "sk-old" });
  expect((await store.read("anthropic"))?.type).toBe("oauth");
});

it("throws on malformed stored JSON (fail-fast)", async () => {
  slots.set(KEY, "{not json");
  await expect(createStrongholdCredentialStore()).rejects.toThrow(/malformed/i);
});

it("drops entries that are not valid Credential shapes", async () => {
  slots.set(KEY, JSON.stringify({ good: { type: "api_key", key: "k" }, bad: { type: "nonsense" } }));
  const store = await createStrongholdCredentialStore();
  expect(await store.read("good")).toEqual({ type: "api_key", key: "k" });
  expect(await store.read("bad")).toBeUndefined();
});

it("clearStrongholdAuthStorage removes the persisted blob", async () => {
  const store = await createStrongholdCredentialStore();
  await store.modify("anthropic", async () => ({ type: "api_key", key: "sk" }));
  expect(slots.has(KEY)).toBe(true);
  await clearStrongholdAuthStorage();
  expect(slots.has(KEY)).toBe(false);
});

it("modify() returning undefined leaves the entry unchanged (no-op, not a delete)", async () => {
  const store = await createStrongholdCredentialStore();
  await store.modify("anthropic", async () => ({ type: "api_key", key: "sk-test" }));

  const result = await store.modify("anthropic", async () => undefined);

  // Contract: undefined means "leave unchanged" — modify() resolves the
  // current (unchanged) credential, not undefined.
  expect(result).toEqual({ type: "api_key", key: "sk-test" });
  expect(await store.read("anthropic")).toEqual({ type: "api_key", key: "sk-test" });
  // The persisted blob must not have been corrupted (no delete persisted).
  expect(JSON.parse(slots.get(KEY)!)).toEqual({ anthropic: { type: "api_key", key: "sk-test" } });
});

it("serializes concurrent modify() calls per provider (mutual exclusion)", async () => {
  const store = await createStrongholdCredentialStore();
  await store.modify("anthropic", async () => ({ type: "api_key", key: "v0" }));

  const observedCurrent: (Credential | undefined)[] = [];

  // Both calls start "concurrently" (before either awaits) to force overlap;
  // each callback yields a microtask before resolving so a naive
  // read-modify-write (no locking) would let both read the same stale value.
  const p1 = store.modify("anthropic", async (current) => {
    observedCurrent.push(current);
    await Promise.resolve();
    return { type: "api_key", key: "v1" };
  });
  const p2 = store.modify("anthropic", async (current) => {
    observedCurrent.push(current);
    await Promise.resolve();
    return { type: "api_key", key: "v2" };
  });

  const [r1, r2] = await Promise.all([p1, p2]);

  // Second call must observe the first call's written value, proving the
  // read-modify-write pair was serialized rather than interleaved.
  expect(observedCurrent[0]).toEqual({ type: "api_key", key: "v0" });
  expect(observedCurrent[1]).toEqual({ type: "api_key", key: "v1" });
  expect(r1).toEqual({ type: "api_key", key: "v1" });
  expect(r2).toEqual({ type: "api_key", key: "v2" });
  expect(await store.read("anthropic")).toEqual({ type: "api_key", key: "v2" });
});

it("throws the friendly malformed error on a non-object JSON blob (e.g. `null`)", async () => {
  slots.set(KEY, "null");
  await expect(createStrongholdCredentialStore()).rejects.toThrow(/malformed/i);
});
