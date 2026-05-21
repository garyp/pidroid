/**
 * mobile-defaults — sensible defaults for mobile use.
 *
 * On session_start, applies mobile-friendly configuration. Currently a stub
 * because the upstream ExtensionAPI does not expose setAutoCompaction or an
 * equivalent method for enabling auto-compaction from an extension. The session-
 * level setAutoCompactionEnabled() lives on AgentSession directly and is not
 * surfaced through the pi extension context.
 *
 * TODO: When @earendil-works/pi-coding-agent exposes auto-compaction control
 * via ExtensionAPI (e.g. pi.setAutoCompaction(true) or ctx.setAutoCompaction(true)),
 * replace the stub handler below with the real call.
 *
 * No UI surface. All actions are silent.
 */
import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";

export function mobileDefaultsFactory(pi: ExtensionAPI): void {
  pi.on("session_start", (_event, _ctx) => {
    // TODO: enable auto-compaction when ExtensionAPI exposes it.
    // pi-coding-agent's setAutoCompactionEnabled lives on AgentSession, not ExtensionAPI.
    // Tracked: upstream API gap for auto-compaction in extension context.
    console.log("[mobile-defaults] session_start (auto-compaction stub — upstream API gap)");
  });
}

export default mobileDefaultsFactory;
