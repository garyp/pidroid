// The `extension-install` built-in (plan 2a Task 8, spec §7.10): `propose_extension` asks the user to install the
// extension the agent drafted in `/workspace/ext-drafts/<name>`. Rust (host call `ext_propose`,
// core/pidroid-core/src/ext/proposal.rs) snapshots the draft, checks it, builds the install card and stages both; the
// user reviews the card in the Inbox. Nothing here installs: only the user's answer, through Rust's trusted UI, does,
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
import { obj, str } from "@earendil-works/pi-schema";
import { validatePayload } from "@a2ui/agent";
import { callOf, declareCapabilities, fsRequest } from "../../approvals.ts";
import { hostCall } from "../../host.ts";
import { runtimeCatalog } from "../a2ui/compile.ts";

/** Where the agent drafts extension `<name>`. */
export const DRAFTS = "/workspace/ext-drafts";
/** Extension names (plan 2a "Extension rules"). */
const NAME = /^[a-z0-9-]{1,64}$/;

/** The draft directory of `name`, or `undefined` for a name that is not an extension name. */
export function draftDir(name: unknown): string | undefined {
  return typeof name === "string" && NAME.test(name) ? `${DRAFTS}/${name}` : undefined;
}

// Rust reads the draft under the call's lease: `fs:/workspace:read` on its directory.
declareCapabilities("propose_extension", args => {
  const dir = draftDir(args.name);
  return dir === undefined ? [] : fsRequest("read", dir);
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

const proposeTool = defineTool({
  name: "propose_extension",
  description:
    `Ask the user to install the extension you drafted in ${DRAFTS}/<name> (package.json, its entries and its test). ` +
    "PiDroid takes a snapshot of the draft now and shows the user an install card with its files, capabilities and " +
    "changes; later edits to the draft are not part of this proposal (propose again with a new version). Nothing is " +
    "installed until the user approves. PiDroid first runs its tests (`pidroid.test`) in a sandbox; if any fails, " +
    "there is no card and the result lists the failures.",
  parameters: obj({
    name: str({ description: `The extension's name: its directory under ${DRAFTS} and its package.json name.` }),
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
      proposed = await hostCall("ext_propose", { ext: "extension-install", ...(call === undefined ? {} : { call }), name: args.name });
    } catch (e) {
      return failure(e instanceof Error ? e.message : String(e));
    }
    return {
      output: [
        {
          type: "text",
          text:
            `Proposed ${args.name} ${proposed.version}. ` +
            "The user reviews it in the Inbox; it is not installed until they approve.",
        },
      ],
    };
  },
});

export const ExtensionInstall = defineExtension({ name: "extension-install", tools: [proposeTool] });
