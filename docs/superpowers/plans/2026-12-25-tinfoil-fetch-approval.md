# Separate Tinfoil page fetches from web search approval (pid-0g0f) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A permission given for searching never covers fetching a page, and the fetch card shows each page address.

**Architecture:** `tinfoil_web_fetch` declares its own request: the transport `POST`, marked `always_ask`, carrying the list of page addresses (`pages`). No stored grant covers a marked request, so every fetch call raises one card, once only, and the card's Once lease also covers the transport requests that call then makes. `web_search` answer mode stops the chat model from opening pages.

**Tech Stack:** Rust (`pidroid-core` broker), TypeScript (`runtime-js`), Flutter integration test.

**Spec:** ticket `.tickets/pid-0g0f.md` (acceptance criteria); related `.tickets/pid-tfxo.md`.

## Root cause

- `builtins/tinfoil/websearch.ts` uses one `request` function for both tools. Outside answer mode it returns `POST https://websearch.tinfoil.sh/mcp`: the transport, not the effect.
- A grant is a verb and a path (`broker/grants.rs` `applies_to`). The tool name, method, query and body are not part of the key. A lasting answer on a search card stores `call /net/https/sh.tinfoil.websearch/mcp`, exact (`approvals.rs` `lasting_grant`), which the fetch's declared request and its real HTTP requests both match.
- Egress checks every real request again (`Request::net(method, url)` through `Broker::ask`), but search and fetch are the same request there; only the JSON-RPC body differs. So the two can only be told apart at the gate.
- Second path to the same effect: answer mode sends `web_search_options` with no `external_web_access`, which defaults to `true`, and the chat model may then open pages (docs.tinfoil.sh/guides/web-search.md, "Search tuning fields"). The lasting grant on `POST inference.tinfoil.sh/v1/chat/completions` therefore covers page fetches too.
- Pinned by `tests/tinfoil_web_tools.rs` `an_always_grant_for_a_search_covers_a_fetch`.

## Design decision

| Option | Why not / why |
|---|---|
| One request per page, scoped to its site, grantable (as `web_fetch`) | Rejected. The page is loaded by Tinfoil's server through a third-party scraper (github.com/tinfoilsh/confidential-websearch `internal/fetch`), so the phone sees no redirect and cannot hold a site grant to that site. `web_fetch` checks every hop on the phone. The transport `POST /mcp` also still needs a cover: a second card per fetch, whose lasting grant would in turn cover searching. A `read` page grant also ignores the query string, and would be shared with `web_fetch` and `git`. |
| One `alwaysAsk` request per page, plus the transport | Rejected. N+1 cards for N addresses, and the transport card stays grantable. |
| A distinct transport URL or resource for fetch | Rejected. The server serves MCP at `/mcp` only (`cmd/websearch-mcp/main.go`, `mux.Handle("/mcp", …)`), and a made-up resource would need the transport covered anyway. |
| **One marked transport request carrying the page list** | Chosen. One card per call, Rust-owned addresses, nothing lasting, existing grants stop applying with no data migration. |

Properties of the chosen design:

- Redirects: each redirect the server follows is invisible to the app. The card approves the addresses asked for, for one call.
- Several addresses: one card lists all of them; Allow or Deny covers the whole call.
- Lasting options: none for Allow (no "1 hour", "This conversation", "Always", site, or subdomains). Deny keeps its scopes; "Always" deny on this card also blocks search, as any deny on a `POST` card does.
- The boundary is the gate declaration, as for a force push (`builtins/git` `destructivePushRequest`): egress cannot tell the two bodies apart. Only the Tinfoil built-in can use the Tinfoil key.

## Global Constraints

