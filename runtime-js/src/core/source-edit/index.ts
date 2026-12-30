// The `source-edit` core module: the agent's tool for changing PiDroid's own JavaScript. PiDroid's source is an ordinary git
// working copy at `/files/repos/pidroid`; the agent edits it with the file tools and commits with the `git` tool, and
// `propose_source_change` asks Rust to read a commit. Rust (host call `source_propose`,
// core/pidroid-core/src/jsbuild/proposal.rs) resolves the commit, checks that it is based on the version installed,
// takes the commit's `runtime-js/src` against that version's, checks every path and cap and pins the result: the build,
// the approval card and the install all use that commit, never the working copy as it is then. Nothing here changes the
// running app: only the user's approval, through Rust's trusted UI, does.
//
// Upstream: pi-durable `defineTool` (README "Tools"), `replay: "unsafe"` as `extension-install`'s tools: a call cut off by
// a restart ends `interrupted` instead of proposing twice.
import { defineExtension, defineTool, section } from "@earendil-works/pi-durable";
import type { ExecutionEnv } from "@earendil-works/pi-durable/env";
import type { Context } from "@earendil-works/chord/context";
import { obj, opt, str } from "@earendil-works/pi-schema";
import git from "isomorphic-git";
import { callOf, declareCapabilities, fsRequest } from "../../approvals.ts";
import { hostCall } from "../../host.ts";
import { envFs } from "../../iso-fs.ts";

/** PiDroid's source repository, where the agent edits and commits. */
export const REPOSITORY = "/files/repos/pidroid";

// Rust reads the repository under the call's lease (`read /fs/files/repos/pidroid`, a default allow).
declareCapabilities("propose_source_change", () => fsRequest("read", REPOSITORY));

/** Says which commit of PiDroid's source the installed app was built from. */
const SOURCE_INFO = "/resources/pidroid-source.json";

/** Whether `HEAD` lacks the installed version's source, by `HEAD` and that version's commit: the walk that answers it
 * reads the shipped pack, so it runs once for each pair rather than on every request. */
const lacking = new Map<string, boolean>();

async function lacks(fs: ReturnType<typeof envFs>, head: string, base: string): Promise<boolean> {
  if (head === base) return false;
  const key = `${head} ${base}`;
  const known = lacking.get(key);
  if (known !== undefined) return known;
  let found: boolean;
  try {
    found = await git.isDescendent({ fs, dir: REPOSITORY, oid: head, ancestor: base, depth: 1000 });
  } catch {
    // A walk that fails (a history cut short, an object missing) did not find the installed version's commit. It may
    // fail only for now, so it is not remembered.
    return true;
  }
  lacking.set(key, !found);
  return !found;
}

/** A note when PiDroid's source folder is older than the installed app; otherwise no section. */
async function render(input: { env?: ExecutionEnv | undefined }, context: Context): Promise<string | undefined> {
  const env = input.env;
  if (env === undefined) return undefined;
  try {
    const info = await env.readTextFile(SOURCE_INFO, context);
    if (!info.ok) return undefined;
    const base: unknown = JSON.parse(info.value).base;
    if (typeof base !== "string" || !/^[0-9a-f]{40}$/.test(base)) return undefined;
    const fs = envFs(env, context);
    const head = await git.resolveRef({ fs, dir: REPOSITORY, ref: "HEAD" });
    if (!(await lacks(fs, head, base))) return undefined;
    return (
      `The PiDroid source in ${REPOSITORY} is older than the installed app, so files there may be outdated. ` +
      `To only read the current code, read it from the tag pidroid-base-${base.slice(0, 12)} without touching the folder. ` +
      "Ask the user before changing the folder unless they asked you to. " +
      'Before either, read "After a PiDroid update" in /resources/docs/own-code.md.'
    );
  } catch {
    return undefined;
  }
}

/** A change of the user's that installing the proposed commit would remove, as Rust reports it. */
type LeftOut = { description: string; waiting: boolean; commit?: string };

/** What the agent reads about `left`, so that it can propose again on top of that change. */
function leftOutNote(left: LeftOut): string {
  const state = left.waiting ? "is waiting to be checked after a PiDroid update, so it is not running" : "is installed";
  const keep =
    left.commit === undefined
      ? "Its commit is not in the repository, so tell the user; they can reject the card."
      : `Its commit is ${left.commit}. Unless the user wants it removed, ` +
        (left.waiting
          ? 'bring its commits and yours onto the newest pidroid-base tag as "After a PiDroid update" in ' +
            "/resources/docs/own-code.md says (it asks the user first), and propose again, which replaces this card. " +
            "If this warning is still there after that, do not repeat the steps: tell the user what you carried over."
          : "start a branch from that commit, cherryPick your commits onto it and propose again, which replaces this card.");
  return (
    ` Warning: this proposal does not include an earlier change, ${JSON.stringify(left.description)}, which ${state}. ` +
    `Installing it would remove that change, and the card tells the user so. ${keep}`
  );
}

function failure(text: string) {
  return { output: [{ type: "text" as const, text }], isError: true };
}

const proposeTool = defineTool({
  name: "propose_source_change",
  description:
    `PiDroid's own source is a git repository at ${REPOSITORY}. Before changing the code, read "What a change comes with" ` +
    "in /resources/docs/own-code.md. Edit the TypeScript under `runtime-js/src` there with the " +
    "file tools (a built-in's `package.json` `name` must equal its directory) and commit with the `git` tool, then call this " +
    "tool: it takes the commit's `runtime-js/src` as the change, and the user reviews it before anything is installed. `ref` " +
    "names the commit: a branch, a tag, `HEAD` or a 40-digit commit id (default `HEAD`); later commits are not part of this " +
    "proposal. The commit must be based on the version of PiDroid installed (after an update, move your commits onto the " +
    "newest `pidroid-base-*` tag; the `pidroid_source` note says when the folder is behind); a change that does not build " +
    "is refused with the error. To share a change, read \"Send the changes " +
    "to git\" in /resources/docs/own-code.md.",
  parameters: obj({
    description: str({ description: "What the change does and why, in a sentence or two (at most 300 characters)." }),
    ref: opt(str({ description: "The branch, tag or commit to propose. Defaults to HEAD." })),
  }),
  replay: "unsafe",
  execute: async (args, api, context: Context) => {
    const call = callOf(context);
    let proposed: {
      digest: string;
      commit: string;
      files: number;
      bytes: number;
      changes: { path: string; change: string }[];
      outside_src: number;
      leaves_out?: LeftOut;
    };
    try {
      proposed = await hostCall("source_propose", {
        ext: "source-edit",
        ...(call === undefined ? {} : { call }),
        toolCallId: api.callId,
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
    const left = proposed.leaves_out === undefined ? "" : leftOutNote(proposed.leaves_out);
    return {
      output: [
        {
          type: "text",
          text:
            `Proposed commit ${proposed.commit.slice(0, 12)}: ${proposed.files} changed file${proposed.files === 1 ? "" : "s"} (${list}), digest ${proposed.digest}. ` +
            `The user reviews it before anything is installed; later commits are not part of this proposal.${outside}${left}`,
        },
      ],
    };
  },
});

export const SourceEdit = defineExtension({
  name: "source-edit",
  tools: [proposeTool],
  sections: [section("pidroid_source", render)],
});
