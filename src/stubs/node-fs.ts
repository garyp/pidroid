// Layer-1 sync filesystem dispatcher.
//
// Pi-coding-agent and its extensions call these sync APIs (via the Vite alias
// for `node:fs`/`fs`).  Each call consults the mount snapshot, applies the
// layer-1 dispatch policy (allows `js:opfs` only in v1), and delegates to the
// registered sync driver — currently `OpfsDriver`.
//
// Plan B Task 3.2 inverted the previous relationship: this module used to be
// the source of truth for OPFS-backed sync I/O, with `OpfsDriver` wrapping
// it.  Now `OpfsDriver` owns the I/O logic + state, and this module is a
// thin dispatcher.  The deferred-write buffer, shadow tree, populateShadow,
// and `initOPFSStub` live in `src/agent/fs-drivers/opfs-state.ts`.  The
// sync-handle pool lives in `src/agent/opfs-fs-root.ts`.
//
// Backward-compatibility re-exports:
//   * `initOPFSStub`, `primeSyncHandle`, `drainWriteBuffer` come from
//     `opfs-state.ts` (the boot helpers operate on the global OPFS state
//     and are not dispatcher-routed).
//   * `StatResult` is re-exported from `opfs.ts` for `node-fs-promises.ts`.

import { Buffer } from "buffer";
import { matchMount } from "../agent/mount/path";
import { getMountSnapshot } from "../agent/mount/snapshot";
import { getJsDriverRegistry } from "../agent/mount/js-driver-registry";
import { LayerDispatchPolicy } from "../agent/mount/layer-policy";
import { OpfsDriver, type StatResult } from "../agent/fs-drivers/opfs";

// Layer-1 v1 policy: only the OPFS-backed mounts under /home/user/.pi are
// allowed.  Anything else (sandbox, bundled_resources, js:memfs, etc.) is
// denied here — callers should use the agent's read tool (layer 2) for those
// mounts.
//
// The Extension Authoring Phase-1 mount split (src-tauri/src/lib.rs) broke
// the single "/home/user/.pi" (id "opfs") mount into per-category sub-mounts
// — "opfs-resources", "opfs-settings", "opfs-models", "opfs-sessions",
// "opfs-ledger" — each carrying its own layer-2 policy for the AGENT's file
// tools. That split is layer-2-only: worker boot itself (writing
// PATH_MODELS_JSON, PATH_APPROVALS_JSON) and pi-coding-agent's own
// SessionManager (agent/sessions JSONL I/O) are layer-1 callers, trusted
// system code that must keep working regardless of the agent-facing policy —
// see the Phase-1 plan's "Layer-1 preserved ... layer-1 writes still
// resolve" invariant. All are still OpfsDriver instances (worker.ts registers
// a sync+async driver per JS mount entry), so allowing every js:opfs* id here
// does not add access. Only listing the exact known ids (not a wildcard
// prefix) so a future new sub-mount doesn't silently get layer-1 access
// without an explicit decision.
const LAYER1_POLICY = LayerDispatchPolicy.fromList("opfs-stub", [
  "js:opfs",
  "js:opfs-resources",
  "js:opfs-settings",
  "js:opfs-models",
  "js:opfs-sessions",
  "js:opfs-ledger",
]);

// Re-export the boot helpers from their new home.  These are NOT
// dispatcher-routed — they operate on the global OPFS state and are called
// once at worker boot to populate the shadow tree and prime sync handles.
export { initOPFSStub, drainWriteBuffer } from "../agent/fs-drivers/opfs-state";
export { primeSyncHandle } from "../agent/opfs-fs-root";

// Re-export the legacy StatResult shape so callers (node-fs-promises.ts) can
// still import the type from "node:fs"-equivalent paths.
export type { StatResult } from "../agent/fs-drivers/opfs";

// ---------------------------------------------------------------------------
// Dispatcher
// ---------------------------------------------------------------------------

interface Dispatched {
  driver: OpfsDriver;
  rel: string;
}

// Pre-init fallback driver: used during module evaluation (before init() has
// run and loaded the mount snapshot) when pi-coding-agent's config.js calls
// readFileSync at module load time.  A root-prefix OpfsDriver stores all paths
// as absolute OPFS path-parts, matching the pre-Plan-B behavior.  It is lazily
// created on first pre-init call so there is no cost when init() runs first.
let _preInitDriver: OpfsDriver | null = null;
function getPreInitDriver(): OpfsDriver {
  if (!_preInitDriver) _preInitDriver = new OpfsDriver("/");
  return _preInitDriver;
}

