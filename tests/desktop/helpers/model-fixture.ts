/**
 * Provisions the GGUF the desktop suite loads, and places it where the app
 * itself would look for it.
 *
 * NOT a synthetic fixture: the file is the SHIPPING catalog entry's own
 * pinned artifact, and this module verifies it against
 * `catalog-data.json`'s pinned sha256 before handing it to the engine. A
 * fabricated file would fail `llama_model_load` immediately and prove
 * nothing about the decode loop, and a file that merely *looks* right would
 * quietly weaken every downstream assertion — so the hash check is part of
 * the test, not a nicety.
 *
 * The destination path is computed with the app's OWN
 * `modelRelativePath(entry, soc)` against the app's OWN downloads root
 * (queried from the running app via `plugin:file-downloader|get_downloads_root`),
 * rather than a path this file spells out by hand. That is deliberate: it
 * means the spec cannot pass by agreeing with itself about a path the
 * product doesn't use.
 */
import { createHash } from "node:crypto";
import { createReadStream, existsSync, linkSync, mkdirSync, copyFileSync, statSync } from "node:fs";
import { homedir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { execFile } from "node:child_process";
import { promisify } from "node:util";
import {
  LOCAL_MODEL_CATALOG,
  isPinned,
  modelRelativePath,
  type LocalModelEntry,
} from "../../../src/local-llm/catalog";

const exec = promisify(execFile);

/** Same cache directory tests/android/global-setup.ts uses, so a machine that
 * has already run the emulator suite does not download anything twice. */
export const MODEL_CACHE_DIR = resolve(homedir(), ".cache/pidroid-test-models");

/**
 * Which catalog entry this suite drives.
 *
 * `qwen3.5-0.8b` is the smallest `runtime: "llama-cpp"` entry that actually
 * SHIPS (550 MB Q4_K_M, MTP-bundled). Picking a shipping entry rather than a test-only
 * one is the whole point: `contextSize`, the artifact filename, the on-disk
 * slot and the runtime string all come from the real catalog, so a change
 * that broke any of them would break this suite.
 */
export const ENTRY_ID = "qwen3.5-0.8b";

export function catalogEntry(): LocalModelEntry & { sha256: string; url: string; fileName: string } {
  const entry = LOCAL_MODEL_CATALOG.find((e) => e.id === ENTRY_ID);
  if (!entry) throw new Error(`catalog has no entry "${ENTRY_ID}"`);
  if (!isPinned(entry)) {
    throw new Error(
      `catalog entry "${ENTRY_ID}" is not pinned — the desktop suite needs its verified ` +
        `url/sha256. Run \`npm run pin-local-models\`.`,
    );
  }
  if (entry.runtime !== "llama-cpp") {
    throw new Error(
      `catalog entry "${ENTRY_ID}" has runtime "${entry.runtime}" — this suite exists to drive ` +
        `the llama.cpp engine, which is the only local-LLM runtime that exists on desktop ` +
        `(see src-tauri/plugins/tauri-plugin-local-llm/src/desktop.rs).`,
    );
  }
  return entry;
}

async function sha256File(path: string): Promise<string> {
  const hash = createHash("sha256");
  await new Promise<void>((res, rej) => {
    createReadStream(path).on("data", (c) => hash.update(c)).on("end", res).on("error", rej);
  });
  return hash.digest("hex");
}

/**
 * Returns the cached GGUF path, downloading it once if absent. Always
 * verifies the hash — a cached file that fails is re-downloaded rather than
 * used.
 */
export async function ensureCachedGguf(): Promise<string> {
  const entry = catalogEntry();
  const cached = join(MODEL_CACHE_DIR, entry.fileName);

  if (existsSync(cached)) {
    const actual = await sha256File(cached);
    if (actual === entry.sha256) return cached;
    console.warn(
      `[desktop] cached ${cached} hashes to ${actual}, expected ${entry.sha256} — re-downloading`,
    );
  }

  mkdirSync(MODEL_CACHE_DIR, { recursive: true });
  console.log(`[desktop] downloading ${entry.fileName} (${entry.sizeBytes} bytes) from ${entry.url}`);
  try {
    await exec("curl", ["-L", "--fail", "--silent", "--show-error", "-o", cached, entry.url], {
      maxBuffer: 1024 * 1024,
    });
  } catch (err) {
    throw new Error(
      `could not download the desktop suite's GGUF from ${entry.url} (${String(err)}). ` +
        `Pre-populate it instead: place the file at ${cached} (sha256 ${entry.sha256}).`,
    );
  }
  const actual = await sha256File(cached);
  if (actual !== entry.sha256) {
    throw new Error(
      `downloaded ${cached} hashes to ${actual}, but the catalog pins ${entry.sha256}`,
    );
  }
  return cached;
}

/**
 * Places the cached GGUF into `downloadsRoot` at the path the APP computes
 * for this entry's portable slot, and returns that absolute path.
 *
 * Hard-links when possible (same filesystem, instant, no extra half-gigabyte
 * on disk) and falls back to a copy.
 */
export function placeModel(downloadsRoot: string, cachedPath: string): string {
  const entry = catalogEntry();
  const dest = join(downloadsRoot, modelRelativePath(entry, "portable"));
  mkdirSync(dirname(dest), { recursive: true });
  if (existsSync(dest)) return dest;
  try {
    linkSync(cachedPath, dest);
  } catch {
    copyFileSync(cachedPath, dest);
  }
  const size = statSync(dest).size;
  if (size !== entry.sizeBytes) {
    throw new Error(`placed model at ${dest} is ${size} bytes, catalog pins ${entry.sizeBytes}`);
  }
  return dest;
}
