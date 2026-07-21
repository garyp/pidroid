/**
 * Extract image content parts from a tool result, for inline rendering in the
 * tool card. Two entry points because the same logical data arrives in two
 * shapes: the LIVE `tool_execution_end.result` (an AgentToolResult whose
 * `content` is `Array<TextContent | ImageContent>`), and the PERSISTED history
 * `toolResult` message `content` (which may be a plain string for text-only
 * results, or the same array). Keeping both here keeps the two call sites in
 * ChatView.tsx DRY and independently testable.
 */

export interface ToolResultImage {
  data: string;
  mimeType: string;
}

function imagePartsFromArray(content: unknown[]): ToolResultImage[] | undefined {
  const images: ToolResultImage[] = [];
  for (const part of content) {
    if (typeof part !== "object" || part === null) continue;
    const p = part as Record<string, unknown>;
    if (p["type"] !== "image") continue;
    if (typeof p["data"] === "string" && typeof p["mimeType"] === "string") {
      images.push({ data: p["data"], mimeType: p["mimeType"] });
    }
  }
  return images.length > 0 ? images : undefined;
}

/** Live tool result: `result.content` is an array of content parts. */
export function extractToolResultImages(result: unknown): ToolResultImage[] | undefined {
  if (!result || typeof result !== "object") return undefined;
  const content = (result as { content?: unknown }).content;
  if (!Array.isArray(content)) return undefined;
  return imagePartsFromArray(content);
}

/** Persisted history toolResult content: a string (text-only) or a parts array. */
export function extractHistoryImages(content: unknown): ToolResultImage[] | undefined {
  if (!Array.isArray(content)) return undefined;
  return imagePartsFromArray(content);
}
