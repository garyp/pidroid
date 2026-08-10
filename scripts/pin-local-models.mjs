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
// Selection rule: for each repo, list files via the HF "tree" API (which —
// unlike the plain model-info API — includes file size and, for Git-LFS-tracked
// files, the LFS blob's sha256 under `lfs.oid`), DISCARD hardware/target-
// specific builds, then pick the LARGEST of the remaining PORTABLE `.litertlm`
// files. Rationale: these repos publish both a portable build and several
// SoC/NPU/GPU-tuned or web/wasm variants (`*.mediatek.*`, `*_qualcomm_*`,
// `*_intel_*`, `*_Google_Tensor_*`, `*-web`, ...). A hardware-specific build
// only loads on its target — e.g. a MediaTek build won't run on a Pixel's
// Tensor TPU or the CPU emulator — so it is NOT a safe single default; picking
// the plain "largest overall" (the original rule) pinned exactly those wrong
// artifacts. Among the portable builds, the largest is still the highest-
// fidelity/least-quantized one, which is what PiDroid offers by default.
// Per-device variant selection, if ever wanted, belongs in a separate layer,
// not this single pinned default. Override by editing CATALOG_REPOS if a repo
// needs a specific variant.
//
// GGUF (runtime: "llama-cpp") selection rule, used by the four `unsloth/*`
// rows in CATALOG_REPOS: resolve the repo's CURRENT revision SHA via
// `fetchModelInfo`, pick the one repo-root `.gguf` whose name carries the
// requested `quant` as a whole token (`selectGgufSibling` — a positive match,
// never "the only/largest .gguf": these repo roots also hold `mmproj-*.gguf`
// vision projectors and `mtp-*.gguf` speculative-decoding drafters), then pin
// it by that SHA rather than by `main` (`buildGgufPinnedRecord`). A floating
// pin would let an upstream chat-template edit silently change on-device
// tool-calling behaviour, since llama.cpp infers its tool-call parser from
// the template embedded in the GGUF. See
// docs/superpowers/decisions/2026-08-01-llama-cpp-model-catalog.md §4/§10.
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
// requiresHfToken, runtime, and — for a "llama-cpp" row — quant; the rest of
// that file's authored metadata doesn't matter here).
// tests/local-llm-catalog.test.ts cross-checks these two lists stay in sync
// so this can't silently drift from the real catalog. `runtime` drives
// `main()`'s dispatch below via `recordForRepo`: a "litert-lm" row is pinned
// against `main` from a tree listing, a "llama-cpp" row resolves a revision
// SHA first and pins the quant named by its `quant` field against that SHA.
export const CATALOG_REPOS = [
  { id: "qwen3-0.6b", hfRepo: "gbpeck/Qwen3-0.6B-litertlm-jinja", requiresHfToken: false, runtime: "litert-lm" },
  { id: "qwen3-8b", hfRepo: "litert-community/Qwen3-8B", requiresHfToken: false, runtime: "litert-lm" },
  {
    id: "gemma-4-e2b-it",
    hfRepo: "litert-community/gemma-4-E2B-it-litert-lm",
    requiresHfToken: false,
    runtime: "litert-lm",
  },
  {
    id: "gemma-4-e4b-it",
    hfRepo: "litert-community/gemma-4-E4B-it-litert-lm",
    requiresHfToken: false,
    runtime: "litert-lm",
  },
  // The GGUF rows. `quant` is REQUIRED for a "llama-cpp" row (`recordForRepo`
  // throws without it) and is the POSITIVE match `selectGgufSibling` uses to
  // pick the weights out of a repo root that also holds `mmproj-*.gguf`
  // vision projectors and `mtp-*.gguf` speculative-decoding drafters.
  // The two Qwen rows point at the MTP-BUNDLED repos (2026-08-03,
  // user-directed swap from the plain -GGUF repos — see
  // docs/superpowers/decisions/2026-08-01-llama-cpp-model-catalog.md §5's
  // second dated amendment). These repos contain NO `mtp-*.gguf`: Qwen3.5's
  // MTP head is inside the Q4_K_M weights themselves, so the blocklist below
  // has nothing to skip here and the selection rule is unchanged.
  { id: "qwen3.5-0.8b", hfRepo: "unsloth/Qwen3.5-0.8B-MTP-GGUF", requiresHfToken: false, runtime: "llama-cpp", quant: "Q4_K_M" },
  { id: "qwen3.5-9b", hfRepo: "unsloth/Qwen3.5-9B-MTP-GGUF", requiresHfToken: false, runtime: "llama-cpp", quant: "Q4_K_M" },
  // Gemma 4 E2B/E4B point at the QAT repos (2026-08-01, user-directed swap
  // from the plain Q4_K_M repos — see
  // docs/superpowers/decisions/2026-08-01-llama-cpp-model-catalog.md §5's
  // dated amendment and §10's tier-2 rows).
  {
    id: "gemma-4-e2b-it-gguf",
    hfRepo: "unsloth/gemma-4-E2B-it-qat-GGUF",
    requiresHfToken: false,
    runtime: "llama-cpp",
    quant: "UD-Q4_K_XL",
  },
  {
    id: "gemma-4-e4b-it-gguf",
    hfRepo: "unsloth/gemma-4-E4B-it-qat-GGUF",
    requiresHfToken: false,
    runtime: "llama-cpp",
    quant: "UD-Q4_K_XL",
  },
];

