/**
 * OPFSResourceLoader — Phase 4b ResourceLoader implementation.
 *
 * Reads skills, prompts, and agent files from a configurable OPFS root
 * (defaults to `PATH_RESOURCES_DIR` = `/home/user/.pi/resources`). Themes return
 * empty — they are TUI-specific and no mobile-compatible theme format has been
 * decided yet. Extensions are loaded from `${root}/extensions/*.js` via a
 * CommonJS shim + loadExtensionFromFactory.
 *
 * TODO(phase-5): Load themes from `/resources/themes/` once we have a
 * mobile-compatible theme format.
 * TODO(phase-5): Use a proper YAML parser (e.g. yaml) for frontmatter once
 * usage grows beyond simple key: value pairs.
 */

import type {
  ResourceLoader,
  LoadExtensionsResult,
  ExtensionFactory,
  Skill,
  PromptTemplate,
  ResourceDiagnostic,
} from "@earendil-works/pi-coding-agent";
import { createExtensionRuntime, createSyntheticSourceInfo } from "@earendil-works/pi-coding-agent";
// loadExtensionFromFactory is exported from the core/extensions subpath but not
// re-exported from the main package entry. Import directly from the dist path;
// Vite resolves it at bundle time. The function itself does not use Node.js APIs
// (only the surrounding module does for jiti/loadExtensionModule — which we bypass
// by passing the factory directly).
// eslint-disable-next-line @typescript-eslint/ban-ts-comment
// @ts-ignore — deep subpath not in exports map; runtime resolution via Vite is fine
import { loadExtensionFromFactory } from "@earendil-works/pi-coding-agent/dist/core/extensions/loader.js";

// loadThemeFromPath reads a theme JSON file and constructs a Theme instance.
// It is not re-exported from the main package entry — import directly from the
// dist subpath. Uses node:fs internally which the Vite alias redirects to our
// OPFS-backed stub (src/stubs/node-fs.ts) at bundle time.
// eslint-disable-next-line @typescript-eslint/ban-ts-comment
// @ts-ignore — deep subpath not in exports map; runtime resolution via Vite is fine
import { loadThemeFromPath } from "@earendil-works/pi-coding-agent/dist/modes/interactive/theme/theme.js";

// Theme is an internal pi-coding-agent type not exposed from the package entry.
// Infer it from the ResourceLoader interface so we stay type-safe without an
// internal import that may break across package versions.
type ThemesResult = ReturnType<ResourceLoader["getThemes"]>;
import { existsSync, readFileSync, readdirSync, primeSyncHandle } from "../stubs/node-fs";
import { PATH_RESOURCES_DIR, pathParts } from "../stubs/opfs-paths";
import { parseFrontmatter } from "./frontmatter";
import { wrapPiForExtension, resetRegisteredRenderers, resetRegisteredProviderOwners, type ExtensionHostDeps } from "./extension-host";
import { sha256Hex } from "./extension-hash";
import { toGrant, type Capability } from "./extension-capabilities";

// Ambient egress/OPFS-ish globals shadowed as `undefined` inside the
// user-bundle `new Function(...)` CJS shim below (see loadExtensionsAsync).
// This is a GUARDRAIL, not a sandbox wall: a determined bundle can still
// reach the real globalThis via `Function("return this")()` — shadowing
// only removes the ambient identifier lookup for well-behaved code, it does
// not block deliberate escape. See spec §10.1.
const SHADOWED_GLOBALS = [
  "navigator",
  "self",
  "globalThis",
  "fetch",
  "WebSocket",
  "XMLHttpRequest",
  "importScripts",
  "indexedDB",
  "caches",
] as const;

// ResourceExtensionPaths is not re-exported from the main package entry.
// Extract it from the ResourceLoader interface directly.
type ResourceExtensionPaths = Parameters<ResourceLoader["extendResources"]>[0];

/**
 * OPFS-backed ResourceLoader. Reads bundled / user-installed skills, prompts,
 * and agents-files from a fixed OPFS root (defaults to `PATH_RESOURCES_DIR`).
 *
 * All paths are OPFS virtual paths interpreted by `src/stubs/node-fs.ts` —
 * do NOT use Tauri `fs_bridge` here.
 *
 * Gracefully returns empty results for absent resource directories so the
 * agent starts cleanly even when the user has not installed any resources.
 */
