/**
 * TEST-ONLY tool. Registered only when PIDROID_TEST_SEAM === "1" (see
 * worker.ts). Returns a tiny 1x1 PNG as an image content part so E2E/Android
 * tests can drive the inline-tool-image rendering path deterministically via
 * the mock-LLM sentinel `[MOCK_TOOL_USE:test_image:{}]`. Never registered in
 * production builds.
 */
import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";
import type { AgentToolResult } from "@earendil-works/pi-agent-core";

// 1x1 transparent PNG (base64), for a cheap, valid image payload.
const TINY_PNG_BASE64 =
  "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";

export function testImageToolFactory(pi: ExtensionAPI): void {
  pi.registerTool({
    name: "test_image",
    label: "Test Image",
    description: "TEST ONLY: returns a tiny PNG image content part.",
    parameters: {
      type: "object" as const,
      properties: {},
      required: [] as const,
    },
    async execute(): Promise<AgentToolResult<null>> {
      return {
        content: [
          { type: "text", text: "here is a test image" },
          { type: "image", data: TINY_PNG_BASE64, mimeType: "image/png" },
        ],
        details: null,
      };
    },
  });
}
