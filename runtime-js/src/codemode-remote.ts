// PiDroid's `CodemodeRemote` (plan 2c Task 2): upstream's `RemoteCodemodeSandbox` (pi-codemode 1.7.0
// `dist/runtime/remote.js` L99–174) runs unchanged here, as the host side of every codemode execution, while each
// script's VM runs in a killable child process the Rust core starts and watches (`core/pidroid-core/src/codemode.rs`,
// `CodemodeHost`). Upstream's other end, `serveCodemodeRemote` (remote.js L12–98), is ported to Rust; this adapter
// only carries upstream's plain-data messages across the host boundary (`remote.d.ts` L16–29):
//
//     codemode_execute({ request, ticket? }) -> { run } | { cancelled: true }
//     codemode_next({ run })                 -> { batch, messages } | { end: true }
//     codemode_reply({ run, batch, reply })  -> {}
//     codemode_stop({ run } | { ticket })    -> { stopped }   (PiDroid's own: kills the run's child at once, or
//                                                             cancels an execution still waiting for a slot)
//
// Each batch is one upstream `exchange`. It is started without being awaited, so concurrent tool calls stay concurrent
// (remote.d.ts L27–29), and its reply goes back once it settles: a rejected exchange is answered `stop`, and `null` (a
// batch without a call, remote.js L48) needs no answer. Replies reach Rust in the order they settle, which is the order
// `CodemodeSandboxBase.deliver()` posts results in (execution.js L186–225). `execute` resolves once Rust reports the
// run's end. A host call that fails (an unknown run, the runtime closing) rejects `execute`, which upstream reports as
// `kind: "sandbox"` (remote.js L142–145).
//
// This is PiDroid's own machinery ("core-only by design", plan 2c Audit): Rust authorizes everything and decides every
// limit; no capability or secret passes through here.
import {
  RemoteCodemodeSandbox,
  type CodemodeRemote,
  type CodemodeRemoteMessage,
  type CodemodeRemoteReply,
} from "@earendil-works/pi-codemode/portable";
import { hostCall } from "./host.ts";

/** The VM heap a sandbox asks for (Rust's `wire::CODEMODE_HEAP_BYTES`, which also caps any request). */
export const CODEMODE_HEAP_BYTES = 64 * 1024 * 1024;

type Next = { batch: number; messages: CodemodeRemoteMessage[] } | { end: true };

/** The last admission ticket: each `codemode_execute` that can be stopped carries a new one. */
let lastTicket = 0;

/**
 * One execution on Rust's remote. Each signal in `stops` that fires kills the run's child at once
 * (`codemode_stop({ run })`): upstream stops a remote VM only at its next exchange (`remote.d.ts` L31–36), so a script
 * that computes without calling a tool would otherwise run on until the compute limit (Task 2 review M1). While the
 * execution still waits for a slot, the signal cancels the admission instead (`codemode_stop({ ticket })`), so no
 * child is started for it (Task 3 review M1); an execution whose signal fired before it began is not sent at all.
 */
