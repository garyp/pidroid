# Research: agent-UI protocols compared with A2UI (2026-11-24)

This is a subagent fact report.

**Verdict.** None is clearly better than A2UI for this app. A2UI is the only option that is all of the following:

- declarative data from a catalog, not code;
- transport-agnostic, so it works in-process with no server;
- has a first-party Flutter renderer;
- has a small-model authoring format (Express);
- has a stable 1.0 spec;
- is Apache-2.0.

**Key facts:**

- **genui is being replaced.** The `a2ui_flutter` 0.5.0 README (2026-11-23) says `a2ui_core` + `a2ui_flutter` + `a2ui_agent` "replace the genui package". Build on `a2ui_core` + `a2ui_flutter`.
- **AG-UI is a transport.** `@ag-ui/core` 1.0.5 is an event stream (run lifecycle, text, tool calls, state deltas) over HTTP+SSE or Protobuf. CopilotKit's summary: "A2UI describes it, AG-UI carries it."
- **Jev is not clearly Google's.** Google mentions "decision models like Jev", but one source credits it to a third party.

| Option | Kind | UI representation | Flutter/mobile | Small-model fit | Security | Maturity |
|---|---|---|---|---|---|---|
| A2UI | Protocol + SDKs | JSON component list, catalog, data model, actions | `a2ui_flutter` 0.5.0 (first-party); SwiftUI; Compose 0.9.1 | Express | Data only, schema-validated | Spec 1.0; packages 0.x; Apache-2.0 |
| AG-UI | Transport | None (carries A2UI etc.) | Dart `ag_ui` 0.3.0 | n/a | n/a | 1.0.5, MIT |
| MCP Apps (SEP-1865) | MCP extension | HTML/JS in sandboxed iframes | WebView only | Poor | Runs code | Stable 2026-01-26, MIT |
| OpenAI Apps SDK / ChatKit | Product SDKs | MCP Apps iframes / web chat | No | n/a | Iframe | OpenAI-hosted |
| OpenUI (thesysdev) | Framework + OpenUI Lang | Compact DSL → React | No Flutter | Strong (up to 67% fewer tokens, vendor claim) | Catalog data | Lang 1.2.0; MIT |
| Thesys C1 / Crayon | Hosted API + React | Proprietary | No | Cloud | Data | Custom license |
| json-render (Vercel Labs) | Library | JSON spec against a Zod catalog | React Native, no Flutter | Good | Data | 0.23.2, experimental |
| Vercel AI SDK genUI / RSC | Framework | React components | No | n/a | Runs app code | RSC experimental |
| Tambo | React toolkit | Registered React components | No | Moderate | App code | Cloud shut down 2026-10-31 |
| Adaptive Cards | Card schema | JSON cards | Official Android/iOS; Flutter via community package only | Verbose | Data | Mature, static |

**Layering:**

- **Transport:** AG-UI / A2A / MCP. In this app, the Rust core's channel takes this role.
- **UI description:** A2UI / json-render / OpenUI Lang / Adaptive Cards.
- **Authoring format:** A2UI Express / OpenUI Lang.
- **Renderer:** `a2ui_flutter`.

A2UI also bridges to MCP Apps (`@a2ui/catalog-mcp`).

**Risks:**

- A2UI renderers are 0.x.
- The genui → `a2ui_flutter` migration is still in progress.
- Express token savings are Google's figures; measure on our own models.

**Sources:**

- https://github.com/a2ui-project/a2ui
- https://pub.dev/packages/a2ui_flutter
- https://pub.dev/packages/genui/changelog
- https://copilotkit.ai/blog/ag-ui-and-a2ui-explained-how-the-emerging-agentic-stack-fits-together
- https://modelcontextprotocol.io/seps/1865-mcp-apps-interactive-user-interfaces-for-mcp
- https://raw.githubusercontent.com/thesysdev/openui/main/README.md
- https://github.com/vercel-labs/json-render
- npm and pub.dev registries, queried 2026-11-24.
