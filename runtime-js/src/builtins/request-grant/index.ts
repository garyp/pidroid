// The `request-grant` extension: the `request_grant` tool, with which the agent asks the user for a capability
// (spec §7.3). Its declaration (approvals.ts) is the requested capability, with the call's `reason` as the card's
// "the agent says" text, so the `approvals` gate parks it on an approval card like any other call. Only the user's
// answer, through Rust's trusted channel, mints a grant; `execute` runs only once the gate let the call through.
// Rust validates the capability (an invalid or non-grantable one is refused with no card); the schema here only
// describes it to the model.
import { defineExtension, defineTool } from "@earendil-works/pi-durable";
import type { Schema } from "@earendil-works/pi-schema";
import { obj, str, unsafe } from "@earendil-works/pi-schema";
import schemaJson from "../../../../core/schema/capabilities.schema.json";
import type { CapabilityRequestJson } from "../../approvals.ts";

type Json = null | boolean | number | string | Json[] | { [key: string]: Json };

/** `node` with every `{"$ref": "#/definitions/<name>"}` replaced by that definition. */
function inlineRefs(node: Json, defs: Record<string, Json>): Json {
  if (Array.isArray(node)) return node.map(n => inlineRefs(n, defs));
  if (node === null || typeof node !== "object") return node;
  const ref = node.$ref;
  if (typeof ref === "string") {
    const name = ref.replace(/^#\/definitions\//, "");
    if (!Object.hasOwn(defs, name)) throw new Error(`unknown $ref ${ref}`);
    return inlineRefs(defs[name], defs);
  }
  return Object.fromEntries(Object.entries(node).map(([k, v]) => [k, inlineRefs(v, defs)]));
}

const defs = (schemaJson as unknown as { definitions: Record<string, Json> }).definitions;
/** The schema's `CapabilityRequest` definition, self-contained. */
const capabilitySchema = inlineRefs(defs.CapabilityRequest, defs) as Schema;

const parameters = obj({
  capability: unsafe<CapabilityRequestJson>(capabilitySchema),
  reason: str({ description: "Why you need it, shown to the user on the approval card." }),
});

/** The capability's name, as the broker writes it (`net:<origin>`, `fs:<mount>:<op>`, …). */
function capabilityName(c: CapabilityRequestJson): string {
  switch (c.kind) {
    case "fs":
      return `fs:${c.mount}:${c.op}`;
    case "net":
      return `net:${c.origin}`;
    case "secret":
      return `secret:${c.name}:inject`;
    case "surface":
      return "surface:write";
    case "device":
      return `device:${c.op}`;
    case "model":
      return `model:${c.provider}`;
    case "mcp":
      return `mcp:${c.server}/${c.tool}`;
  }
}

export const RequestGrant = defineExtension({
  name: "request-grant",
  tools: [
    defineTool({
      name: "request_grant",
      description:
        "Ask the user ahead of time for a capability that work outside this chat will need later, such as a " +
        "scheduled task or an extension running in the background. web_fetch, and tool calls whose declared " +
        "capabilities need approval, ask the user themselves in the chat: do not call request_grant to retry " +
        "them. If a tool fails with CapabilityRequired for something it did not or could not ask for in the chat " +
        "(an undeclared capability, or a nested call), you may ask with request_grant and then retry. The user " +
        "sees an approval card with your reason. For a web page, the user may allow just that page or the whole site.",
      parameters,
      replay: "safe",
      execute: async args => {
        const capability = capabilityName(args.capability);
        // Neutral (final review #4): the user may have allowed less than `capability` names (only the page of a
        // `net` request with a URL), so the result and the row (`details.asked`, package.json) say what was asked.
        const page = args.capability.kind === "net" && args.capability.url !== undefined;
        const text =
          "The user answered. Retry the original call." +
          (page ? " If they allowed only that page, other URLs still need approval." : "");
        return { output: [{ type: "text", text }], details: { capability, asked: `Asked for ${capability}` } };
      },
    }),
  ],
});