/**
 * Resolve `path` to the (driver, rel) tuple it should be served by, applying
 * the layer-1 policy.  Throws a clear error when the mount is allowed but
 * cannot be served by layer 1 (no sync driver), or when the policy rejects.
 *
 * Falls back to a root-prefix OpfsDriver when the mount snapshot or driver
 * registry is not yet loaded (i.e. during module evaluation before init()).
 */
function dispatch(path: string): Dispatched {
  let snapshot;
  try {
    snapshot = getMountSnapshot();
  } catch {
    // Snapshot not yet loaded — module evaluation phase. Route to the
    // pre-init driver which behaves like the legacy monolithic node-fs.ts.
    return { driver: getPreInitDriver(), rel: path.startsWith("/") ? path.slice(1) : path };
  }
  const { entry, rel } = matchMount(path, snapshot);
  const kind = entry.driver_kind === "js" ? `js:${entry.js_driver_id}` : entry.driver_kind;
  if (!LAYER1_POLICY.allows(kind)) {
    throw new Error(
      `path under mount '${entry.prefix}' (kind ${kind}) is not accessible from sync layer 1 — use the read tool to access this path`,
    );
  }
  if (entry.driver_kind !== "js" || !entry.js_driver_id) {
    throw new Error(
      `path under mount '${entry.prefix}' (kind ${kind}) cannot be served by sync layer 1: no sync interface available`,
    );
  }
  const sync = getJsDriverRegistry().getSync(entry.js_driver_id);
  if (!sync) {
    throw new Error(
      `path under mount '${entry.prefix}' (kind ${kind}): no sync driver registered for ${entry.js_driver_id}`,
    );
  }
  // The policy gate above limits us to the enumerated js:opfs* ids
  // ("opfs", "opfs-resources", "opfs-settings", "opfs-models",
  // "opfs-sessions", "opfs-ledger"), so the registered sync driver MUST be an
  // OpfsDriver instance — worker.ts registers an OpfsDriver per JS mount
  // entry. Cast accordingly — we want typed access to the OPFS-specific
  // extras (appendFileSync, rmSync, realpathSyncOf, openSync/readSync/
  // closeSync) plus the *Raw variants that accept Node-style options.
  return { driver: sync as OpfsDriver, rel };
}

/**
 * Look up the OpfsDriver by id, without path dispatch.  Used by the
 * fd-based readSync/closeSync APIs which carry their path in the fd table
 * inside the driver.  Falls back to the pre-init driver when the registry
 * is not yet initialized.
 */
function getOpfsDriver(): OpfsDriver {
  try {
    const sync = getJsDriverRegistry().getSync("opfs");
    if (!sync) throw new Error("OpfsDriver not registered (expected js_driver_id='opfs')");
    return sync as OpfsDriver;
  } catch {
    return getPreInitDriver();
  }
}

// ---------------------------------------------------------------------------
// Public sync API
// ---------------------------------------------------------------------------

type ReadFileOptions =
  | string
  | { encoding?: string; flag?: string }
  | null
  | undefined;

type WriteFileOptions =
  | string
  | { encoding?: string; flag?: string; mode?: number }
  | null
  | undefined;

const CTX = {};

export function readFileSync(path: string, options?: ReadFileOptions): Buffer | string {
  const { driver, rel } = dispatch(path);
  return driver.readFileSyncRaw(rel, options);
}

export function writeFileSync(
  path: string | number,
  data: string | Uint8Array,
  _options?: WriteFileOptions,
): void {
  // fd overload (Node's fs.writeFileSync(fd, data)): pi-coding-agent's
  // SessionManager._rewriteFile()/_persist() open the session file with
  // "w"/"wx" and loop writeFileSync(fd, line) to atomically rewrite it.
  // Route through the same fd table readSync/closeSync use.
  if (typeof path === "number") {
    getOpfsDriver().writeSync(path, data);
    return;
  }
  const { driver, rel } = dispatch(path);
  driver.writeFileSyncRaw(rel, data);
}

