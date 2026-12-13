// The `source-edit` built-in (Phase 7 Task 11): the agent's two tools for editing PiDroid's own JavaScript. `edit_source`
// copies a file of the current source (the base the APK carries, with the active generation's overlay applied) into the
// drafts directory; `propose_source_change` asks Rust to snapshot the drafts. Rust (host calls `source_edit` and
// `source_propose`, core/pidroid-core/src/jsbuild/proposal.rs) reads the source, checks every path and cap and pins the
// snapshot: the build, the approval card and the install all use that snapshot, never the drafts as they are then.
// Nothing here changes the running app: only the user's approval, through Rust's trusted UI, does.
//
// Upstream: pi-durable `defineTool` (README "Tools"), `replay: "unsafe"` as `extension-install`'s tools: a call cut off by
// a restart ends `interrupted` instead of copying or proposing twice.
import { defineExtension, defineTool } from "@earendil-works/pi-durable";
import type { Context } from "@earendil-works/chord/context";
import { bool, obj, opt, str } from "@earendil-works/pi-schema";
import { callOf, declareCapabilities, fsRequest } from "../../approvals.ts";
import { hostCall } from "../../host.ts";

/** Where the agent drafts its source edits: a draft of `src/agent.ts` is `<DRAFTS>/src/agent.ts`. */
export const DRAFTS = "/workspace/src-drafts";

// Rust writes the draft under the call's lease (`write /fs/workspace/…`, a default allow: the agent's own scratch) and
// reads the drafts the same way.
declareCapabilities("edit_source", () => fsRequest("write", DRAFTS));
declareCapabilities("propose_source_change", () => fsRequest("read", DRAFTS));

function failure(text: string) {
  return { output: [{ type: "text" as const, text }], isError: true };
}

const editTool = defineTool({
  name: "edit_source",
  description:
    "Copy a file of PiDroid's own source into your drafts so you can change it. `path` is the file's path in the source " +
    "tree, for example `src/agent.ts` or `src/builtins/fs-search/index.ts`; it must be under `src/` (all of " +
    "`runtime-js/src` is editable, `node_modules` and the build configuration are not). The source is TypeScript: edit " +
    `the copy at ${DRAFTS}/<path> with the file tools. A path the source does not have gets an empty draft, which is how ` +
    "you add a file. A built-in's `package.json` is editable, but its `name` must equal its directory. To delete a file, " +
    "create an empty file named `<path>.deleted` in the drafts (and have no draft of the file itself). Edits are made " +
    "against the current source, which includes the changes the user already approved. Refused when the draft already " +
    "exists, unless replace is true (which starts over from the current source). After a PiDroid update, the user's " +
    "edits that no longer fit the new code are parked in /workspace/src-parked/<build>/ (one folder per update, same paths; PARKED.md says why; a " +
    "`<path>.deleted` file is a deletion): to re-apply one, call edit_source for the same path, make the change again " +
    "on the current file using the parked copy, and propose it as usual. Nothing changes until you call " +
    "propose_source_change and the user approves.",
  parameters: obj({
    path: str({ description: "The file's path in the source tree, under src/ (for example src/agent.ts)." }),
    replace: opt(bool({ description: "Overwrite the draft if it already exists." })),
  }),
  replay: "unsafe",
  execute: async (args, _api, context: Context) => {
    const call = callOf(context);
    let copied: { draft: string; base_hash: string; from: "base" | "overlay" | "new" };
    try {
      copied = await hostCall("source_edit", {
        ext: "source-edit",
        ...(call === undefined ? {} : { call }),
        path: args.path,
        replace: args.replace === true,
      });
    } catch (e) {
      return failure(e instanceof Error ? e.message : String(e));
    }
    const what =
      copied.from === "new"
        ? "an empty draft for a new file"
        : copied.from === "overlay"
          ? "a copy of the file as the user's approved changes left it"
          : "a copy of the file";
    return {
      output: [{ type: "text", text: `Created ${copied.draft}: ${what}. Edit it, then call propose_source_change.` }],
      details: copied,
    };
  },
});

const proposeTool = defineTool({
  name: "propose_source_change",
  description:
    `Propose the changes you drafted under ${DRAFTS} to PiDroid's own source. PiDroid takes a snapshot of the drafts now ` +
    "(drafts that equal the current source are ignored; an empty `<path>.deleted` file marks a deletion), and the user " +
    "reviews the change before anything is installed; later edits to the drafts are not part of this proposal, so " +
    "propose again after changing them. The changes must be TypeScript that builds, and a built-in's `package.json` " +
    "`name` must equal its directory; a change that does not build is refused with the error.",
  parameters: obj({
    description: str({ description: "What the change does and why, in a sentence or two (at most 300 characters)." }),
  }),
  replay: "unsafe",
  execute: async (args, _api, context: Context) => {
    const call = callOf(context);
    let proposed: { digest: string; files: number; bytes: number; changes: { path: string; change: string }[] };
    try {
      proposed = await hostCall("source_propose", {
        ext: "source-edit",
        ...(call === undefined ? {} : { call }),
        description: args.description,
      });
    } catch (e) {
      return failure(e instanceof Error ? e.message : String(e));
    }
    const list = proposed.changes.map(c => `${c.change} ${c.path}`).join(", ");
    return {
      output: [
        {
          type: "text",
          text:
            `Snapshotted ${proposed.files} changed file${proposed.files === 1 ? "" : "s"} (${list}), digest ${proposed.digest}. ` +
            "The user reviews it before anything is installed; later edits to the drafts are not part of this proposal.",
        },
      ],
    };
  },
});

export const SourceEdit = defineExtension({ name: "source-edit", tools: [editTool, proposeTool] });
