// Retention sweep for session exports (src/agent/prune-exports.ts).
//
// The sweep exists because the exported file must OUTLIVE the share: on Android
// the recipient reads a FileProvider content:// URI asynchronously, so there is
// no safe moment to delete right after sharing. These tests pin the two rules
// that keep that from becoming unbounded growth, and — most importantly — that
// the file currently being shared is never one of the casualties.
import { beforeEach, describe, expect, it, vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import {
  pruneExports,
  EXPORT_KEEP_NEWEST,
  EXPORT_MAX_AGE_MS,
} from "../src/agent/prune-exports";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn().mockResolvedValue(undefined),
}));

const mockInvoke = vi.mocked(invoke);

const NOW = 1_800_000_000_000;

/** Wire fs_readdir/fs_stat to a fixture of {name → mtime}, and record removals. */
function seedExports(files: Record<string, number>): { removed: string[] } {
  const removed: string[] = [];
  mockInvoke.mockImplementation((cmd: string, args?: unknown) => {
    if (cmd === "fs_readdir") {
      return Promise.resolve(
        Object.keys(files).map((name) => ({ name, is_file: true, is_dir: false, size: 1 })),
      );
    }
    if (cmd === "fs_stat") {
      const name = String((args as { path?: string })?.path).split("/").pop()!;
      return Promise.resolve({ is_file: true, is_dir: false, size: 1, modified_ms: files[name] });
    }
    if (cmd === "fs_remove") {
      removed.push(String((args as { path?: string })?.path).split("/").pop()!);
      return Promise.resolve(undefined);
    }
    return Promise.resolve(undefined);
  });
  return { removed };
}

describe("pruneExports", () => {
  beforeEach(() => {
    mockInvoke.mockReset();
  });

  it("keeps the newest EXPORT_KEEP_NEWEST files and drops the rest", async () => {
    const files: Record<string, number> = {};
    for (let i = 0; i < EXPORT_KEEP_NEWEST + 3; i++) {
      files[`s-${i}.jsonl`] = NOW - i * 60_000; // s-0 newest
    }
    seedExports(files);

    const removed = await pruneExports({ now: NOW });

    const expected = Array.from({ length: 3 }, (_, i) => `s-${EXPORT_KEEP_NEWEST + i}.jsonl`);
    expect(removed.sort()).toEqual(expected.sort());
  });

  it("never deletes keepPath, even when it would fall outside the keep count", async () => {
    // The file just written is the one being handed to the share sheet. Make it
    // look like the OLDEST file so only the explicit keepPath guard can save it.
    const files: Record<string, number> = { "being-shared.jsonl": NOW - 10 * 60_000 };
    for (let i = 0; i < EXPORT_KEEP_NEWEST + 2; i++) {
      files[`s-${i}.jsonl`] = NOW - i * 1_000;
    }
    seedExports(files);

    const removed = await pruneExports({ keepPath: "exports/being-shared.jsonl", now: NOW });

    expect(removed).not.toContain("being-shared.jsonl");
    expect(removed.length).toBeGreaterThan(0);
  });

  it("drops files past the age limit even when within the keep count", async () => {
    seedExports({
      "fresh.jsonl": NOW - 1_000,
      "ancient.jsonl": NOW - EXPORT_MAX_AGE_MS - 1_000,
    });

    const removed = await pruneExports({ now: NOW });

    expect(removed).toEqual(["ancient.jsonl"]);
  });

  it("ignores non-jsonl files in exports/", async () => {
    const removed: string[] = [];
    mockInvoke.mockImplementation((cmd: string, args?: unknown) => {
      if (cmd === "fs_readdir") {
        return Promise.resolve([
          { name: "notes.txt", is_file: true, is_dir: false, size: 1 },
          { name: "subdir", is_file: false, is_dir: true, size: 0 },
        ]);
      }
      if (cmd === "fs_remove") {
        removed.push(String((args as { path?: string })?.path));
        return Promise.resolve(undefined);
      }
      return Promise.resolve({ modified_ms: 0 });
    });

    await pruneExports({ now: NOW });

    expect(removed).toEqual([]);
  });

  it("returns quietly when exports/ does not exist yet", async () => {
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === "fs_readdir") return Promise.reject(new Error("No such file or directory"));
      return Promise.resolve(undefined);
    });

    await expect(pruneExports({ now: NOW })).resolves.toEqual([]);
    expect(mockInvoke.mock.calls.some((c) => c[0] === "fs_remove")).toBe(false);
  });

  it("keeps going when one delete fails", async () => {
    const files: Record<string, number> = {};
    for (let i = 0; i < EXPORT_KEEP_NEWEST + 2; i++) files[`s-${i}.jsonl`] = NOW - i * 60_000;
    const removed: string[] = [];
    mockInvoke.mockImplementation((cmd: string, args?: unknown) => {
      if (cmd === "fs_readdir") {
        return Promise.resolve(
          Object.keys(files).map((name) => ({ name, is_file: true, is_dir: false, size: 1 })),
        );
      }
      if (cmd === "fs_stat") {
        const name = String((args as { path?: string })?.path).split("/").pop()!;
        return Promise.resolve({ modified_ms: files[name] });
      }
      if (cmd === "fs_remove") {
        const name = String((args as { path?: string })?.path).split("/").pop()!;
        if (name === `s-${EXPORT_KEEP_NEWEST}.jsonl`) return Promise.reject(new Error("EPERM"));
        removed.push(name);
        return Promise.resolve(undefined);
      }
      return Promise.resolve(undefined);
    });

    const result = await pruneExports({ now: NOW });

    // The undeletable file is skipped; the next one over the cap still goes.
    expect(result).toEqual([`s-${EXPORT_KEEP_NEWEST + 1}.jsonl`]);
    expect(removed).toEqual([`s-${EXPORT_KEEP_NEWEST + 1}.jsonl`]);
  });
});