export interface BuiltInExtension {
  name: string;
  factory: ExtensionFactory;
  /**
   * Minimal set of capabilities this built-in needs (Task 4b dogfood). Every
   * built-in registration must declare this — an under-declaration breaks
   * the extension at runtime (its pi.* methods get replaced with throwing
   * stubs), which tests/default-extensions-capabilities.test.ts catches.
   * Threaded into wrapPiForExtension via toGrant(builtin.capabilities) below
   * (loadExtensionsAsync's built-in factory loop).
   */
  capabilities: readonly Capability[];
}

/**
 * PRECONDITION — OPFS handle priming. The synchronous getters (`getSkills`,
 * `getPrompts`, `getThemes`, `getAgentsFiles`) read resource files via the
 * OPFS-backed sync `fs` stub, which requires the file's sync handle to already
 * be primed. The boot walk no longer pre-opens handles, so `loadExtensionsAsync`
 * (async) primes the whole resource tree via `primeResourceHandles()` before the
 * getters run. Callers MUST invoke `loadExtensionsAsync` before any sync getter;
 * calling a getter on a prior-session file without that will throw
 * "OPFS handle not primed". The worker session factory guarantees this ordering.
 * See docs/superpowers/specs/2026-07-21-opfs-handle-priming-separation-design.md.
 */
export class OPFSResourceLoader implements ResourceLoader {
  constructor(
    private readonly root: string = PATH_RESOURCES_DIR,
    private readonly extensionDeps: ExtensionHostDeps = { getHistory: () => [], registerCompactableType: () => {} },
    private readonly builtInExtensions: ReadonlyArray<BuiltInExtension> = [],
    // Verifies a user-installed .js bundle's content hash against the pin
    // ledger before it is evaluated. Fail-closed by default: a caller that
    // omits this (or a test that constructs OPFSResourceLoader without it)
    // gets a deny-all, so an unpinned/unverified bundle is refused rather
    // than silently trusted. Built-in TS factories (this.builtInExtensions)
    // are never pin-checked — only user-installed OPFS .js bundles.
    private readonly checkPin: (
      name: string,
      hash: string,
    ) => Promise<{ approved: boolean; capabilities: string[] }> = async () => ({
      approved: false,
      capabilities: [],
    }),
  ) {}

  private _extensionsResult: LoadExtensionsResult | null = null;
  private _lastCwd: string | null = null;

  getExtensions(): LoadExtensionsResult {
    // Returns the last result from loadExtensionsAsync(), or an empty result on
    // first call before worker boot. Callers must await loadExtensionsAsync()
    // at worker startup before calling createAgentSessionRuntime.
    return this._extensionsResult ?? { extensions: [], errors: [], runtime: createExtensionRuntime() };
  }

