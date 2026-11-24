# Research: agent harness alternatives to Pi Durable (2026-11-24)

This is a subagent fact report. Versions come from the registries; dependency counts are direct runtime deps.

**Verdict.** Nothing is clearly better than Pi Durable for an embedded Android assistant. Pi Durable is the only candidate that combines all of these:

- full durability: commit-before-show, crash resume, durable sleeps, signals, approval parking;
- pluggable storage;
- deferred tools with `tool_search`;
- codemode with deterministic replay;
- a core with no Node imports. Checked in the tarball: Node built-ins appear only in the `./env/node`, `./images/node` and `./storage/*/node` subpaths.

Its main risk is that it is marked experimental. Mitigate by pinning or vendoring it and keeping the integration thin.

**Node imports found in the other candidates (from tarball checks):**

- `@workflow/core`: `node:vm`, `node:async_hooks`.
- `@langchain/langgraph`: `node:async_hooks`.
- `@openai/agents-core`: `fs`, `child_process` and `stream`, in several places.
- `pi-ai`: Node imports only in the OAuth callback server.

| Candidate | Runtime | Embeddable on Android (QuickJS/Rust)? | Durability | Codemode | Version / license |
|---|---|---|---|---|---|
| Pi Durable | TS | Good (Node code isolated in subpaths) | Full | Yes (QuickJS-WASM, replay) | 1.6.0, MIT, 7 deps, experimental |
| pi-agent-core | TS | Good | None | No | 1.6.0, MIT |
| Vercel AI SDK v7 + Workflow (`WorkflowAgent`) | TS | `ai` alone likely yes; Workflow needs Node + a "World" | Event-log replay | No | ai 7.0.181, workflow 5.8.0, Apache-2.0 |
| Mastra | TS/Node | Poor (execa, ws, hono) | Snapshots | Partial | 1.85.0 |
| LangGraph.js | TS | Moderate (AsyncLocalStorage shim) | Per-step checkpointer; `interrupt()` re-runs the node | No | 1.7.5, MIT |
| OpenAI Agents SDK JS | TS | Moderate/poor | `RunState` serialization only | No | 0.22.0, pre-1.0 |
| Claude Agent SDK | TS → CLI subprocess | No | Session files | n/a | proprietary |
| Google ADK | TS/Java/Go/Py | Poor (TS: 24 deps) | Session services | No | TS 2.5.0 |
| Cloudflare Agents | Workers | No (needs Durable Objects) | DO SQLite | Yes | 0.34.0 |
| Inngest AgentKit | TS + server | No | Inngest steps | No | 0.13.2, stale (last release 2025-11) |
| Temporal / Restate / DBOS | Server + SDKs | No | Strong | n/a | — |
| Koog (JetBrains) | Kotlin Multiplatform | Native on Android | Checkpoints you trigger yourself; reported `context.storage` restore gap | No | 1.3.0, Apache-2.0, on-device LiteRT support |
| Rig (`rig-core`) | Rust | Yes | None | No | 0.47.0, MIT, the most-used Rust option |
| Goose (Block) | Rust app | Heavy; not a library | Sessions; Dapr add-on | No | v1.60.0 |
| adk-rust, small Rust durable crates | Rust | Yes | Checkpoints / write-ahead log | — | Young, low adoption |

**Strongest alternatives.**

- **Koog.** Native on Android, with on-device LiteRT. But it moves the agent host to Kotlin, has coarser checkpoints, and has no codemode, durable sleeps or hot-loaded TypeScript extensions.
- **Rig plus our own durability layer.** Pure Rust, but we would rebuild durability, approvals, compaction and `tool_search`. Agent-written TypeScript would still need a JS engine.
- **Vercel AI SDK.** The largest ecosystem, but its durable layer needs Node and a server.

**Unverified:**

- Pi Durable has not been run under QuickJS. It needs fetch, crypto, timers and streams.
- Koog's LiteRT support plus persistence is undocumented.
- The Rust durable crates were not code-reviewed.

**Sources:**

- npm: `@earendil-works/pi-durable`, `ai`, `@workflow/core`, `@mastra/core`, `@langchain/langgraph`, `@openai/agents`, `@inngest/agent-kit`.
- crates.io: `rig-core`.
- Maven: `ai.koog:koog-agents-android`.
- https://github.com/earendil-works/pi (packages/durable)
- https://blog.jetbrains.com/ai/2026/05/koog-1-0-is-out-stable-core-better-interop/
- https://vercel.com/kb/guide/durable-ai-agents
- https://docs.langchain.com/oss/javascript/langgraph/interrupts
- https://openai.github.io/openai-agents-js/guides/human-in-the-loop