export function appendFileSync(
  path: string,
  data: string | Uint8Array,
  _options?: WriteFileOptions,
): void {
  const { driver, rel } = dispatch(path);
  driver.appendFileSync(rel, data);
}

/**
 * Return true when `path` is a virtual parent directory in the mount namespace
 * — i.e. a path that has child mounts listed in the snapshot's `child_mounts`
 * map but is not itself served by a layer-1 driver (e.g. "/" and "/home" sit
 * above the js:opfs mount but belong to the sandbox driver which layer-1
 * cannot serve).  These paths conceptually exist as directories even though
 * no sync driver can stat them.
 *
 * Called as a fallback inside existsSync / statSync so that pi-coding-agent's
 * cwd-existence check ("does VIRTUAL_CWD '/' exist?") doesn't spuriously fail
 * and throw MissingSessionCwdError on Android where the snapshot is fully
 * loaded before createAgentSessionRuntime runs.
 */
function isVirtualMountParent(path: string): boolean {
  try {
    const snapshot = getMountSnapshot();
    const normalized = path === "/" ? "/" : path.replace(/\/+$/, "");
    return Object.prototype.hasOwnProperty.call(snapshot.child_mounts, normalized);
  } catch {
    return false;
  }
}

export function existsSync(path: string): boolean {
  // Match the legacy contract: existsSync NEVER throws.  Any dispatch error
  // (unmatched mount, policy denial, missing registry) reads as "does not
  // exist" so callers using existsSync as a guard before another sync call
  // continue to behave the same.
  try {
    const { driver, rel } = dispatch(path);
    return driver.existsSync(rel, CTX);
  } catch {
    // Path may be a virtual parent directory (e.g. "/" or "/home") that exists
    // in the mount namespace but is not serviced by a layer-1 driver.
    return isVirtualMountParent(path);
  }
}

export function mkdirSync(
  path: string,
  options?: { recursive?: boolean; mode?: number } | number,
): void {
  const { driver, rel } = dispatch(path);
  driver.mkdirSyncRaw(rel, options);
}

export function unlinkSync(path: string): void {
  const { driver, rel } = dispatch(path);
  driver.unlinkSyncRaw(rel);
}

export function rmSync(
  path: string,
  options?: { recursive?: boolean; force?: boolean },
): void {
  const { driver, rel } = dispatch(path);
  driver.rmSync(rel, options);
}

export function readdirSync(path: string, _options?: unknown): string[] {
  const { driver, rel } = dispatch(path);
  return driver.readdirSyncRaw(rel);
}

export function statSync(path: string): StatResult {
  try {
    const { driver, rel } = dispatch(path);
    return driver.statSyncRaw(rel);
  } catch (e) {
    // Synthesise a directory stat for virtual mount parent paths (e.g. "/").
    if (isVirtualMountParent(path)) {
      const now = new Date();
      return {
        size: 0,
        mtime: now, mtimeMs: now.getTime(),
        atime: now, ctime: now, birthtime: now,
        isFile: () => false, isDirectory: () => true,
        isSymbolicLink: () => false, isBlockDevice: () => false,
        isCharacterDevice: () => false, isFIFO: () => false, isSocket: () => false,
      };
    }
    throw e;
  }
}

function _realpathSyncFn(path: string): string {
  return path;
}
export const realpathSync = Object.assign(_realpathSyncFn, {
  native: (path: string): string => path,
});

// ---------------------------------------------------------------------------
// fd-based API (openSync / readSync / closeSync)
//
// openSync routes via dispatch (it takes a path).  readSync / closeSync take
// an fd, not a path, so they go directly to the OpfsDriver instance.
// ---------------------------------------------------------------------------

export function openSync(path: string, flags: string | number, mode?: number): number {
  const { driver, rel } = dispatch(path);
  return driver.openSync(rel, flags, mode);
}

export function readSync(
  fd: number,
  buffer: Uint8Array | Buffer,
  offset: number,
  length: number,
  position: number | null,
): number {
  return getOpfsDriver().readSync(fd, buffer as Uint8Array, offset, length, position);
}

export function closeSync(fd: number): void {
  getOpfsDriver().closeSync(fd);
}