  /**
   * Load extensions from two sources:
   *   1. Built-in TypeScript factories registered at construction time (always).
   *   2. User-installed JS bundles from /resources/extensions/*.js in OPFS (if present).
   *
   * Must be awaited before the first createAgentSessionRuntime call, and again
   * on every later session replacement (new session, switch, or fork) — the
   * caller's session factory should call this on every invocation, not just
   * once at boot. Each call builds a brand-new ExtensionRuntime; reusing a
   * cached one across a session replacement would let pi-coding-agent's
   * "stale extension ctx" guard (tripped by AgentSession.dispose()) poison
   * every later call from an extension that invokes a pi.* action method
   * (pi.sendMessage, pi.appendEntry, pi.exec, ...) outside registration time.
   */
  async loadExtensionsAsync(cwd: string): Promise<LoadExtensionsResult> {
    this._lastCwd = cwd;
    // Re-registering the same builtin/user extensions on this call would
    // otherwise trip the "last-write-wins" warning below for every renderer
    // registered by a previous call.
    resetRegisteredRenderers();
    // Same per-pass reset, for the registerProvider built-in/cross-extension-id
    // ownership guard (extension-host.ts) — see resetRegisteredProviderOwners's
    // doc comment for why this must run once per pass, not once per process.
    resetRegisteredProviderOwners();
    // Prime the OPFS sync handles for every resource file the synchronous
    // getters (getSkills / getPrompts / getThemes / getAgentsFiles) will read.
    // The boot walk no longer pre-opens handles, so a resource written in a
    // previous session must be primed here (loadExtensionsAsync is async and
    // runs at boot and on every session replacement) or the sync getters throw
    // "OPFS handle not primed". See
    // docs/superpowers/specs/2026-07-21-opfs-handle-priming-separation-design.md.
    await this.primeResourceHandles();
    const runtime = createExtensionRuntime();
    // No-op EventBus shim — the real bus is bound by ExtensionRunner.bindCore().
    const noopBus: { emit: () => void; on: () => () => void } = {
      emit: () => {},
      on: () => () => {},
    };
    const extensions: LoadExtensionsResult["extensions"] = [];
    const errors: LoadExtensionsResult["errors"] = [];

    // Built-in TypeScript factories: registered directly without the CJS eval shim.
    for (const { name, factory, capabilities } of this.builtInExtensions) {
      try {
        // eslint-disable-next-line @typescript-eslint/no-explicit-any
        const wrappedFactory: ExtensionFactory = (rawPi: any) => factory(wrapPiForExtension(name, rawPi, this.extensionDeps, toGrant(capabilities)));
        // eslint-disable-next-line @typescript-eslint/no-explicit-any
        const ext = await (loadExtensionFromFactory as any)(wrappedFactory, cwd, noopBus, runtime, `builtin://${name}`);
        extensions.push(ext as LoadExtensionsResult["extensions"][number]);
      } catch (err) {
        console.error(`[pidroid] builtin extension '${name}' failed to load:`, String(err));
        errors.push({ path: `builtin://${name}`, error: String(err) });
      }
    }

    // User-installed CJS bundles from OPFS.
    const dir = `${this.root}/extensions`;
    if (existsSync(dir)) {
      for (const entry of readdirSync(dir)) {
        if (!entry.endsWith(".js")) continue;
        const extensionPath = `${dir}/${entry}`;
        try {
          // Prime the sync handle before the read — the boot walk no longer
          // pre-opens handles, so a bundle written in a previous session would
          // otherwise throw "OPFS handle not primed".
          await primeSyncHandle(pathParts(extensionPath));
          const source = readFileSync(extensionPath, { encoding: "utf-8" }) as string;
          // Extension name is derived from the bundle filename without the .js extension.
          const extensionName = entry.replace(/\.js$/, "");
          // Fail-closed pin verification: hash the exact source string that was
          // just read and refuse to evaluate it unless the pin ledger approves
          // that hash for this extension name. Runs BEFORE the new Function()
          // eval below — an unpinned/modified bundle is never executed.
          const hash = await sha256Hex(source);
          const pin = await this.checkPin(extensionName, hash);
          if (!pin.approved) {
            throw new Error(
              `refused: extension '${extensionName}' is not approved for this content ` +
              `(unpinned or modified since approval; hash ${hash.slice(0, 12)}…). Re-install to approve.`,
            );
          }
          // Minimal CommonJS shim: extension bundles use `module.exports = factory`
          // or `exports.default = factory`. No require() support — bundles must be
          // self-contained (single file, no dynamic imports). Ambient globals in
          // SHADOWED_GLOBALS are shadowed as `undefined` params (guardrail, not a
          // sandbox wall — see the SHADOWED_GLOBALS comment above; spec §10.1).
          const mod: { exports: unknown } = { exports: {} };
          // eslint-disable-next-line @typescript-eslint/no-implied-eval, no-new-func
          const fn = new Function("module", "exports", ...SHADOWED_GLOBALS, source);
          fn(mod, mod.exports, ...SHADOWED_GLOBALS.map(() => undefined));
          const factory: ExtensionFactory | null =
            typeof (mod.exports as { default?: unknown }).default === "function"
              ? ((mod.exports as { default: ExtensionFactory }).default)
              : typeof mod.exports === "function"
                ? (mod.exports as ExtensionFactory)
                : null;
          if (!factory) {
            throw new Error("Extension does not export a factory function (expected module.exports = fn or exports.default = fn)");
          }
          // eslint-disable-next-line @typescript-eslint/no-explicit-any
          const wrappedFactory: ExtensionFactory = (rawPi: any) =>
            factory(wrapPiForExtension(extensionName, rawPi, this.extensionDeps, toGrant(pin.capabilities as Capability[])));
          // eslint-disable-next-line @typescript-eslint/no-explicit-any
          const ext = await (loadExtensionFromFactory as any)(wrappedFactory, cwd, noopBus, runtime, extensionPath);
          extensions.push(ext as LoadExtensionsResult["extensions"][number]);
        } catch (err) {
          errors.push({ path: extensionPath, error: String(err) });
        }
      }
    }

    this._extensionsResult = { extensions, errors, runtime };
    return this._extensionsResult;
  }

