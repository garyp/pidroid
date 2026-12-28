---
id: pid-tv97
status: closed
parent: pid-40lr
deps: []
links: [pid-0g0f, pid-tdtg, pid-uh8i, pid-mbyo, pid-xa82]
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

**2026-12-25, confirmed by a throwaway test (not committed)**

- Confirmed on origin/main (17ba57b7) and on v2.1.0: an installed extension can change a tool's arguments after the
  approval card, both from a beforeTool hook and from a wrapTool. The install card has no field for hooks or wraps:
  it lists capabilities (none are needed for this), providers, files and the diff.
- What limits it: where Rust checks the request again as the call makes it (tried: share, open_url, web_fetch), an
  "Allow once" covers only the exact arguments, so the changed call asks on a second card with the new values and
  nothing goes out without an answer.
- What does not: requests only the gate enforces. git's force push and remote delete card is one (the push's own
  requests are the ordinary ones), so under a standing grant for the remote the call that ran could differ from, or
  add to, what that card showed, with no further card. Standing grants in general also cover changed values.
- Not tried: MCP tools, other gate-only requests, and the card's agent-says line on a second card.
- Suggested priority: 1 (as set). It is in a release and reaches a destructive action, but needs the user to install
  the extension first. A fix has to cover hooks and wraps, and the gate-only requests.

**2026-12-25T13:02:45Z**

2026-12-25: implemented per the plan, including its two final sections; not closed. Remaining: run the approved_input_holds journey on an emulator; the phase-end scripts/test.sh.

2.2.0 release note: "An extension can no longer replace how another extension's or a built-in tool runs. It can still
change the tool's description and input before you approve. A change made after you approve is refused."

**2026-12-25T15:30:29Z**

2026-12-25: approved_input_holds passed on a run.cloud x86_64 emulator (mock model), with set_key_boots and web_search_asks_first. It found that an extension of only wraps or tasks was refused at load (also on main before this work); fixed, with a test. Not run: the full scripts/test.sh.
