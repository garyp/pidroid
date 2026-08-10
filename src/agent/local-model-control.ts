/**
 * The on-device-model control surface the Pi-RPC server drives from its command
 * handlers (`set_local_llm_constrained_decoding`,
 * `set_local_llm_speculative_decoding`, `load_local_model`, and the reset inside
 * `set_prefer_hardware_accelerated_models`).
 *
 * The local-model EXTENSION implements this (see `local-model-provider.ts`'s
 * `control`); the runtime (`pi-rpc-server.ts`) depends only on this contract, not
 * on the extension's module — dependency inversion, so the RPC server no longer
 * imports extension internals. `worker.ts` injects the extension's implementation
 * into `createPiRpcServer`'s options (`localModelControl`). Any default extension
 * that wants to expose RPC-driven controls follows this shape.
 */

/**
 * Result of an explicit "load this model now" request (Settings' "Load" button).
 * Structurally matches `local-model-provider.ts`'s `LoadEntryNowResult`.
 */
export type LoadLocalModelResult =
  | { ok: true; activeBackend: string; supportsSpeculativeDecoding?: boolean }
  | { ok: false; error: string };

export interface LocalModelControl {
  /** Constrained-decoding mode; read per-request by the provider's `streamSimple`. */
  setConstrainedDecoding(mode: "auto" | "on" | "off"): void;
  /** Speculative-decoding mode; applied at the NEXT model load. */
  setSpeculativeDecoding(mode: "auto" | "on" | "off"): void;
  /** Invalidate the currently-loaded model so the next generate reloads it. */
  resetLoad(): void;
  /** Load a catalog entry into the native engine right now. */
  loadEntry(entryId: string): Promise<LoadLocalModelResult>;
}
