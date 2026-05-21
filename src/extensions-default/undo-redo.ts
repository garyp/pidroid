/**
 * undo-redo — /undo and /redo checkpoint commands.
 *
 * NOTE: pi-coding-agent sessions are append-only JSONL. "Undo" here records
 * a checkpoint marker entry (type "custom", customType "undo_checkpoint"); it
 * does NOT remove or revert prior turns. True branch-based undo (via fork())
 * is a future enhancement — see UX design doc open question 1.
 *
 * API shape (verified against dist/core/extensions/types.d.ts):
 *   - pi.registerCommand(name, { handler(args, ctx) })
 *   - pi.appendEntry(customType, data?)
 *   - ctx.ui.confirm(title, message) → Promise<boolean>
 *   - ctx.ui.notify(message, type?)  → void
 *   - ctx.sessionManager.getEntries() → SessionEntry[]
 */
import type { ExtensionAPI, ExtensionCommandContext } from "@earendil-works/pi-coding-agent";
import type { CustomEntry } from "@earendil-works/pi-coding-agent";

export function undoRedoFactory(pi: ExtensionAPI): void {
  pi.registerCommand("/undo", {
    description: "Record an undo checkpoint for the most recent agent turn",
    handler: async (_args: string, ctx: ExtensionCommandContext) => {
      const confirmed = await ctx.ui.confirm(
        "Undo last turn",
        "This records an undo checkpoint marker in the session. The history is preserved — pi sessions are append-only.",
      );
      if (!confirmed) return;
      pi.appendEntry("undo_checkpoint", { action: "undo", timestamp: Date.now() });
    },
  });

  pi.registerCommand("/redo", {
    description: "Re-apply the most recently undone turn",
    handler: async (_args: string, ctx: ExtensionCommandContext) => {
      const entries = ctx.sessionManager.getEntries();
      const lastUndo = [...entries]
        .reverse()
        .find(
          (e): e is CustomEntry =>
            e.type === "custom" && (e as CustomEntry).customType === "undo_checkpoint",
        );
      if (!lastUndo) {
        ctx.ui.notify("Nothing to redo.", "info");
        return;
      }
      const confirmed = await ctx.ui.confirm(
        "Redo",
        "Reapply the previously undone turn by recording a redo checkpoint marker.",
      );
      if (!confirmed) return;
      pi.appendEntry("redo_checkpoint", { action: "redo", timestamp: Date.now() });
    },
  });
}

export default undoRedoFactory;
