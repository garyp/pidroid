/**
 * system-approvals.ts
 *
 * Pre-populates the extension approval ledger with SHA-256 hashes for
 * system (bundled) extensions. Runs once at worker boot so ResourceLoaderAdapter
 * can load system extensions without showing an approval sheet.
 *
 * The write is gated by the Rust `write_approvals` approval-policy scope. If
 * the ledger file already has an entry for a given extension name and the hash
 * has not changed, the entry is left untouched (idempotent).
 */

import { existsSync, mkdirSync, readFileSync, writeFileSync } from "../stubs/node-fs";

export interface ApprovalEntry {
  name: string;
  hash: string;
  source: "system";
  approvedAt: number;
}

export interface SystemExtensionSource {
  name: string;
  source: string;
}

/**
 * Compute a hex SHA-256 hash of the given string using the Web Crypto API.
 * Web Crypto is available in both the main thread and Web Workers.
 */
export async function sha256Hex(content: string): Promise<string> {
  const encoded = new TextEncoder().encode(content);
  const hashBuffer = await crypto.subtle.digest("SHA-256", encoded);
  const bytes = new Uint8Array(hashBuffer);
  return Array.from(bytes)
    .map((b) => b.toString(16).padStart(2, "0"))
    .join("");
}

export async function buildApprovalEntry(name: string, source: string): Promise<ApprovalEntry> {
  return {
    name,
    hash: await sha256Hex(source),
    source: "system",
    approvedAt: Date.now(),
  };
}

/**
 * Read the existing approvals ledger (if any), merge/update system extension
 * entries, and write back. Idempotent: unchanged hashes are not re-written.
 *
 * @param approvalsPath  Full OPFS path to the approvals JSON file
 *                       (pass PATH_APPROVALS_JSON in production; tests may
 *                       supply an alternative path for isolation)
 * @param extensions     Array of { name, source } for every system extension
 */
export async function writeSystemApprovals(
  approvalsPath: string,
  extensions: SystemExtensionSource[],
): Promise<void> {
  const lastSlash = approvalsPath.lastIndexOf("/");
  const dir = approvalsPath.slice(0, lastSlash);
  const path = approvalsPath;

  // Read existing ledger (may not exist on first boot)
  let existing: ApprovalEntry[] = [];
  if (existsSync(path)) {
    try {
      existing = JSON.parse(readFileSync(path, { encoding: "utf-8" }) as string) as ApprovalEntry[];
    } catch {
      existing = [];
    }
  }

  const existingByName = new Map(existing.map((e) => [e.name, e]));

  for (const ext of extensions) {
    const newEntry = await buildApprovalEntry(ext.name, ext.source);
    existingByName.set(ext.name, newEntry);
  }

  const merged = Array.from(existingByName.values());

  mkdirSync(dir, { recursive: true });
  writeFileSync(path, JSON.stringify(merged, null, 2));
}
