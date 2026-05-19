import { invoke } from "@tauri-apps/api/core";
import { Buffer } from "buffer";
import { relative as posixRelative } from "path-browserify";
import type {
  ReadOperations,
  EditOperations,
  WriteOperations,
  GrepOperations,
  FindOperations,
  LsOperations,
  BashOperations,
} from "@earendil-works/pi-coding-agent";
import { minimatch } from "minimatch";
import type { BashToolEnv } from "./bash-tool-env";
import type { ToolPool } from "./tool-pool";

// Virtual working directory. pi-coding-agent resolves relative paths to
// absolute before calling Operations; we strip the leading "/" before
// passing to Tauri (fs_bridge prepends the real sandbox root).
export const VIRTUAL_CWD = "/";

function tauriPath(absolutePath: string): string {
  return absolutePath.replace(/^\/+/, "") || ".";
}

// ---------------------------------------------------------------------------
// coreutils direct-dispatch helpers
// ---------------------------------------------------------------------------

// Commands from coreutils 0.8.0 that coreutils.wasm provides. This list is
// used to decide whether to bypass wash and invoke coreutils directly.
// Keep in sync with `coreutils --list` output.
const COREUTILS_COMMANDS = new Set([
  "arch", "b2sum", "base32", "base64", "basename", "basenc", "cat", "cksum",
  "comm", "cp", "csplit", "cut", "date", "dir", "dircolors", "dirname",
  "echo", "expand", "factor", "false", "fmt", "fold", "head", "join", "link",
  "ln", "ls", "md5sum", "mkdir", "mv", "nl", "nproc", "numfmt", "od",
  "paste", "pathchk", "pr", "printenv", "printf", "ptx", "pwd", "readlink",
  "realpath", "rm", "rmdir", "seq", "sha1sum", "sha224sum", "sha256sum",
  "sha384sum", "sha512sum", "shred", "shuf", "sleep", "sort", "split", "sum",
  "tail", "tee", "touch", "tr", "true", "truncate", "tsort", "uname",
  "unexpand", "uniq", "unlink", "vdir", "wc", "yes",
]);

/**
 * If `command` is a simple invocation of a coreutils command (no shell
 * metacharacters — no pipes, redirections, semicolons, backticks, $(), etc.),
 * parse it with POSIX-style word splitting and return the argument array
 * (e.g. `["echo", "hello"]` for `echo hello`). Returns null if the command
 * uses shell syntax or isn't a known coreutils command.
 *
 * This is intentionally conservative: any shell metacharacter causes fallback
 * to wash. Simple quoting (single/double quotes, backslash escape) is handled.
 */
