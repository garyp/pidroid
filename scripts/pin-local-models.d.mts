// Ambient type declarations for pin-local-models.mjs (plain Node ESM, no
// build step — see that file's header comment for why). This file exists
// solely so tests/local-llm-catalog.test.ts can import the script's pure
// functions under TS strict mode without pulling `scripts/` into the
// compiled program (tsconfig.json's `include` is intentionally just
// ["src", "tests"]).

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

export function selectModelFile(treeEntries: HfTreeEntry[]): HfTreeEntry;

export function buildPinnedRecord(hfRepo: string, entry: HfTreeEntry): PinnedRecord;

export function mergeCatalogData(
  existing: Record<string, unknown>,
  id: string,
  record: PinnedRecord,
): Record<string, unknown>;
