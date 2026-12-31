// The `extension-install` core module (plan 2a Task 8, spec §7.10): `propose_extension` asks the user to install the
// extension the agent drafted in `/workspace/ext-drafts/<name>`. Rust (host call `ext_propose`,
// core/pidroid-core/src/ext/proposal.rs) snapshots the draft, checks it, builds the install card and stages both; the
// user reviews the card in the conversation or the Inbox. Nothing here installs: only the user's answer, through Rust's trusted UI, does,
// and it installs the staged snapshot, never the draft as it is then.
//
// Upstream: the tool is a pi-durable `defineTool` (README "Tools"), `replay: "unsafe"` because a proposal acts outside
// the conversation (a call cut off by a restart ends `interrupted` instead of proposing twice). Installing is the
// Registry's `install`, by name, replacing in place (`dist/harness/types.d.ts` `Registry`), which Rust's hot activation
// drives through `installExtension` (src/extensions.ts). Tool views are checked as the build checks the built-ins'
// (`collectToolViews` in build-plugin.mjs: `validatePayload` from `@a2ui/agent` against the catalog, here the runtime's
// copy of it, `runtimeCatalog` in a2ui/compile.ts), so a bad view is a tool error naming its tool before anything is
// staged; Rust checks the rest of the manifest.
import { defineExtension, defineTool } from "@earendil-works/pi-durable";
import type { Context } from "@earendil-works/chord/context";
import { bool, obj, opt, str } from "@earendil-works/pi-schema";
import { validatePayload } from "@a2ui/agent";
import { callOf, declareCapabilities, fsRequest } from "../../approvals.ts";
import { hostCall, hostCallUntil } from "../../host.ts";
import { runtimeCatalog } from "../a2ui/compile.ts";

/** Where the agent drafts extension `<name>`. */
export const DRAFTS = "/workspace/ext-drafts";
/** Extension names (plan 2a "Extension rules"). */
const NAME = /^[a-z0-9-]{1,64}$/;

/** The draft directory of `name`, or `undefined` for a name that is not an extension name. */
export function draftDir(name: unknown): string | undefined {
  return typeof name === "string" && NAME.test(name) ? `${DRAFTS}/${name}` : undefined;
}

// Rust reads the draft under the call's lease: `read /fs/workspace/…` on its directory.
declareCapabilities("propose_extension", args => {
  const dir = draftDir(args.name);
  return dir === undefined ? [] : fsRequest("read", dir);
});

// `edit_extension` writes the draft under the call's lease: `write /fs/workspace/…` on its directory (a default allow, so
// no card: it writes only into the agent's own scratch, with bytes from an extension the user installed). The installed
// files are read by Rust from the store, the trusted copy, so the read side needs no request of its own.
declareCapabilities("edit_extension", args => {
  const dir = draftDir(args.name);
  return dir === undefined ? [] : fsRequest("write", dir);
});

function failure(text: string) {
  return { output: [{ type: "text" as const, text }], isError: true };
}

/**
 * The first invalid tool view in `packageJson` (`pidroid.toolViews`), as an error naming its tool; `undefined` when
 * every view with `components` is a valid surface. A `package.json` that does not parse is left to Rust.
 */
export function toolViewError(packageJson: string): string | undefined {
  let pkg: unknown;
  try {
    pkg = JSON.parse(packageJson);
  } catch {
    return undefined;
  }
  const views = (pkg as { pidroid?: { toolViews?: unknown } } | null)?.pidroid?.toolViews;
  if (views === null || typeof views !== "object" || Array.isArray(views)) return undefined;
  const catalog = runtimeCatalog().transformedCatalog;
  for (const [tool, view] of Object.entries(views)) {
    const components = (view as { components?: unknown } | null)?.components;
    if (components === undefined) continue;
    try {
      validatePayload(
        [catalog],
        [{ version: "1.0", createSurface: { surfaceId: "tool-view", catalogId: catalog.id, components } }] as never,
      );
    } catch (e) {
      return `pidroid.toolViews.${tool}: invalid view components: ${e instanceof Error ? e.message : String(e)}`;
    }
  }
  return undefined;
}

/** Whether `packageJson` lists any `dependencies`. One that does not parse is left to Rust. */
export function asksForPackages(packageJson: string): boolean {
  try {
    const { dependencies } = JSON.parse(packageJson) as { dependencies?: unknown };
    return typeof dependencies === "object" && dependencies !== null && Object.keys(dependencies).length > 0;
  } catch {
    return false;
  }
}

