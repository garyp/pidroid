// Ambient type declarations for pin-local-models.mjs (plain Node ESM, no
// build step — see that file's header comment for why). This file exists
// solely so tests/local-llm-catalog.test.ts can import the script's pure
// functions under TS strict mode without pulling `scripts/` into the
// compiled program (tsconfig.json's `include` is intentionally just
// ["src", "tests"]).
//
// MAINTENANCE: there is no build step or codegen tying this file to
// pin-local-models.mjs — TypeScript only checks that call SITES match
// these signatures, not that the .mjs actually exports them this way. If
// you add/rename/retype an export in pin-local-models.mjs (CATALOG_REPOS,
// isHardwareSpecific, selectModelFile, buildPinnedRecord, mergeCatalogData,
// parseVariant, selectModelFileVariants, selectGgufSibling,
// buildGgufPinnedRecord), you MUST update
// the matching declaration here by hand in the same change, or `tsc` will
// happily typecheck against a stale/wrong shape. tests/local-llm-catalog.test.ts
// importing and exercising every one of these functions is the runtime
// safety net that would catch an outright missing export; it will NOT catch
// a signature that's merely typed wrong here.

export interface CatalogRepoEntry {
  id: string;
  hfRepo: string;
  requiresHfToken: boolean;
}

export const CATALOG_REPOS: CatalogRepoEntry[];

export interface HfTreeEntry {
  type: string;
  path: string;
  size?: number;
  lfs?: { oid: string; size: number; pointerSize: number };
}

export interface PinnedRecord {
  pinned: true;
  url: string;
  fileName: string;
  sizeBytes: number;
  sha256: string;
}

export function isHardwareSpecific(fileName: string): boolean;

export function selectModelFile(treeEntries: HfTreeEntry[]): HfTreeEntry;

export function buildPinnedRecord(hfRepo: string, entry: HfTreeEntry): PinnedRecord;

export function parseVariant(fileName: string): { vendor: string; soc: string } | null;

export interface VariantRecord extends PinnedRecord {
  vendor: string;
  soc: string;
  backends: string[];
}

export function selectModelFileVariants(treeEntries: HfTreeEntry[], hfRepo?: string): VariantRecord[];

export function mergeCatalogData(
  existing: Record<string, unknown>,
  id: string,
  record: PinnedRecord | (PinnedRecord & { variants: VariantRecord[] }),
): Record<string, unknown>;

// --- GGUF (runtime: "llama-cpp") sibling selection -------------------------

export interface HfSibling {
  rfilename: string;
  size?: number;
  lfs?: { oid: string; size: number; pointerSize: number };
}

export function selectGgufSibling(siblings: HfSibling[], quant: string): HfSibling;

export interface GgufPinnedRecord {
  pinned: true;
  url: string;
  fileName: string;
  sizeBytes: number;
  sha256: string;
  revision: string;
}

export function buildGgufPinnedRecord(hfRepo: string, revision: string, entry: HfSibling): GgufPinnedRecord;
