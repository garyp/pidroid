import { describe, expect, it, vi, beforeEach } from "vitest";

// ──────────────────────────────────────────────────────────────────────────────
// Fake Stronghold infrastructure (same pattern as auth-migration.test.ts)
// ──────────────────────────────────────────────────────────────────────────────

type Bytes = number[];
class FakeStore {
  data = new Map<string, Bytes>();
  shouldFailOnInsertOf: string | null = null;
  async get(key: string): Promise<Uint8Array | null> {
    const v = this.data.get(key);
    return v ? new Uint8Array(v) : null;
  }
  async insert(key: string, value: Bytes): Promise<void> {
    if (this.shouldFailOnInsertOf === key) {
      throw new Error(`forced failure on ${key}`);
    }
    this.data.set(key, value);
  }
  async remove(key: string): Promise<void> {
    this.data.delete(key);
  }
}
const fakeStore = new FakeStore();
const fakeClient = { getStore: () => fakeStore };
const fakeStronghold = {
  loadClient: vi.fn(async () => fakeClient),
  createClient: vi.fn(async () => fakeClient),
  save: vi.fn(async () => {}),
};

vi.mock("@tauri-apps/plugin-stronghold", () => ({
  Stronghold: { load: vi.fn(async () => fakeStronghold) },
  Client: class {},
}));

vi.mock("@tauri-apps/api/path", () => ({
  appDataDir: vi.fn(async () => "/tmp/fake-app-data"),
  join: vi.fn(async (...parts: string[]) => parts.join("/")),
}));

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(async () => undefined),
}));

// ──────────────────────────────────────────────────────────────────────────────
// Helpers
// ──────────────────────────────────────────────────────────────────────────────

/**
 * Flush the microtask queue so that fire-and-forget Stronghold persist calls
 * triggered by the synchronous withLock path have a chance to complete.
 */
async function flushMicrotasks(): Promise<void> {
  await new Promise<void>((resolve) => setTimeout(resolve, 0));
}

/**
 * Read the raw JSON blob stored in Stronghold under the auth-storage key.
 * Returns parsed AuthStorageData or null if not present.
 */
function readStoredBlob(): Record<string, unknown> | null {
  const STRONGHOLD_KEY = "auth-storage/json-blob";
  const bytes = fakeStore.data.get(`credentials/${STRONGHOLD_KEY}`);
  if (!bytes) return null;
  const json = new TextDecoder().decode(new Uint8Array(bytes));
  return JSON.parse(json) as Record<string, unknown>;
}

// ──────────────────────────────────────────────────────────────────────────────
// Module under test — imported after mocks are in place
// ──────────────────────────────────────────────────────────────────────────────

import {
  createStrongholdAuthStorage,
  clearStrongholdAuthStorage,
} from "../src/agent/stronghold-auth-storage";
import type { AuthCredential } from "@earendil-works/pi-coding-agent";

beforeEach(() => {
  fakeStore.data.clear();
  fakeStore.shouldFailOnInsertOf = null;
  fakeStronghold.save.mockClear();
});

// ──────────────────────────────────────────────────────────────────────────────
// Tests
// ──────────────────────────────────────────────────────────────────────────────

