> Adapted from the pi-coding-agent 1.8.0 documentation by Mario Zechner (MIT; see /resources/LICENSE-pi-coding-agent.md).

# MCP servers

PiDroid connects to [Model Context Protocol](https://modelcontextprotocol.io) servers over Streamable HTTP (stdio is impossible on Android) and makes their tools available to you. The user adds MCP servers in Settings; you cannot add or change them. A server's token, if it has one, is a secret that PiDroid sends only to the server's exact endpoint URL; you never see it.

## Reaching the tools

Each server's tools are `mcp__<server>__<tool>`. They are deferred: they are not declared to you until you find them.

- Find them with `tool_search`; the tools that match are then offered to you for the next model call.
- Or call them from [codemode](codemode.md) scripts: `tools.mcp__<server>__<tool>(args)`, `searchTools()`, `describeNamespace("mcp__<server>")`. A script receives the complete MCP `CallToolResult`, including `content`, `structuredContent` and `isError`; a result with `isError` resolves inside a script but is reported as an error for a direct call. `image(result.content[0])` forwards an image block. Server instructions are not part of any tool description; `describeNamespace("mcp__<server>")` returns them with the server's tool names.

Tool names starting `mcp__` are reserved for MCP servers: an extension cannot declare one.

## Results

Text over 20 KB reaches you with its middle removed around a `…N chars truncated…` marker. The full text is saved under `/workspace/.tmp/mcp/`; the result names the file, and you read it with `offset` and `limit`. Codemode scripts receive the complete result and can reduce it before returning output to you.

PiDroid does not read MCP resources or prompts, and does not open the server-to-client stream.

## Permissions

Every MCP tool is its own request path, `call /mcp/<server>/<tool>`. A tool asks the user on an approval card, which shows `server`, `tool` and `arguments`, unless the server marks the tool read-only. PiDroid takes that mark from the server's own `tools/list` answer, not from anything you say. The user can turn the exemption off per server with "Ask before every tool". "Once" covers those exact arguments; a lasting answer (an hour, always) covers any arguments. Calls from codemode scripts ask on their own cards in the same way.

A denied call ends `CapabilityDenied`; tell the user, do not retry it. If an MCP server cannot be reached, the user gets an Inbox notice, "MCP server <name> is not reachable. See Settings › MCP servers."; tell them to check Settings.