const proposeTool = defineTool({
  name: "propose_extension",
  description:
    `Ask the user to install the extension you drafted in ${DRAFTS}/<name> (package.json, its entries and its test). ` +
    "PiDroid takes a snapshot of the draft now and shows the user an install card with its files, capabilities and " +
    "changes; later edits to the draft are not part of this proposal (propose again with a new version). Nothing is " +
    "installed until the user approves. PiDroid first runs its tests (`pidroid.test`) in a sandbox; if any fails, " +
    "there is no card and the result lists the failures. " +
    "Packages listed in package.json `dependencies` are locked for you: write no package-lock.json. npm is only " +
    "contacted once the user allows it, and not at all for packages already on the phone. Their versions stay as they " +
    "are unless latestPackages is true, which is how to update them.",
  parameters: obj({
    name: str({ description: `The extension's name: its directory under ${DRAFTS} and its package.json name.` }),
    latestPackages: opt(
      bool({ description: "Take the newest versions the ranges allow from npm, to update packages." }),
    ),
  }),
  replay: "unsafe",
  execute: async (args, api, context: Context) => {
    const dir = draftDir(args.name);
    if (dir === undefined) return failure("name: not 1-64 characters of lowercase letters, digits and hyphens");
    if (api.env === undefined) return failure("No execution environment is configured");
    const pkg = await api.env.readTextFile(`${dir}/package.json`, context);
    if (pkg.ok) {
      const bad = toolViewError(pkg.value);
      if (bad !== undefined) return failure(bad);
    }
    const call = callOf(context);
    let proposed: { proposalId: string; version: string; digest: string };
    try {
      // A host call reports no progress of its own, and looking packages up can take a while.
      if (pkg.ok && asksForPackages(pkg.value)) await api.details({ progress: "Checking the packages" }, context);
      proposed = await hostCallUntil(
        "ext_propose",
        {
          ext: "extension-install",
          ...(call === undefined ? {} : { call }),
          toolCallId: api.callId,
          name: args.name,
          ...(args.latestPackages === true ? { latestPackages: true } : {}),
        },
        context.abortSignal,
      );
    } catch (e) {
      return failure(e instanceof Error ? e.message : String(e));
    }
    return {
      output: [
        {
          type: "text",
          text:
            `Proposed ${args.name} ${proposed.version}. ` +
            "The user reviews it in this conversation or the Inbox; it is not installed until they approve.",
        },
      ],
    };
  },
});

// `edit_extension` (plan 2d Task 7, owner answer 13): copies the active installed version of an extension back into
// its draft, byte for byte, so the agent can change it and propose it again. Rust (host call `ext_edit`,
// core/pidroid-core/src/ext/proposal.rs) refuses built-ins, unknown extensions, ones the user turned off (one PiDroid
// turned off for being written for an older PiDroid is copied, to be rewritten), files that no longer match what the user
// installed, and a draft that already has files unless `replace` is set; the copy is swapped in whole, so a
// failure leaves the old draft or nothing. `replay: "unsafe"` as `propose_extension`: a call cut off by a restart ends
// `interrupted`, and a second run would only meet the existing draft.
const editTool = defineTool({
  name: "edit_extension",
  description:
    `Copy the active installed version of an extension (or the one turned off for being written for an older ` +
    `PiDroid) into ${DRAFTS}/<name>, so you can change it: edit the draft, ` +
    "raise its version and call propose_extension; the card shows what changed. Refused when the draft already has " +
    "files, unless replace is true (which overwrites them); reuse that draft instead if it is current.",
  parameters: obj({
    name: str({ description: "The installed extension's name." }),
    replace: opt(bool({ description: `Overwrite ${DRAFTS}/<name> if it already has files.` })),
  }),
  replay: "unsafe",
  execute: async (args, _api, context: Context) => {
    const dir = draftDir(args.name);
    if (dir === undefined) return failure("name: not 1-64 characters of lowercase letters, digits and hyphens");
    const call = callOf(context);
    let copied: { draft: string; version: string };
    try {
      copied = await hostCall("ext_edit", {
        ext: "extension-install",
        ...(call === undefined ? {} : { call }),
        name: args.name,
        replace: args.replace === true,
      });
    } catch (e) {
      return failure(e instanceof Error ? e.message : String(e));
    }
    return {
      output: [
        {
          type: "text",
          text: `Copied ${args.name} ${copied.version} to ${dir}/. Edit it, raise version and call propose_extension.`,
        },
      ],
    };
  },
});

export const ExtensionInstall = defineExtension({ name: "extension-install", tools: [proposeTool, editTool] });
