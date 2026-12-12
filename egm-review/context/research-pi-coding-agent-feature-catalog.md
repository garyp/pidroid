# Research: pi-coding-agent 1.6.0 features vs pi-durable 1.6.0 (2026-11-24)

This is a subagent fact report. The agent read the npm tarballs (READMEs, docs, `.d.ts` files). No code was executed.

pi-durable is a library. It has no slash commands, no on-disk resource discovery (extensions, skills, prompts, themes, context files), no settings files, no auth store and no UI.

## Feature catalog

**Durable** = equivalent in pi-durable (Yes / Partial / No). **Rel.** = relevance to a phone assistant.

| Feature | Durable | Rel. | Recommendation |
|---|---|---|---|
| read/write/edit tools | Yes (`/tools`, via `ExecutionEnv`) | Med | Use upstream over a Rust `ExecutionEnv` |
| bash | Yes (needs exec) | Low | Skip (Android W^X) |
| grep/find/ls | No | Med | v1 built-in over Rust FS |
| web fetch/search, todo | No (CA neither) | High | Fetch v1 via Rust egress; search/todo follow-up |
| codemode | Yes (`/codemode`) | High | Upstream |
| tool_search | Yes (`/tool-search`) | High | Upstream |
| MCP client (`builtin:mcp`) | No (primitives in pi-mcp) | High | Own `mcp` extension, HTTP only |
| Context files (AGENTS.md, SYSTEM.md) | No (`section()` exists) | Med | User-instructions section |
| Skills | No | High | v1 skills extension |
| Prompt templates | No | Low–Med | Follow-up (UI quick actions) |
| Slash commands | No | Med | Map to app UI actions |
| Session list/resume | Partial (`scanConversations`; no title or timestamps) | High | v1 conversation-meta doc and index |
| Session naming | No | High | v1 auto-title |
| Labels | No | Low | Skip |
| Fork/clone | Partial (`fork(entryId)`) | Med | Use `fork()`; skip tree and branch summaries |
| Export/import/share | No | Low–Med | Follow-up Markdown export; skip share |
| Compaction | Yes (`compact()`, `settings.compaction`, `beforeCompact`) | High | Upstream |
| Steer/follow-up/abort | Yes | High | Upstream |
| Retries | Yes (`settings.retry`, `restartLimit`) | High | Upstream |
| Cost/usage | Yes (`pi.usage`, `harness.usage()`) | Med | Upstream plus UI |
| Prompt-cache warming | No | Low | Skip |
| Model registry | Partial (pi-ai `createModels`) | High | App gateway and UI |
| Scoped models/cycling | No | Low | Skip |
| Thinking levels | Yes (`configure({thinkingLevel})`) | Med | Upstream plus UI |
| Virtual models | No (CA only) | Med | Follow-up router in gateway |
| Custom providers (models.json) | Partial | Med | Follow-up settings UI |
| Auth/OAuth login | Partial (pi-ai flows are Node-only) | High | In Rust/Kotlin |
| Settings/trust | Partial (`HarnessSettings`) | Med | App settings; skip trust |
| Extension events | Partial (Durable hooks; no input/model/session lifecycle events) | High | Upstream hooks |
| Extension UI (commands, dialogs, widgets) | No | High | Approvals via `beforeTool` and signals; UI via A2UI |
| registerProvider/registerMcpServer | No | Med | MCP extension reads app config |
| Extension discovery/reload | Partial (`registry.install/uninstall`, live replace) | High | App loader |
| Pi packages (`pi` manifest) | No | Med | Honor `pi` manifest in app loader |
| Themes/keybindings/TUI | No | None | Skip |
| @file attach | No | Med | Attachment picker → `fitImage()` |
| Image handling | Yes (`/images/fit`, Photon wasm) | High | Upstream; Photon on QuickJS unverified |
| Print/JSON/RPC modes | No | Low | Skip (`watch()` feeds UI) |
| Subagents/plan mode | Patterns only | Med | Follow-up |
| Telemetry | Yes (spans) | Low | Local only |

## Q1: Pi package convention

A top-level `"pi"` key in `package.json`:

- `pi.extensions`, `pi.skills`, `pi.prompts`, `pi.themes` hold path arrays, which accept globs and `!` exclusions.
- `pi.changelogPath`, `pi.image` and `pi.video` are also recognized.
- The `"pi-package"` keyword marks a package for the gallery.
- Without the `"pi"` key, Pi uses conventional directories: `extensions/`, `skills/`, `prompts/`, `themes/`.
- Host-provided Pi packages go in `peerDependencies: "*"`.

Source: coding-agent `docs/packages.md`. pi-durable implements none of this.

## Q2: pi-mcp under pi-durable

pi-mcp is usable from pi-durable, but there is no ready bridge. pi-mcp exports primitives: `createMcpToolName`, `normalizeMcpInputSchema`, `limitMcpContent`, `toLlmContent`, `validateMcpServerConfig`.

Node dependencies to handle:

- stdio uses `node:child_process`/`cross-spawn`, re-exported from the root entry;
- naming uses `node:crypto` (sha256);
- several files use the `Buffer` global;
- OAuth uses `node:http` (a loopback server) and `node:crypto`.

Transports:

- **Streamable HTTP:** works (fetch-based; `fetch` is injectable).
- **stdio:** impossible on Android.
- **Pipe:** only if the host supplies a pipe.
- **In-memory:** works.

MCP OAuth tokens would pass through the runtime, so run MCP OAuth in Rust instead.

## Recommended v1 built-in extensions

- **mcp-http**
- **skills**
- **fs-search** (grep, find, ls)
- **web-fetch**
- **conversation-meta**
- **user-instructions**
- **approvals**
- **attachments**

Use upstream as-is: codemode, tool_search, compaction, queueing, retry, usage, thinking, fork.

Follow-up: prompt templates, virtual-model router, custom-provider UI, export, subagents/plan mode, `pi`-manifest package import, MCP over a pipe transport.

## Unverified

- pi-mcp and pi-durable running on QuickJS.
- Photon on QuickJS.
- Virtual models' absence from pi-ai (inferred).
