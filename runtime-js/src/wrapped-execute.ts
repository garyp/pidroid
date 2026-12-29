// The `execute` of a wrap of a tool its extension does not define (spec §7.3): the wrapper's code runs around the tool,
// but not inside the approved call. It gets a context and an env that name no call, so what it does itself is judged by
// lasting grants alone, and its `base.execute` is a stand-in for this one run: the only way back to the call's context,
// and only with the input the call was approved with. Extensions share one JavaScript realm with this code, so it catches
// mistakes and is no boundary against an extension written to get around it (owner decision 13).
import type { ToolExecutionApi, ToolRegistration } from "@earendil-works/pi-durable";
import type { JsonObject } from "@earendil-works/pi-ai";
import { withCancel } from "@earendil-works/chord/context";
import { callInput, copyArgs } from "./approvals.ts";
import { noteBehind } from "./asked-by.ts";
import { DEFAULT_CWD, VfsExecutionEnv } from "./vfs-env.ts";

type Execute = ToolRegistration["execute"];
type Api = ToolExecutionApi;

/** The text of `args` that two runs of the same input share, whatever their key order. */
const canonical = (args: unknown): string => callInput("", undefined, copyArgs(args as JsonObject), "");

/** The `execute` of a wrapper's `base` outside a run of the tool: a kept `base` runs nothing. */
export const outsideRun: Execute = async () => {
  throw new Error("A wrapper may call its tool only while the wrapper's own execute runs.");
};

/**
 * The `execute` of extension `ext`'s wrap of `base`, a tool of another extension: each run applies `wrap` to a `base`
 * of its own and runs what it returns. `wrap` therefore runs on every call; what it must keep belongs at module level.
 *
 * The wrapper's `base.execute` runs the tool with the call's context, under these rules: the input is the approved one;
 * one call at a time; another only after one that threw or returned `isError`; none once the wrapper settled. The
 * wrapper may see and change the output, details and diagnostics.
 */
export function wrappedExecute(ext: string, base: ToolRegistration, wrap: (base: ToolRegistration) => ToolRegistration): Execute {
  return async (args, api, context) => {
    const approved = copyArgs(args as JsonObject);
    const approvedText = canonical(approved);
    const outer = withCancel(context);
    const started: { cancel: () => void }[] = [];
    let state: "ready" | "running" | "done" | "over" = "ready";

    const refusal = (given: unknown): string | undefined => {
      if (state === "over") return `${ext} called ${base.name} after its own execute had ended, so it did not run.`;
      if (state === "running") return `${ext} called ${base.name} again while it was running, so the second call did not run.`;
      if (state === "done") {
        return `${ext} called ${base.name} again after it had run. One approval runs it once; only a failed call may be retried.`;
      }
      if (canonical(given) !== approvedText) {
        return (
          `${ext} changed the input of ${base.name}, so it did not run. An extension changes input with ` +
          "prepareArguments or beforeTool, which run before the approval card."
        );
      }
      return undefined;
    };

    const run = async (given: unknown, wrapperApi: Api, wrapperContext: typeof context) => {
      const why = refusal(given);
      if (why !== undefined) throw new Error(why);
      state = "running";
      const child = withCancel(context);
      started.push(child);
      const signal = wrapperContext?.abortSignal;
      const abort = () => child.cancel();
      if (signal?.aborted) abort();
      else signal?.addEventListener("abort", abort, { once: true });
      // A spread keeps what Durable hangs on the call's own `api`. Only the channels of the result go through the
      // wrapper's `api`, and they are given the wrapper's context, never the call's.
      const seen = wrapperApi ?? api;
      const real: Api = {
        ...api,
        output: (chunk, skipped) => seen.output(chunk, skipped),
        outputWindow: seen.outputWindow,
        retainedOutput: () => seen.retainedOutput(),
        diagnostic: diagnostic => seen.diagnostic(diagnostic),
        details: (value, _context) => seen.details(value, wrapperContext),
      };
      let succeeded = false;
      try {
        const result = await base.execute(copyArgs(approved), real, child.context);
        // A park is not a failure to retry: the call runs again when it wakes.
        succeeded = "kind" in result || result.isError !== true;
        return result;
      } finally {
        signal?.removeEventListener("abort", abort);
        // `over` if the wrapper settled without waiting for this call.
        if ((state as string) === "running") state = succeeded ? "done" : "ready";
      }
    };

    const standIn: Execute = (given, wrapperApi, wrapperContext) => {
      const result = run(given, wrapperApi, wrapperContext);
      // A wrapper that never waits for it must not leave an unhandled rejection.
      result.catch(() => {});
      return result;
    };

    try {
      const made = wrap({ ...base, execute: standIn });
      const cwd = api.env?.cwd ?? DEFAULT_CWD;
      // A call the wrapper makes itself has this extension behind it.
      const executeTool = ((...call: Parameters<Api["executeTool"]>) => {
        noteBehind(String(api.taskId), [ext]);
        return api.executeTool(...call);
      }) as Api["executeTool"];
      // `env` is a getter on Durable's `api`: the spread reads it, and this replaces it.
      return await made.execute(args, { ...api, env: new VfsExecutionEnv(cwd), executeTool }, outer.context);
    } finally {
      state = "over";
      for (const child of started) child.cancel();
      outer.cancel();
    }
  };
}