function tryParseAsCoreutilsCommand(command: string): string[] | null {
  // Reject if any shell metacharacter is present.
  if (/[|;&<>`${}()\n]/.test(command)) return null;

  // POSIX word split (handles single quotes, double quotes, backslash).
  const words: string[] = [];
  let i = 0;
  const len = command.length;
  while (i < len) {
    // Skip whitespace.
    while (i < len && /\s/.test(command[i]!)) i++;
    if (i >= len) break;

    let word = "";
    while (i < len && !/\s/.test(command[i]!)) {
      const ch = command[i]!;
      if (ch === "'") {
        // Single-quoted string: consume until closing '
        i++;
        while (i < len && command[i] !== "'") {
          word += command[i++];
        }
        if (i < len) i++; // skip closing '
      } else if (ch === '"') {
        // Double-quoted string: backslash escapes only for \ and "
        i++;
        while (i < len && command[i] !== '"') {
          if (command[i] === "\\" && i + 1 < len &&
              (command[i + 1] === '"' || command[i + 1] === "\\")) {
            i++;
            word += command[i++];
          } else {
            word += command[i++];
          }
        }
        if (i < len) i++; // skip closing "
      } else if (ch === "\\") {
        // Backslash escape outside quotes
        i++;
        if (i < len) word += command[i++];
      } else {
        word += ch;
        i++;
      }
    }
    if (word.length > 0) words.push(word);
  }

  if (words.length === 0) return null;
  const cmdName = words[0]!;
  if (!COREUTILS_COMMANDS.has(cmdName)) return null;
  return words;
}

// ---------------------------------------------------------------------------
// Adapter — exposes per-tool Operations interfaces required by
// pi-coding-agent's createCodingTools (readOps, editOps, writeOps, grepOps,
// lsOps, findOps, bashOps), all backed by Tauri fs_bridge IPC commands.
// ---------------------------------------------------------------------------

export class ExecutionEnvAdapter {
  private readonly bashToolEnv: BashToolEnv;
  private readonly toolPool: ToolPool;

  constructor(bashToolEnv: BashToolEnv, toolPool: ToolPool) {
    this.bashToolEnv = bashToolEnv;
    this.toolPool = toolPool;
  }

  readonly readOps: ReadOperations = {
    readFile: async (absolutePath) => {
      const content: string = await invoke("fs_read_file", { path: tauriPath(absolutePath) });
      return Buffer.from(content);
    },
    access: async (absolutePath) => {
      const exists: boolean = await invoke("fs_exists", { path: tauriPath(absolutePath) });
      if (!exists) throw new Error(`ENOENT: no such file or directory: ${absolutePath}`);
    },
  };

  readonly editOps: EditOperations = {
    readFile: async (absolutePath) => {
      const content: string = await invoke("fs_read_file", { path: tauriPath(absolutePath) });
      return Buffer.from(content);
    },
    writeFile: async (absolutePath, content) => {
      await invoke("fs_write_file", { path: tauriPath(absolutePath), content });
    },
    access: async (absolutePath) => {
      const exists: boolean = await invoke("fs_exists", { path: tauriPath(absolutePath) });
      if (!exists) throw new Error(`ENOENT: no such file or directory: ${absolutePath}`);
    },
  };

  readonly writeOps: WriteOperations = {
    writeFile: async (absolutePath, content) => {
      await invoke("fs_write_file", { path: tauriPath(absolutePath), content });
    },
    mkdir: async (absolutePath) => {
      await invoke("fs_mkdir", { path: tauriPath(absolutePath) });
    },
  };

  readonly grepOps: GrepOperations = {
    isDirectory: async (absolutePath) => {
      const raw: { is_dir: boolean } = await invoke("fs_stat", { path: tauriPath(absolutePath) });
      return raw.is_dir;
    },
    readFile: async (absolutePath): Promise<string> => {
      return invoke("fs_read_file", { path: tauriPath(absolutePath) });
    },
  };

  readonly lsOps: LsOperations = {
    exists: (absolutePath) => invoke("fs_exists", { path: tauriPath(absolutePath) }),
    stat: async (absolutePath) => {
      const raw: { is_dir: boolean } = await invoke("fs_stat", { path: tauriPath(absolutePath) });
      return { isDirectory: () => raw.is_dir };
    },
    readdir: async (absolutePath) => {
      const entries: Array<{ name: string }> = await invoke("fs_readdir", {
        path: tauriPath(absolutePath),
      });
      return entries.map((e) => e.name);
    },
  };

  readonly findOps: FindOperations = {
    exists: (absolutePath) => invoke("fs_exists", { path: tauriPath(absolutePath) }),
    glob: async (pattern, cwd, options) => {
      const { ignore, limit } = options;
      const results: string[] = [];

      const walk = async (dirPath: string): Promise<void> => {
        if (results.length >= limit) return;
        let entries: Array<{ name: string; is_dir: boolean }>;
        try {
          entries = await invoke("fs_readdir", { path: tauriPath(dirPath) });
        } catch (err) {
          const msg = String(err).toLowerCase();
          if (
            msg.includes("not found") ||
            msg.includes("enoent") ||
            msg.includes("enotdir") ||
            msg.includes("no such file")
          ) {
            return;
          }
          throw err;
        }
        for (const entry of entries) {
          if (results.length >= limit) break;
          const childAbs = dirPath === "/" ? `/${entry.name}` : `${dirPath}/${entry.name}`;
          const rel = posixRelative(cwd, childAbs);
          // TODO: ignore patterns don't use matchBase, so `*.test.ts` won't prune
          // nested files — only root-level matches. Fix before wiring findOps in Phase 3.
          if (ignore.some((ig) => minimatch(rel, ig, { dot: true }))) continue;
          if (!entry.is_dir && minimatch(rel, pattern, { dot: true, matchBase: true })) {
            results.push(childAbs);
          }
          if (entry.is_dir) await walk(childAbs);
        }
      };

      await walk(cwd);
      return results;
    },
  };

  // Phase 3b: bash routes through ToolPool → WASM via JSPI.
  //
  // Execution strategy:
  //   1. Simple commands (single word or POSIX-word-splittable, no shell
  //      metacharacters) whose first token is a known coreutils command are
  //      dispatched directly to coreutils.wasm. This bypasses wash's
  //      subprocess-spawning layer, which requires wasi_ext_spawn host
  //      support that browser_wasi_shim does not provide.
  //   2. Everything else falls back to wash.wasm -c <command>. These will
  //      work for exit/variable expansion/conditionals but will fail if they
  //      need external commands until TODO(phase-3b/T5) subprocess spawning
  //      is implemented.
  //
  // exec signature from @earendil-works/pi-coding-agent/dist/core/tools/bash.d.ts:
  //   exec(command, cwd, { onData, signal?, timeout?, env? }) → Promise<{ exitCode }>
  readonly bashOps: BashOperations = {
    exec: async (command, cwd, options) => {
      if (this.bashToolEnv.degraded) {
        throw new Error(
          "bash unavailable: JSPI not supported in this WebView (Chromium 137+ required)",
        );
      }
      const washModule = this.bashToolEnv.getModule("wash.wasm");
      if (!washModule) {
        throw new Error(
          "bash unavailable: wash.wasm not bundled (see src-tauri/resources/wasm/README.md)",
        );
      }

      const envRecord: Record<string, string> = {};
      if (options.env) {
        for (const [k, v] of Object.entries(options.env)) {
          if (v !== undefined) envRecord[k] = v;
        }
      }

      // Determine the best runner for this command.
      const coreutilsModule = this.bashToolEnv.getModule("coreutils.wasm");
      const coreutilsArgs = coreutilsModule
        ? tryParseAsCoreutilsCommand(command)
        : null;

      let module: WebAssembly.Module;
      let args: string[];
      let preopens: Record<string, "memfs" | "tauri">;

      if (coreutilsArgs !== null) {
        // Direct coreutils invocation — no shell needed, no preopens required.
        module = coreutilsModule!;
        args = ["coreutils", ...coreutilsArgs];
        preopens = { "/tmp": "memfs", "/work": "tauri" };
      } else {
        // Fall back to wash for complex shell expressions.
        module = washModule;
        args = ["wash", "-c", command];
        preopens = { "/tmp": "memfs", "/work": "tauri" };
      }

      const { runId, result } = await this.toolPool.run({
        module,
        args,
        env: envRecord,
        stdin: new Uint8Array(),
        cwd: cwd ?? "/work",
        preopens,
      });

      // Wire abort signal so the UI/agent can cancel a running command.
      options.signal?.addEventListener("abort", () => {
        this.toolPool.abort(runId);
      }, { once: true });

      const final = await result;

      // Feed combined stdout+stderr to onData so pi-coding-agent can stream
      // output to the UI. We emit one chunk for each of stdout and stderr.
      if (final.stdout.byteLength > 0) {
        options.onData(Buffer.from(final.stdout) as Buffer);
      }
      if (final.stderr.byteLength > 0) {
        options.onData(Buffer.from(final.stderr) as Buffer);
      }

      return { exitCode: final.exitCode };
    },
  };
}
