// src/agent/mount/path.ts
import type { MountSnapshot, MountSnapshotEntry } from "./types";

export function normalizePath(raw: string): string {
  if (!raw.startsWith("/")) throw new Error(`path must be absolute: ${raw}`);
  if (raw.includes("\0")) throw new Error("path contains NUL byte");
  const parts = raw.split("/").filter((p) => p.length > 0);
  for (const p of parts) {
    if (p === "..") throw new Error("path contains .. component");
  }
  return parts.length === 0 ? "/" : `/${parts.join("/")}`;
}

export function validateRelPath(raw: string): string {
  if (raw.startsWith("/")) throw new Error("RelPath must not start with /");
  if (raw.includes("\0")) throw new Error("RelPath contains NUL byte");
  if (raw.length > 0) {
    const parts = raw.split("/");
    for (const p of parts) {
      if (p === "..") throw new Error("RelPath contains .. component");
      if (p === "") throw new Error("RelPath contains empty component (double slash?)");
    }
  }
  return raw;
}

export interface MountMatch {
  entry: MountSnapshotEntry;
  rel: string;
}

export function matchMount(path: string, snapshot: MountSnapshot): MountMatch {
  const normalized = normalizePath(path);
  for (const entry of snapshot.entries) {
    const rel = stripMountPrefix(normalized, entry.prefix);
    if (rel !== null) {
      return { entry, rel: validateRelPath(rel) };
    }
  }
  // Defensively, this should never happen if "/" is mounted, but guard anyway.
  throw new Error(`no mount matches path: ${path}`);
}

function stripMountPrefix(path: string, prefix: string): string | null {
  if (prefix === "/") return path.replace(/^\/+/, "");
  if (path === prefix) return "";
  if (path.startsWith(prefix + "/")) return path.slice(prefix.length + 1);
  return null;
}
