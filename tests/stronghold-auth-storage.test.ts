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
