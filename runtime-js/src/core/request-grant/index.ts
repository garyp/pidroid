// The `request-grant` core module: the `request_grant` tool, with which the agent asks the user for a grant ahead of
// time (spec §7.3). Its declaration (approvals.ts) is the request its template resolves to (P14), with the call's
// `reason` as the card's "the agent says" text, so the `approvals` gate parks it on an approval card like any other
// call. Only the user's answer, through Rust's trusted channel, mints a grant; `execute` runs only once the gate let
// the call through. Rust validates the request (an invalid or non-grantable one is refused with no card); the schema
// here only describes it to the model.
import { defineExtension, defineTool } from "@earendil-works/pi-durable";
import type { Schema } from "@earendil-works/pi-schema";
import { obj, str, unsafe } from "@earendil-works/pi-schema";
import { resolveTemplate, type Template } from "../../approvals.ts";
import { DEFAULT_CWD } from "../../vfs-env.ts";

/** A request template without placeholders: `{verb, path | file | url, method?, args?}`. */
const templateSchema = {
  type: "object",
  description:
    "What to ask for: a verb and exactly one of url, file or path. A web site: " +
    '{"verb": "read", "url": "https://example.com/"}. Files: {"verb": "write", "file": "/files/notes"}. ' +
    'An MCP tool: {"verb": "call", "path": "/mcp/<server>/<tool>"}.',
  properties: {
    verb: {
      enum: ["read", "write", "call"],
      description: "read looks; write changes files; call sends requests that can change things or runs an action.",
    },
    url: { type: "string", description: "An http(s) URL: the page, or with a path ending in / its site." },
    method: { type: "string", description: "With url: the HTTP method (GET unless given)." },
    file: { type: "string", description: "A file or folder path, such as /files/notes: it and everything below it." },
    path: { type: "string", description: "A resource path, such as /mcp/<server>/<tool> or /model/<provider>." },
    args: { type: "object", description: "Arguments of a device request." },
  },
  required: ["verb"],
  additionalProperties: false,
} as unknown as Schema;

const parameters = obj({
  capability: unsafe<Template>(templateSchema),
  reason: str({ description: "Why you need it, shown to the user on the approval card." }),
});

export const RequestGrant = defineExtension({
  name: "request-grant",
  tools: [
    defineTool({
      name: "request_grant",
      description:
        "Ask the user ahead of time for access that hooks and background tasks (such as a scheduled task) " +
        "will need later: they run outside any tool call, so nothing asks for them and a missing grant fails " +
        "with CapabilityRequired. Tool calls ask the user themselves in the chat, on an approval card: their " +
        "declared requests, their nested calls, and the requests they make with the call's signal. Do not " +
        "call request_grant for a tool call or to retry one. The user sees an approval card with your reason. " +
        "For a web page, the user may allow just that page, the whole site, or the site and its subdomains.",
      parameters,
      replay: "safe",
      execute: async args => {
        const r = resolveTemplate(args.capability, {}, DEFAULT_CWD);
        const capability = r === undefined ? JSON.stringify(args.capability) : `${r.verb} ${r.path}`;
        // Neutral (final review #4): the user may have allowed less than was asked (only the page of a `/net`
        // request with a URL), so the result and the row (`details.asked`, package.json) say what was asked.
        const page = r?.args?.url !== undefined && r.verb === "read";
        const text =
          "The user answered. Retry the original call." +
          (page
            ? " If they allowed only that page, it and the pages below it are allowed; other URLs still need approval."
            : "");
        return { output: [{ type: "text", text }], details: { capability, asked: `Asked for ${capability}` } };
      },
    }),
  ],
});
