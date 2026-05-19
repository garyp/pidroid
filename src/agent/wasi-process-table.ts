// src/agent/wasi-process-table.ts
//
// ProcessState for Phase 3c/T2: cwd, env, pid with path-normalization helpers.
// FdTable is deferred to T3.
//
// Contract: tool-worker/entry.ts must call setProcessState() before any
// extended syscall is dispatched; getProcessState() throws if it hasn't.

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

/**
 * Maximum CWD length in bytes. Matches POSIX PATH_MAX in spirit.
 * normalizePath() rejects results that exceed this.
 */
export const MAX_CWD_LEN = 4096;

// ---------------------------------------------------------------------------
// ProcessState
// ---------------------------------------------------------------------------

export interface ProcessState {
  pid: number;
  cwd: string;
  env: Map<string, string>;
  // TODO(phase-3c/T3): add fdTable: FdTable once T3 is implemented
}

// ---------------------------------------------------------------------------
// Path normalization
// ---------------------------------------------------------------------------

/**
 * Resolve `path` against `cwd` and return a normalized absolute POSIX path.
 *
 * Rules:
 * - An absolute `path` (starts with "/") is resolved from root, ignoring cwd.
 * - A relative `path` is resolved against `cwd`.
 * - `.` segments are discarded.
 * - `..` segments pop the last component (clamped at root — no escape above "/").
 * - Trailing slashes are stripped (except bare "/").
 * - An empty `path` is treated as "." (returns cwd unchanged).
 * - Throws if the resulting path exceeds MAX_CWD_LEN bytes.
 */
export function normalizePath(cwd: string, path: string): string {
  if (path === "") {
    path = ".";
  }

  // Choose the base: absolute paths start from root, relative from cwd.
  const base = path.startsWith("/") ? "/" : cwd;

  // Split into components, filtering empty strings from leading/trailing/double slashes.
  const baseComponents = base === "/" ? [] : base.slice(1).split("/").filter(Boolean);
  const pathComponents = path.split("/").filter(Boolean);

  const parts: string[] = [...baseComponents];
  for (const component of pathComponents) {
    if (component === ".") {
      // No-op.
    } else if (component === "..") {
      if (parts.length > 0) {
        parts.pop();
      }
      // If already at root, stay at root (no escape above "/").
    } else {
      parts.push(component);
    }
  }

  const result = "/" + parts.join("/");

  if (new TextEncoder().encode(result).length > MAX_CWD_LEN) {
    throw new Error(
      `[wasi-process-table] path exceeds MAX_CWD_LEN (${MAX_CWD_LEN}): ${result.slice(0, 64)}…`,
    );
  }

  return result;
}

// ---------------------------------------------------------------------------
// setCwd
// ---------------------------------------------------------------------------

/**
 * Validate `newCwd` and assign it to `state.cwd`.
 *
 * Throws if the path is empty or exceeds MAX_CWD_LEN bytes.
 * The caller (chdir handler) is responsible for normalizing the path first.
 */
export function setCwd(state: ProcessState, newCwd: string): void {
  if (!newCwd) {
    throw new Error("[wasi-process-table] setCwd: empty path");
  }
  const byteLen = new TextEncoder().encode(newCwd).length;
  if (byteLen > MAX_CWD_LEN) {
    throw new Error(
      `[wasi-process-table] setCwd: path exceeds MAX_CWD_LEN (${MAX_CWD_LEN}): ${newCwd.slice(0, 64)}…`,
    );
  }
  state.cwd = newCwd;
}

// ---------------------------------------------------------------------------
// Module-level singleton (set by tool-worker/entry.ts before any syscall)
// ---------------------------------------------------------------------------

let _processState: ProcessState | null = null;

export function setProcessState(state: ProcessState): void {
  _processState = state;
}

export function getProcessState(): ProcessState {
  if (!_processState) {
    throw new Error(
      "ProcessState not initialized — tool-worker entry must call setProcessState before any extended syscall",
    );
  }
  return _processState;
}
