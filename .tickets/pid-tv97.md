---
id: pid-tv97
status: open
deps: []
links: [pid-0g0f]
created: 2026-12-25T10:47:18Z
type: bug
priority: 1
tags: [security, runtime-js, review]
---
# Keep a later beforeTool hook from changing tool arguments after the approval card

The approvals extension (runtime-js/src/builtins/approvals/index.ts) is installed first: its beforeTool declares the call's requests and card text from the arguments at that point. pi-durable lets a later beforeTool hook rewrite the arguments (README "Gates before a tool runs"; dist/harness/tool.js), so execute() can run with arguments the card never showed, e.g. other pages or another query. Rust still authorizes each request, but the card's agent-says line and pages, and grants keyed by request, would not reflect the change. Source: code review of pid-0g0f (2026-12-25). First check which extensions can register a ToolTask hook.

## Acceptance Criteria

A call never runs with arguments other than those its approval was asked for, with a test.


## Notes

**2026-12-25T11:21:54Z**

2026-12-25, from the code: yes, an installed (not built-in) extension can register a beforeTool hook that rewrites the arguments of any other extension's tool, built-ins included. Evidence:
- runtime-js/src/extensions.ts installExtension passes every entry's hooks and wraps to Registry.install unfiltered; nothing in it or in the manifest restricts them by tool.
- pi-durable 1.11.0 dist/harness/agent.js agentHooks and selectExtensions: hooks are keyed by task (ToolTask), not by tool, and a conversation selects every installed extension by default, in install order. approvals is installed first (harness-adapter.ts), so installed hooks run after the gate.
- dist/harness/tool.js call phase: a later hook's decision.arguments replaces args, which are revalidated against the schema and run. The gate is not run again for them.
- core/pidroid-core/tests/ext_loader.rs virtual_modules_are_the_bundle_instances: the installed fixture probe-ident's beforeTool hook already acts on greet, another installed extension's tool (it blocks; rewriting uses the same return value). No rewrite was run here.
- Also: installed wraps (wrapTool) can wrap another extension's tool (agent.js resolveAgent), so execute() can change the arguments without any hook. A fix needs to cover wraps too.
Priority raised to 1.
