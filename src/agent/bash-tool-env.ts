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
        // Tauri IPC serialises Vec<u8> as a JSON number array; ensure we have
        // a typed buffer before passing to WebAssembly.compile.
        const raw = await this.invoke("asset_serving", { name });
        const bytes = raw instanceof Uint8Array ? raw : new Uint8Array(raw as unknown as number[]);
        const module = await WebAssembly.compile(bytes);
        this.modules.set(name, module);
      } catch (err) {
        // Missing one binary doesn't disable the whole env. bashOps.exec
        // surfaces a specific error only when an attempt to use that binary
        // is made (getModule returns undefined → caller throws).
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
