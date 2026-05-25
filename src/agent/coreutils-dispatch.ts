// src/agent/coreutils-dispatch.ts
//
// Phase 3c/T5 — coreutils multicall command dispatch.
//
// coreutils.wasm is a multicall binary: it dispatches on argv[0] to run the
// named utility. This module provides the canonical list of bundled commands
// and a path-to-module resolver used by the wasi_ext_spawn handler.
//
// Commands sourced from uutils/coreutils 0.8.0 — the same set that ships in
// the jswasi host's coreutils bundle.

// ---------------------------------------------------------------------------
// COREUTILS_COMMANDS
// ---------------------------------------------------------------------------

/**
 * Set of command basenames that coreutils.wasm handles as a multicall binary.
 *
 * When the spawn handler sees `path === "/usr/bin/<cmd>"` (or any path whose
 * basename is in this set), it maps the spawn to coreutils.wasm with `argv[0]`
 * set to the command name.
 */
export const COREUTILS_COMMANDS: ReadonlySet<string> = new Set([
  "arch",
  "b2sum",
  "base32",
  "base64",
  "basename",
  "basenc",
  "cat",
  "chcon",
  "chgrp",
  "chmod",
  "chown",
  "chroot",
  "cksum",
  "comm",
  "cp",
  "csplit",
  "cut",
  "date",
  "dd",
  "df",
  "dir",
  "dircolors",
  "dirname",
  "du",
  "echo",
  "env",
  "expand",
  "expr",
  "factor",
  "false",
  "fmt",
  "fold",
  "groups",
  "hashsum",
  "head",
  "hostid",
  "hostname",
  "id",
  "install",
  "join",
  "kill",
  "link",
  "ln",
  "logname",
  "ls",
  "md5sum",
  "mkdir",
  "mkfifo",
  "mknod",
  "mktemp",
  "more",
  "mv",
  "nl",
  "nohup",
  "nproc",
  "numfmt",
  "od",
  "paste",
  "pathchk",
  "pinky",
  "pr",
  "printenv",
  "printf",
  "ptx",
  "pwd",
  "readlink",
  "realpath",
  "rm",
  "rmdir",
  "runcon",
  "seq",
  "sha1sum",
  "sha224sum",
  "sha256sum",
  "sha384sum",
  "sha3sum",
  "sha512sum",
  "shred",
  "shuf",
  "sleep",
  "sort",
  "split",
  "stat",
  "stdbuf",
  "stty",
  "sum",
  "sync",
  "tac",
  "tail",
  "tee",
  "test",
  "timeout",
  "touch",
  "tr",
  "true",
  "truncate",
  "tsort",
  "tty",
  "uname",
  "unexpand",
  "uniq",
  "unlink",
  "uptime",
  "users",
  "vdir",
  "wc",
  "who",
  "whoami",
  "yes",
  "[",
]);

// ---------------------------------------------------------------------------
// resolveToModule
// ---------------------------------------------------------------------------

export interface ModuleResolution {
  /** The WASM module filename to load (e.g. "coreutils.wasm"). */
  moduleName: string;
  /**
   * argv[0] for the child process — the command name to dispatch on.
   * For coreutils multicall this is the basename of the executable path.
   */
  argv0: string;
}

/**
 * Resolve an executable path from a spawn payload to a WASM module name.
 *
 * Returns `null` if the path is not a known bundled binary (caller should
 * return WASI_ENOEXEC in that case).
 *
 * Examples:
 *   "/usr/bin/echo"   → { moduleName: "coreutils.wasm", argv0: "echo" }
 *   "/bin/ls"         → { moduleName: "coreutils.wasm", argv0: "ls" }
 *   "/usr/bin/python" → null
 */
export function resolveToModule(path: string): ModuleResolution | null {
  // Extract basename — last path component, ignoring trailing slashes.
  const normalized = path.replace(/\/+$/, "");
  const basename = normalized.split("/").pop() ?? normalized;

  if (COREUTILS_COMMANDS.has(basename)) {
    return { moduleName: "coreutils.wasm", argv0: basename };
  }

  // sh and bash resolve to wash.wasm — wash is a POSIX shell that can execute
  // shell scripts (`sh /path/to/script.sh`). This lets the agent run scripts
  // written to /tmp without needing a separate shell binary.
  if (basename === "sh" || basename === "bash") {
    return { moduleName: "wash.wasm", argv0: basename };
  }

  return null;
}