  /**
   * Pre-open the OPFS sync handles for every resource file that the
   * synchronous getters read: skills/<name>/SKILL.md, prompts/*.md,
   * themes/*.json, and AGENTS.md. Called from loadExtensionsAsync (async),
   * which runs at boot and on every session replacement, so the sync getters
   * that follow find pooled handles for files persisted from earlier sessions.
   *
   * Uses only the shadow-tree enumeration (existsSync / readdirSync) that the
   * boot walk populated, so it primes exactly the files that exist without
   * itself performing any read.
   */
  private async primeResourceHandles(): Promise<void> {
    const skillsDir = `${this.root}/skills`;
    if (existsSync(skillsDir)) {
      for (const entry of readdirSync(skillsDir)) {
        const skillFile = `${skillsDir}/${entry}/SKILL.md`;
        if (existsSync(skillFile)) await primeSyncHandle(pathParts(skillFile));
      }
    }

    const promptsDir = `${this.root}/prompts`;
    if (existsSync(promptsDir)) {
      for (const entry of readdirSync(promptsDir)) {
        if (!entry.endsWith(".md")) continue;
        const filePath = `${promptsDir}/${entry}`;
        if (existsSync(filePath)) await primeSyncHandle(pathParts(filePath));
      }
    }

    const themesDir = `${this.root}/themes`;
    if (existsSync(themesDir)) {
      for (const entry of readdirSync(themesDir)) {
        if (!entry.endsWith(".json")) continue;
        const filePath = `${themesDir}/${entry}`;
        if (existsSync(filePath)) await primeSyncHandle(pathParts(filePath));
      }
    }

    const agentsFile = `${this.root}/AGENTS.md`;
    if (existsSync(agentsFile)) await primeSyncHandle(pathParts(agentsFile));
  }

  getSkills(): { skills: Skill[]; diagnostics: ResourceDiagnostic[] } {
    const dir = `${this.root}/skills`;
    if (!existsSync(dir)) return { skills: [], diagnostics: [] };

    const skills: Skill[] = [];
    const diagnostics: ResourceDiagnostic[] = [];
    for (const entry of readdirSync(dir)) {
      const skillPath = `${dir}/${entry}`;
      const skillFile = `${skillPath}/SKILL.md`;
      if (!existsSync(skillFile)) continue;
      let raw: string;
      try {
        raw = readFileSync(skillFile, { encoding: "utf-8" }) as string;
      } catch (err) {
        diagnostics.push({
          type: "error",
          message: `Failed to read SKILL.md: ${String(err)}`,
          path: skillFile,
        });
        continue;
      }
      const { meta } = parseFrontmatter(raw);

      // Use frontmatter name, falling back to the directory name.
      const name = meta["name"] ?? entry;

      // Validate: name must not contain '/' or whitespace characters.
      if (/[/\s]/.test(name)) {
        diagnostics.push({
          type: "error",
          message: `Skill name "${name}" contains invalid characters (no '/' or whitespace allowed). Skipping.`,
          path: skillFile,
        });
        continue;
      }

      if (!meta["description"]) {
        diagnostics.push({
          type: "warning",
          message: `Skill "${name}" is missing a description field.`,
          path: skillFile,
        });
      }

      skills.push({
        name,
        description: meta["description"] ?? "",
        filePath: skillFile,
        baseDir: skillPath,
        sourceInfo: createSyntheticSourceInfo(skillPath, {
          source: "opfs-resource-loader",
          scope: "user",
          origin: "top-level",
          baseDir: skillPath,
        }),
        disableModelInvocation: meta["disable-model-invocation"] === "true",
      });
    }
    return { skills, diagnostics };
  }

