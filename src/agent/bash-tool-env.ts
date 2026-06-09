/**
 * BashToolEnv — lazy WASM module loader + JSPI capability check.
 *
 * Owned by the Agent Worker. Probes JSPI in the constructor; if unavailable,
 * sets `degraded` and BashOperations.exec must throw an actionable error.
 *
 * WASM modules are NOT compiled at construction. The first call to
 * `ensureInitialized()` — triggered lazily by the first bash command —
 * compiles every allowlisted module in parallel via the injected
 * `ModuleLoader`. The worker injects a loader that streams same-origin static
 * assets (`/wasm/<name>`) through `WebAssembly.compileStreaming`, which overlaps
 * the network fetch with compilation per module.
 *
 * NOTE: compileStreaming does NOT skip recompilation on warm Android restarts.
 * Measured 2026-06-09 (tests/android/wasm-code-cache.spec.ts): warm-boot compile
 * time matches cold (~620ms total for wash+coreutils+diffutils), so V8's
 * persistent code cache is not surviving process death on Android WebView —
 * almost certainly because the Tauri custom-protocol response carries no
 * cache-validation headers. The `[wasm-timing]` log in `_initialize()` is the
 * standing instrument for this; re-measure if the serving path gains caching.
 *
 * Loading is fail-fast: a module that fails to compile is recorded in `failed`
 * and surfaced via getCapabilities(); there is no byte-fetch fallback.
 */

export type ModuleLoader = (name: string) => Promise<WebAssembly.Module>;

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
  private _initPromise: Promise<void> | undefined;
  private _readyHandler: ((caps: BashCapabilities) => void) | undefined;
  private _readyFired = false;

  constructor(
    private readonly names: readonly string[],
    private readonly compile: ModuleLoader,
  ) {
    // JSPI probe is synchronous so getCapabilities() at boot (before any
    // compile) reports the correct `degraded` flag immediately.
    if (
      typeof (WebAssembly as { promising?: unknown }).promising !== "function"
    ) {
      this.degraded = true;
    }
  }

  /**
   * Idempotent async gate. The first caller triggers compilation of every
   * module; concurrent and subsequent callers await the same promise, which
   * resolves immediately once compilation has completed. No-op when degraded.
   */
  ensureInitialized(): Promise<void> {
    if (this._initPromise === undefined) {
      this._initPromise = this._initialize();
    }
    return this._initPromise;
  }

  private async _initialize(): Promise<void> {
    if (this.degraded) {
      this._fireReady();
      return;
    }
    // Each binary is independent — compile them concurrently. compileStreaming
    // overlaps network + compilation per module, so the wall-clock cost is
    // roughly max(loadᵢ) rather than the serial sum.
    const results = await Promise.allSettled(
      this.names.map(async (name) => {
        // Per-module compile timing. Emitted as a parseable, always-on debug
        // line: V8's persistent WASM code cache has no observable JS API, so the
        // cold-vs-warm wall-clock delta of compileStreaming is the only signal
        // for whether the cache survived a process restart. Cost is one
        // performance.now() pair + one log line per module per worker boot.
        const start = performance.now();
        const module = await this.compile(name);
        const ms = performance.now() - start;
        console.log(`[wasm-timing] ${name} compiled in ${ms.toFixed(1)}ms`);
        return { name, module };
      }),
    );
    for (let idx = 0; idx < results.length; idx++) {
      const result = results[idx]!;
      if (result.status === "fulfilled") {
        this.modules.set(result.value.name, result.value.module);
        this._loaded.push(result.value.name);
      } else {
        // Fail fast per module: record the failure and surface it via
        // getCapabilities(). bashOps.exec throws a specific error only when an
        // attempt to use a missing binary is made (getModule returns undefined).
        const name = this.names[idx]!;
        const reason =
          result.reason instanceof Error
            ? result.reason.message
            : String(result.reason);
        console.warn(`[BashToolEnv] failed to load ${name}: ${reason}`);
        this._failed.push({ name, reason });
      }
    }
    this._fireReady();
  }

  /**
   * Registers a one-shot callback fired exactly once, immediately after the
   * first ensureInitialized() resolves. The worker uses this to emit the full
   * bash_capabilities event after lazy init; the boot-time event carries only
   * the degraded flag with empty module lists.
   */
  setReadyHandler(handler: (caps: BashCapabilities) => void): void {
    this._readyHandler = handler;
  }

  private _fireReady(): void {
    if (this._readyFired) return;
    this._readyFired = true;
    this._readyHandler?.(this.getCapabilities());
  }

  getModule(name: string): WebAssembly.Module | undefined {
    return this.modules.get(name);
  }

  /**
   * Returns a summary of which binaries loaded and which failed. Before
   * ensureInitialized() resolves, `loaded` and `failed` are empty; `degraded`
   * is always accurate (set in the constructor).
   */
  getCapabilities(): BashCapabilities {
    return {
      degraded: this.degraded,
      loaded: [...this._loaded],
      failed: [...this._failed],
    };
  }
}
