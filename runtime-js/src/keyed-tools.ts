// Tools offered only while a provider's key is stored. A built-in names the extension holding such tools and the
// provider whose key they need (`offerKeyedTools`); `syncKeyedTools` installs the extension while the key is stored and
// uninstalls it otherwise, as the MCP servers' extensions come and go while the runtime runs
// (`installRuntimeExtension`; upstream: `Registry.install` replaces an installed extension in place and `uninstall`
// removes it, pi-durable `dist/harness/types.d.ts`, `Registry`). A conversation's next request sees the change. The
// tools' calls are gated and stamped as a built-in's are (`stampTool`).
import type { Extension } from "@earendil-works/pi-durable";
import { stampTool, toolOwners } from "./builtins/install.ts";
import { installRuntimeExtension, uninstallRuntimeExtension } from "./extensions.ts";

type Keyed = {
  /** The provider whose stored key switches the tools on. */
  provider: string;
  /** The built-in the tools belong to (their stamp, and so the UI's view of their results). */
  ext: string;
  ver: string;
  /** The extension holding the tools; its own name, distinct from every other extension's. */
  extension: Extension;
  /** Whether it is installed now. */
  on: boolean;
};

const offered: Keyed[] = [];

/** Offers `extension`, whose tools belong to built-in `ext` at `ver`, for installing while `provider`'s key is stored. */
export function offerKeyedTools(provider: string, ext: string, ver: string, extension: Extension): void {
  offered.push({ provider, ext, ver, extension, on: false });
}

/** Forgets what was offered: a new runtime boots with none installed. */
export function resetKeyedTools(): void {
  offered.length = 0;
}

/** Installs each offered extension whose provider has a key (`hasKey`), and uninstalls the others. */
export function syncKeyedTools(hasKey: (provider: string) => boolean): void {
  for (const k of offered) {
    const want = hasKey(k.provider);
    if (want === k.on) continue;
    if (want) {
      for (const t of k.extension.tools ?? []) toolOwners.set(t.name, { ext: k.ext, ver: k.ver });
      installRuntimeExtension({ ...k.extension, tools: k.extension.tools?.map(t => stampTool(t, k.ext, k.ver)) });
    } else {
      uninstallRuntimeExtension(k.extension.name);
    }
    k.on = want;
  }
}
