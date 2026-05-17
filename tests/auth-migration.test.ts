import { describe, expect, it, vi, beforeEach } from "vitest";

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

const legacyFile = { present: true, raw: "" };
vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(async (cmd: string, args: any) => {
    if (cmd === "fs_exists") {
      return args.path === "credentials.json" ? legacyFile.present : false;
    }
    if (cmd === "fs_read_file") {
      if (args.path === "credentials.json" && legacyFile.present) return legacyFile.raw;
      throw new Error(`no such file: ${args.path}`);
    }
    if (cmd === "fs_remove") {
      if (args.path === "credentials.json") legacyFile.present = false;
      return undefined;
    }
    return undefined;
  }),
}));

import { migrateLegacyCredentials, getCredential, listProviders } from "../src/lib/auth";

beforeEach(() => {
  fakeStore.data.clear();
  fakeStore.shouldFailOnInsertOf = null;
  legacyFile.present = true;
  legacyFile.raw = "";
});

describe("migrateLegacyCredentials", () => {
  it("moves every string entry from the legacy file into the vault", async () => {
    legacyFile.raw = JSON.stringify({ anthropic: "sk-ant", openai: "sk-oai" });
    const { migrated } = await migrateLegacyCredentials();
    expect(migrated).toBe(2);
    expect(await getCredential("anthropic")).toBe("sk-ant");
    expect(await getCredential("openai")).toBe("sk-oai");
    expect(legacyFile.present).toBe(false);
    expect((await listProviders()).sort()).toEqual(["anthropic", "openai"]);
  });

  it("no-ops when the legacy file is absent", async () => {
    legacyFile.present = false;
    const result = await migrateLegacyCredentials();
    expect(result).toEqual({ migrated: 0, remaining: 0 });
  });

  it("preserves the legacy file on mid-loop failure and reports partial progress", async () => {
    legacyFile.raw = JSON.stringify({ anthropic: "sk-ant", openai: "sk-oai" });
    fakeStore.shouldFailOnInsertOf = "credentials/openai";
    await expect(migrateLegacyCredentials()).rejects.toThrow(/migration failed after 1 of 2/);
    expect(legacyFile.present).toBe(true);
    expect(await getCredential("anthropic")).toBe("sk-ant");
  });

  it("re-running migration after partial failure idempotently completes", async () => {
    legacyFile.raw = JSON.stringify({ anthropic: "sk-ant", openai: "sk-oai" });
    fakeStore.shouldFailOnInsertOf = "credentials/openai";
    await expect(migrateLegacyCredentials()).rejects.toThrow();
    fakeStore.shouldFailOnInsertOf = null;
    const { migrated } = await migrateLegacyCredentials();
    expect(migrated).toBe(2);
    expect(legacyFile.present).toBe(false);
  });
});
