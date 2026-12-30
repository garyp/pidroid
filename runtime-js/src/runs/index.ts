// Extension runs: PiDroid's runner for one extension handler (an `onAction` tap or a command) and its dialogs, as a
// Durable task. This is the unit's whole public surface; the rest of the runtime imports only from here.
//
//   - lifecycle.ts: the task, its gate and lease, notices, and starting and answering a run;
//   - dialogs.ts: `ctx.ui.custom` and the `select`, `confirm` and `input` built on it;
//   - conversation.ts: `ctx.sendUserMessage` and the run's row in the chat;
//   - exchange.ts: the entry that tells a tool's question and the user's answer;
//   - request.ts: the run request and the handler it names.
//
// The runtime installs `RunExtension`, the Durable extension that registers the task kind, with the registry
// directly: the runner is not an extension an owner can turn off.
export { EXT_RUN_TASK, RunExtension, answerRun, failEndedRun, runsWaitingOnCards, startRun } from "./lifecycle.ts";
export type { UiAnswer } from "./lifecycle.ts";
export { EXT_RUN_END_KIND, EXT_RUN_ENTRY_KIND } from "./conversation.ts";
export type { RunEnd } from "./conversation.ts";
export { EXCHANGE_KIND, answerText, exchangeOf } from "./exchange.ts";
export type { Exchange } from "./exchange.ts";
export { runRequest } from "./request.ts";
export type { ActionRequest, CommandRequest, RunRequest } from "./request.ts";