- No stored format change: `policy.db` schema and grant rows stay as 2.1.0 wrote them (CLAUDE.md, "Data compatibility").
- `pages` is valid only on a `call` request with `always_ask: true`; 1 to 20 `http(s)` URLs, no credentials, no trailing-dot host.
- Card line, exactly: `tinfoil_web_fetch wants to read a web page through websearch.tinfoil.sh`, or `… read <n> web pages through …`.
- Card rows on a `pages` request: one `url` row per page, in call order, and nothing else.
- No `docs/CHANGELOG.md` edit (written at release).
- Comments describe the code as it is (CLAUDE.md, "Code comments").

## Review Focus

1. An installed extension can write a `pages` request (a placeholder `path` with literal `args` skips the manifest's args check). Its card says "read pages" while the Once lease covers any body to that URL, as any `POST` card's does. The `url` must still equal the request's path (test in Task 1); see Open decisions.
2. A card left pending by 2.1.0 for a fetch, answered after the update: the call must ask again on the new card (Task 4).
3. Five long addresses on a narrow phone: the card scrolls and every address is readable (Task 5).
4. The user spends over 10 minutes on the attestation card: the lease expires and a plain `POST` card appears. Existing behaviour for search too; expected, not fixed here.
5. An address the server's parser could read differently from the card: the tool sends exactly the normalized strings the card shows (Task 4).

---

### Task 1: `pages` on a net request, and lease coverage of its transport

**Files:**
- Modify: `core/pidroid-core/src/broker/request.rs` (`net_checked`, new accessors, module table comment)
- Modify: `core/pidroid-core/src/broker/grants.rs` (`Grant::applies_to`/`applies_at` pin check)
- Test: `core/pidroid-core/tests/broker.rs`

**Interfaces:**
- Produces: request args `{always_ask: true, method, pages: [string], url}` (keys in that order, pages normalized by `parse_http_url`)
- Produces: `Request::pages(&self) -> Vec<&str>` (empty without pages)
- Produces: `pub(crate) Request::covered_by_pin(&self, pin: &str) -> bool`: true when `pin == args_text`, or when `pin` has `pages` and `self` is unmarked with the same `method` and `url`

- [ ] **Step 1: Write the failing tests** in `broker.rs`, with a helper `fetch_req(pages: &[&str]) -> Request` building `Request::new(Verb::Call, p("/net/https/test.s/mcp"), Some(json!({"always_ask": true, "method": "POST", "url": "https://s.test/mcp", "pages": pages})))`:
  - `a_pages_request_is_checked`: rejected without `always_ask`; with `[]`; with 21 entries; with `file:///x`; with credentials; with a `url` that is not the path's; with a `GET` method. Accepted `HTTPS://A.example` is stored as `https://a.example/`.
  - `a_transport_grant_does_not_cover_a_pages_request`: with `call` on the `/mcp` path allowed as `Always`, `Conversation` and `OneHour` (via the `spec` helper and admin), `gate` of `[fetch_req(..)]` returns `Ask`; `pending()[0]` has `always_allowed`, `conversation_allowed`, `site_allowed` all false and `domain` `None`; `answer(Allow(Always))` is `InvalidGrant`.
  - `a_pages_card_lease_covers_the_transport_of_its_call_only`: `Allow(Once)`, gate again gives `Allow { lease }`; `authorize(Request::net("POST", url), None, Some(&lease))` is `Ok` twice; the same `POST` with another path is `Err`; with no lease, or another task's lease, is `Err`.
  - `an_always_ask_lease_without_pages_covers_only_its_own_text`: a marked request with no pages (the force-push shape) leaves the unmarked `POST` of the same URL refused.
- [ ] **Step 2:** `cd core && mise exec -- cargo nextest run -p pidroid-core --features test-hooks --test integration broker::` . Expected: the new tests FAIL (`pages` is not an accepted arg).
- [ ] **Step 3:** Implement the validation and `covered_by_pin`; use it in the pin check of `applies_at`. Leave the `always_ask() && Allow && args_pin.is_none()` rule as is.
- [ ] **Step 4:** Rerun; all `broker::` tests PASS.
- [ ] **Step 5:** Commit `Carry page addresses on an always-ask net request (pid-0g0f)`.

### Task 2: Card text

**Files:**
- Modify: `core/pidroid-core/src/broker/card.rs` (`request_line`, `card_details`)
- Test: `core/pidroid-core/tests/broker.rs`

**Interfaces:**
- Consumes: `Request::pages`
- Produces: the card line and rows in Global Constraints

- [ ] **Step 1: Failing test** `a_pages_card_names_each_page`: `card_what("tinfoil_web_fetch", &fetch_req(&["https://a.example/p?q=1"]), None)` has text `tinfoil_web_fetch wants to read a web page through s.test`, `what_host` slicing to `s.test`; two pages give `read 2 web pages through s.test`; `card_details` equals `[("url", "https://a.example/p?q=1")]`.
- [ ] **Step 2:** Run as Task 1; expected FAIL (the line reads "make a change that may not be reversible at").
- [ ] **Step 3:** Branch on non-empty `pages()` before the `always_ask` branch.
- [ ] **Step 4:** Rerun; PASS.
- [ ] **Step 5:** Commit `Show each page address on a fetch card (pid-0g0f)`.

### Task 3: Answer mode does not open pages

**Files:**
- Modify: `runtime-js/src/builtins/tinfoil/websearch.ts` (`answer`, the `web_search` description)
- Test: `runtime-js/test/tinfoil.test.mjs`

- [ ] **Step 1: Failing test** `web_search_answer_mode_keeps_the_model_from_opening_pages`: in `withSearch`, call `web_search {query: "q", mode: "answer", allowed_domains: ["a.example"]}`; `JSON.parse(mock.opened.at(-1)).web_search_options` deep-equals `{external_web_access: false, filters: {allowed_domains: ["a.example"]}}`.
- [ ] **Step 2:** `cd runtime-js && node --test test/tinfoil.test.mjs`. Expected FAIL.
- [ ] **Step 3:** Always send `external_web_access: false`. In the description, say the answer is built from search results and that reading a page is `tinfoil_web_fetch`.
- [ ] **Step 4:** Rerun; PASS.
- [ ] **Step 5:** Commit `Keep answer-mode search from opening pages (pid-0g0f)`.

### Task 4: The fetch tool declares its own request

**Files:**
- Modify: `runtime-js/src/approvals.ts`
- Modify: `runtime-js/src/builtins/tinfoil/websearch.ts`
- Test: `runtime-js/test/tinfoil.test.mjs`, `core/pidroid-core/tests/tinfoil_web_tools.rs`

**Interfaces:**
- Produces: `export function readsPages(request: Request, pages: string[]): Request` in `approvals.ts` (adds `always_ask: true` and `pages`)
- Produces, internal to `websearch.ts`: `pageUrls(urls: string[]): string[] | undefined`, the normalized hrefs, or `undefined` if any is not `http(s)`, has credentials or a trailing-dot host. Used by both `declare` and `execute`.

- [ ] **Step 1: Failing JS tests.** Split `web_tools_declare_a_net_request_and_untrusted_content`: search declares as now; fetch with `{urls: ["HTTPS://A.example/p q"]}` declares
  `[{verb: "call", path: "/net/https/sh.tinfoil.websearch/mcp", args: {method: "POST", url: "https://websearch.tinfoil.sh/mcp", always_ask: true, pages: ["https://a.example/p%20q"]}}]`; an unfetchable URL declares `[]`. In `tinfoil_web_fetch_reads_pages_and_reports_failures`, assert the server receives the normalized hrefs and a URL with credentials sends nothing. Replace the two `agentSays` assertions on `tinfoil_web_fetch` with: it returns `undefined` (the Rust rows show the addresses in full; the agent's line is length-capped).
- [ ] **Step 2: Failing Rust tests** in `tinfoil_web_tools.rs`:
  - Replace `an_always_grant_for_a_search_covers_a_fetch` with `a_search_grant_never_covers_a_fetch`: same setup and two `Always` answers (the grant rows 2.1.0 writes); then expect `Parked`, exactly one pending card for `tinfoil_web_fetch`, `card_details` equal to `[("url", "https://a.example/p")]`, `always_allowed` false. `Deny(Once)`; the result contains `CapabilityDenied` and `web.requests()` gained nothing.
  - In `a_search_asks_first_and_shows_the_query`, change the fetch row: `agent_says` `None`, fields `[("url", "https://a.example/p")]` (assert per tool).
  - Add `a_2_1_0_fetch_card_answered_late_asks_again`: file the 2.1.0 request directly (`agent.broker()` or the test hook used by neighbouring tests; unmarked `POST /mcp`, tool `tinfoil_web_fetch`, same task), answer it `Allow(Once)`, gate the marked request for that task and expect `Ask` with a different approval id. If the agent exposes no broker handle, write this one in `broker.rs` with `Broker::gate`.
- [ ] **Step 3:** `cd runtime-js && npm run build && node --test test/tinfoil.test.mjs`; then prefill the base cache (`docs/agent-memory/prefilled-base-cache.md`) and `cd ../core && mise exec -- cargo nextest run -p pidroid-core --features test-hooks --test integration tinfoil_web_tools::`. Expected FAIL.
- [ ] **Step 4:** Give each tool its own `declareCapabilities`. Fetch: `[]` without a key or when `pageUrls` is `undefined`, else `[readsPages(netRequest("POST", `${origin}/mcp`), pages)]`. `execute` sends `pageUrls(args.urls)`. `says` covers search only. Fetch description: the user is asked before every fetch, sees each address, and the approval is for that call only; pages are loaded by Tinfoil's web-search service, not by the phone. Update the file header comment to match.
- [ ] **Step 5:** Rerun Step 3; PASS. Also `npm test` in `runtime-js`, and `mise exec -- cargo nextest run -p pidroid-core --features test-hooks --test integration ext_tool_origin::`.
- [ ] **Step 6:** Commit `Ask for every Tinfoil page fetch (pid-0g0f)`.

### Task 5: Device check, tickets

**Files:**
- Modify: `ui/integration_test/app_test.dart` (`web_search_asks_first`)
- Modify: `.tickets/pid-0g0f.md`, `.tickets/pid-tfxo.md`

- [ ] **Step 1:** Extend the journey. After the search card: answer a search with scope `Always`, label `Allow`; an attestation card follows; `Deny` it (nothing leaves the device); deny any repeat. Load `tinfoil_web_fetch` with `tool_search`, call it with two long addresses, and expect one card containing `read 2 web pages through websearch.tinfoil.sh` and both addresses in full; `ValueKey('scope-1h')` and `ValueKey('scope-conversation')` absent; `Deny`. In `finally`, revoke the grants the journey made (`g.grants()` / `g.revokeGrant(id)`) besides removing the key.
- [ ] **Step 2:** `UI_ONLY=set_key_boots,web_search_asks_first KEEP_LOGCAT=/tmp/pid-0g0f.log scripts/emulator-selftest.sh ui` (run.cloud, mock model). Expected `SELFTEST DONE` with no failures. Take a screenshot of the fetch card if the run is repeated by hand. Then `runcloud android list --json` prints `[]`.
- [ ] **Step 3:** Record in `pid-tfxo` what the emulator cannot show without a real Tinfoil key: a successful attestation followed by the sealed `POST /mcp` going out under the card's lease with no second card; real fetch results and redirect behaviour; whether chat completions honour `external_web_access: false`. Task 1's lease test stands in for the first.
- [ ] **Step 4:** Run `scripts/tk close pid-0g0f`; file the follow-ups under Open decisions and "Other findings" after searching existing tickets (`tickets` skill).
- [ ] **Step 5:** Commit `Check the fetch card on a device and close pid-0g0f`.

## Open decisions

1. **Lasting grants for fetch.** This plan offers none, so a research task asks once per fetch call. The alternative is per-site grants, accepting that redirects cannot be checked.
2. **Lasting grants made on a 2.1.0 fetch card** are `POST /mcp` grants and keep covering search (never fetch). They could be revoked at upgrade by the approval's recorded tool; this plan leaves them.
3. **Answer mode without page access.** It could instead keep page access and ask every time (mark its request too). This plan turns page access off.
4. **Public extension API.** The Tinfoil built-in already imports `approvals.ts` internals (`declareCapabilities`, `netRequest`), and manifest templates cannot express its declarations, so by owner decision 35 it is core today. `readsPages` adds to that. Making Tinfoil stand alone needs a public dynamic-declaration API: a separate ticket.
5. **Installed extensions and `pages`** (Review Focus 1). Refusing `args` on placeholder `net` paths in the manifest and filler would close it.

## Other findings (not fixed here)

- `schedule_create`: a reminder and an agent run with a `prompt` share `write /schedules/<conversation>`, so a "This conversation" or "1 hour" grant from a reminder card covers later unattended, paid runs. Same kind of flaw; needs its own ticket.
- `git updatePullRequest`: a lasting grant on `PATCH …/pulls/<n>` covers every later update of that pull request. `git push`: a lasting grant covers later pushes of any branch (force push and delete still ask). Covered by the card's "every kind of change" note.
- No escalation found: results-mode search (after this change), the attestation `GET` (shared by search, fetch and status; read only; a path grant ignores the nonce), `tinfoil_status` (declares nothing), MCP tools (one path per server and tool), `request_grant` (grants what its card names, and refuses always-ask requests), file tools, `open_url`, `share`, `notify`.
- Grants are per address, not per tool, by design (`docs/release/known-limits.md`). `web_fetch` page grants ignore the query string (same document, "A site you allow can be used to send data away").

## Product decisions on the card (product manager, 2026-12-25)

These replace the card line in Global Constraints and add to Tasks 2, 4 and 5.

1. The allow button reads "Allow once", as on the local network card.
2. The card line: `tinfoil_web_fetch wants to send this page address to websearch.tinfoil.sh and read the page`, or
   `… send these <n> page addresses to websearch.tinfoil.sh and read the pages`. Rewording to fit is fine; keep "send"
   and the host.
3. Every address shows in full, never cut. If the card limits length, refuse a longer address with an error the agent
   can read. Test with an address at the limit.
4. Test that a 2.1.0 search "Always" grant leaves the first fetch asking.
5. The fetch tool description says each call asks, and that several pages in one call need one card.
6. Release note (in the ticket and PR, not `docs/CHANGELOG.md`): "Tinfoil page fetches now ask each time. A
   permission given for web search no longer covers them."
7. Emulator: a search allowed with Always, then a fetch that still shows the card. What needs a real Tinfoil key goes
   on the owner's phone checks (`pid-tfxo`).

## Architect's required changes (approved to build with these, 2026-12-25)

These win over the tasks above and over the product card line where they differ.

1. The card states only what Rust knows. Keep the `method` and `url` rows and add one row per page after them,
   labelled `tool says it reads`. The line attributes the pages to the tool and keeps "send" and the host:
   `tinfoil_web_fetch wants to send a request to websearch.tinfoil.sh, and says it will read this page`
   (or `… read these <n> pages`). This replaces "one `url` row per page and nothing else".
2. Extension manifests refuse `pages`, including templates with a placeholder path (whose args are only checked once
   filled). Test both.
3. Update the architecture spec, the section with the request steps (around lines 399 to 408): the `pages` argument,
   and that the Once lease also covers the call's plain request.
4. Lease rule, general: a marked request's own lease covers the same call's unmarked request with the same method and
   url, with or without pages. So `an_always_ask_lease_without_pages_covers_only_its_own_text` is replaced by a test
   of the general rule. `pages` stays neutral in Rust, with no mention of Tinfoil.

Open decisions: 1, 2 and 3 as proposed (name 1 and 3 in the PR text). 4: ticket. 5: covered by change 2. Ticket the
`schedule_create` finding, tagged security.