describe("createStrongholdAuthStorage", () => {
  it("returns an AuthStorage instance with no credentials when Stronghold is empty", async () => {
    const authStorage = await createStrongholdAuthStorage();
    expect(authStorage.list()).toEqual([]);
    expect(authStorage.get("anthropic")).toBeUndefined();
  });

  it("set stores a credential retrievable via get", async () => {
    const authStorage = await createStrongholdAuthStorage();
    const cred: AuthCredential = { type: "api_key", key: "sk-ant-test123" };
    authStorage.set("anthropic", cred);
    expect(authStorage.get("anthropic")).toEqual(cred);
  });

  it("set persists the credential to Stronghold in the background", async () => {
    const authStorage = await createStrongholdAuthStorage();
    const cred: AuthCredential = { type: "api_key", key: "sk-ant-test123" };
    authStorage.set("anthropic", cred);
    await flushMicrotasks();
    const blob = readStoredBlob();
    expect(blob).not.toBeNull();
    expect((blob as Record<string, { type: string; key: string }>)["anthropic"]).toEqual(cred);
  });

  it("get returns undefined for an unknown provider", async () => {
    const authStorage = await createStrongholdAuthStorage();
    expect(authStorage.get("unknown-provider")).toBeUndefined();
  });

  it("remove makes get return undefined for that provider", async () => {
    const authStorage = await createStrongholdAuthStorage();
    const cred: AuthCredential = { type: "api_key", key: "sk-ant-test456" };
    authStorage.set("anthropic", cred);
    expect(authStorage.get("anthropic")).toEqual(cred);
    authStorage.remove("anthropic");
    expect(authStorage.get("anthropic")).toBeUndefined();
  });

  it("remove persists the deletion to Stronghold", async () => {
    const authStorage = await createStrongholdAuthStorage();
    const cred: AuthCredential = { type: "api_key", key: "sk-ant-test456" };
    authStorage.set("anthropic", cred);
    authStorage.remove("anthropic");
    await flushMicrotasks();
    const blob = readStoredBlob();
    // Blob should exist but anthropic key should be absent
    expect(blob).not.toBeNull();
    expect(blob!["anthropic"]).toBeUndefined();
  });

  it("list returns all providers that have been set", async () => {
    const authStorage = await createStrongholdAuthStorage();
    authStorage.set("anthropic", { type: "api_key", key: "sk-ant-aaa" });
    authStorage.set("openai", { type: "api_key", key: "sk-oai-bbb" });
    expect(authStorage.list().sort()).toEqual(["anthropic", "openai"]);
  });

  it("list does not include removed providers", async () => {
    const authStorage = await createStrongholdAuthStorage();
    authStorage.set("anthropic", { type: "api_key", key: "sk-ant-ccc" });
    authStorage.set("openai", { type: "api_key", key: "sk-oai-ddd" });
    authStorage.remove("anthropic");
    expect(authStorage.list()).toEqual(["openai"]);
  });

  it("has returns true for a stored provider and false for an unknown one", async () => {
    const authStorage = await createStrongholdAuthStorage();
    authStorage.set("anthropic", { type: "api_key", key: "sk-ant-eee" });
    expect(authStorage.has("anthropic")).toBe(true);
    expect(authStorage.has("unknown")).toBe(false);
  });

  it("loads previously persisted credentials on construction", async () => {
    // First session: store a credential
    const authStorage1 = await createStrongholdAuthStorage();
    const cred: AuthCredential = { type: "api_key", key: "sk-ant-persisted" };
    authStorage1.set("anthropic", cred);
    await flushMicrotasks();

    // Verify it is in Stronghold
    expect(readStoredBlob()).not.toBeNull();

    // Second session: create a fresh AuthStorage — should load from Stronghold
    const authStorage2 = await createStrongholdAuthStorage();
    expect(authStorage2.get("anthropic")).toEqual(cred);
    expect(authStorage2.list()).toContain("anthropic");
  });

  // T10: back-to-back sync writes preserve both
  it("persists both credentials when two sync set() calls happen back-to-back", async () => {
    const authStorage = await createStrongholdAuthStorage();
    authStorage.set("anthropic", { type: "api_key", key: "first" });
    authStorage.set("openai", { type: "api_key", key: "second" });
    await flushMicrotasks();
    const blob = readStoredBlob() as Record<string, { type: string; key: string }>;
    expect(blob.anthropic).toEqual({ type: "api_key", key: "first" });
    expect(blob.openai).toEqual({ type: "api_key", key: "second" });
  });

  // T11: persist failure invokes onPersistError
  it("invokes onPersistError when Stronghold rejects the write", async () => {
    const errors: unknown[] = [];
    const authStorage = await createStrongholdAuthStorage({
      onPersistError: (err) => errors.push(err),
    });
    fakeStore.shouldFailOnInsertOf = "credentials/auth-storage/json-blob";
    authStorage.set("anthropic", { type: "api_key", key: "x" });
    await flushMicrotasks();
    expect(errors.length).toBe(1);
    expect(String(errors[0])).toMatch(/forced failure/);
  });

  // T12: malformed JSON on load throws
  it("throws on malformed Stronghold JSON at load time", async () => {
    // Pre-populate Stronghold with bad JSON
    fakeStore.data.set(
      "credentials/auth-storage/json-blob",
      Array.from(new TextEncoder().encode("{ not valid json")),
    );
    await expect(createStrongholdAuthStorage()).rejects.toThrow(/malformed AuthStorage JSON/);
  });
});

describe("clearStrongholdAuthStorage", () => {
  it("removes the persisted blob from Stronghold", async () => {
    const authStorage = await createStrongholdAuthStorage();
    authStorage.set("anthropic", { type: "api_key", key: "sk-ant-fff" });
    await flushMicrotasks();
    expect(readStoredBlob()).not.toBeNull();

    await clearStrongholdAuthStorage();
    expect(readStoredBlob()).toBeNull();
  });
});
