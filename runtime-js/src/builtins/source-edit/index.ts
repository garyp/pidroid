// The `source-edit` built-in: the agent's tool for changing PiDroid's own JavaScript. PiDroid's source is an ordinary git
// working copy at `/files/repos/pidroid`; the agent edits it with the file tools and commits with the `git` tool, and
// `propose_source_change` asks Rust to read a commit. Rust (host call `source_propose`,
// core/pidroid-core/src/jsbuild/proposal.rs) resolves the commit, checks that it is based on the version installed,
// takes the commit's `runtime-js/src` against that version's, checks every path and cap and pins the result: the build,
// the approval card and the install all use that commit, never the working copy as it is then. Nothing here changes the
// running app: only the user's approval, through Rust's trusted UI, does.
//
// Upstream: pi-durable `defineTool` (README "Tools"), `replay: "unsafe"` as `extension-install`'s tools: a call cut off by
// a restart ends `interrupted` instead of proposing twice.
import { defineExtension, defineTool } from "@earendil-works/pi-durable";
import type { Context } from "@earendil-works/chord/context";
import { obj, opt, str } from "@earendil-works/pi-schema";
import { callOf, declareCapabilities, fsRequest } from "../../approvals.ts";
import { hostCall } from "../../host.ts";

/** PiDroid's source repository, where the agent edits and commits. */
export const REPOSITORY = "/files/repos/pidroid";

// Rust reads the repository under the call's lease (`read /fs/files/repos/pidroid`, a default allow).
declareCapabilities("propose_source_change", () => fsRequest("read", REPOSITORY));

function failure(text: string) {
  return { output: [{ type: "text" as const, text }], isError: true };
}

const proposeTool = defineTool({
  name: "propose_source_change",
  description:
    `PiDroid's own source is a git repository at ${REPOSITORY}. Edit the TypeScript under \`runtime-js/src\` there with the ` +
    "file tools (a built-in's `package.json` `name` must equal its directory) and commit with the `git` tool, then call this " +
    "tool: it takes the commit's `runtime-js/src` as the change, and the user reviews it before anything is installed. `ref` " +
    "names the commit: a branch, a tag, `HEAD` or a 40-digit commit id (default `HEAD`); later commits are not part of this " +
    "proposal. The commit must be based on the version of PiDroid installed (after an update, rebase onto the newest " +
    "`pidroid-base-*` tag); a change that does not build is refused with the error. To share a change, push a branch with the " +
    "`git` tool's `push` and `args.pullRequest`; when the remote lacks the base commit, fetch `origin/main` and cherry-pick " +
    "your commits onto it first.",
  parameters: obj({
    description: str({ description: "What the change does and why, in a sentence or two (at most 300 characters)." }),
    ref: opt(str({ description: "The branch, tag or commit to propose. Defaults to HEAD." })),
  }),
  replay: "unsafe",
  execute: async (args, _api, context: Context) => {
    const call = callOf(context);
    let proposed: {
      digest: string;
      commit: string;
      files: number;
      bytes: number;
      changes: { path: string; change: string }[];
      outside_src: number;
    };
    try {
      proposed = await hostCall("source_propose", {
        ext: "source-edit",
        ...(call === undefined ? {} : { call }),
        description: args.description,
        ...(args.ref === undefined ? {} : { ref: args.ref }),
      });
    } catch (e) {
      return failure(e instanceof Error ? e.message : String(e));
    }
    const list = proposed.changes.map(c => `${c.change} ${c.path}`).join(", ");
    const outside =
      proposed.outside_src > 0
        ? ` The commit also changes ${proposed.outside_src} file${proposed.outside_src === 1 ? "" : "s"} outside runtime-js/src; they are not installed.`
        : "";
    return {
      output: [
        {
          type: "text",
          text:
            `Proposed commit ${proposed.commit.slice(0, 12)}: ${proposed.files} changed file${proposed.files === 1 ? "" : "s"} (${list}), digest ${proposed.digest}. ` +
            `The user reviews it before anything is installed; later commits are not part of this proposal.${outside}`,
        },
      ],
    };
  },
});

export const SourceEdit = defineExtension({ name: "source-edit", tools: [proposeTool] });