function execute(
  request: Parameters<CodemodeRemote["execute"]>[0],
  exchange: Parameters<CodemodeRemote["execute"]>[1],
  stops: readonly AbortSignal[],
): Promise<void> {
  return new Promise<void>((resolve, reject) => {
    const answer = (run: number, batch: number, reply: CodemodeRemoteReply): void => {
      if (reply === null) return;
      hostCall("codemode_reply", { run, batch, reply }).catch(reject);
    };
    void (async () => {
      if (stops.some(signal => signal.aborted)) return;
      let admitted: { run: number } | { cancelled: true };
      if (stops.length === 0) {
        admitted = await hostCall<{ run: number }>("codemode_execute", { request });
      } else {
        const ticket = ++lastTicket;
        // Registered by Rust when called, so a stop from here on finds it; a stop after the admission finds nothing.
        const cancel = (): void => void hostCall("codemode_stop", { ticket }).catch(() => {});
        for (const signal of stops) signal.addEventListener("abort", cancel, { once: true });
        try {
          admitted = await hostCall<{ run: number } | { cancelled: true }>("codemode_execute", { request, ticket });
        } finally {
          for (const signal of stops) signal.removeEventListener("abort", cancel);
        }
      }
      // Stopped while queued: upstream's execution has already finished, so returning reports nothing.
      if ("cancelled" in admitted) return;
      const { run } = admitted;
      // The run may have ended meanwhile: Rust then stops nothing, or refuses a run whose end was read.
      const stop = (): void => void hostCall("codemode_stop", { run }).catch(() => {});
      for (const signal of stops) signal.addEventListener("abort", stop, { once: true });
      try {
        // Also a signal that fired after the admission ended, before the listeners above.
        if (stops.some(signal => signal.aborted)) stop();
        for (;;) {
          const next = await hostCall<Next>("codemode_next", { run });
          if ("end" in next) return;
          const { batch, messages } = next;
          exchange(messages).then(
            reply => answer(run, batch, reply),
            () => answer(run, batch, { type: "stop" }),
          );
        }
      } finally {
        for (const signal of stops) signal.removeEventListener("abort", stop);
      }
    })().then(resolve, reject);
  });
}

/** The remote whose executions stop only by upstream's `stop` reply, at the script's next exchange. */
export const pidroidRemote: CodemodeRemote = {
  execute: (request, exchange) => execute(request, exchange, []),
};

/** A remote for one execution: `signals` that fire kill its child at once (`codemode_stop`). */
export function stoppableRemote(...signals: (AbortSignal | undefined)[]): CodemodeRemote {
  const stops = signals.filter((s): s is AbortSignal => s !== undefined);
  return { execute: (request, exchange) => execute(request, exchange, stops) };
}

type StartOptions = Parameters<RemoteCodemodeSandbox["start"]>[1];
type CodemodeRun = ReturnType<RemoteCodemodeSandbox["start"]>;

/**
 * The sandbox the codemode built-in hands Durable: a {@link RemoteCodemodeSandbox} whose `start()` runs each script on
 * its own `RemoteCodemodeSandbox`, whose remote holds that start's `options.signal`. Durable aborts that signal when
 * the tool call is stopped (pi-durable 1.7.0 `dist/codemode/codemode.js` L259–270), and the remote then kills the
 * child at once; `close()` kills every running child too. Upstream's `remote` option is documented as "called once
 * per `execute()`" (`remote.d.ts` L71–75) but given no signal, so a remote of its own per start is how a run's remote
 * learns its signal without relying on when upstream calls it.
 *
 * `execute()` (the non-deterministic API) is upstream's, on {@link pidroidRemote}; Durable uses only `start()`
 * (`codemode.js` L264).
 */
export class PidroidCodemodeSandbox extends RemoteCodemodeSandbox {
  readonly #running = new Set<RemoteCodemodeSandbox>();
  readonly #closing = new AbortController();

  constructor() {
    super({ remote: () => pidroidRemote, memoryLimitBytes: CODEMODE_HEAP_BYTES });
  }

  override start(code: string, options: StartOptions): CodemodeRun {
    if (this.#closing.signal.aborted) throw new Error("Sandbox is closed");
    const closing = this.#closing.signal;
    const sandbox = new RemoteCodemodeSandbox({
      remote: () => stoppableRemote(options.signal, closing),
      memoryLimitBytes: CODEMODE_HEAP_BYTES,
    });
    const run = sandbox.start(code, options);
    this.#running.add(sandbox);
    void run.result.finally(() => this.#running.delete(sandbox));
    return run;
  }

  /** Aborts every running script (`kind: "aborted"`, which Durable leaves to replay), kills its child, and rejects new ones. */
  override async close(): Promise<void> {
    this.#closing.abort();
    await Promise.all([super.close(), ...[...this.#running].map(sandbox => sandbox.close())]);
  }
}

/** The sandbox for the codemode built-in: {@link PidroidCodemodeSandbox}, with the full VM heap. */
export function createSandbox(): PidroidCodemodeSandbox {
  return new PidroidCodemodeSandbox();
}
