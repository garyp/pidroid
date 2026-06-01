/**
 * BashToolEnv — Phase 3b WASM module cache + JSPI capability check.
 *
 * Owned by the Agent Worker. Probes JSPI at boot; if unavailable, sets
 * `degraded` and BashOperations.exec must throw an actionable error. If JSPI
 * is present, loads each allowlisted WASM via the Tauri `asset_serving`
 * command, compiles into a WebAssembly.Module, and caches by name. Tool
 * Workers receive these cached modules in their `Run` message.
 *
 * After initialize() resolves, call getCapabilities() to retrieve a summary
 * of which binaries loaded and which failed. The worker emits this as a
 * `bash_capabilities` Pi RPC event so the UI can surface degraded-shell hints.
 */

export type AssetServingInvoke = (
  cmd: "asset_serving",
  args: { name: string },
) => Promise<Uint8Array<ArrayBuffer>>;

export interface BashCapabilities {
  degraded: boolean;
  loaded: string[];
  failed: Array<{ name: string; reason: string }>;
}

export class BashToolEnv {
  private readonly modules = new Map<string, WebAssembly.Module>();
  degraded = false;
  private _loaded: string[] = [];
  private _failed: Array<{ name: string; reason: string }> = [];

  constructor(private readonly invoke: AssetServingInvoke) {}

  async initialize(names: readonly string[]): Promise<void> {
    if (
      typeof (WebAssembly as { promising?: unknown }).promising !== "function"
    ) {
      this.degraded = true;
      return;
    }
    // Fetch + compile all WASM modules in parallel. Each binary is independent,
    // so there is no ordering requirement. Running them concurrently cuts the
    // serial sum (fetch₁ + compile₁ + fetch₂ + compile₂ + …) down to roughly
    // max(fetchᵢ + compileᵢ) — a significant win for 5 modules totalling ~15 MB.
    const results = await Promise.allSettled(
      names.map(async (name) => {
        // Tauri's IPC may serialize binary returns as `number[]` in some paths;
        // this wrap normalizes either shape into a true `Uint8Array` so
        // `WebAssembly.compile` accepts it.
        const raw = await this.invoke("asset_serving", { name });
        const bytes = raw instanceof Uint8Array ? raw : new Uint8Array(raw as unknown as number[]);
        // An empty buffer means the binary is not available in this environment
        // (e.g. E2E tests return Uint8Array(0) intentionally). Mark as absent
        // without attempting compilation — WebAssembly.compile rejects on empty
        // input and the resulting warning floods CI logs.
        if (bytes.byteLength === 0) {
          const err = new Error("binary not available");
          err.name = "BinaryUnavailable";
          throw err;
        }
        const module = await WebAssembly.compile(bytes);
        return { name, module };
      }),
    );
    for (let idx = 0; idx < results.length; idx++) {
      const result = results[idx]!;
      if (result.status === "fulfilled") {
        this.modules.set(result.value.name, result.value.module);
        this._loaded.push(result.value.name);
      } else {
        // Missing one binary doesn't disable the whole env. bashOps.exec
        // surfaces a specific error only when an attempt to use that binary
        // is made (getModule returns undefined → caller throws).
        const name = names[idx]!;
        const reason = result.reason instanceof Error ? result.reason.message : String(result.reason);
        // BinaryUnavailable is an expected absence (e.g. E2E test mock) — not a warn-worthy event.
        if (!(result.reason instanceof Error && result.reason.name === "BinaryUnavailable")) {
          console.warn(`[BashToolEnv] failed to load ${name}: ${reason}`);
        }
        this._failed.push({ name, reason });
      }
    }
  }

  getModule(name: string): WebAssembly.Module | undefined {
    return this.modules.get(name);
  }

  /**
   * Returns a summary of which binaries loaded and which failed.
   * Call after initialize() has resolved. The worker emits this snapshot as a
   * `bash_capabilities` Pi RPC event so the UI can surface degraded-shell hints
   * without waiting for a user to invoke a missing binary.
   */
  getCapabilities(): BashCapabilities {
    return {
      degraded: this.degraded,
      loaded: [...this._loaded],
      failed: [...this._failed],
    };
  }
}
