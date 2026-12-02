// The `codemode` built-in (plan 2c Task 3): upstream's code mode, unchanged. pi-durable 1.7.0's
// `createCodemodeExtension` (`dist/codemode/codemode.js` L76–87, README "Code Mode") brings the `codemode` tool, its
// journal and replay, and the `codemode` prompt section; scripts run on PiDroid's native remote (`createSandbox`,
// `../../codemode-remote.ts`), each in its own killable process. `models: false`: scripts get no `models.*`; the only provider is
// Anthropic (plan 2c "Scope decisions").
//
// Durable's extension has no guideline, so the one pi-coding-agent 1.7.0 gives the model for this tool
// (`dist/extensions/codemode/tool.js` L41–46, `codemodeToolSystemPromptContribution.guidelines`) is added verbatim as
// the section `codemode_guideline`. PiDroid installs the tool by default, as every PiDroid model is a cloud model (plan
// 2c "Scope decisions"); pi-coding-agent registers it inactive until `defaultTools` names it (`docs/settings.md` L49).
// Other tools stay offered to the model next to it, as with upstream's default `codemode.mode` `on` (L46).
//
// PiDroid's own machinery ("core-only by design", plan 2c Audit): it reaches Rust only through the `codemode_*` host
// calls of the remote. Rust decides every limit, and each nested call goes through the same gate as any call.
import { section } from "@earendil-works/pi-durable";
import type { Extension } from "@earendil-works/pi-durable";
import { createCodemodeExtension } from "@earendil-works/pi-durable/codemode";
import { createSandbox } from "../../codemode-remote.ts";

/** pi-coding-agent 1.7.0 `tool.js` L44, verbatim. */
export const CODEMODE_GUIDELINE =
  "Use codemode to batch independent tool calls (Promise.allSettled), chain them, or filter large output, instead of many separate calls.";

const sandbox = createSandbox();
const upstream = createCodemodeExtension({ sandbox, models: false });

export const Codemode: Extension = {
  ...upstream,
  sections: [...(upstream.sections ?? []), section("codemode_guideline", () => CODEMODE_GUIDELINE)],
};

/**
 * Closes the sandbox: running scripts are aborted (Durable stores no outcome for them and replays them in the next
 * runtime, README "Code Mode") and their children killed. Called before the Harness closes.
 */
export async function closeCodemode(): Promise<void> {
  await sandbox.close();
}
