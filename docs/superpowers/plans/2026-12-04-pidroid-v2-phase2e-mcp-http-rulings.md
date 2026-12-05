# PiDroid v2 Phase 2e (MCP over HTTP, 2026-12-04/05): Rulings

Plan: `2026-12-04-pidroid-v2-phase2e-mcp-http.md`. Commits 5899744..2c81bd6 plus the Task 10 records. Ten tasks with
reviews (Task 4 took three fix rounds, Task 6 one), a final whole-branch review (With fixes) and one fix wave (all ten
findings addressed). Task 10 at 2c81bd6: `scripts/test.sh` all steps passed (core 183 + 1238, runtime-js 244, Flutter
323, Android APKs); emulator `ui` 41/41, `all` 44/44.

The plan was written and adopted without owner review (CLAUDE.md autonomy). Its decisions 1–15 stand as written,
except where a ruling below overrides plan text. For the owner: decision 4 (deferred tools behind `tool_search`
instead of pi-coding-agent's default `codemode` exposure), decision 2 (a lasting answer covers any arguments of one
tool) and decision 9 (no MCP resources or prompts in 2e).

## Controller rulings (each with its cost if wrong)

1. **McpUnreachable moved from Task 7 to Task 6**, which files it. Cost: none.
2. **Implementers export the Flutter and Android SDK paths.** Cost: none.
3. **Task 3: "Once" never mints `Target::Any`; the wire always builds `Params::Mcp`** (missing args = `{}`). Overrides
   the plan's "no args = capability scope" (spec L366, decision 2). Cost: a manifest-declared mcp request with no
   arguments is bound to `{}`.
4. **Task 4 round 1: every POST to a configured server's origin is checked; the token only at the exact endpoint.**
   Overrides the plan's "only that exact URL" / "origin-bound" (spec §9 L732, decision 3). Cost: a non-MCP JSON API
   on an MCP server's origin is refused unless its bodies are valid non-`tools/call` JSON-RPC.
5. **Task 4 round 2:** bodies of any HTTP method are checked; `Content-Encoding` other than identity is refused; a
   UTF-16/32 BOM or an early NUL counts as JSON-looking. Cost: compressed or UTF-16 uploads to that origin are refused.
6. **Task 4 round 3:** one `Content-Type`, charset only `utf-8`; at the endpoint Rust sends exactly
   `content-type: application/json`. Cost: an API on that origin that needs another charset is refused.
7. **Positive "pi-mcp client bundled" check moved from Task 5 to Task 6.** Cost: none.
8. **The build was red between Task 5 and Task 6** (no placeholder `index.ts`). Cost: one commit does not build.
9. **Inbox card text overrides the plan's Copy line:** `MCP server <name> is not reachable. See Settings › MCP
   servers.` The reason (runtime or server text) appears only in Settings, inside `AgentContentFrame` (F5 precedent).
   Cost: one extra tap to see why.
10. **Task 7:** server and runtime text and tool names and descriptions only inside `AgentContentFrame`; with "Ask
    before every tool" on, every tool row says `Asks first`. Cost: UI rework.
11. **`Connected · 1 tool`** (singular) accepted. Cost: one string.
12. **Removing or turning off a server dismisses its unreachable notice.** Cost: no record of past failures.
13. **Spec text: the token goes only to the exact endpoint URL.** Cost: none.
14. **The final review and its fix wave ran before Task 10**, so one full run covers both. Cost: none.
15. **Fix-wave scope:** I1–I3, M2–M4, four deferred items (partial-save revoke order, Flutter guards, two test
    assertions) and ruling 12; the rest stay. Cost: a later cleanup pass.

## Beyond the plan (reviewed)

- **`UiMcpServer.skipped`** carries the count of tools skipped for unsupported names.
- **Mirror headers (final review I3):** `Mcp-Method`, `Mcp-Name` and `Mcp-Param-*` must equal the body, decoded as
  pi-mcp 1.8.0 `dist/protocol/http-headers.js` encodes them; duplicates are refused. A call with `Mcp-Param-*` is
  refused when Rust has not observed the tool's schema (lists over 4 MiB or 256 tools; integers ≥ 1e21).
- **`replay`** is `"unsafe"` on an ask-always server even for read-only-marked tools (final review I2).
- **The decision-5 wait:** a `tool_search`/`codemode` call whose wait connected a server parks 1 ms at its gate and
  reruns against the new tools (Durable fixes a call's tools for its call phase).
- **`mcp_config` entries** carry `askAlways` and `localNetwork`; a toggle reconnects the server.
- **Divergence from upstream `index.js` L296:** `assignToolNames` hashes collisions among valid names only, and caps
  a server at 256 tools.
- The CLI build fix for `Params::Mcp` (dd0c7f9) and the earlier MCP tests' `debug_mcp_off` (test-hooks only).

## Parked (small, or accepted risk)

- A toggle of "Ask before every tool" or "On my local network" aborts an in-flight call or open card on that server.
- On a store I/O failure during save, a server can show `Connecting…` until the next change, or the save returns an
  error though it took effect.
- A failure report in flight when a server is turned off can refile its notice just after the dismissal.
- Read-only observation trusts the shape of JS's `tools/list` request (a multi-tenant server could list differently
  per request).
- pi-mcp 1.8.0 `callTool` resends `tools/call` after a -32020 header-mismatch answer, under the same lease.
- An Allow Once lease covers identical repeats within its own call (leases are per call by design).
- Deferred minors from the task reviews (25 in the ledger, triaged "can stay" by the final review), among them: f64
  display of huge integers on cards; an unterminated last SSE event goes unobserved (fails safe); the
  `spawn_mcp_states` watch race; status reports without a generation; `stopMcp` closes twice; a bare `Not reachable:`
  for an unknown state; the Kotlin mock accepts any live session id; agent docs cite upstream only in their header.
