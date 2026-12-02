// PiDroid's `CodemodeRemote` (plan 2c Task 2): upstream's `RemoteCodemodeSandbox` (pi-codemode 1.7.0
// `dist/runtime/remote.js` L99–174) runs unchanged here, as the host side of every codemode execution, while each
// script's VM runs in a killable child process the Rust core starts and watches (`core/pidroid-core/src/codemode.rs`,
// `CodemodeHost`). Upstream's other end, `serveCodemodeRemote` (remote.js L12–98), is ported to Rust; this adapter
// only carries upstream's plain-data messages across the host boundary (`remote.d.ts` L16–29):
//
//     codemode_execute({ request })          -> { run }
//     codemode_next({ run })                 -> { batch, messages } | { end: true }
//     codemode_reply({ run, batch, reply })  -> {}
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

export const pidroidRemote: CodemodeRemote = {
  execute(request, exchange) {
    return new Promise<void>((resolve, reject) => {
      const answer = (run: number, batch: number, reply: CodemodeRemoteReply): void => {
        if (reply === null) return;
        hostCall("codemode_reply", { run, batch, reply }).catch(reject);
      };
      void (async () => {
        const { run } = await hostCall<{ run: number }>("codemode_execute", { request });
        for (;;) {
          const next = await hostCall<Next>("codemode_next", { run });
          if ("end" in next) return;
          const { batch, messages } = next;
          exchange(messages).then(
            reply => answer(run, batch, reply),
            () => answer(run, batch, { type: "stop" }),
          );
        }
      })().then(resolve, reject);
    });
  },
};

/** A sandbox whose executions run on {@link pidroidRemote}, with the full VM heap. */
export function createSandbox(): RemoteCodemodeSandbox {
  return new RemoteCodemodeSandbox({ remote: () => pidroidRemote, memoryLimitBytes: CODEMODE_HEAP_BYTES });
}
