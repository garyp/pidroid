/**
 * session-share — /share slash command.
 *
 * Opens the Android native share sheet for the current session JSONL.
 * No endpoint configuration required — the system chooser lets the user
 * pick Gmail, Drive, Telegram, Copy, etc.
 *
 * Flow:
 *   1. Get session file path from ctx.sessionManager.getSessionFile().
 *   2. Read the JSONL via pi.exec("cat", [path]).
 *   3. Call the `share_text` Tauri command with the JSONL content.
 *   4. Notify "Sharing session…" (the share sheet is the success signal).
 *   5. On any error: ctx.ui.notify(error, "error").
 *
 * The extension calls Tauri directly via `invoke("share_text", { text })`
 * because worker-tauri-proxy.ts installs a worker-side `__TAURI_INTERNALS__`
 * that proxies every invoke() call to the main thread (see AGENTS.md gotcha:
 * "Workers don't get __TAURI_INTERNALS__ on Android"). No Pi RPC layer needed.
 *
 * On non-Android platforms `share_text` returns an error; the extension
 * surfaces it via ctx.ui.notify so desktop users get a clear message.
 *
 * API contract (verified against dist/core/extensions/types.d.ts):
 *   - pi.registerCommand(name, { description?, handler(args, ctx) })
 *   - pi.exec(command, args, opts?) → Promise<{ stdout, stderr, code, killed }>
 *   - ctx.ui.notify(message, type?) → void
 *   - ctx.sessionManager.getSessionFile() → string | undefined
 */
import type { ExtensionAPI, ExtensionCommandContext } from "@earendil-works/pi-coding-agent";
import { invoke } from "@tauri-apps/api/core";

export function sessionShareFactory(pi: ExtensionAPI): void {
  pi.registerCommand("/share", {
    description: "Share the current session via the native share sheet",
    handler: async (_args: string, ctx: ExtensionCommandContext) => {
      const sessionFile = ctx.sessionManager.getSessionFile();
      if (!sessionFile) {
        ctx.ui.notify("No active session file — start a session before sharing.", "error");
        return;
      }

      ctx.ui.notify("Sharing session…", "info");

      // Read session content
      const catResult = await pi.exec("cat", [sessionFile]);
      if (catResult.code !== 0) {
        ctx.ui.notify(
          `Failed to read session file: ${catResult.stderr || `exit code ${catResult.code}`}`,
          "error",
        );
        return;
      }

      // Invoke the native share sheet via Tauri (proxied through worker-tauri-proxy.ts)
      try {
        await invoke("share_text", { text: catResult.stdout });
      } catch (err) {
        ctx.ui.notify(
          `Share failed: ${err instanceof Error ? err.message : String(err)}`,
          "error",
        );
      }
    },
  });
}

export default sessionShareFactory;
