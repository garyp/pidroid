/**
 * session-share — /share slash command.
 *
 * Uploads the current session JSONL to a user-configured HTTP(S) endpoint.
 *
 * Configuration:
 *   --share-endpoint <URL>   HTTPS endpoint that accepts a POST of
 *                            application/x-ndjson session data.
 *
 * Flow:
 *   1. Read --share-endpoint flag; notify warning if not set or not https:.
 *   2. Confirm with user (shows endpoint URL).
 *   3. Get session file path from ctx.sessionManager.getSessionFile().
 *   4. Read session content via pi.exec("cat", [path]).
 *   5. POST to endpoint via pi.exec("curl", [...args]).
 *   6. Notify success or error based on curl exit code.
 *
 * API contract (verified against dist/core/extensions/types.d.ts):
 *   - pi.registerCommand(name, { description?, handler(args, ctx) })
 *   - pi.registerFlag(name, { type, default, description? })
 *   - pi.getFlag(name) → boolean | string | undefined
 *   - pi.exec(command, args, opts?) → Promise<{ stdout, stderr, code, killed }>
 *   - ctx.ui.confirm(title, message) → Promise<boolean>
 *   - ctx.ui.notify(message, type?) → void
 *   - ctx.sessionManager.getSessionFile() → string | undefined
 */
import type { ExtensionAPI, ExtensionCommandContext } from "@earendil-works/pi-coding-agent";

export function sessionShareFactory(pi: ExtensionAPI): void {
  pi.registerFlag("--share-endpoint", {
    type: "string",
    default: "",
    description:
      "HTTPS URL for the /share command to POST session JSONL to. " +
      "Example: https://share.example.com/api/sessions",
  });

  pi.registerCommand("/share", {
    description: "Upload the current session JSONL to the configured share endpoint",
    handler: async (_args: string, ctx: ExtensionCommandContext) => {
      const endpoint = (pi.getFlag("share-endpoint") as string | undefined) ?? "";

      if (!endpoint) {
        // TODO: Once a shareEndpoint field is added to SettingsView, update this
        // message to say "Set one in Settings." instead of directing the user to
        // the CLI flag (--share-endpoint is a terminal-only affordance that feels
        // awkward in a mobile UI). Tracked in UX doc follow-ups.
        ctx.ui.notify(
          "No share endpoint set. Run pi with --share-endpoint <URL> to configure it.",
          "warning",
        );
        return;
      }

      let parsed: URL;
      try {
        parsed = new URL(endpoint);
      } catch {
        ctx.ui.notify(`Invalid share endpoint URL: ${endpoint}`, "warning");
        return;
      }

      if (parsed.protocol !== "https:") {
        ctx.ui.notify(
          `Share endpoint must use https: (got ${parsed.protocol}). Set --share-endpoint to an https URL.`,
          "warning",
        );
        return;
      }

      const confirmed = await ctx.ui.confirm(
        "Share session",
        `Upload the current session to:\n${endpoint}\n\nAnyone with the link can read it.`,
      );
      if (!confirmed) return;

      const sessionFile = ctx.sessionManager.getSessionFile();
      if (!sessionFile) {
        ctx.ui.notify("No active session file — start a session before sharing.", "warning");
        return;
      }

      ctx.ui.notify("Uploading session…", "info");

      // Read session content
      const catResult = await pi.exec("cat", [sessionFile]);
      if (catResult.code !== 0) {
        ctx.ui.notify(
          `Failed to read session file: ${catResult.stderr || `exit code ${catResult.code}`}`,
          "error",
        );
        return;
      }

      // POST to endpoint via curl
      const curlResult = await pi.exec("curl", [
        "-s",
        "-w", "\n%{http_code}",
        "-X", "POST",
        "-H", "Content-Type: application/x-ndjson",
        "-d", catResult.stdout,
        endpoint,
      ]);

      if (curlResult.code !== 0) {
        ctx.ui.notify(
          `Share failed: curl exited with code ${curlResult.code}. ${curlResult.stderr}`.trim(),
          "error",
        );
        return;
      }

      // Extract HTTP status from the last line (added by -w "\n%{http_code}")
      const lines = curlResult.stdout.trim().split("\n");
      const httpStatus = parseInt(lines[lines.length - 1] ?? "0", 10);
      if (httpStatus >= 400 || httpStatus === 0) {
        ctx.ui.notify(
          `Share failed: server returned HTTP ${httpStatus}. ${curlResult.stderr}`.trim(),
          "error",
        );
        return;
      }

      ctx.ui.notify("Session shared successfully.", "info");
    },
  });
}

export default sessionShareFactory;