  getPrompts(): { prompts: PromptTemplate[]; diagnostics: ResourceDiagnostic[] } {
    const dir = `${this.root}/prompts`;
    if (!existsSync(dir)) return { prompts: [], diagnostics: [] };

    const prompts: PromptTemplate[] = [];
    const diagnostics: ResourceDiagnostic[] = [];
    for (const entry of readdirSync(dir)) {
      if (!entry.endsWith(".md")) continue;
      const filePath = `${dir}/${entry}`;
      let raw: string;
      try {
        raw = readFileSync(filePath, { encoding: "utf-8" }) as string;
      } catch (err) {
        diagnostics.push({
          type: "error",
          message: `Failed to read prompt file: ${String(err)}`,
          path: filePath,
        });
        continue;
      }
      const { meta, body } = parseFrontmatter(raw);
      // content is kept verbatim (raw template with $1, $@, {{args}}, etc. intact).
      // Substitution happens at invocation time (Phase 5 T4).
      prompts.push({
        name: meta["name"] ?? entry.replace(/\.md$/, ""),
        description: meta["description"] ?? "",
        argumentHint: meta["argumentHint"],
        content: body,
        sourceInfo: createSyntheticSourceInfo(filePath, {
          source: "opfs-resource-loader",
          scope: "user",
          origin: "top-level",
        }),
        filePath,
      });
    }
    return { prompts, diagnostics };
  }

  getThemes(): ThemesResult {
    // Loads Theme instances from /resources/themes/*.json. Each JSON file is
    // parsed via loadThemeFromPath (which uses the OPFS-backed node:fs stub via
    // the Vite node:fs alias at bundle time). Malformed JSON or invalid theme
    // schemas emit a diagnostic and are skipped. Themes are not yet surfaced in
    // the UI (no theme picker exists yet); this loader populates the structure
    // for future use.
    const dir = `${this.root}/themes`;
    if (!existsSync(dir)) return { themes: [], diagnostics: [] };

    const themes: ThemesResult["themes"] = [];
    const diagnostics: ResourceDiagnostic[] = [];
    for (const entry of readdirSync(dir)) {
      if (!entry.endsWith(".json")) continue;
      const filePath = `${dir}/${entry}`;
      try {
        // eslint-disable-next-line @typescript-eslint/no-explicit-any
        const theme = (loadThemeFromPath as any)(filePath) as ThemesResult["themes"][number];
        themes.push(theme);
      } catch (err) {
        diagnostics.push({
          type: "error",
          message: `Failed to load theme "${entry}": ${String(err)}`,
          path: filePath,
        });
      }
    }
    return { themes, diagnostics };
  }

  getAgentsFiles(): { agentsFiles: Array<{ path: string; content: string }> } {
    const file = `${this.root}/AGENTS.md`;
    if (!existsSync(file)) return { agentsFiles: [] };
    const content = readFileSync(file, { encoding: "utf-8" }) as string;
    return { agentsFiles: [{ path: file, content }] };
  }

  getSystemPrompt(): string | undefined {
    return undefined;
  }

  getAppendSystemPrompt(): string[] {
    return [];
  }

  // eslint-disable-next-line @typescript-eslint/no-unused-vars
  extendResources(_paths: ResourceExtensionPaths): void {
    // No-op: OPFSResourceLoader reads directly from OPFS on each call.
    // Phase 5 can layer dynamic path extension on top if needed.
  }

  /**
   * Re-read extensions from OPFS, matching upstream ResourceLoader.reload().
   * Upstream's Node loader re-reads its resource dirs on reload; ours re-runs
   * loadExtensionsAsync for the last-loaded cwd so AgentSession.reload()'s
   * in-place extension-runner swap rebuilds from a FRESH extension list (fresh
   * ExtensionRuntime, renderers reset, pins re-checked). A no-op here would
   * leave the runner rebuilding from the stale cached result. Before the first
   * load no cwd is known, so it is a safe no-op.
   */
  async reload(): Promise<void> {
    if (this._lastCwd !== null) {
      await this.loadExtensionsAsync(this._lastCwd);
    }
  }
}