// A `.litertlm` filename token (split on `.` `_` `-`) that marks the build as
// tuned for a specific SoC/NPU/GPU or the web/wasm runtime rather than being a
// portable default. Matched whole-token + case-insensitively so it never trips
// on a substring inside a legitimate model name (e.g. it must NOT match "e2b",
// "8b", "int8"). SoC codes are matched by shape (mt6993, qcs8275, sm8750).
const HARDWARE_TARGET_TOKEN =
  /^(?:mediatek|mt\d{3,}|qualcomm|snapdragon|qcs\d+|sm\d{4,}|intel|ptl|lnl|tensor|exynos|samsung|apple|coreml|ane|hexagon|adreno|mali|npu|dsp|tpu|web)$/i;

/**
 * True if `fileName` looks like a hardware/target-specific `.litertlm` build
 * (MediaTek/Qualcomm/Intel/Google-Tensor/web/...), i.e. NOT a portable default.
 */
export function isHardwareSpecific(fileName) {
  const base = fileName.replace(/\.litertlm$/i, "");
  return base.split(/[._-]/).some((token) => HARDWARE_TARGET_TOKEN.test(token));
}

/**
 * Pure selection rule: given a Hugging Face "tree" API response body (array
 * of `{type, path, size, lfs?}` entries), return the largest PORTABLE
 * `.litertlm` file entry (hardware/target-specific builds excluded — see
 * `isHardwareSpecific` and the module header). Falls back to the largest
 * overall (with a warning) only if every candidate looks hardware-specific.
 * Throws if there is no `.litertlm` file at all.
 */
