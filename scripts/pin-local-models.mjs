#!/usr/bin/env node
// Pins the network-derived fields (url, fileName, sizeBytes, sha256) of
// src/local-llm/catalog-data.json against the real Hugging Face API.
//
// Why this script exists: the implementation sandbox for
// docs/superpowers/plans/2026-07-24-local-llm-litert.md's Task 6 had
// huggingface.co proxy-blocked, so those fields could not be queried at
// authoring time. src/local-llm/catalog.ts ships with every entry
// `pinned: false` and these fields `null` — an honest "not yet verified"
// state. Run this script from a network-capable machine (the plan owner's
// checkpoint session) to fill them in, then commit the updated
// catalog-data.json.
//
// Node >=18 plain ESM, no dependencies beyond the runtime (global `fetch`,
// `node:fs`, `node:path`, `node:url`). Idempotent: re-running against
// unchanged upstream repos produces byte-identical output.
//
// Selection rule (documented per Task 6 brief step 2): for each repo, list
// files via the HF "tree" API (which — unlike the plain model-info API —
// includes file size and, for Git-LFS-tracked files, the LFS blob's sha256
// under `lfs.oid`) and pick the LARGEST `.litertlm` file. Rationale: these
// repos publish multiple quantization/precision variants of the same model;
// the largest is the highest-fidelity/least-quantized `.litertlm` build,
// which is the one PiDroid wants to offer by default. If a repo ever needs a
// different variant, override by editing CATALOG_REPOS or re-running with a
// narrower selection rule — this is intentionally simple, not clever.
//
// sha256 caveat: HF's LFS metadata's `oid` IS the sha256 of the file for the
// default (sha256-keyed) LFS backend, which is what huggingface.co uses —
// see https://huggingface.co/docs/hub/en/repositories-next-steps (LFS
// pointer files store `oid sha256:<hex>`) and the tree API's `lfs.oid`
// field, which is that hex digest with no prefix. If a selected file is NOT
// LFS-tracked (small non-LFS blob — shouldn't happen for multi-hundred-MB
// `.litertlm` files, but checked defensively), `buildPinnedRecord` throws
// rather than silently pinning a fabricated/missing hash.

import { readFile, writeFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import path from "node:path";

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const CATALOG_DATA_PATH = path.join(__dirname, "..", "src", "local-llm", "catalog-data.json");

// Mirrors src/local-llm/catalog.ts's AUTHORED_MODELS (id, hfRepo,
// requiresHfToken only — the rest of that file's authored metadata doesn't
// matter here). tests/local-llm-catalog.test.ts cross-checks these two
// lists stay in sync so this can't silently drift from the real catalog.
export const CATALOG_REPOS = [
  { id: "qwen3-0.6b", hfRepo: "litert-community/Qwen3-0.6B", requiresHfToken: false },
  { id: "qwen3-8b", hfRepo: "litert-community/Qwen3-8B", requiresHfToken: false },
  { id: "gemma-4-e2b-it", hfRepo: "litert-community/gemma-4-E2B-it-litert-lm", requiresHfToken: false },
];

/**
 * Pure selection rule: given a Hugging Face "tree" API response body (array
 * of `{type, path, size, lfs?}` entries), return the largest `.litertlm`
 * file entry. Throws if none is found.
 */
export function selectModelFile(treeEntries) {
  const candidates = treeEntries.filter(
    (entry) => entry.type === "file" && typeof entry.path === "string" && entry.path.endsWith(".litertlm"),
  );
  if (candidates.length === 0) {
    throw new Error("selectModelFile: no .litertlm file found in tree listing");
  }
  return candidates.reduce((largest, entry) => ((entry.size ?? 0) > (largest.size ?? 0) ? entry : largest));
}

/**
 * Pure builder: turns a selected tree entry (plus the repo id it came from)
 * into the `catalog-data.json` record shape. Throws with a clear message if
 * the file has no LFS sha256 — never fabricates a hash.
 */
export function buildPinnedRecord(hfRepo, entry) {
  const oid = entry.lfs?.oid;
  if (!oid || !/^[0-9a-f]{64}$/i.test(oid)) {
    throw new Error(
      `buildPinnedRecord: "${hfRepo}"'s selected file "${entry.path}" has no usable LFS sha256 ` +
        `(entry.lfs.oid was ${JSON.stringify(oid)}). Refusing to pin without a verified hash — ` +
        "inspect the tree API response for this repo manually.",
    );
  }
  const fileName = entry.path.split("/").pop();
  const sizeBytes = entry.size ?? entry.lfs?.size;
  if (typeof sizeBytes !== "number" || sizeBytes <= 0) {
    throw new Error(`buildPinnedRecord: "${hfRepo}"'s selected file "${entry.path}" has no positive size`);
  }
  return {
    pinned: true,
    url: `https://huggingface.co/${hfRepo}/resolve/main/${entry.path}`,
    fileName,
    sizeBytes,
    sha256: oid.toLowerCase(),
  };
}

/**
 * Pure merge: returns a NEW catalog-data object with `id`'s record replaced
 * by `record`, leaving every other id untouched. Never mutates `existing`.
 */
export function mergeCatalogData(existing, id, record) {
  return { ...existing, [id]: record };
}

async function fetchTree(hfRepo, token) {
  const url = `https://huggingface.co/api/models/${hfRepo}/tree/main?recursive=true`;
  const headers = token ? { Authorization: `Bearer ${token}` } : undefined;
  const res = await fetch(url, { headers });
  if (!res.ok) {
    throw new Error(`fetchTree: GET ${url} -> ${res.status} ${res.statusText}`);
  }
  return res.json();
}

async function main() {
  const existingRaw = await readFile(CATALOG_DATA_PATH, "utf-8");
  let data = JSON.parse(existingRaw);

  for (const { id, hfRepo, requiresHfToken } of CATALOG_REPOS) {
    const token = requiresHfToken ? process.env.HF_TOKEN : undefined;
    if (requiresHfToken && !token) {
      throw new Error(`main: "${hfRepo}" (id "${id}") requires HF_TOKEN to be set to query a gated repo`);
    }
    console.log(`Querying ${hfRepo}...`);
    const tree = await fetchTree(hfRepo, token);
    const selected = selectModelFile(tree);
    const record = buildPinnedRecord(hfRepo, selected);
    data = mergeCatalogData(data, id, record);
    console.log(`  -> ${record.fileName} (${record.sizeBytes} bytes, sha256 ${record.sha256})`);
  }

  await writeFile(CATALOG_DATA_PATH, JSON.stringify(data, null, 2) + "\n", "utf-8");
  console.log(`Wrote ${CATALOG_DATA_PATH}`);
}

// Only run network side-effects when invoked directly (`node
// scripts/pin-local-models.mjs`), not when imported for its pure functions
// by tests/local-llm-catalog.test.ts.
if (process.argv[1] === __filename) {
  main().catch((err) => {
    console.error(err);
    process.exitCode = 1;
  });
}
