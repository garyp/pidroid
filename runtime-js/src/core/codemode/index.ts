// The `codemode` core module (plan 2c Task 3): upstream's code mode, unchanged. pi-durable 1.12.0's
// `createCodemodeExtension` (`dist/codemode/codemode.js` L78–89, README "Code Mode") brings the `codemode` tool, its
// journal and replay, and the `codemode` prompt section; scripts run on PiDroid's native remote (`createSandbox`,
// `../../codemode-remote.ts`), each in its own killable process.
//
// `models: true` (upstream's default, `codemode.d.ts` L162–163; Task 5m, owner 2026-12-02): scripts get upstream's `models.*`
// (`dist/codemode/models.js`). The catalog globals answer from `api.models`, the Harness's pi-ai `Models` read at each
// access (`catalogCall`, models.js L68–84), so it lists exactly the providers `harness-adapter.ts` registers with
// `setProvider` and nothing here names one: a provider added there shows up in scripts with no change here.
// `models.classify()` and `models.generateImages()` run as nested calls of upstream's internal tools
// `pi.codemode.models.*` (models.js L198–231, `codemode.js` L648–668), stamped and gated like every tool of this extension
// (`installBuiltin`): the `approvals` gate, the provider's auth (a placeholder that Rust egress swaps for the key) and the
// call's own signal, as any model request. Upstream hides them from the model and from scripts' `tools`
// (`callers: ["tools"]`; `hidden`, codemode.js L197–200).
//
// Durable's extension has no guideline, so the one pi-coding-agent 1.12.0 gives the model for this tool
// (`dist/extensions/codemode/tool.js` L43–48, `codemodeToolSystemPromptContribution.guidelines`) is added verbatim as
// the section `codemode_guideline`, with a note on time zones after it. PiDroid installs the tool by default, as every PiDroid model is a cloud model (plan
// 2c "Scope decisions"); pi-coding-agent registers it inactive until `defaultTools` names it (`docs/settings.md` L49).
// Other tools stay offered to the model next to it, as with upstream's default `codemode.mode` `on` (L46).
//
// The `codemode` tool declares `untrustedContent` (B45): a script's output carries what its nested calls returned (web
// pages, MCP answers), which reach the script unframed, so the script's result reaches the model framed once.
//
// PiDroid's own machinery ("core-only by design", plan 2c Audit): it reaches Rust only through the `codemode_*` host
// calls of the remote. Rust decides every limit, and each nested call goes through the same gate as any call.
import { section } from "@earendil-works/pi-durable";
import type { Extension } from "@earendil-works/pi-durable";
import { CODEMODE_TOOL_NAME, createCodemodeExtension } from "@earendil-works/pi-durable/codemode";
import { declareToolTraits } from "../../approvals.ts";
import { createSandbox } from "../../codemode-remote.ts";
import { recordCodemodeRenders } from "../a2ui/index.ts";

/** pi-coding-agent 1.12.0 `tool.js` L46, verbatim. */
export const CODEMODE_GUIDELINE =
  "Use codemode to batch independent tool calls (Promise.allSettled), chain them, or filter large output, instead of many separate calls.";

/** A script's VM is upstream's deterministic one, in UTC and without `Intl`, so the model has to hand it local time. */
const CODEMODE_TIME_NOTE =
  "Codemode scripts run in UTC, whatever the phone's time zone, and have no `Intl`. When a script needs a local date or time, take the phone's zone and today's date from this prompt and write them into the script, with the offset (2027-01-04T21:00:00+01:00).";

const sandbox = createSandbox();
const upstream = createCodemodeExtension({ sandbox, models: true });

declareToolTraits(CODEMODE_TOOL_NAME, { untrustedContent: true });

/**
 * The `codemode` tool with `recordCodemodeRenders` around it: a script's `tools.render_ui` is a nested call, whose
 * result never enters the transcript, so the script's own result carries what it drew (`details.renders`) for the feed.
 */
const tools = (upstream.tools ?? []).map(tool =>
  tool.name === CODEMODE_TOOL_NAME
    ? { ...tool, execute: (args: never, api: never, context: never) => recordCodemodeRenders(api, context, a => tool.execute(args, a, context)) }
    : tool,
);

export const Codemode: Extension = {
  ...upstream,
  tools,
  sections: [...(upstream.sections ?? []), section("codemode_guideline", () => `${CODEMODE_GUIDELINE}\n${CODEMODE_TIME_NOTE}`)],
};

/**
 * Closes the sandbox: running scripts are aborted (Durable stores no outcome for them and replays them in the next
 * runtime, README "Code Mode") and their children killed. Called before the Harness closes.
 */
export async function closeCodemode(): Promise<void> {
  await sandbox.close();
}
