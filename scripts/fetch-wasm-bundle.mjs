#!/usr/bin/env node
// Fetch and verify the external WASM bundle declared in
// scripts/wasm/bundle.lock.json.
//
// Behavior:
// - For each entry: if local file exists with matching SHA256, skip.
// - Otherwise download, verify SHA256, write to disk. Mismatch on download
//   bytes refuses to write and exits non-zero.
// - Mismatch on a local file (e.g., lockfile was updated to a new pin) is
//   treated as "stale" and re-downloaded.
//
// Tarball entries (tarball: true):
// - Download the .tar.gz, verify sha256_archive.
// - Extract the file named by `extract` from the tarball.
// - Verify the extracted file's sha256 matches.
// - Write as <key> in the bundle dir.
// - No npm dependencies — tar is hand-rolled over gzip via node:zlib.
//
// Reproducibility contract: the lockfile is authoritative. Anyone running
// this script with a given lockfile will end up with byte-identical files.

import { createHash } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { gunzipSync } from "node:zlib";

const __dirname = dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = resolve(__dirname, "..");
// Binary output dir: a Vite public/ asset dir so the files are served at the
// origin root (/wasm/<name>) in dev and copied verbatim into dist/ at build.
const BUNDLE_DIR = resolve(REPO_ROOT, "public/wasm");
// Lockfile is the committed reproducibility input, kept next to this script.
// It lives outside public/ so Vite does not copy it into dist/.
const LOCK_PATH = resolve(REPO_ROOT, "scripts/wasm/bundle.lock.json");

function sha256(bytes) {
  return createHash("sha256").update(bytes).digest("hex");
}

function logInfo(msg) {
  console.log(`[wasm-bundle] ${msg}`);
}

function logError(msg) {
  console.error(`[wasm-bundle] ${msg}`);
}

/**
 * Extract a single named file from an uncompressed tar buffer.
 *
 * Tar format (POSIX ustar):
 *  - 512-byte blocks
 *  - Header: name[100], mode[8], uid[8], gid[8], size[12 octal], mtime[12],
 *    checksum[8], typeflag[1], linkname[100], magic[6], version[2],
 *    uname[32], gname[32], devmajor[8], devminor[8], prefix[155], pad to 512
 *  - File data follows header, padded to 512-byte block alignment
 *  - Two consecutive zero-blocks signal end of archive
 *
 * @param {Buffer} tarBuf  Uncompressed tar data
 * @param {string} target  Path inside tarball to extract (e.g. "dir/file.wasm")
 * @returns {Buffer}       Contents of the matched file
 */
function extractFromTar(tarBuf, target) {
  const BLOCK = 512;
  let offset = 0;

  while (offset + BLOCK <= tarBuf.length) {
    const header = tarBuf.subarray(offset, offset + BLOCK);

    // Two consecutive zero-blocks = end of archive
    if (header.every((b) => b === 0)) {
      break;
    }

    // Name: bytes 0-99, null-terminated
    const nameRaw = header.subarray(0, 100);
    const nameEnd = nameRaw.indexOf(0);
    const name = nameRaw.subarray(0, nameEnd === -1 ? 100 : nameEnd).toString("utf8");

    // Prefix (ustar): bytes 345-499, null-terminated
    const prefixRaw = header.subarray(345, 500);
    const prefixEnd = prefixRaw.indexOf(0);
    const prefix = prefixRaw.subarray(0, prefixEnd === -1 ? 155 : prefixEnd).toString("utf8");
    const fullName = prefix.length > 0 ? `${prefix}/${name}` : name;

    // Typeflag: byte 156; '0' or '\0' = regular file
    const typeflag = header[156];

    // File size: bytes 124-135, octal string, null-terminated
    const sizeStr = header.subarray(124, 136).toString("utf8").trimEnd().replace(/\0/g, "");
    const fileSize = parseInt(sizeStr, 8);

    offset += BLOCK;

    if (typeflag === 0x30 /* '0' */ || typeflag === 0x00 /* '\0' */) {
      if (fullName === target || name === target) {
        return Buffer.from(tarBuf.subarray(offset, offset + fileSize));
      }
      // Skip file content (padded to 512-byte boundary)
      offset += Math.ceil(fileSize / BLOCK) * BLOCK;
    }
    // For non-regular-file entries (directories, symlinks, etc.) there is no
    // data block (or the size is 0), so we only advance past any content blocks.
    else {
      if (fileSize > 0) {
        offset += Math.ceil(fileSize / BLOCK) * BLOCK;
      }
    }
  }

  throw new Error(
    `extractFromTar: "${target}" not found in archive. Available entries listed above.`,
  );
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

  const rawBytes = new Uint8Array(await res.arrayBuffer());

  if (entry.tarball) {
    // Verify the archive hash first
    const archiveHash = sha256(rawBytes);
    if (archiveHash !== entry.sha256_archive) {
      throw new Error(
        `${name}: tarball SHA256 is ${archiveHash}, expected ${entry.sha256_archive}. Refusing to extract — the upstream artifact may have been republished. Update bundle.lock.json explicitly if this is intentional.`,
      );
    }

    // Decompress and extract the target file
    logInfo(`${name}: extracting ${entry.extract} from tarball`);
    const tarBuf = gunzipSync(rawBytes);
    const extracted = extractFromTar(tarBuf, entry.extract);

    // Verify extracted file hash
    const extractedHash = sha256(extracted);
    if (extractedHash !== entry.sha256) {
      throw new Error(
        `${name}: extracted file SHA256 is ${extractedHash}, expected ${entry.sha256}. Refusing to write.`,
      );
    }
    if (typeof entry.size === "number" && extracted.length !== entry.size) {
      throw new Error(
        `${name}: extracted file is ${extracted.length} bytes, lockfile expects ${entry.size}. Refusing to write.`,
      );
    }

    writeFileSync(dest, extracted);
    return { name, status: "downloaded", size: extracted.length };
  }

  // Plain (non-tarball) download
  const fetchedHash = sha256(rawBytes);
  if (fetchedHash !== entry.sha256) {
    throw new Error(
      `${name}: downloaded bytes have SHA256 ${fetchedHash}, expected ${entry.sha256}. Refusing to write — the upstream artifact may have been republished. Update bundle.lock.json explicitly if this is intentional.`,
    );
  }
  if (typeof entry.size === "number" && rawBytes.length !== entry.size) {
    throw new Error(
      `${name}: downloaded ${rawBytes.length} bytes, lockfile expects ${entry.size}. Refusing to write.`,
    );
  }

  writeFileSync(dest, rawBytes);
  return { name, status: "downloaded", size: rawBytes.length };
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
