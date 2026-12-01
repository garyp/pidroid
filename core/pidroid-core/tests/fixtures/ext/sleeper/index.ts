// A durable task kind of its own, `sleeper.nap`, which sleeps until `input.until` (a stored sleep, upstream README
// "Sleeping and Waking Up"), and a tool `nap` that starts one in the background and returns at once. Turned off, the
// extension leaves the nap without a definition (plan 2a P21).
import { defineExtension, defineTask, defineTool } from "@earendil-works/pi-durable";
import { num, obj } from "@earendil-works/pi-schema";

export const Nap = defineTask<{ until: number }, { phase: "nap" } | { phase: "wake" }, null>({
  name: "sleeper.nap",
  version: 1,
  initial: () => ({ phase: "nap" }),
  phases: {
    nap: (task, runtime, context) => runtime.sleepUntil(task.input.until, { phase: "wake" }, context),
    wake: async (_task, runtime, context) => {
      await runtime.commit(() => ({ status: "terminal", outcome: { status: "completed", result: null } }), context);
    },
  },
  abort: (_task, runtime, context) =>
    runtime.commit(() => ({ status: "terminal", outcome: { status: "aborted" } }), context),
});

const nap = defineTool({
  name: "nap",
  description: "Nap in the background for `ms` milliseconds; returns at once.",
  parameters: obj({ ms: num({ description: "How long to nap, in milliseconds" }) }),
  execute: async (args, api, context) => {
    const until = api.now() + args.ms;
    const id = await api.createTask(Nap, { until }, { ownership: { kind: "conversation" }, background: true, key: "nap" }, context);
    return { output: [{ type: "text", text: `napping as task ${id}` }] };
  },
});

export const Sleeper = defineExtension({ name: "sleeper", tools: [nap], tasks: [Nap] });
