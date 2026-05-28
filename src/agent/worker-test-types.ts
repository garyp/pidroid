/**
 * Discriminated-union types for the worker test-seam message channel.
 *
 * The channel carries messages with `__pidroidWorkerTest: true` — a sentinel
 * that routes them past the Pi RPC dispatcher in both the worker handler
 * (src/agent/worker.ts) and the client router (src/pi-rpc/client.ts).
 *
 * These types are imported by both sides of the channel so TypeScript catches
 * disagreements at compile time instead of at runtime.
 *
 * Wire format is intentionally kept identical to the pre-typed encoding:
 *   main → worker : WorkerTestRequest
 *   worker → main : WorkerTestResponse
 *
 * Only used when PIDROID_TEST_SEAM=1; stripped from production builds.
 */

// ---------------------------------------------------------------------------
// Op-only payloads (public API for call sites in test-seam.ts)
// ---------------------------------------------------------------------------

/** The op-specific part of a request (no envelope fields). */
export type WorkerTestOp =
  | { op: "writeResource"; parts: string[]; content: string }
  | { op: "clearResources" }
  | { op: "flushBuffer" };

// ---------------------------------------------------------------------------
// Full wire envelopes
// ---------------------------------------------------------------------------

/** main → worker */
export type WorkerTestRequest = { __pidroidWorkerTest: true; seq: number } & WorkerTestOp;

/** worker → main */
export type WorkerTestResponse =
  | { __pidroidWorkerTest: true; seq: number; ok: true }
  | { __pidroidWorkerTest: true; seq: number; ok: false; error: string };

// ---------------------------------------------------------------------------
// Exhaustiveness helper
// ---------------------------------------------------------------------------

/**
 * Assert that a value is `never` — used in switch exhaustiveness checks.
 * TypeScript will flag a compile error if any op variant falls through to this
 * call without being handled.
 */
export function assertNever(x: never, label: string): never {
  throw new Error(`[worker-test] unhandled op in ${label}: ${String((x as { op?: string }).op)}`);
}