export function selectModelFile(treeEntries) {
  const candidates = treeEntries.filter(
    (entry) => entry.type === "file" && typeof entry.path === "string" && entry.path.endsWith(".litertlm"),
  );
  if (candidates.length === 0) {
    throw new Error("selectModelFile: no .litertlm file found in tree listing");
  }
  const portable = candidates.filter((entry) => !isHardwareSpecific(path.basename(entry.path)));
  if (portable.length === 0) {
    console.warn(
      `selectModelFile: all ${candidates.length} .litertlm candidates look hardware/target-specific; ` +
        `falling back to the largest overall — review the repo's file list and the HARDWARE_TARGET_TOKEN set.`,
    );
  }
  const pool = portable.length > 0 ? portable : candidates;
  return pool.reduce((largest, entry) => ((entry.size ?? 0) > (largest.size ?? 0) ? entry : largest));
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

// Vendor token -> family, matched by exact family word or SoC-code shape
// (mt6993, qcs8275, sm8750, ptl, lnl, tensor). Shares the shape vocabulary
// with HARDWARE_TARGET_TOKEN above but returns which vendor family a token
// belongs to, not just "is this hardware-specific".
function vendorFromToken(token) {
  const s = token.toLowerCase();
  if (s === "google" || s === "tensor") return "google";
  if (s === "qualcomm" || s === "snapdragon" || /^qcs\d+$/.test(s) || /^sm\d{4,}$/.test(s)) return "qualcomm";
  if (s === "mediatek" || /^mt\d{3,}$/.test(s)) return "mediatek";
  if (s === "intel" || s === "ptl" || s === "lnl") return "intel";
  return null;
}

/**
 * Parse a hardware-specific `.litertlm` filename into `{vendor, soc}`, or
 * `null` for a portable/web build (no recognized vendor/SoC token anywhere
 * in the name). `soc` is every filename token from the first recognized
 * vendor/SoC-shaped token through the end of the name, lowercased and
 * joined with "-" — e.g. "..._Google_Tensor_G5" -> "google-tensor-g5",
 * "..._qualcomm_sm8750" -> "qualcomm-sm8750", ".mediatek.mt6993" ->
 * "mediatek-mt6993".
 */
export function parseVariant(fileName) {
  const base = fileName.replace(/\.litertlm$/i, "");
  const tokens = base.split(/[._-]/).filter(Boolean);
  const firstIdx = tokens.findIndex((t) => vendorFromToken(t) !== null);
  if (firstIdx === -1) return null; // portable or web/wasm — no vendor/SoC token
  const vendor = vendorFromToken(tokens[firstIdx]);
  const soc = tokens
    .slice(firstIdx)
    .map((t) => t.toLowerCase())
    .join("-");
  return { vendor, soc };
}

/**
 * All hardware-specific `.litertlm` builds in a tree, as pinned variant
 * records (one per recognized SoC build; portable and web/wasm builds are
 * excluded). `hfRepo` is forwarded to `buildPinnedRecord` to compose each
 * variant's download `url`. This function only ever looks at `.litertlm`
 * tree entries, so every variant it emits is `runtime: "litert-lm"` —
 * `LocalModelVariant.runtime` (`src/local-llm/catalog.ts`) is a REQUIRED
 * field, so omitting it here would silently strip it from
 * `catalog-data.json` on the next `npm run pin-local-models` run and let
 * `runtimeForSlot`'s `?? entry.runtime` fallback mask the loss for every
 * variant that happens to share its parent's runtime — masking it exactly
 * for the mixed-runtime case the field exists to support.
 */
export function selectModelFileVariants(treeEntries, hfRepo = "") {
  const out = [];
  for (const entry of treeEntries) {
    if (entry.type !== "file" || typeof entry.path !== "string" || !entry.path.endsWith(".litertlm")) continue;
    const name = entry.path.split("/").pop();
    if (!isHardwareSpecific(name)) continue; // excludes the portable build
    const parsed = parseVariant(name);
    if (!parsed) continue; // e.g. a "-web"/wasm build: hardware-flagged but no vendor/SoC token
    const rec = buildPinnedRecord(hfRepo, entry);
    out.push({ vendor: parsed.vendor, soc: parsed.soc, runtime: "litert-lm", backends: ["npu", "gpu", "cpu"], ...rec });
  }
  return out.sort((a, b) => a.soc.localeCompare(b.soc));
}

/**
 * Pure merge: returns a NEW catalog-data object with `id`'s record replaced
 * by `record`, leaving every other id untouched. Never mutates `existing`.
 */
export function mergeCatalogData(existing, id, record) {
  return { ...existing, [id]: record };
}

// --- GGUF (runtime: "llama-cpp") sibling selection -------------------------
//
// A GGUF repo's "quant" is a real file, not a hardware target: publishers
// (unsloth especially) put several quants of the same model AND unrelated
// same-format artifacts side by side in one repo root — a vision-projector
// (`mmproj-*.gguf`) and, for Gemma-4-family repos, a speculative-decoding
// drafter (`mtp-*.gguf`). Neither is the weights file. Selection therefore
// must be a POSITIVE match on the requested quant token, never "the only
// .gguf present" or "the largest .gguf" — see
// docs/superpowers/decisions/2026-08-01-llama-cpp-model-catalog.md §4.
//
// Multi-part GGUF (`-00001-of-00003.gguf` and friends) is explicitly out of
// v1 scope (the downloader fetches one URL per artifact; stitching several
// shards into one logical file is a separate feature). Pinning part 1 alone
// would silently ship a truncated, unloadable model, so this throws instead.
const MULTI_PART_GGUF_RE = /-\d{5}-of-\d{5}\.gguf$/i;

// A `.gguf` sibling that is NEVER the model weights, even if its name
// happens to contain a quant token — `mmproj-*.gguf` (vision projector) and
// `mtp-*.gguf` (speculative-decoding MTP drafter) both ship alongside the
// weights in real repos, and the drafter is routinely quant-suffixed (e.g.
// unsloth's `MTP/mtp-gemma-4-E2B-it-Q8_0.gguf`), so a plain positive quant
// match alone is not enough to exclude it — see
// docs/superpowers/decisions/2026-08-01-llama-cpp-model-catalog.md §4, whose
// own recommendation this implements: "Constrain the search to the repo
// root AND match the quant, or blocklist the mtp-/mmproj- prefixes
// explicitly — preferably both." `isGgufWeightCandidate` below does both.
const NON_WEIGHT_GGUF_PREFIX_RE = /^(?:mmproj|mtp)-/i;

function escapeRegExp(literal) {
  return literal.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

/**
 * True if `rfilename` could possibly be a model-weights GGUF: ends in
 * `.gguf`, sits at the REPO ROOT (no `/` — excludes e.g. the `MTP/`
 * subdirectory some repos ship), and does not start with a known
 * never-the-weights prefix (`mmproj-`, `mtp-`) even when that file also sits
 * at the repo root (some repos ship a root-level `mtp-*.gguf` convenience
 * alias, see the decision doc §4). Does NOT check the quant — see
 * `selectGgufSibling`.
 */
function isGgufWeightCandidate(rfilename) {
  if (typeof rfilename !== "string" || !rfilename.toLowerCase().endsWith(".gguf")) return false;
  if (rfilename.includes("/")) return false;
  return !NON_WEIGHT_GGUF_PREFIX_RE.test(rfilename);
}

/**
 * Pure selection rule: given a Hugging Face repo's `siblings` list (as
 * returned by `/api/models/<repo>`, `{rfilename}` per entry — deliberately
 * NOT the tree API's `{path, size, lfs}` shape, since only the filename is
 * needed to pick a quant) and the target quant token (e.g. "Q4_K_M"),
 * return the one repo-root `.gguf` sibling whose filename contains that
 * quant as a whole TOKEN (`\b`-bounded, case-insensitive — underscore counts
 * as part of the token, so requesting "Q4_K_M" does NOT match
 * "...-Q4_K_M_XL.gguf": the character after the match would be `_`, which is
 * a word character, so there is no boundary there and the match is
 * rejected). A plain substring match would also wrongly accept that case.
 *
 * `mmproj-*`/`mtp-*` siblings and anything outside the repo root are
 * excluded before quant matching even runs — see `isGgufWeightCandidate`.
 *
 * Throws (never silently guesses) when: the match is a multi-part shard
 * (`-\d{5}-of-\d{5}\.gguf`); there is no match at all; or there is more than
 * one match (ambiguous — e.g. a repo shipping both `Q4_K_M` and a
 * differently-suffixed same-tier file that both happen to contain the token
 * would otherwise pin arbitrarily).
 */
export function selectGgufSibling(siblings, quant) {
  const quantTokenRe = new RegExp(`\\b${escapeRegExp(quant)}\\b`, "i");
  const candidates = siblings.filter((sibling) => isGgufWeightCandidate(sibling.rfilename));
  const matches = candidates.filter((sibling) => quantTokenRe.test(sibling.rfilename));
  const multiPart = matches.find((sibling) => MULTI_PART_GGUF_RE.test(sibling.rfilename));
  if (multiPart) {
    throw new Error(
      `selectGgufSibling: "${multiPart.rfilename}" matches quant "${quant}" but is a multi-part GGUF shard ` +
        "(multi-part GGUF is out of scope for v1) — refusing to pin part 1 alone.",
    );
  }
  if (matches.length === 0) {
    throw new Error(`selectGgufSibling: no .gguf sibling matched quant "${quant}"`);
  }
  if (matches.length > 1) {
    throw new Error(
      `selectGgufSibling: ambiguous match for quant "${quant}" — multiple .gguf siblings matched: ` +
        matches.map((sibling) => sibling.rfilename).join(", "),
    );
  }
  return matches[0];
}

/**
 * Pure builder: turns a selected GGUF file (`{rfilename, size, lfs}`, the
 * shape a HF tree-API lookup for that one filename returns — see
 * `buildPinnedRecord`'s sha256 caveat, which applies identically here) plus
 * the repo id and REVISION SHA it was resolved at into the
 * `catalog-data.json` record shape for a `runtime: "llama-cpp"` entry.
 *
 * The URL is built against `revision`, never `main` or a branch name: a
 * floating pin means an upstream template edit (unsloth has shipped
 * corrected chat templates in place before) can silently change or break
 * tool-calling on-device with no change on our side, since llama.cpp infers
 * its tool-call parser from the chat template embedded in the GGUF. See
 * docs/superpowers/decisions/2026-08-01-llama-cpp-model-catalog.md and
 * docs/superpowers/specs/2026-07-31-local-llm-llama-cpp-design.md.
 *
 * Throws with a clear message if the file has no LFS sha256 or no positive
 * size — never fabricates either, matching `buildPinnedRecord`.
 */
export function buildGgufPinnedRecord(hfRepo, revision, entry) {
  const oid = entry.lfs?.oid;
  if (!oid || !/^[0-9a-f]{64}$/i.test(oid)) {
    throw new Error(
      `buildGgufPinnedRecord: "${hfRepo}"@"${revision}"'s selected file "${entry.rfilename}" has no usable ` +
        `LFS sha256 (entry.lfs.oid was ${JSON.stringify(oid)}). Refusing to pin without a verified hash — ` +
        "inspect the tree API response for this repo/revision manually.",
    );
  }
  const sizeBytes = entry.size ?? entry.lfs?.size;
  if (typeof sizeBytes !== "number" || sizeBytes <= 0) {
    throw new Error(`buildGgufPinnedRecord: "${hfRepo}"'s selected file "${entry.rfilename}" has no positive size`);
  }
  return {
    pinned: true,
    url: `https://huggingface.co/${hfRepo}/resolve/${revision}/${entry.rfilename}`,
    fileName: entry.rfilename,
    sizeBytes,
    sha256: oid.toLowerCase(),
    revision,
  };
}

/**
 * `revision` defaults to `"main"` — the existing `litert-lm` behavior,
 * unchanged by this task (those entries are not revision-pinned). A
 * `llama-cpp` caller passes the SHA resolved by `fetchModelInfo` instead.
 */
async function fetchTree(hfRepo, token, revision = "main") {
  const url = `https://huggingface.co/api/models/${hfRepo}/tree/${revision}?recursive=true`;
  const headers = token ? { Authorization: `Bearer ${token}` } : undefined;
  const res = await fetch(url, { headers });
  if (!res.ok) {
    throw new Error(`fetchTree: GET ${url} -> ${res.status} ${res.statusText}`);
  }
  return res.json();
}

/**
 * The plain HF model-info endpoint (as opposed to `fetchTree`'s "tree" one):
 * gives `.sha` — "the revision SHA of `main` at the time of reading" (see
 * the decision doc's §9 "Hugging Face metadata + tree listings" note) — and
 * `.siblings` (`{rfilename}[]`, no size/hash — see `selectGgufSibling`'s doc
 * comment for why that's the right shape for quant selection). This is how
 * a `llama-cpp` entry's revision gets RESOLVED rather than hardcoded: pin
 * against whatever `.sha` reads back today, not against the literal string
 * "main".
 */
export async function fetchModelInfo(hfRepo, token) {
  const url = `https://huggingface.co/api/models/${hfRepo}`;
  const headers = token ? { Authorization: `Bearer ${token}` } : undefined;
  const res = await fetch(url, { headers });
  if (!res.ok) {
    throw new Error(`fetchModelInfo: GET ${url} -> ${res.status} ${res.statusText}`);
  }
  return res.json();
}

/**
 * Pure dispatcher: given one `CATALOG_REPOS`-shaped entry (`id`, `hfRepo`,
 * `requiresHfToken`, `runtime`, and — for `"llama-cpp"` — `quant`) and the
 * network data already fetched for it, returns the `catalog-data.json`
 * record for that id. Contains NO I/O itself, so it's fully testable with
 * synthetic data — which is how both branches are unit-tested, independently
 * of the four real `llama-cpp` rows in `CATALOG_REPOS` that exercise this
 * against the live API on a `npm run pin-local-models` run.
 *
 * - `runtime: "litert-lm"`: `data` is `{ tree }` (the repo's recursive tree
 *   listing at `main`, unchanged behavior). Returns
 *   `{ ...buildPinnedRecord(...), variants: selectModelFileVariants(...) }`.
 * - `runtime: "llama-cpp"`: `data` is `{ modelInfo, tree }` — `modelInfo` is
 *   the `/api/models/<repo>` response (its `.sha` is the RESOLVED revision;
 *   its `.siblings` is what `selectGgufSibling` picks a quant from), and
 *   `tree` is that same repo's recursive tree listing AT `modelInfo.sha`
 *   (used to look up the selected file's size + LFS sha256, which the plain
 *   siblings list doesn't carry). Throws if `repoEntry.quant` is missing, or
 *   if the sibling `selectGgufSibling` picked isn't present in `tree` at
 *   that revision (shouldn't happen — `tree` is fetched at the same `.sha`
 *   `siblings` came from — but never silently pin a fabricated entry).
 */
export function recordForRepo(repoEntry, data) {
  if (repoEntry.runtime === "llama-cpp") {
    if (!repoEntry.quant) {
      throw new Error(`recordForRepo: "${repoEntry.hfRepo}" (id "${repoEntry.id}") is runtime "llama-cpp" but has no quant`);
    }
    const sibling = selectGgufSibling(data.modelInfo.siblings, repoEntry.quant);
    const treeEntry = data.tree.find((entry) => entry.path === sibling.rfilename);
    if (!treeEntry) {
      throw new Error(
        `recordForRepo: "${repoEntry.hfRepo}"'s selected file "${sibling.rfilename}" was not found in the ` +
          `tree listing at revision "${data.modelInfo.sha}"`,
      );
    }
    return buildGgufPinnedRecord(repoEntry.hfRepo, data.modelInfo.sha, {
      rfilename: treeEntry.path,
      size: treeEntry.size,
      lfs: treeEntry.lfs,
    });
  }
  const selected = selectModelFile(data.tree);
  const record = buildPinnedRecord(repoEntry.hfRepo, selected);
  const variants = selectModelFileVariants(data.tree, repoEntry.hfRepo);
  return { ...record, variants };
}

async function main() {
  const existingRaw = await readFile(CATALOG_DATA_PATH, "utf-8");
  let catalogData = JSON.parse(existingRaw);

  for (const repoEntry of CATALOG_REPOS) {
    const { id, hfRepo, requiresHfToken, runtime } = repoEntry;
    const token = requiresHfToken ? process.env.HF_TOKEN : undefined;
    if (requiresHfToken && !token) {
      throw new Error(`main: "${hfRepo}" (id "${id}") requires HF_TOKEN to be set to query a gated repo`);
    }
    console.log(`Querying ${hfRepo}...`);
    const data =
      runtime === "llama-cpp"
        ? await (async () => {
            const modelInfo = await fetchModelInfo(hfRepo, token);
            const tree = await fetchTree(hfRepo, token, modelInfo.sha);
            return { modelInfo, tree };
          })()
        : { tree: await fetchTree(hfRepo, token) };
    const record = recordForRepo(repoEntry, data);
    catalogData = mergeCatalogData(catalogData, id, record);
    console.log(`  -> ${record.fileName} (${record.sizeBytes} bytes, sha256 ${record.sha256})`);
    if (record.revision) {
      console.log(`  -> revision: ${record.revision}`);
    }
    if (record.variants?.length > 0) {
      console.log(`  -> variants: ${record.variants.map((v) => v.soc).join(", ")}`);
    }
  }

  await writeFile(CATALOG_DATA_PATH, JSON.stringify(catalogData, null, 2) + "\n", "utf-8");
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
