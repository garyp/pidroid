#!/usr/bin/env node
// Fetch and verify the external WASM bundle declared in
// src-tauri/resources/wasm/bundle.lock.json.
//
// Behavior:
// - For each entry: if local file exists with matching SHA256, skip.
// - Otherwise download, verify SHA256, write to disk. Mismatch on download
//   bytes refuses to write and exits non-zero.
// - Mismatch on a local file (e.g., lockfile was updated to a new pin) is
//   treated as "stale" and re-downloaded.
//
// Reproducibility contract: the lockfile is authoritative. Anyone running
// this script with a given lockfile will end up with byte-identical files.

import { createHash } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const __dirname = dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = resolve(__dirname, "..");
const BUNDLE_DIR = resolve(REPO_ROOT, "src-tauri/resources/wasm");
const LOCK_PATH = join(BUNDLE_DIR, "bundle.lock.json");

function sha256(bytes) {
  return createHash("sha256").update(bytes).digest("hex");
}

function logInfo(msg) {
  console.log(`[wasm-bundle] ${msg}`);
}

function logError(msg) {
  console.error(`[wasm-bundle] ${msg}`);
}

async function fetchAndVerify(name, entry) {
  const dest = join(BUNDLE_DIR, name);

  if (existsSync(dest)) {
    const localHash = sha256(readFileSync(dest));
    if (localHash === entry.sha256) {
      return { name, status: "skip" };
    }
    logInfo(
      `${name}: local hash ${localHash.slice(0, 12)}… != lockfile ${entry.sha256.slice(0, 12)}…, refetching`,
    );
  }

  logInfo(`downloading ${name} from ${entry.url}`);
  const res = await fetch(entry.url, { redirect: "follow" });
  if (!res.ok) {
    throw new Error(
      `${name}: HTTP ${res.status} ${res.statusText} from ${entry.url}`,
    );
  }

  const bytes = new Uint8Array(await res.arrayBuffer());
  const fetchedHash = sha256(bytes);
  if (fetchedHash !== entry.sha256) {
    throw new Error(
      `${name}: downloaded bytes have SHA256 ${fetchedHash}, expected ${entry.sha256}. Refusing to write — the upstream artifact may have been republished. Update bundle.lock.json explicitly if this is intentional.`,
    );
  }
  if (typeof entry.size === "number" && bytes.length !== entry.size) {
    throw new Error(
      `${name}: downloaded ${bytes.length} bytes, lockfile expects ${entry.size}. Refusing to write.`,
    );
  }

  writeFileSync(dest, bytes);
  return { name, status: "downloaded", size: bytes.length };
}

async function main() {
  if (!existsSync(LOCK_PATH)) {
    logError(`lockfile missing at ${LOCK_PATH}`);
    process.exit(1);
  }
  const lock = JSON.parse(readFileSync(LOCK_PATH, "utf8"));
  mkdirSync(BUNDLE_DIR, { recursive: true });

  const entries = Object.entries(lock);
  const results = await Promise.all(
    entries.map(([name, entry]) => fetchAndVerify(name, entry)),
  );

  const downloaded = results.filter((r) => r.status === "downloaded");
  if (downloaded.length === 0) {
    logInfo(`all ${entries.length} binary(ies) present with matching hash`);
  } else {
    logInfo(
      `${downloaded.length} binary(ies) downloaded and verified (${entries.length - downloaded.length} already present)`,
    );
  }
}

main().catch((err) => {
  logError(err instanceof Error ? err.message : String(err));
  process.exit(1);
});