// ---------------------------------------------------------------------------
// createReadStream — minimal shim, NOT a real Readable stream
//
// pi-coding-agent 0.80.10 rewrote SessionManager.buildSessionInfo() (used by
// SessionManager.list()/listAll() to build the session picker) to parse
// session JSONL files via `fs.createReadStream(path) + readline.createInterface()`
// instead of 0.75.4's `fs/promises.readFile() + string.split("\n")`. There is
// no OPFS-backed streaming primitive here, so this eagerly reads the whole
// file through the existing readFileSync() path and hands the content to our
// own readline.createInterface() shim (src/stubs/node-readline.ts), which
// knows how to consume this exact marker shape. Session files are small
// JSONL logs, so loading them fully into memory is an acceptable trade-off —
// this is NOT a general Readable-stream implementation (no .pipe(), no
// backpressure, no chunked reads, no 'data'/'end' events) and must not be
// used for anything else.
// ---------------------------------------------------------------------------

export interface OpfsStaticReadStream {
  readonly __opfsStaticContent: string;
}

export function createReadStream(
  path: string,
  options?: { encoding?: string },
): OpfsStaticReadStream {
  const content = readFileSync(path, { encoding: options?.encoding ?? "utf8" }) as string;
  return { __opfsStaticContent: content };
}

// ---------------------------------------------------------------------------
// Methods NOT backed by OPFS — keep throwing.  Same set as the legacy stub.
// ---------------------------------------------------------------------------

const notAvailable = (name: string): ((...args: unknown[]) => never) =>
  (..._args: unknown[]): never => {
    throw new Error(
      `node:fs.${name} is not available — I/O must go through Operations interfaces`,
    );
  };

export const lstatSync = notAvailable("lstatSync");
export const readlinkSync = notAvailable("readlinkSync");
export const copyFileSync = notAvailable("copyFileSync");
export const accessSync = notAvailable("accessSync");
export const createWriteStream = notAvailable("createWriteStream");
export const readFile = notAvailable("readFile");
export const writeFile = notAvailable("writeFile");
export const mkdir = notAvailable("mkdir");
export const stat = notAvailable("stat");
export const lstat = notAvailable("lstat");
export const access = notAvailable("access");
export const readdir = notAvailable("readdir");
export const rm = notAvailable("rm");
export const chmodSync = notAvailable("chmodSync");
export const renameSync = notAvailable("renameSync");
export const open = notAvailable("open");
export const watch = notAvailable("watch");
export const watchFile = notAvailable("watchFile");
export const unwatchFile = notAvailable("unwatchFile");

// fs.constants — used for file access mode checks (F_OK, R_OK, W_OK, X_OK)
export const constants = { F_OK: 0, R_OK: 4, W_OK: 2, X_OK: 1 };

export const promises = {
  /**
   * Async readdir — wraps the sync dispatcher so SessionManager.list() and
   * the prune sweep can enumerate session files without crashing.
   * Returns file/directory names (not full paths), matching Node.js semantics.
   */
  readdir: async (path: string): Promise<string[]> => readdirSync(path),
  /**
   * Async readFile — wraps readFileSync so buildSessionInfo() can read session
   * JSONL files when building the session list (SessionManager.list()).
   */
  readFile: async (
    path: string,
    options?: string | { encoding?: string } | null,
  ): Promise<string | Buffer> => readFileSync(path, options as ReadFileOptions),
  /**
   * Async stat — wraps statSync so buildSessionInfo() can obtain mtime for
   * session sorting in SessionManager.list().
   */
  stat: async (path: string): Promise<StatResult> => statSync(path),
  writeFile: notAvailable("promises.writeFile"),
  mkdir: notAvailable("promises.mkdir"),
  access: notAvailable("promises.access"),
  rm: notAvailable("promises.rm"),
};

// Import for default export below.
import { initOPFSStub as _initOPFSStub } from "../agent/fs-drivers/opfs-state";

export default {
  readFileSync,
  writeFileSync,
  appendFileSync,
  mkdirSync,
  existsSync,
  readdirSync,
  statSync,
  unlinkSync,
  rmSync,
  realpathSync,
  openSync,
  readSync,
  closeSync,
  lstatSync,
  readlinkSync,
  copyFileSync,
  accessSync,
  createWriteStream,
  createReadStream,
  readFile,
  writeFile,
  mkdir,
  stat,
  lstat,
  access,
  readdir,
  rm,
  chmodSync,
  renameSync,
  open,
  watch,
  watchFile,
  unwatchFile,
  constants,
  promises,
  initOPFSStub: _initOPFSStub,
};
