/**
 * BashToolEnv — Phase 3b WASM module cache + JSPI capability check.
 *
 * Owned by the Agent Worker. Probes JSPI at boot; if unavailable, sets
 * `degraded` and BashOperations.exec must throw an actionable error. If JSPI
 * is present, loads each allowlisted WASM via the Tauri `asset_serving`
 * command, compiles into a WebAssembly.Module, and caches by name. Tool
 * Workers receive these cached modules in their `Run` message.
 */

export type AssetServingInvoke = (
  cmd: "asset_serving",
  args: { name: string },
) => Promise<Uint8Array<ArrayBuffer>>;

export class BashToolEnv {
  private readonly modules = new Map<string, WebAssembly.Module>();
  degraded = false;

  constructor(private readonly invoke: AssetServingInvoke) {}

  async initialize(names: readonly string[]): Promise<void> {
    if (
      typeof (WebAssembly as { promising?: unknown }).promising !== "function"
    ) {
      this.degraded = true;
      return;
    }
    for (const name of names) {
      try {
        // Tauri's IPC may serialize binary returns as `number[]` in some paths;
        // this wrap normalizes either shape into a true `Uint8Array` so
        // `WebAssembly.compile` accepts it.
        const raw = await this.invoke("asset_serving", { name });
        const bytes = raw instanceof Uint8Array ? raw : new Uint8Array(raw as unknown as number[]);
        const module = await WebAssembly.compile(bytes);
        this.modules.set(name, module);
      } catch (err) {
        // Missing one binary doesn't disable the whole env. bashOps.exec
        // surfaces a specific error only when an attempt to use that binary
        // is made (getModule returns undefined → caller throws).
        // TODO: surface per-binary load failures via a new `bash_capabilities`
        // Pi RPC event so the UI can show "limited shell — only wash builtins
        // available" or similar. Full implementation: new event type + emit +
        // client handler + UI banner. Deferred to Phase 3 follow-up; see
        // docs/superpowers/plans/2026-05-17-pidroid-phases-overview.md.
        console.warn(
          `[BashToolEnv] failed to load ${name}: ${(err as Error).message}`,
        );
      }
    }
  }

  getModule(name: string): WebAssembly.Module | undefined {
    return this.modules.get(name);
  }
}
