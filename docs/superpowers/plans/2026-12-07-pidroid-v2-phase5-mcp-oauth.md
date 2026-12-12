# PiDroid v2 Phase 5 (MCP OAuth) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

> **Amended after the Anytype phase (2026-12-08).** The Anytype MCP phase ([plan](2026-12-08-pidroid-v2-anytype-mcp.md), [design](../specs/2026-12-08-pidroid-v2-anytype-mcp-design.md) "Phase 5 relationship") ran before this plan and took `mcp.json` v3, `SaveEffect.auth_changed`, journey J47 and `ui` 38. This block overrides the refresh note below where they differ; the values in the body are already changed to match.
>
> 1. **D10 becomes v4.** `CONFIG_VERSION = 4`; v3 and older are refused with the unchanged "delete the data directory" error. Task 2's tests: `previous_versions_refused` covers v3 (the Anytype phase's shape, with a `kind: anytype` entry), v2 and v1; the "a version this build does not read" probe is `Version(5)`; `v3_round_trip` becomes `v4_round_trip` and includes an Anytype entry (`{"kind":"anytype","package":…,"tier":…}`, `url: null`).
> 2. **`McpAuth` already exists** as `#[serde(tag = "kind", rename_all = "lowercase", rename_all_fields = "camelCase")] enum McpAuth { Token { header, prefix }, Anytype { package, tier } }` (`core/pidroid-core/src/mcp/config.rs`). Task 2 adds only `OAuth { client_id: Option<String> }`, which serializes as `"kind":"oauth"` with `clientId`, and keeps `anytype`.
> 3. **`SaveEffect.auth_changed` already exists** (an Anytype tier or package change, saved `fresh`). P11 extends it to a kind or client-id change and drops its own definition.
> 4. **Task 9** excludes `kind: anytype` from its 401 recording: an Anytype 401 means "reconnect the bridge" (it goes to `AnytypeLink`), never `NeedsSignIn`. The "`auth: null` server answering a Bearer 401" rule never matches it, since its auth is not null.
> 5. **Task 10's `fresh_tokens` and `Refresher` skip bindings with method `anytype_bridge`.** The Anytype key lives in `EgressSecrets`' memory-only layer; there is no refresh, and the bridge is the renewal.
> 6. **Task 11** gives an Anytype server no `AuthProvider` and no `mcp_unauthorized`.
> 7. **`UiMcpServer.auth_kind` gains `anytype`** (P6, Task 8). The sheet's `Authentication` choice never offers it: Anytype is added through `Add Anytype` only.
> 8. **Journeys become J48 and J49, and the `ui` count 40** (37 at Phase 4 end + the Anytype phase's J47 + J48 + J49). `all` is 48 at Phase 4 end, not 46.
> 9. **`policy.db` stays at 8** (P14); the Anytype phase added no column (its notice kind is stored by name).

> **Refreshed after Phase 4 (2026-12-07).** Phase 4 Tasks 1–7 are committed (HEAD `d2883a6`); Task 8 is in progress. This plan was checked against that code and the Phase 4 plan's Global Constraints and Preflight rulings (F5, F30), and `.superpowers/sdd/2026-12-07-pidroid-v2-phase6-calendar/preflight.md` (F1). What changed here:
>
> 1. **`mcp.json` goes to version 3, not 2.** Phase 4 Task 4 already made it version 2 (`readOnlyAuto`, `pins`; `config.rs` `CONFIG_VERSION = 2`). The `auth` tag changes the format again, so D10, Values, Task 2 and the commit message say 3. Version 2 and older are refused with the "delete the data directory" error. No migration code (`CLAUDE.md`, pre-release data policy).
> 2. **`policy.db` is at 8** (Phase 4 Task 6: `args_text`; `policy/schema.rs` `VERSION = 8`), not 7. Phase 5 adds no column: its new notice and audit kinds are stored as names, so it stays at 8 (P14). **If an implementer finds Phase 5 needs a change, it takes 9 and Phase 6 (calendar, planned as 9) must take 10:** update the Phase 6 plan then.
> 3. **MCP tools ask by default** (Phase 4 Task 4, F5): "Allow read-only tools without asking" is an opt-in on the server page, pinned to tool and instructions digests. D17 is reworded. J48 (was J47) already turns the toggle on (step 3a); the Expected "no card" line now says so. A save that changes the auth kind or client id now also drops the server's read-only opt-in, pins and grants (P11 amended): a different account is a different server.
> 4. **Phase 4's MCP egress rules are accounted for** (`egress/mcp.rs`, `egress/mod.rs`, Task 4 fix rounds 1–3): Rust reads the JSON-RPC message the way pi-mcp does (`SseScanner` port), watches every endpoint body including redirected ones, refuses a redirect from one configured server's endpoint onto another's (and taints the first), and sends the token only on an unpinned hop to the exact endpoint URL. Consequences, noted in Tasks 3, 9 and 11: the sign-in's auth requests never follow redirects and never touch these rules; the 401 record is taken only on the endpoint hop itself (never on a redirect-followed or pinned hop); a 401 on an observed request (`tools/list`, `initialize`) must not leave the server tainted or its answer unread after the retry (new test `retry_after_401_observed_normally`).
> 5. **Phase 4 Task 6 card changes** (`args_text`, pinned IP, `site_label`/`domain_label`, "Once" on a site grants 1 hour): Phase 5 files no approval card of its own and adds no `Params` or card text, so nothing here changes. The one MCP card it meets is the `tools/call` card, which already shows the sent args.
> 6. **Phase 4 Task 8 (arming and the overlay shield)** is referenced by its planned names (`ui/lib/trusted/arming.dart`: `Arming.delay` 600 ms, `ArmedButtons`; `ui/lib/trusted/shield.dart`: `CardShield.acquire/release`; they may not exist yet). Task 13's sign-in confirm sheet (the one place Phase 5 asks the user to approve something) holds the shield and arms `Continue`; the MCP server page already holds the shield from Phase 4 and keeps it. Task 14's journeys wait `Arming.delay` plus one frame before tapping `Continue`.
> 7. **Upstream re-checked 2026-12-07:** `@earendil-works/pi-mcp` and `@earendil-works/pi-ai` are still **1.8.0** on npm (pi-mcp modified 2026-12-03); nothing changed for the cited `dist/oauth` files. The MCP specification clone is still at `1df64b2` (2026-12-06, revision 2026-07-28); GitHub was not reachable from this session, so the upstream `main` head was not re-read. Re-run `npm view` and re-read the authorization page when Task 1 starts.
> 8. Journey ids and counts are unchanged: Phase 4 ends at `ui` 37 and `all` 46, so Phase 5's 39 and J47–J48 stand. *(Superseded by the Anytype amendment above: `all` 48, journeys J48–J49, `ui` 40.)*

**Goal:** The user signs in to a hosted MCP server from Settings → MCP servers. Rust discovers the server's authorization server, identifies PiDroid to it, runs PKCE with the RFC 9207 `iss` check, keeps the tokens and renews them inside egress. It finds out from a 401 that a server needs a sign-in and asks the user, never the agent.

**Architecture:**

- **The flow is a Rust port of pi-mcp 1.8.0's `./oauth`** (D4, and [Decision O1](#o1-the-owners-question-a-js-flow-with-placeholder-tokens) on the owner's question). pi-mcp's JS stays out of the bundle (the `build.mjs` ban stays). It is the reference for every step, and in Node it is the oracle for a shared vectors file.
- **It reuses 2h's pieces:** PKCE, `random_token`, the listener with an `iss` rule added, the `SignInSession` with a second target, the `Refresher` with a second kind of key, and `AuthHttp` with a new `discovered` client that reaches origins found at runtime, over https and public addresses only.
- **Egress reads every 401 from a configured MCP endpoint.** It records the challenge and the server's sign-in state. The runtime's pi-mcp `AuthProvider` hook asks `mcp_unauthorized`. Rust decides from what it saw itself whether to renew and retry, or to ask the user.
- **The runtime keeps sending `Authorization: Bearer pidroid-secret:mcp-<server>`.** JS never holds a token, a code, a verifier or `state`.

**Tech Stack:** Rust 1.97.0 (`pidroid-core`, `test-support`). pi-mcp **1.8.0**: the pinned version and the latest on npm. The design checked 2026-12-07 that nothing under `packages/mcp/src/oauth` changed on `main` after it; the refresh note above re-checked the npm versions after Phase 4's tasks 1–7. The planner re-read `dist/oauth/{flow,discovery,auth-provider,provider,sign-in,types}.js` and `dist/transports/streamable-http.js` for this plan. MCP specification revision **2026-07-28**. Node test runner for `runtime-js`, Flutter 3.50.1 widget and integration tests. No new dependency.

**Spec:** [`2026-12-07-pidroid-v2-phase5-mcp-oauth-design.md`](../specs/2026-12-07-pidroid-v2-phase5-mcp-oauth-design.md), referred to below as "the design". The design binds every task: Design, Security, Copy, Testing and Review focus. Its abbreviations (`PMO`, `PM`, `SPEC`, `CORE`) are used here too.

**Inputs:**

- `CLAUDE.md`: upstream first, dependencies, the pre-release data policy, the testing cadence, autonomy.
- [Upstream research, section A](../decisions/2026-12-07-upstream-research-phases-5-9.md).
- The [2h plan](2026-12-07-pidroid-v2-phase2h-sign-in.md) for the session, listener, refresh and journey patterns.
- The [2i plan](2026-12-07-pidroid-v2-phase2i-provider-keys.md), which is in progress and is **assumed landed** (see [2i interfaces](#2i-interfaces-this-plan-depends-on)).

---

## Decisions (owner may override)

### O1. The owner's question: a JS flow with placeholder tokens

**Question.** Could PiDroid run upstream's `@earendil-works/pi-mcp/oauth` flow as it is, in JS, instead of porting it? Egress would swap real tokens for placeholders in token-endpoint answers, and swap them back in requests, so tokens never enter JS. This is a middle path between the design's Rust port and a separate JS "core" process. The JS core process is not worth building for this alone: it is Phase 11's trusted actor, and the owner's plan keeps secrets in the Rust kernel even then.

**What the middle path would need**, read from pi-mcp 1.8.0 and PiDroid's fetch path:

1. **Can egress intercept the token answer reliably? Only with new machinery, and only for known endpoints.**
   - `tokenRequest` reads `response.text()` and runs `JSON.parse` whatever the `Content-Type` (`PMO/flow.js` L112–L117). Egress would have to buffer every answer from a token endpoint whole and rewrite it as JSON, whatever its declared type. Today egress streams bodies chunk by chunk through `fetch_read` (`CORE/shims/globals.js` L1371–L1395), and its contract is that "responses are passed to JS as received" (`CORE/egress/mod.rs` L5–L6).
   - **Error bodies reach JS verbatim.** A non-2xx answer that is not an OAuth error becomes `OAuthError("server_error", "HTTP <status>: <text>")` (`PMO/flow.js` L122–L123). An AS that echoes the refresh token in an error page hands it to JS. Egress would have to scrub every known token value from every byte of every such answer, not just the JSON fields.
   - **Refresh.** The refresh grant posts `refresh_token` in a form body (`PMO/flow.js` L152–L155). Egress refuses any placeholder in a body today (`CORE/egress/secrets.rs` L263–L264, "is not allowed in the request body"). The middle path needs a new substitution site: a form field, on a token endpoint only.
   - **Which hop is a token endpoint?** JS chooses the URL (`metadata.token_endpoint`, from JS's own discovery). If egress trusts JS's choice, a compromised runtime can aim the real code or refresh token at any endpoint it names. That is the mix-up attack, run from inside. If egress does not trust it, Rust must discover and validate the metadata itself. That is most of the port, plus the interception.
2. **Does the flow need a token's real value in JS? It needs identity, not value.**
   - Nothing decodes a JWT. `id_token` is parsed and stored, never read (`PMO/types.js` L99). Expiry comes from `expires_in`.
   - The flow does compare tokens. `adaptOAuthProvider` skips a refresh when `context.token !== current` (`PMO/flow.js` L336–L339). `createMcpAuthProvider` refreshes only when the stored token still equals the stale one (`PMO/auth-provider.js` L33).
   - With one fixed placeholder per server, every comparison says "unchanged". Two concurrent 401s would then each refresh with the same rotating refresh token, and the second gets `invalid_grant`, which throws the grant away. Placeholders would have to be versioned per token, and egress would map old versions.
   - **The code and the PKCE verifier would be in JS.** `pkce()` makes the verifier in JS (`PMO/flow.js` L61–L66). Rust's listener would have to hand the code to `completeMcpSignIn`, because pi-mcp's callback server needs `node:http` (`PMO/callback.js` L1). A code plus its verifier can be redeemed by anyone. A compromised runtime could send both out through any reach it has, such as a granted `net:` origin or a `tools/call` argument, and the attacker gets real tokens. Closing that needs a code placeholder too, swapped in a body, on an endpoint only Rust can name.
3. **Where would the metadata and the `iss` and mix-up checks live? In JS, where they protect nothing.**
   - pi-mcp checks `iss` at the exchange (`PMO/flow.js` L244–L251) and the issuer at discovery (`PMO/discovery.js` L91–L97), both in JS. A compromised runtime skips them.
   - For egress to substitute the code and refresh token only at the right endpoint, Rust needs its own validated copy of the AS metadata and its own record of the expected issuer. Rust would run discovery twice, or trust JS.
   - There is a further cost. Discovery GETs from JS go through the runtime's `fetch`, so each is an ordinary `net:` hop to an origin the server chose. A sign-in that Settings starts has no tool call, so it gets no card and is refused (`CORE/egress/mod.rs` L38–L45). Egress would need a new "sign-in fetch" mode whose reach JS describes. That breaks the anti-goal "A request whose destination JS chose".
4. **What does the Rust port have that the middle path loses?**
   - Every check in the design's table "Where PiDroid is stricter than pi-mcp": PKCE refused when the list is absent, `resource` always sent, `state` then `iss` before `error`, the exact issuer match, no http on loopback, and no CIMD without `iss`. The middle path runs upstream as it is, so it inherits upstream's relaxations; patching vendored code is the alternative to porting that `CLAUDE.md` rules out.
   - **Rust decides on a 401 itself.** With the JS flow, the runtime decides when to refresh and when to drop tokens (`invalidateCredentials("tokens")` on `invalid_grant`, `PMO/flow.js` L316–L318). Rust only executes what JS asks.
   - **A strict, short-lived SSRF client** with no `localhost` exception and IP literals checked. The runtime's `fetch` keeps the `localhost` exception for its own reasons (`CORE/egress/ssrf.rs` L163–L175).
   - **The runtime does not need to be running** to sign in or to renew. 2h's refresh needs no runtime round trip either.
   - **Shims.** The JS flow needs `node:crypto`'s `createHash` (`PMO/client-settings.js` L6), `Buffer` (`PMO/flow.js` L53, L63) and a `node:http` stub. The bundle check in `runtime-js/build.mjs` L225–L233 would have to be lifted for `pi-mcp/dist/oauth/`.

**Ruling: the design's Rust port (D4).** The middle path keeps tokens out of JS only if Rust also discovers and validates the metadata, names the token endpoint, holds the code, versions the placeholders, rewrites and scrubs answers, and substitutes inside bodies. That is more Rust than the port, and it is new egress surface (body substitution, response rewriting) that every other hop would then sit next to. What the middle path saves is the protocol logic: about 600 lines of pi-mcp that are mostly pure functions. The plan ports those and pins them to upstream with the parity vectors (Task 4), so a pi-mcp change shows up as a failing test.

**Cost if wrong:** PiDroid carries about 1,500 lines of Rust for OAuth that upstream also maintains. Each later MCP authorization revision is ported by hand. The parity vectors catch drift only in the pure functions, not in the flow's order. If Phase 11's trusted actor ever runs JS that may hold secrets, this flow could move there with pi-mcp as it is, and the Rust port would be deleted.

### The design's rulings (each adopted unless marked)

| # | Ruling | Cost if wrong |
|---|---|---|
| D1 | CIMD ships in code behind `PIDROID_MCP_CIMD_URL` (unset); DCR is the working default. | An AS that drops DCR before a document is hosted needs a pre-registered client id. |
| D2 | An optional `Client ID` field: a public client, redirect `http://127.0.0.1/callback` on any port; it beats CIMD and DCR. | An AS that pins the port cannot be used with a pre-registered id. |
| D3 | No client secrets; a DCR answer's `client_secret` is dropped. | ASes that accept only confidential clients cannot be used. |
| D4 | The flow runs in Rust; pi-mcp's `./oauth` is a reference and an oracle only (O1). | See O1. |
| D5 | No PRM: the server's origin is the AS. **Narrowed (P3):** only when every PRM candidate is a miss. | A few servers sign in that a strict client would refuse. |
| D6 | No `authServerMetadataUrl` override. | A server advertising the wrong AS cannot be used until it is fixed. |
| D7 | 401: Rust observes, JS asks, Rust decides; at most one forced renewal per access token. | A flapping server shows `Sign in again` early; one tap fixes it. |
| D8 | Confirm the AS host in trusted UI before the browser opens. | One extra tap per sign-in. |
| D9 | AS endpoints are always https. The local-network flag lifts the address filter only for the server's own origin. | Home-lab ASes must share the server's origin. |
| D10 | `mcp.json` goes to version **4** (Phase 4 made it 2, the Anytype phase 3) and refuses version 3 and older; the secrets format stays 3. | A test device deletes its data dir. |
| D11 | `offline_access` is added when the AS lists it, with `prompt=consent`. No retry without it (P9). | An AS that refuses the scope fails the sign-in. |
| D12 | MCP renews 30 s before expiry (pi-mcp `REFRESH_SKEW_MS`). | A slow network sends a token that expires in flight; the 401 path renews it. |
| D13 | An `iss` mismatch ends the sign-in. | None known. |
| D14 | The agent never starts a sign-in; it gets the tool-error text and the user gets an Inbox notice. | One more step for the user. |
| D15 | The issuer is compared exactly. **Amended (P2)** for the no-PRM fallback. | A server whose PRM and AS differ by a slash fails; pi's trim is a one-line change. |
| D16 | Expired means "no access token" for every `oauth` credential. | A provider credential with access and no refresh counts as usable; none exists. |
| D17 | Read-only auto-allow and pins stay Phase 4's (opt-in, off for a new server, pinned to digests); a sign-in or sign-out bumps the generation, so the pins are compared with the signed-in list and a mismatch drops the opt-in. Phase 5 adds no auto-allow. | None: Phase 4 ruled "ask by default". The owner item about "Ask before every tool" is closed. |

### Planner decisions

| # | Question | Ruling | Cost if wrong |
|---|---|---|---|
| P1 | Which `MCP-Protocol-Version` do the discovery GETs send? The design says `2026-07-28`, citing `PMO/discovery.js` L46–L51. | `2025-11-25`, pi-mcp 1.8.0's `LATEST_PROTOCOL_VERSION` (`PM/protocol/types.js` L1), which is what that code sends. This is a design defect; parity wins. | A server that keys its PRM on `2026-07-28` answers a 4xx, and discovery falls back to the root path. |
| P2 | The no-PRM fallback's expected issuer. | The server's origin serialized **without** a trailing slash (`https://host`), which is what RFC 8414 issuers look like. The design's D15 reason ("Rust keeps the listed string") has no listed string here. A listed issuer is still compared exactly. | An AS on the origin whose issuer is `https://host/` fails the fallback. |
| P3 | Does a PRM that fails validation fall back to the origin, as pi-mcp does (`PMO/discovery.js` L111–L114 catches every non-`TypeError`)? | No. Only a miss (4xx or 502 at every candidate) falls back. A PRM that is not a JSON object, has a bad `resource` or `authorization_servers`, or fails `selectResource` fails the sign-in (`the sign-in service's details are not valid`). This is marked as a difference in the vectors. | A server with a broken PRM and a working origin AS cannot sign in. |
| P4 | Which challenge makes a server need a sign-in? | Only a `Bearer` challenge. `parse_www_authenticate` reads `Bearer` and `DPoP` as pi-mcp does (parity), but a `DPoP`-only challenge sets no state: PiDroid does not support DPoP (design non-goal). | A DPoP-only server shows `Not reachable` instead of `Sign in needed`. |
| P5 | `invalid_client` or `unauthorized_client` on refresh. | Store the expired shape **without** `meta.clientId`, `registration` and `redirectUri` for a `dcr` client. The design keeps `meta`, so its "reuse a stored DCR client" rule would reuse the client the AS just rejected. Preset and CIMD clients keep theirs. | A preset id the AS revoked is retried at the next sign-in; the user edits it. |
| P6 | `UiMcpServer.state` values. The design adds `sign-in-needed` and `signed-in`. | `state` gains only `sign-in-needed`. A `signed-in` state would hide `connecting`, `connected` and `failed`, which a signed-in server still has. New fields: `auth_kind` (`none`, `token`, `oauth`, and `anytype` from the Anytype phase, never offered in the sheet), `auth_host: Option<String>`, `sign_in_need: Option<String>` (`sign-in`, `sign-in-again`, `more-access`). Flutter shows `Signed in at <host>` beside the connection line. | One more field than the design. |
| P7 | Where does `McpPlan` live (left to the planner)? | In `mcp/oauth/`, which holds the MCP knowledge: rules, discovery, client identity, the token answer and `McpMeta`. `signin/session.rs` gains `Target::Mcp(McpPlan)` and stays generic. | A move is a rename. |
| P8 | Cancel while discovery runs, before a session exists. | `App::start_mcp_sign_in` runs under 2h's `sign_in_start` lock and holds a `CancellationToken`. `cancel_mcp_sign_in_start()` (frb) cancels it, and the start returns `AppError::Failed("Sign-in cancelled.")`. | None known. |
| P9 | Retry without `offline_access` when the AS refuses it (D11 leaves it open)? | No (YAGNI). | One AS family fails; a later fix adds the retry. |
| P10 | Order inside `start`: discovery, then the listener, then client identity. | The listener binds before DCR, because DCR registers this sign-in's exact `http://127.0.0.1:<port>/callback`. | None known. |
| P11 | Does changing the server's `auth` kind or client id delete its credential? | Yes, as a URL change does (`SaveEffect.auth_changed`, which the Anytype phase already added for a tier or package change; this plan extends it and does not redefine it). A token and a sign-in never coexist under `mcp-<server>`. **Amended after Phase 4:** `auth_changed` also makes the save `fresh` in `App::save_mcp_server` (`app.rs`, the `fresh` flag): the server's `mcp:<name>/*` grants, read-only opt-in and pins go, as for a URL change, because a different account or client sees different tools. | A user who edits the client id signs in again and turns the read-only toggle on again. |
| P12 | The Inbox notice's action. | `UiNotice` gains `mcp_server: Option<String>`. The card for `McpSignInNeeded` has a `Sign in` button that starts the same finding, confirm and browser steps as the row action. The Inbox is trusted UI (D14 holds). | None known. |
| P13 | Journeys (design J46–J48). | **Two journeys, J48 and J49**, numbered after the Anytype phase's J47 (originally J47 and J48, after 2i's J46, the highest id in `app_test.dart` and `user-journeys.md` once 2i lands). The design's J48 (renewal) becomes J48's last step: the mock arms `expires_in` 31, so the next request is inside the 30 s margin and renews without any wait. The design's J46–J48 numbering collides with 2i's J46 (a design defect). | About 1.5 minutes per `ui` run; renewal on the device is proven by the mock's refresh count, not by a separate journey. |
| P14 | `policy.db` and new kinds. | It stays at version **8** (Phase 4 Task 6 took it from 7; a Phase 5 change would take 9 and move Phase 6 to 10). `NoticeKind::McpSignInNeeded` and `AuditKind::{McpSignIn, McpSignInRefresh}` are stored as names (`(kind, detail)`), as 2h's `SignIn` was. | None for users. |
| P15 | A mid-phase run (design Constraints). | Task 12: `scripts/test.sh` and the `ui` suite after the Rust flow, refresh and runtime hook, before Flutter. | About 40 minutes. |
| P16 | Rust error kinds for MCP refusals. | New `EgressError::McpSignInNeeded(String)` and `McpSignInRefreshFailed(String)` with the design's `mcp_sign_in_needed` and `mcp_sign_in_refresh_failed` texts. 2h's `SignInExpired` stays for providers. | None known. |

### 2i interfaces this plan depends on

The plan assumes 2i has landed (its Task 11 committed). It uses these 2i interfaces, and nothing else from 2i:

- `Egress::check_placeholders(&self, req, bindings, on_route) -> Result<Claim, EgressError>`, which runs `hop_claim` first. An `mcp-*` binding has `provider() == None`, so an MCP hop's claim is `key: None`. MCP endpoints are never on a model route (2i Q5: a provider and an MCP server never share an origin), so no `x-pidroid-provider` tag is needed or allowed there. Task 9 asserts that.
- `PreparedRequest.provider_tag: Option<String>`. Any new `PreparedRequest { .. }` literal sets it to `None`.
- `Registry::provider_origins()`, which the MCP save uses to refuse a provider's origin (2i A6, A7). An MCP sign-in does not change it, and discovered AS origins are not saved origins.
- 2i Task 0's `store_sign_in` checks the cancel before `put_credential`. Task 8 reuses that path for MCP.
- `audit_refusal` records claim refusals (2i P15). This plan adds no claim cases.
- **J46 `provider_shared_origin`** and the `ui` count of **37**; the Anytype phase's J47 makes it 38. Phase 5 makes it **40**.

If 2i has not landed when Task 1 starts, the implementer stops and reports.

---

## Global Constraints

### Carried

- **Plans 1a–2i's Global Constraints apply unchanged:**
  - exact pins;
  - build Rust from `core/`;
  - the runcloud CLI on API 36 for the emulator, never the MCP upload tools (`CLAUDE.md`);
  - an frb API without data enums or `u64`;
  - frb output (`cd ui && flutter_rust_bridge_codegen generate`) and Pigeon output are committed.
- **Commits name every touched file by explicit path,** never `git add -A`. Other agents work on this branch. Every commit message ends with exactly:

  ```
  Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
  Claude-Session: https://claude.ai/code/session_01UCJ3BEvm8CKanFQsWqijrP
  ```
- **Testing cadence:** each task runs only the tests in its steps. `scripts/test.sh` and the emulator suites run only in Tasks 12 and 15.
- **Environment:**
  - Rust: `export CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0`.
  - Flutter, Gradle, `scripts/test.sh` or the emulator: `export PATH=$HOME/.cache/pidroid-flutter/3.50.1/flutter/bin:$PATH ANDROID_HOME=/opt/android-sdk ANDROID_NDK_HOME=/opt/android-sdk/ndk/30.0.16248370`.
  - No second Android build tree and no `--release` Android build.
- **Test-hook tests:** `cd core && cargo nextest run -p pidroid-core --features test-hooks --test <name>`.
- **Journeys:** happy paths only, numbered after J47 (the Anytype phase).
- **Phase 4's constraints that reach this phase** (its Global Constraints and Preflight rulings F5, F30): Rust stays the only boundary and every adversarial test asserts Rust-side evidence only; MCP tools ask by default and the read-only toggle is the user's opt-in, outside any card; trusted UI that grants or raises something holds `CardShield`, and approval cards arm their buttons (`Arming.delay`, 600 ms); build the `pidroid-runtime` child binaries before any `cargo nextest` run that starts an agent (Phase 4 F10; `scripts/test.sh` does it). Journeys wait `Arming.delay` plus one frame before a tap on `Allow`, `Deny`, `Install`, `Always` or this phase's `Continue`.
- **Review order** (2f ruling 2): the whole-branch review and its fix wave run after Task 14, before Task 15.

### From the design (verbatim values)

- **Rust is the only security boundary.** Discovery, registration, PKCE, `state`, `iss`, the listener, the exchange, refresh and storage run in Rust. Kotlin opens the browser and holds the `shortService`, as in 2h.
- **Tokens never leave Rust.** JS, Kotlin, Flutter, logs, audit rows, exports and Diagnostics never see an access token, a refresh token, a code, a PKCE verifier or `state`.
- **No request whose destination JS chose.** Discovery, registration, the token exchange and refresh go only where Rust's discovery found, from the server URL the user typed in trusted UI. Rust builds the authorize URL.
- **One sign-in at a time, app-wide** (2h C14 extends to MCP).
- **Dependencies:** none new (crate, npm, Dart, Android). Reuse `reqwest`, `url`, `sha2`, `base64`, `getrandom`, `hyper`, androidx.browser 1.10.0.
- **No migration code.** `mcp.json` goes to version 4; `keys/secrets.sealed` stays at format 3, `config/providers.json` at 1 and `policy.db` at 8 (P14).

### Values

| What | Value |
|---|---|
| `mcp.json` `CONFIG_VERSION` | 3 (Phase 4 left it at 2) |
| `auth` shapes | `{"kind":"token","header":"<h>","prefix":"<p>"}`, `{"kind":"oauth","clientId":null\|"<id>"}`, `null` |
| Client id | at most 256 visible ASCII characters |
| Credential method | `mcp_oauth`, under the secret `mcp-<server>`, slot `authorization` / `Bearer ` |
| `meta` keys (non-secret) | `issuer`, `tokenEndpoint`, `clientId`, `registration` (`preset`\|`cimd`\|`dcr`), `redirectUri`, `resource`, `serverUrl` |
| `expires_ms` | `now + expires_in·1000`, or `i64::MAX` without `expires_in` |
| Redirect | `http://127.0.0.1:<port>/callback`, port 0 (ephemeral) or a reused DCR client's port |
| PKCE | 32 bytes, S256 (2h's `pkce`) |
| Session timeout | 5 minutes (2h) |
| Refresh margin (MCP) | 30 s; 2h's providers keep 5 minutes |
| Auth requests | https only; strict resolver (no `localhost` exception); IP literals checked; no redirects; 64 KiB answers; 15 s per request; 60 s for all of discovery |
| Discovery headers | `Accept: application/json`, `MCP-Protocol-Version: 2025-11-25` (P1) |
| Recorded 401 window for `mcp_unauthorized` | 60 s, current generation only |
| DCR body | `{client_name:"PiDroid", redirect_uris:[<exact loopback URI>], grant_types:["authorization_code","refresh_token"], response_types:["code"], token_endpoint_auth_method:"none", application_type:"native", scope?}` |
| CIMD conditions | `PIDROID_MCP_CIMD_URL` set; `client_id_metadata_document_supported: true`; `token_endpoint_auth_methods_supported` contains `none`; `authorization_response_iss_parameter_supported: true` |
| Test origins (test-hooks only) | `https://mcp.test`, `https://as.test` → the mock |
| Journey count | 37 (2i) + J47 (Anytype) + J48 + J49 = 40 |

### Copy

The design's Copy table is binding, word for word. This plan adds:

| Where | Text |
|---|---|
| Inbox notice title (`McpSignInNeeded`) | `MCP server needs you to sign in` |
| Inbox notice button (P12) | `Sign in` |
| Start cancelled during discovery (P8) | `Sign-in cancelled.` (2h's snackbar) |

## Review Focus

These are inputs and conditions the design implies but its test list does not pin, most likely first. Each has a test in the task that owns the code.

1. **A server whose PRM, metadata or token answer is huge, slow or not JSON.** The sign-in fails with `the answer was not understood` or `timed out`, and no partial credential is stored. *Task 5: `oversized_and_garbage_answers`.*
2. **The user edits a signed-in server: renames the description, toggles "On my local network", changes the URL or the client id.** Description and the toggle keep the sign-in. URL, client id and kind delete it (P11), and the generation bumps. *Task 2: `edits_keep_or_drop_sign_in`.*
3. **Two servers on one AS, both signed in, one signs out.** The other keeps its credential and keeps working. Each `mcp-<server>` refreshes under its own lock. *Task 10: `two_servers_one_as`.*
4. **A sign-in started while the agent is stopped.** It completes and stores. The server connects when the agent next runs, without another sign-in. *Task 8: `sign_in_without_runtime`.*
5. **An AS that answers the token request with `token_type: "Bearer"` in any case, `expires_in` as a string, or `scope: ""`.** Accepted as pi-mcp's `parseOAuthTokens` accepts them (`PMO/types.js` L87–L101); `scope: ""` keeps the requested scope. *Task 7: `token_answer_lenient_shapes`.*

---

## File structure

| Path | Change | Task |
|---|---|---|
| `core/test-support/src/mock_provider/mcp_oauth.rs` (new), `core/test-support/src/{mock_provider.rs,mcp.rs,lib.rs}`, `core/pidroid-core/src/jni/{mod.rs,debug.rs}` | mock AS, `/mcp-oauth`, challenge mode, debug ops, test origins | 1 |
| `core/pidroid-core/src/mcp/config.rs`, `src/secrets/mod.rs`, `src/mcp/oauth/{mod.rs,meta.rs}` (new), `src/mcp/mod.rs`, `src/app.rs` (MCP save effects), `tests/{mcp_config.rs,secrets.rs,export.rs,signin_refresh.rs}` | `mcp.json` v4, the credential, D16 | 2 |
| `core/pidroid-core/src/egress/{auth_http.rs,ssrf.rs}`, `tests/signin_mcp_http.rs` (new) | `AuthHttp::discovered` | 3 |
| `core/pidroid-core/src/mcp/oauth/rules.rs` (new), `tests/mcp_oauth_rules.rs` (new), `tests/fixtures/mcp-oauth-vectors.json` (new), `runtime-js/test/mcp-oauth-parity.test.mjs` (new) | pure rules, parity | 4 |
| `core/pidroid-core/src/mcp/oauth/discovery.rs` (new), `tests/signin_mcp_discovery.rs` (new) | discovery | 5 |
| `core/pidroid-core/src/mcp/oauth/client.rs` (new), `src/app.rs` (`mcp_cimd_url`), `tests/signin_mcp_client.rs` (new) | client identity | 6 |
| `core/pidroid-core/src/signin/listener.rs`, `src/mcp/oauth/token.rs` (new), `tests/signin_listener.rs`, `tests/mcp_oauth_rules.rs` | the `iss` rule, the token answer | 7 |
| `core/pidroid-core/src/signin/session.rs`, `src/ui/signin.rs`, `src/ui/api/{mod.rs,types.rs}`, `src/app.rs`, `src/policy/audit.rs`, `src/frb_generated.rs`, `ui/lib/src/rust/**`, `tests/signin_mcp_app.rs` (new) | the MCP target, `App` calls, frb API | 8 |
| `core/pidroid-core/src/egress/{mod.rs,mcp.rs}`, `src/mcp/{mod.rs,host.rs}`, `src/policy/mod.rs`, `src/ui/inbox.rs`, `tests/{mcp_egress.rs,mcp_http.rs,ui_inbox.rs}` | the 401 observation, sign-in state, `mcp_config`, the notice | 9 |
| `core/pidroid-core/src/signin/refresh.rs`, `src/egress/{mod.rs,secrets.rs}`, `src/mcp/oauth/token.rs`, `tests/signin_mcp_refresh.rs` (new) | refresh in egress | 10 |
| `core/pidroid-core/src/mcp/host.rs`, `runtime-js/src/builtins/mcp-http/{index.ts,servers.ts}`, `runtime-js/test/mcp-http.test.mjs`, `core/pidroid-core/tests/{signin_mcp_refresh.rs,mcp_http.rs}` | `mcp_unauthorized`, the `AuthProvider` | 11 |
| `docs/testing/user-journeys.md` ("Last runs") | mid-phase run | 12 |
| `ui/lib/settings/{mcp_servers_page.dart,mcp_server_sheet.dart,sign_in_sheet.dart}`, `ui/lib/inbox/*` (the notice card), `ui/lib/gateway/{gateway.dart,rust_gateway.dart}`, `ui/test/{fake_gateway.dart,mcp_servers_page_test.dart,sign_in_sheet_test.dart,inbox_test.dart}`, `ui/integration_test/app_test.dart` (J32's sheet step) | Flutter | 13 |
| `ui/integration_test/app_test.dart`, `docs/testing/user-journeys.md` | J48, J49 | 14 |
| `docs/testing/user-journeys.md`, this plan, `docs/superpowers/plans/2026-12-07-pidroid-v2-phase5-mcp-oauth-rulings.md` (new), `docs/superpowers/specs/2026-11-24-pidroid-v2-architecture-design.md` | phase end | 15 |

---

### Task 1: The mocks, the test origins and the debug ops

**Files:**
- Create: `core/test-support/src/mock_provider/mcp_oauth.rs`.
- Modify: `core/test-support/src/mock_provider.rs` (routing, `MockProvider` methods), `core/test-support/src/mcp.rs` (`McpTestConfig.challenge`), `core/pidroid-core/src/jni/mod.rs` (test origins), `core/pidroid-core/src/jni/debug.rs` (debug ops).

**Interfaces:**
- **Consumes:** `MockProvider`, `reply`, `Resp`, 2h's `s256` pattern (`mock_provider/oauth.rs`), `mock_provider/mcp.rs`'s MCP answers.
- **Produces:**
  - `pub struct McpOAuthConfig { pub prm: Prm, pub issuer_path: Option<String>, pub metadata: Meta, pub iss: Iss, pub cimd: bool, pub dcr: bool, pub pkce: Option<Vec<String>>, pub scopes_supported: Vec<String>, pub challenge_scope: Option<String>, pub challenge_resource_metadata: bool }` with `Prm { AtPath, AtRoot, None, Garbage }`, `Meta { Rfc8414, Oidc, OidcAppend }`, `Iss { On, Off, Wrong }`. `Default` gives `AtPath`, no issuer path, `Rfc8414`, `On`, no CIMD, DCR on, `Some(vec!["S256"])`, `["mcp.read","offline_access"]`, no challenge scope, `resource_metadata` on.
  - `pub enum McpOAuthArm { InvalidGrant, InvalidClient, ServerError, Stall(Duration), WrongTokenType, ExpiresIn(i64), NoExpiresIn, NoRefreshToken, InsufficientScope, Revoke }`. Each applies once, except `ExpiresIn` and `NoExpiresIn`, which hold until re-armed. `InsufficientScope` makes the next MCP request get a 403 `insufficient_scope` with scope `mcp.write`. `Revoke` makes every live access token stop working.
  - `MockProvider::{configure_mcp_oauth(McpOAuthConfig), arm_mcp_oauth(McpOAuthArm), mcp_oauth_counts() -> McpOAuthCounts { registrations, exchanges, refreshes, metadata_paths: Vec<String>, last_registration: Option<Value>, last_token_form: Option<HashMap<String,String>> }}`. `last_token_form` has `code`, `code_verifier` and `refresh_token` replaced with `<set>`.
  - Routes on the mock (one origin; `https://mcp.test` and `https://as.test` both rewrite to it):
    - `/.well-known/oauth-protected-resource/mcp-oauth` and `/.well-known/oauth-protected-resource`, per `Prm`: `{"resource":"https://mcp.test/mcp-oauth","authorization_servers":["https://as.test<issuer_path>"],"scopes_supported":[…]}`;
    - the three AS metadata paths, per `Meta` and `issuer_path`. The metadata holds `issuer`, `authorization_endpoint` `https://as.test/oauth/authorize`, `token_endpoint` `https://as.test/oauth/token`, `registration_endpoint` (when DCR is on), `response_types_supported:["code"]`, `code_challenge_methods_supported` (per `pkce`; absent when `None`), `token_endpoint_auth_methods_supported:["none"]`, `client_id_metadata_document_supported`, `authorization_response_iss_parameter_supported` (true for `On` and `Wrong`) and `scopes_supported`;
    - `POST /oauth/register`, `GET /oauth/authorize` (an `Allow` page whose link carries `code`, `state` and, per `Iss`, `iss`), and `POST /oauth/token`. The token route checks PKCE, `resource`, `client_id` and the exact `redirect_uri`. Refresh tokens rotate. Tokens are named `mcp-access-<n>` and `mcp-refresh-<n>`;
    - `/mcp-oauth`: the `/mcp` MCP answers (`echo`, `add_note`). A request without a live access token issued for resource `https://mcp.test/mcp-oauth` gets 401 with `WWW-Authenticate: Bearer resource_metadata="https://mcp.test/.well-known/oauth-protected-resource/mcp-oauth"` (plus `scope="…"` when `challenge_scope` is set).
  - `McpTestConfig.challenge: Option<String>`: the `WWW-Authenticate` value on its 401 (`require_bearer`).
  - `jni/mod.rs`: `MOCK_MCP_OAUTH_ORIGIN = "https://mcp.test"` and `MOCK_AS_ORIGIN = "https://as.test"`, added to `origin_rewrites` beside `MOCK_MCP_ORIGIN`.
  - Debug ops: `mockArmMcpOAuth {arm, expiresIn?}` (the arm names in snake case) and `mockMcpOAuthCounts` → `{registrations, exchanges, refreshes}`.

- [ ] **Step 1: Write the failing tests** in `mock_provider/mcp_oauth.rs` `mod tests`:
  - `metadata_paths_follow_issuer`: with `issuer_path: Some("/t")`, `Meta::OidcAppend`, only `/t/.well-known/openid-configuration` answers 200, and its `issuer` is `https://as.test/t`.
  - `token_checks_pkce_resource_redirect`: a code exchanged with a wrong verifier, a missing `resource` or another `redirect_uri` gets `400 invalid_grant`; the right one gets `{access_token, token_type:"Bearer", expires_in:3600, refresh_token, scope}`.
  - `refresh_rotates`: the old refresh token is refused after one use.
  - `resource_needs_live_token`: `/mcp-oauth` without a token gets 401 with the `resource_metadata` challenge; with a live token it answers `initialize`; after `Revoke` it gets 401.
  - `iss_modes`: the `Allow` link carries `iss=https://as.test` (`On`), no `iss` (`Off`), or `iss=https://evil.test` (`Wrong`).
  - In `core/test-support/src/mcp.rs` `mod tests`: `challenge_on_401` returns the configured header.
- [ ] **Step 2: Run them and confirm they fail.** `cd core && cargo nextest run -p test-support`. Expected: FAIL (no module).
- [ ] **Step 3: Implement** the module, the routing (before the 2h OAuth routes), the `MockProvider` methods, `challenge`, the two test origins and the two debug ops.
- [ ] **Step 4: Run the tests.** The same command, plus `cargo nextest run -p pidroid-core --features test-hooks --test mcp_http` (J32's mock is unchanged). Expected: PASS.
- [ ] **Step 5: Commit.** `git add core/test-support/src/mock_provider/mcp_oauth.rs core/test-support/src/mock_provider.rs core/test-support/src/mcp.rs core/test-support/src/lib.rs core/pidroid-core/src/jni/mod.rs core/pidroid-core/src/jni/debug.rs && git commit -m "test(mock): an MCP authorization server, an OAuth-protected MCP endpoint and their debug ops"` (footer).

---

### Task 2: `mcp.json` version 4, the `mcp_oauth` credential and "expired means no access" (D10, D16, P11)

**Files:**
- Create: `core/pidroid-core/src/mcp/oauth/mod.rs`, `core/pidroid-core/src/mcp/oauth/meta.rs`.
- Modify: `core/pidroid-core/src/mcp/config.rs`, `src/mcp/mod.rs` (`pub mod oauth`), `src/secrets/mod.rs` (`is_expired`, `prepare`), `src/signin/refresh.rs` (only the refusal of an empty refresh, for built-ins), `src/app.rs` (the MCP save's effects); tests `core/pidroid-core/tests/{mcp_config.rs,secrets.rs,export.rs,signin_refresh.rs}`.

**Interfaces:**
- **Consumes:** `OAuthCredential`, `Credential::Oauth`, `SecretBinding`, `SaveEffect`, `secret_name`.
- **Produces:**
  - `config.rs`: `CONFIG_VERSION = 4`. Keep Phase 4's `McpServer.read_only_auto` and `pins` (and `McpPins`) and the Anytype phase's `McpAuth::Anytype` and nullable `url` as they are. Add `OAuth { client_id: Option<String> }` to the existing `McpAuth` (`#[serde(tag = "kind", rename_all = "lowercase", rename_all_fields = "camelCase")]`, so `"kind":"oauth"` with `clientId`); `McpAuth::for_header` returns `Token`. `check` refuses a client id that is empty, longer than 256 bytes or not visible ASCII, with `Client ID must be at most 256 visible characters`.
  - `binding(s)`: for `OAuth`, the slot `authorization` / `Bearer ` and `method: "mcp_oauth"`; for `Token`, as today (`api_key`).
  - `SaveEffect.auth_changed: bool` (exists since the Anytype phase; extend it): the kind or the client id changed. The caller deletes `mcp-<server>` and bumps the generation, and treats the save as `fresh` like a URL change (grants revoked, `forget`, read-only opt-in and pins cleared; P11 amended). Today `app.rs` computes `fresh = old.is_none() || effect.url_changed || stale` and `header_changed` compares whole `McpAuth` values; both must follow the new enum, and a `Token` header edit stays `header_changed` only.
  - `pub const MCP_OAUTH_METHOD: &str = "mcp_oauth"` in `mcp/oauth/mod.rs`.
  - `meta.rs`: `pub struct McpMeta { pub issuer: String, pub token_endpoint: String, pub client_id: String, pub registration: Registration, pub redirect_uri: String, pub resource: String, pub server_url: String }`, `pub enum Registration { Preset, Cimd, Dcr }`, `McpMeta::to_map(&self) -> BTreeMap<String, String>` and `McpMeta::from_map(&BTreeMap<String, String>) -> Option<McpMeta>`. The keys are those in Values.
  - `OAuthCredential::is_expired` becomes `self.access.is_empty()` (D16). `SecretStore::prepare` accepts a `mcp_oauth` credential on an `mcp-*` binding whose method is `mcp_oauth`.
  - The `Refresher` still refuses a **built-in** credential with an empty refresh token. MCP is Task 10.

- [ ] **Step 1: Write the failing tests.**
  - `mcp_config.rs`:
    - `v4_round_trip`: four servers with `token`, `oauth` (`clientId: null` and `"abc"`), `anytype` (`url: null`) and `null` serialize to the Values shapes and read back equal;
    - `previous_versions_refused`: a version-3 file (the Anytype phase's shape, with a `kind: anytype` entry), a version-2 file (Phase 4's shape, with `readOnlyAuto` and `pins`) and a version-1 file give `McpError::Version(3)` / `Version(2)` / `Version(1)` and the "delete the data directory" text; the existing `config_roundtrip_and_version_refused` asserts `Version(4)` as "a version this build does not read", which is now the current one, so it asserts `Version(5)` instead, and its `Version(1)` case stays;
    - `v4_keeps_read_only_pins`: a server with `readOnlyAuto: true` and `pins` round-trips with `auth.kind = oauth`;
    - `client_id_rules`: an empty id, 257 bytes, or one with a space is refused with the text;
    - `edits_keep_or_drop_sign_in` (Review Focus 2): description and `localNetwork` edits give `SaveEffect::default()`; a URL, kind or client-id change sets `url_changed` or `auth_changed`; an `auth_changed` save clears `readOnlyAuto` and `pins` (P11);
    - `oauth_binding`: slot `authorization`/`Bearer `, method `mcp_oauth`, origin the URL's.
  - `secrets.rs`:
    - `mcp_oauth_prepare` accepts on `mcp-x` and refuses `mcp_oauth` on a `provider-*` binding;
    - `expired_means_no_access`: access set and refresh empty is not expired; the expired shape is expired, for a built-in and for `mcp_oauth`.
  - `export.rs` `export_mcp_oauth_has_no_token`: an exported archive's `mcp.json` holds `"kind":"oauth"` and no `mcp-access-` text anywhere.
  - `signin_refresh.rs`: the existing tests pass unchanged (run, not edited).
  - App-level (`mcp_config.rs` `kind_change_deletes_credential`, through `App::save_mcp_server`): a server with a stored `mcp_oauth` credential whose client id changes loses `mcp-<server>`, its read-only opt-in and grants, and its generation bumps.
- [ ] **Step 2: Run them and confirm they fail.** `cd core && cargo nextest run -p pidroid-core --features test-hooks --test mcp_config --test secrets --test export`. Expected: FAIL.
- [ ] **Step 3: Implement** the enum, the version, `check`, `binding`, `auth_changed` and its handling in `app.rs`, `McpMeta`, `is_expired` and `prepare`. Fix every `McpAuth { header, prefix }` use (`grep -rn "McpAuth" core/pidroid-core/src core/pidroid-core/tests`); `ui/api` keeps `auth_header` until Task 8.
- [ ] **Step 4: Run the tests.** The same command plus `--test signin_refresh --test mcp_http --test mcp_egress`. Expected: PASS.
- [ ] **Step 5: Commit** `git add` the Files list (and each file the grep touched) `&& git commit -m "feat(mcp): mcp.json version 4 with a sign-in kind; an MCP sign-in is a sealed mcp_oauth credential"` (footer).

---

### Task 3: `AuthHttp::discovered` (design "Auth requests and SSRF", D9)

**Files:**
- Modify: `core/pidroid-core/src/egress/auth_http.rs`, `core/pidroid-core/src/egress/ssrf.rs` (a strict mode).
- Create: `core/pidroid-core/tests/signin_mcp_http.rs`.

**Interfaces:**
- **Consumes:** `SsrfResolver`, `is_blocked`, `rewrites`, `client`, `tls_config`, `MAX_ANSWER`.
- **Produces:**
  - `SsrfResolver::strict(dns_overrides) -> SsrfResolver`: like `new`, without the `localhost` exception.
  - `AuthHttp` builds two more clients at `new`: `strict` (the strict resolver) and `open` (unfiltered, for a local-network server's own origin).
  - `pub struct AuthScope { pub server_origin: String, pub local_network: bool }` and `AuthHttp::discovered(self: &Arc<Self>, scope: AuthScope) -> DiscoveredHttp`.
  - `DiscoveredHttp::allow(&mut self, url: &Url)` adds its origin. `get_json(&self, url: &str) -> Result<AuthAnswer, AuthHttpError>` sends `Accept: application/json` and `MCP-Protocol-Version: 2025-11-25` (P1). `post(&self, url: &str, body: AuthBody) -> Result<AuthAnswer, AuthHttpError>`. Every request checks, in order:
    1. https (`NotPublic` otherwise);
    2. the origin is allowed (`OriginNotAllowed`);
    3. an IP-literal host is refused when `is_blocked` (`NotPublic`);
    4. the remaining 60 s budget (`Timeout`).
    Then it applies the test-hooks rewrites and sends: no redirects, 15 s per request, 64 KiB cap.
    The client is `open` only when `local_network` is set and the origin is `server_origin`; otherwise `strict`. No credentials, cookies or extra headers.
  - **Redirects (Phase 4).** These clients never follow one: a 3xx is an answer, so none of `egress/mcp.rs`'s redirect rules (pinned hops, the refusal of a redirect onto another server's endpoint, the taint) can apply to a sign-in request, and none of them sends the MCP token. The auth requests do not go through `Egress::fetch_open`.
  - `AuthHttpError::NotPublic` (Copy: `<server> points to an address PiDroid does not contact`).
  - Test-hooks only: `AuthHttp::with_mcp_timeouts(per_request, budget)`. A rewritten origin may target `http` loopback, as for 2h's hosts.

- [ ] **Step 1: Write the failing tests** in `signin_mcp_http.rs` (each against the mock through `https://as.test`):
  - `refuses_http`: `http://as.test/x` gives `NotPublic`, and the mock saw nothing;
  - `refuses_private_targets`: `https://localhost/`, `https://127.0.0.1/`, `https://[::1]/`, `https://10.0.0.1/`, `https://169.254.169.254/`, and a name that a DNS override maps to `192.168.1.2`, each refused before any connection;
  - `origin_not_allowed_until_allowed`;
  - `no_redirects`: a 302 comes back as an answer;
  - `answer_cap`: a 65 KiB body gives `TooLarge`;
  - `per_request_timeout` and `budget_spent` (with `with_mcp_timeouts(200ms, 500ms)`; a stalled route);
  - `local_network_own_origin_only`: with `local_network`, the server's own origin resolving to a private address is reached, and another origin resolving to one is refused;
  - `discovery_headers`: the mock recorded `accept: application/json` and `mcp-protocol-version: 2025-11-25`, and no `authorization` or `cookie`.
- [ ] **Step 2: Run and confirm they fail.** `cd core && cargo nextest run -p pidroid-core --features test-hooks --test signin_mcp_http`. Expected: FAIL.
- [ ] **Step 3: Implement** the strict resolver, the clients, `AuthScope`, `DiscoveredHttp` and `NotPublic`.
- [ ] **Step 4: Run** the same command plus `--test signin_exchange --test signin_refresh` (2h's `post` is unchanged). Expected: PASS.
- [ ] **Step 5: Commit** `git add core/pidroid-core/src/egress/auth_http.rs core/pidroid-core/src/egress/ssrf.rs core/pidroid-core/tests/signin_mcp_http.rs && git commit -m "feat(egress): a sign-in client for discovered origins: https, public addresses, no redirects"` (footer).

---

### Task 4: The pure rules and the parity vectors

**Files:**
- Create: `core/pidroid-core/src/mcp/oauth/rules.rs`, `core/pidroid-core/tests/mcp_oauth_rules.rs`, `core/pidroid-core/tests/fixtures/mcp-oauth-vectors.json`, `runtime-js/test/mcp-oauth-parity.test.mjs`.

**Interfaces:**
- **Produces** (`mcp/oauth/rules.rs`):
  - `pub struct Challenge { pub bearer: bool, pub resource_metadata: Option<Url>, pub scope: Option<String>, pub error: Option<String> }` and `pub fn parse_www_authenticate(h: Option<&str>) -> Challenge`. It follows `PMO/discovery.js` L20–L45: the scheme `bearer` or `dpop`, else everything is absent; field names in any case, quoted or bare; an empty value is absent. `bearer` is true only for the `Bearer` scheme (P4).
  - `pub fn prm_urls(server: &Url, challenged: Option<&Url>) -> Vec<Url>` (`PMO/discovery.js` L52–L62).
  - `pub fn as_metadata_urls(issuer: &str) -> Option<Vec<Url>>` (`buildAuthorizationServerDiscoveryUrls`, L69–L79).
  - `pub fn select_resource(server: &Url, prm_resource: &str) -> Result<String, ()>` (L141–L155).
  - `pub fn canonical_resource(server: &Url) -> String`: no fragment, and the trailing slash dropped unless the path is `/` (`SPEC/index.mdx` L217–L252).
  - `pub fn step_up_scope(granted: Option<&str>, challenged: Option<&str>) -> Option<String>` (`PMO/flow.js` L164–L169).
  - `pub fn pick_scope(challenged: Option<&str>, prm_scopes: Option<&[String]>, as_scopes: Option<&[String]>) -> Option<String>`: the challenge's scope, else the PRM's joined (an empty result falls through, as `||` does in `PMO/flow.js` L201), else none. Then `offline_access` is appended when `as_scopes` lists it and the scope does not have it (D11).
  - `pub enum IssError { Mismatch, Missing }` and `pub fn check_iss(expected: &str, advertised: bool, iss: &[&str]) -> Result<(), IssError>`: the design's four-row table. Two values are a mismatch. Exact bytes after form-decoding.
- **Vectors** (`mcp-oauth-vectors.json`): `{"wwwAuthenticate":[{header, expected}], "prmUrls":[{server, challenged?, expected}], "asMetadataUrls":[{issuer, expected}], "selectResource":[{server, resource, expected|"error"}], "stepUpScope":[{granted, challenged, expected}], "differences":[{case, piMcp, pidroid, why}]}`. `differences` holds: a resource with no PRM (pi-mcp `undefined`, PiDroid canonical); the issuer trailing slash; a `DPoP` challenge setting no state (P4); and an invalid PRM (pi-mcp falls back, PiDroid fails, P3).

- [ ] **Step 1: Write the failing tests.**
  - `mcp_oauth_rules.rs`:
    - `vectors_match`: reads the file and checks every row against the Rust function;
    - `iss_table`: the four rows, plus `["a","a"]` → `Mismatch`, `https://as.test/` vs `https://as.test` → `Mismatch`, a percent-encoded variant → `Mismatch`;
    - `pick_scope_order`: challenge beats PRM beats none, `[]` falls through, `offline_access` only when the AS lists it;
    - `canonical_resource_cases`: `https://h/mcp/` → `https://h/mcp`, `https://h/` → `https://h/`, `#f` dropped.
  - `mcp-oauth-parity.test.mjs` imports `parseWwwAuthenticate`, `buildAuthorizationServerDiscoveryUrls`, `selectResource` from `node_modules/@earendil-works/pi-mcp/dist/oauth/discovery.js` and `stepUpScope` from `…/flow.js`. It checks every non-`differences` row. For each `differences` row it asserts pi-mcp's value is `piMcp`, so an upstream change fails the test.
  - The vectors hold at least 12 headers, including `Bearer`, `bearer`, `DPoP`, `Basic`, quoted and bare values, `scope=""` and a bad `resource_metadata` URL. They hold 4 servers for `prmUrls`, 3 issuers (none, a path, a trailing slash) and 6 `selectResource` cases.
- [ ] **Step 2: Run and confirm they fail.** `cd core && cargo nextest run -p pidroid-core --test mcp_oauth_rules` and `cd runtime-js && node --test test/mcp-oauth-parity.test.mjs`. Expected: the Rust test FAILS. The Node test passes only once the file exists and its rows are right.
- [ ] **Step 3: Implement** `rules.rs`, and fill the vectors from pi-mcp's outputs in Node.
- [ ] **Step 4: Run** both commands and `cd runtime-js && npm test`. Expected: PASS.
- [ ] **Step 5: Commit** `git add core/pidroid-core/src/mcp/oauth/rules.rs core/pidroid-core/src/mcp/oauth/mod.rs core/pidroid-core/tests/mcp_oauth_rules.rs core/pidroid-core/tests/fixtures/mcp-oauth-vectors.json runtime-js/test/mcp-oauth-parity.test.mjs && git commit -m "feat(mcp): MCP sign-in rules ported from pi-mcp, with shared parity vectors"` (footer).

---

### Task 5: Discovery (design "Discovery", D5, P2, P3)

**Files:**
- Create: `core/pidroid-core/src/mcp/oauth/discovery.rs`, `core/pidroid-core/tests/signin_mcp_discovery.rs`.

**Interfaces:**
- **Consumes:** Task 3's `DiscoveredHttp`; Task 4's rules.
- **Produces:**
  - `pub struct AsMetadata { pub issuer: String, pub authorization_endpoint: Url, pub token_endpoint: Url, pub registration_endpoint: Option<Url>, pub scopes_supported: Option<Vec<String>>, pub token_auth_methods: Option<Vec<String>>, pub cimd_supported: bool, pub iss_supported: bool }`.
  - `pub struct Discovered { pub issuer: String, pub metadata: AsMetadata, pub resource: String, pub scope: Option<String>, pub prm_scopes: Option<Vec<String>> }`.
  - `pub enum SignInFail { NoSignInPage, DetailsInvalid, NoPkce, NotContacted, CannotRegister, OtherService, Answered { host: String, code: String }, Http(u16), TimedOut, NotUnderstood, Cancelled }` and `SignInFail::reason(&self, server: &str) -> String`, which gives the design's Copy failure texts (without the `Sign-in failed: ` prefix, which the session adds).
  - `pub async fn discover(http: &mut DiscoveredHttp, server: &Url, challenge: Option<&Challenge>, step_up_from: Option<&str>) -> Result<Discovered, SignInFail>`. The steps are the design's 1–6:
    1. Try the PRM candidates. A candidate that answers 4xx or 502 is a miss; every candidate missing means the AS is the origin, with the expected issuer `https://host` (P2, P3).
    2. Pick the first AS listed. `allow` its origin.
    3. Try the metadata URLs in order; a 4xx or 502 tries the next. None left: `NoSignInPage`.
    4. Validate:
       - the issuer is exact;
       - `code` is among the response types;
       - the endpoints are https;
       - the PKCE list is present and has `S256`, else `NoPkce`;
       - anything else that fails is `DetailsInvalid`.
       `allow` the endpoint origins.
    5. The resource: `select_resource`, or `canonical_resource` without a PRM.
    6. The scope: `pick_scope`, or `step_up_scope` when `step_up_from` is set.

- [ ] **Step 1: Write the failing tests** (against `MockProvider` with `configure_mcp_oauth`):
  - `prm_at_path`, `prm_at_root` (`metadata_paths` shows the path candidate first), `challenge_prm_first` (a challenged URL is the only PRM request);
  - `no_prm_uses_origin` (`Prm::None` and metadata on `https://mcp.test`: issuer `https://mcp.test`, resource `https://mcp.test/mcp-oauth`);
  - `invalid_prm_fails` (`Prm::Garbage` → `DetailsInvalid`, P3);
  - `resource_mismatch_fails`;
  - `issuer_with_path_order` (each `Meta` mode with `issuer_path: Some("/t")`: the recorded paths match `as_metadata_urls`);
  - `issuer_exact` (metadata issuer `https://as.test/` against listed `https://as.test` → `DetailsInvalid`);
  - `pkce_absent_refused`, `pkce_without_s256_refused` (both `NoPkce`);
  - `http_endpoint_refused` (`token_endpoint` `http://…` → `DetailsInvalid`);
  - `scope_order` and `step_up_union`;
  - `oversized_and_garbage_answers` (Review Focus 1): a 65 KiB PRM, a non-JSON metadata body and a stalled metadata route give `NotUnderstood`, `NotUnderstood` and `TimedOut`;
  - `private_as_refused`: an AS listed as `https://10.0.0.1/` gives `NotContacted`.
- [ ] **Step 2: Run and confirm they fail.** `cd core && cargo nextest run -p pidroid-core --features test-hooks --test signin_mcp_discovery`. Expected: FAIL.
- [ ] **Step 3: Implement** `discovery.rs`.
- [ ] **Step 4: Run** the same command. Expected: PASS.
- [ ] **Step 5: Commit** `git add core/pidroid-core/src/mcp/oauth/discovery.rs core/pidroid-core/src/mcp/oauth/mod.rs core/pidroid-core/tests/signin_mcp_discovery.rs && git commit -m "feat(mcp): find an MCP server's authorization server (RFC 9728, RFC 8414), stricter than pi-mcp where the spec says MUST"` (footer).

---

### Task 6: Client identity (design "Client identity", D1–D3)

**Files:**
- Create: `core/pidroid-core/src/mcp/oauth/client.rs`, `core/pidroid-core/tests/signin_mcp_client.rs`.
- Modify: `core/pidroid-core/src/app.rs` (`AppConfig::mcp_cimd_url()`: `option_env!("PIDROID_MCP_CIMD_URL")`, overridable in test-hooks builds as 2h's SIWC client id is).

**Interfaces:**
- **Consumes:** `Discovered`, `DiscoveredHttp`, `McpMeta`, `Registration`.
- **Produces:**
  - `pub struct ClientChoice { pub client_id: String, pub registration: Registration, pub redirect_uri: String }`.
  - `pub fn reusable_port(stored: Option<&McpMeta>, issuer: &str) -> Option<u16>`: the port of a stored `dcr` client's `redirect_uri` when its issuer equals `issuer`.
  - `pub async fn choose_client(http: &DiscoveredHttp, d: &Discovered, preset: Option<&str>, cimd_url: Option<&str>, stored: Option<&McpMeta>, port: u16) -> Result<ClientChoice, SignInFail>`. In order:
    1. **preset:** redirect `http://127.0.0.1:<port>/callback`;
    2. **CIMD:** the four conditions; `client_id` is the URL;
    3. **a stored `dcr` client:** same issuer and `reusable_port == Some(port)`;
    4. **DCR:** when there is a `registration_endpoint`; the Values body; `client_id` must be non-empty; `client_secret` is dropped (D3);
    5. otherwise `CannotRegister`.

- [ ] **Step 1: Write the failing tests:**
  - `preset_wins` (also over CIMD and a stored client);
  - `cimd_needs_all_four`: a table of 16 combinations, of which only all-true chooses CIMD and every other one registers;
  - `dcr_body`: `last_registration` equals the Values body with this port's exact URI and `application_type: "native"`;
  - `client_secret_dropped`;
  - `dcr_reuse_same_issuer_port`: no new registration;
  - `dcr_new_when_issuer_or_port_differs`;
  - `no_way_to_register`: DCR off, no preset, no CIMD → `CannotRegister`, whose reason is `<server> does not let PiDroid register. Enter a client ID in the server's settings.`
- [ ] **Step 2: Run and confirm they fail.** `cd core && cargo nextest run -p pidroid-core --features test-hooks --test signin_mcp_client`. Expected: FAIL.
- [ ] **Step 3: Implement** `client.rs` and `mcp_cimd_url`.
- [ ] **Step 4: Run** the same command. Expected: PASS.
- [ ] **Step 5: Commit** `git add core/pidroid-core/src/mcp/oauth/client.rs core/pidroid-core/src/mcp/oauth/mod.rs core/pidroid-core/src/app.rs core/pidroid-core/tests/signin_mcp_client.rs && git commit -m "feat(mcp): identify PiDroid to an MCP authorization server: client id, CIMD with iss only, else DCR"` (footer).

---

### Task 7: The `iss` rule in the listener and the token answer (D13; design "The sign-in session" 3–4)

**Files:**
- Modify: `core/pidroid-core/src/signin/listener.rs` (`Expect.iss`, `check_callback`), `core/pidroid-core/tests/signin_listener.rs`.
- Create: `core/pidroid-core/src/mcp/oauth/token.rs`. Its unit tests go in `tests/mcp_oauth_rules.rs`.

**Interfaces:**
- **Consumes:** `check_iss`, `IssError`.
- **Produces:**
  - `pub struct IssRule { pub expected: String, pub advertised: bool }` and `Expect.iss: Option<IssRule>` (`None` for 2h's providers; every 2h `Expect { .. }` literal gains `iss: None`).
  - `check_callback` order for a target with `iss: Some`:
    1. GET and the exact path, else 404, keep waiting;
    2. exactly one `state`, matching in constant time, else 400, keep waiting;
    3. `check_iss`: an error ends the sign-in, `Reject::Iss` (400 and the error page), and `error`, `error_description` and `error_uri` are not read;
    4. `error`: ends the sign-in, shown only when it matches `[a-z_]{1,64}`;
    5. exactly one non-empty `code`, else 400, keep waiting.
    The paste path calls the same function.
  - `token.rs`: `pub struct McpTokens { pub access: Zeroizing<String>, pub refresh: Option<Zeroizing<String>>, pub expires_in: Option<f64>, pub scope: Option<String> }` with a redacted `Debug`, and `pub fn parse_token_answer(status: u16, body: &[u8]) -> Result<McpTokens, TokenFail>`.
    - `TokenFail { OAuth(String /* code */), Http(u16), NotUnderstood }`.
    - Order as `PMO/flow.js` L112–L124: an OAuth `error` string in a JSON body is reported whatever the status; then a non-2xx is `Http`; then the checks.
    - The checks: `access_token` non-empty, at most 8 KiB of visible ASCII; `token_type` equal to `bearer` ignoring case; `expires_in` absent, null or `""`, or a finite number above 0 (strings parsed as `Number` does); `scope` `""` or null is absent; `refresh_token` optional.
    - Neither the error nor the `Debug` output carries body text.

- [ ] **Step 1: Write the failing tests.**
  - `signin_listener.rs`:
    - `iss_rows`: the four table rows through a real listener;
    - `iss_before_error`: `state` right, `iss` wrong, `error=access_denied` → ends as `OtherService`, and the page and the state carry no `access_denied`;
    - `state_before_iss`: a wrong `state` with a wrong `iss` keeps waiting;
    - `repeated_iss_mismatch`;
    - `paste_same_order`;
    - `providers_unchanged`: 2h's existing listener tests run unchanged.
  - `mcp_oauth_rules.rs`:
    - `token_answer_errors`: `400 {"error":"invalid_grant"}` → `OAuth("invalid_grant")`; `200 {"error":"invalid_client"}` → `OAuth("invalid_client")`; `502 text` → `Http(502)`; `200 not-json` → `NotUnderstood`;
    - `token_answer_checks`: `token_type: "mac"`, an empty access token, a 9 KiB access token, a space inside it, and `expires_in` 0, `-1` or `"abc"` each → `NotUnderstood`;
    - `token_answer_lenient_shapes` (Review Focus 5): `"BEARER"`, `expires_in: "3600"`, `scope: ""` and `refresh_token: null` are accepted, with scope `None`;
    - `token_debug_redacted`.
- [ ] **Step 2: Run and confirm they fail.** `cd core && cargo nextest run -p pidroid-core --features test-hooks --test signin_listener --test mcp_oauth_rules`. Expected: FAIL.
- [ ] **Step 3: Implement** `IssRule`, the order, `Reject::Iss` and `token.rs`.
- [ ] **Step 4: Run** the same command plus `--test signin_app --test signin_exchange`. Expected: PASS.
- [ ] **Step 5: Commit** `git add core/pidroid-core/src/signin/listener.rs core/pidroid-core/src/mcp/oauth/token.rs core/pidroid-core/src/mcp/oauth/mod.rs core/pidroid-core/tests/signin_listener.rs core/pidroid-core/tests/mcp_oauth_rules.rs` plus each file with an `Expect {` literal `&& git commit -m "feat(signin): RFC 9207 iss check before the code or an error is read; the MCP token answer"` (footer).

---

### Task 8: The MCP sign-in session, the `App` calls and the frb API (design "The sign-in session" 1–6, D8, P6, P8)

**Files:**
- Modify:
  - `core/pidroid-core/src/signin/session.rs` (`Target`);
  - `src/ui/signin.rs` (`start_mcp_sign_in`, `cancel_mcp_sign_in_start`, `sign_out_mcp_server`; the store path);
  - `src/ui/api/{mod.rs,types.rs}` (`UiSignIn.auth_host`, `UiMcpServer`, `UiMcpServerInput`, `UiNotice.mcp_server`);
  - `src/app.rs` (`mcp_servers` fills the new fields; the save takes `auth_kind`, `client_id`);
  - `src/policy/audit.rs` (`McpSignIn`, `McpSignInRefresh`);
  - `src/frb_generated.rs`, `ui/lib/src/rust/**` (generated);
  - `ui/lib/gateway/{gateway.dart,rust_gateway.dart}` and `ui/test/fake_gateway.dart`, signatures only, so Flutter builds.
- Create: `core/pidroid-core/tests/signin_mcp_app.rs`.

**Interfaces:**
- **Consumes:** Tasks 2–7; 2h's `SignInSession`, `Params`, `store_sign_in` (with 2i Task 0's cancel check), `end_sign_in`, `sign_in_start`, `watch_sign_in`, `finish_sign_in`, `cancel_sign_in`.
- **Produces:**
  - `session.rs`:
    - `pub(crate) enum Target { Provider { provider: &'static BuiltinProvider, method: &'static OAuthMethod }, Mcp(McpPlan) }`.
    - `pub(crate) struct McpPlan { pub server: String, pub generation: u64, pub discovered: Discovered, pub client: ClientChoice }`.
    - `Params.target` replaces `provider` and `method`.
    - For `Mcp`, the authorize URL is built from `authorization_endpoint` with `response_type=code`, `client_id`, `code_challenge`, `code_challenge_method=S256`, `redirect_uri`, `state`, `scope?`, `prompt=consent` (when the scope has `offline_access`) and `resource`. No `nonce`.
    - The exchange posts the form `grant_type=authorization_code`, `code`, `code_verifier`, `redirect_uri`, `client_id` and `resource` through `DiscoveredHttp` to `token_endpoint`, then `parse_token_answer`.
    - The stored credential: `method: "mcp_oauth"`; `scopes` the granted scope, else the requested one; `meta` from `McpMeta`.
  - `App::start_mcp_sign_in(self: &Arc<Self>, server: &str) -> Result<SignInStart, AppError>`, under `sign_in_start`:
    1. end a running sign-in (C14);
    2. take the stored challenge (Task 9 fills it; an empty record until then) and the server's `localNetwork`;
    3. discover;
    4. bind `127.0.0.1:<reusable_port or 0>`, retrying once on port 0 if the reused port is busy;
    5. `choose_client`;
    6. PKCE and `state`;
    7. `Expect { path: "/callback", state, iss: Some(IssRule { expected: issuer, advertised: iss_supported }), … }`;
    8. arm the timeout;
    9. audit `McpSignIn { server, outcome: "started", issuer_host }`.
    A `SignInFail` gives `AppError::Failed("Sign-in failed: <reason>")`.
  - On a stored sign-in: `auth: null` becomes `OAuth { client_id: None }`, the generation bumps, the server's sign-in state becomes `SignedIn` (Task 9's field; until then nothing), `mcpChanged` runs, and the audit outcome is `stored`.
  - `App::cancel_mcp_sign_in_start(&self)` (P8) and `App::sign_out_mcp_server(&self, server: &str) -> Result<(), AppError>`. The sign-out deletes `mcp-<server>`, keeps `auth.kind = oauth`, bumps the generation and runs `mcpChanged`.
  - frb (`ui/api/mod.rs`): `start_mcp_sign_in(server: String) -> Result<UiSignIn, UiError>`, `cancel_mcp_sign_in_start() -> Result<(), UiError>`, `sign_out_mcp_server(server: String) -> Result<(), UiError>`. The sign-in's own watch, finish and cancel are 2h's.
  - `UiSignIn.auth_host: Option<String>`: the authorize URL's host after IDNA (punycode for mixed scripts, as the card renderer shows hosts); `None` for providers. `provider_name` is the server name; `method_label` is `Sign in`.
  - `UiMcpServer` gains `auth_kind: String` (`none`, `token`, `oauth`, `anytype`; the sheet never offers `anytype`), `client_id: Option<String>`, `auth_host: Option<String>` (the stored `meta.issuer`'s host), `sign_in_need: Option<String>`, and `state` value `sign-in-needed` (P6). `auth_header` and `has_token` stay; for `oauth`, `has_token` means a non-empty access token.
  - `UiMcpServerInput` gains `auth_kind: String` (`none`, `token`, `oauth`) and `client_id: Option<String>`.

- [ ] **Step 1: Write the failing tests** in `signin_mcp_app.rs` (an `App` with the mock rewrites, the 2h helpers `allow`, `collect` and `within` copied as 2h's file has them):
  - `sign_in_happy_path`: add `s` at `https://mcp.test/mcp-oauth` with `oauth`, then `start_mcp_sign_in("s")`. The URL's host is the mock and its query holds `resource=https://mcp.test/mcp-oauth`, `code_challenge_method=S256`, `scope=mcp.read offline_access` and `prompt=consent`. `auth_host` is `as.test`. `allow` → `Done`. The stored credential has `method` `mcp_oauth` and `meta.issuer` `https://as.test`. `last_token_form` holds `client_id`, `resource`, `redirect_uri` and `code_verifier`. The audit rows `started` and `stored` name no token.
  - `null_auth_becomes_oauth`, and `generation_bumps_on_sign_in_and_out`.
  - `one_sign_in_at_a_time`: starting an MCP sign-in ends a running provider sign-in, and the reverse.
  - `cancel_during_discovery`: a stalled metadata route, then `cancel_mcp_sign_in_start` → `Sign-in cancelled.`, and no listener is bound.
  - `iss_mismatch_ends`: `Iss::Wrong` → `Failed` with `the answer came from another sign-in service`, and nothing stored.
  - `paste_path`: `finish_sign_in` with the `Allow` link's URL stores the same credential.
  - `failure_keeps_old_sign_in`: a signed-in server whose second sign-in fails (`InvalidGrant`) keeps its first credential.
  - `sign_out_keeps_kind`.
  - `sign_in_without_runtime` (Review Focus 4): with the agent stopped the sign-in stores; after `start_agent` the server reaches `connected`.
  - `no_token_exposure`: every `UiMcpServer`, `UiSignIn` `Debug`, audit row, notice and log line captured during `sign_in_happy_path` contains none of the mock's `mcp-access-`, `mcp-refresh-`, `code=` values, the verifier or `state`. This extends 2h's scan.
- [ ] **Step 2: Run and confirm they fail.** `cd core && cargo nextest run -p pidroid-core --features test-hooks --test signin_mcp_app`. Expected: FAIL.
- [ ] **Step 3: Implement** `Target`, the MCP branches, the `App` calls, the UI types and the audit kinds. Then `cd ui && flutter_rust_bridge_codegen generate`, and add the gateway signatures with `UnimplementedError` in the fake.
- [ ] **Step 4: Run** the same command plus `--test signin_app --test signin_refresh --test mcp_config --test mcp_http`, then `cd ui && flutter analyze`. Expected: PASS, no analyzer issue.
- [ ] **Step 5: Commit** `git add` the Files list `&& git commit -m "feat(signin): sign in to an MCP server from Settings, one sign-in at a time; frb API"` (footer).

---

### Task 9: The 401 observation, the sign-in state, `mcp_config` and the notice (design "Finding out that a server needs sign-in", P4, P12)

**Anytype amendment:** generalise the Anytype phase's 401 observer but exclude `kind: anytype` from the challenge recording; an Anytype 401 stays a bridge reconnect (`AnytypeLink`), never `NeedsSignIn`.

**Files:**
- Modify:
  - `core/pidroid-core/src/egress/mod.rs` (the response head, next to the `tools/list` observer);
  - `src/egress/mcp.rs` (`record_challenge`);
  - `src/mcp/mod.rs` (`McpState` challenge and sign-in state);
  - `src/mcp/host.rs` (`mcp_config` leaves out servers that need a sign-in, adds `auth`);
  - `src/policy/mod.rs` (`NoticeKind::McpSignInNeeded`);
  - `src/ui/inbox.rs` (the notice text, `mcp_server`);
  - `src/ui/signin.rs` (Task 8's `start_mcp_sign_in` reads the challenge);
  - tests `core/pidroid-core/tests/{mcp_egress.rs,mcp_http.rs,ui_inbox.rs,signin_mcp_app.rs}`.

**Interfaces:**
- **Consumes:** `McpState::{generation, bump, changed}`, `parse_www_authenticate`, the hop's `mcp_token` record, 2i's `Claim` (unchanged).
- **Produces:**
  - `mcp/mod.rs`:
    - `pub struct RecordedChallenge { pub status: u16, pub challenge: Challenge, pub token_hash: Option<[u8; 32]>, pub generation: u64, pub at_ms: i64 }`;
    - `pub enum McpNeed { SignIn, SignInAgain, MoreAccess }`, shown as `sign-in`, `sign-in-again`, `more-access`;
    - `pub enum McpAuthState { SignedIn, NeedsSignIn(McpNeed) }`;
    - `McpState::{record_challenge(server, RecordedChallenge), challenge(server) -> Option<RecordedChallenge>, auth_state(server) -> Option<McpAuthState>, set_auth_state(server, Option<McpAuthState>)}`.
    `set_auth_state` calls `changed()`. A bump clears both the challenge and the auth state.
  - Egress: an **endpoint hop** of the current generation that answers 401, or 403 whose challenge `error` is `insufficient_scope`, is recorded. The hop is the exact unpinned endpoint URL, the only hop that carries the token (`egress/mod.rs` docs, "MCP endpoints"); the record is taken from that hop's own response head, before any redirect. A 401 on a redirect-followed hop, a pinned hop or another path of the origin (`McpHop::OnOrigin`) is not recorded, and a redirect from this endpoint onto another configured server's endpoint is Phase 4's refusal and taint, with no record. Phase 4's `BodyWatch` also marks an observed request (`tools/list`, `initialize`) whose answer is not 2xx unreadable: that mark does not taint the server on its own, and Task 11 tests the retry. `token_hash` is the SHA-256 of the value substituted for `mcp-<server>` on that hop, or `None`. A hop elsewhere on the origin is not recorded. Then:
    - `auth: null` and a `Bearer` challenge → `NeedsSignIn(SignIn)` (P4);
    - `oauth` and a 403 `insufficient_scope` → `NeedsSignIn(MoreAccess)`;
    - an `oauth` 401 is left to Tasks 10–11.
  - `mcp_config`: a server in `NeedsSignIn`, or with `auth.kind = oauth` and no non-empty access token, is left out. An `oauth` entry has `"auth": "oauth"` and the placeholder header `authorization: Bearer pidroid-secret:mcp-<server>`.
  - A change into `NeedsSignIn` while an agent runs files one `McpSignInNeeded` notice `{server, need}`, unless one is open for the server. Signing in dismisses it. The text: title `MCP server needs you to sign in`; body `<server> needs you to sign in.` or `<server> needs more access. Sign in again to allow it.` (the `SignInAgain` body is the first one). `UiNotice.mcp_server` is set.
  - `UiMcpServer.state` is `sign-in-needed` and `sign_in_need` is set while in `NeedsSignIn`, or when `oauth` has no usable credential (`sign-in`, or `sign-in-again` for the expired shape).

- [ ] **Step 1: Write the failing tests.**
  - `mcp_egress.rs`:
    - `records_endpoint_401_only`: a 401 on the endpoint is recorded with its challenge, and a 401 on `https://mcp.test/other` is not;
    - `records_403_insufficient_scope`, and `ignores_403_other`;
    - `old_generation_not_recorded`: a 401 that lands after a bump is dropped;
    - `token_hash_of_substituted`;
    - `null_auth_bearer_needs_sign_in`, and `dpop_only_sets_nothing` (P4);
    - `redirect_hop_401_not_recorded`: the endpoint answers 302 to another path of its origin, which answers 401 → nothing recorded and no sign-in state; and a 302 onto a second configured server's endpoint (Phase 4's refusal) records nothing for either;
    - `mcp_hop_needs_no_provider_tag`: an MCP endpoint hop without `x-pidroid-provider` passes 2i's claim (2i interface check).
  - `mcp_http.rs`:
    - `needs_sign_in_left_out_of_config`: a server answering 401 `Bearer` drops out of `mcp_config` after the first connect, and Settings shows `sign-in-needed`;
    - `oauth_entry_has_auth_field`.
  - `ui_inbox.rs`:
    - `mcp_sign_in_notice_once`: two 401s → one notice, and no `McpUnreachable` notice for the same server (`mcp/host.rs` files one on a first connect failure; a server that needs sign-in must file only `McpSignInNeeded`; check the reporter in `mcp/host.rs` (L131–L195) before implementing);
    - `notice_texts`: both bodies, the title and `mcp_server`;
    - `notice_kinds_all`: `NoticeKind::ALL` (12 entries at HEAD, 13 with `McpSignInNeeded`) lists the kind, so `policy/mod.rs` `ALL` and any test that counts it change.
  - `signin_mcp_app.rs`:
    - `challenge_scope_used`: with `challenge_scope: Some("mcp.admin")`, a recorded challenge makes the authorize URL's scope `mcp.admin offline_access`;
    - `sign_in_dismisses_notice`.
- [ ] **Step 2: Run and confirm they fail.** `cd core && cargo nextest run -p pidroid-core --features test-hooks --test mcp_egress --test mcp_http --test ui_inbox --test signin_mcp_app`. Expected: FAIL.
- [ ] **Step 3: Implement** the recording, `McpState`'s fields, the `mcp_config` filter, the notice and `start_mcp_sign_in`'s use of the challenge.
- [ ] **Step 4: Run** the same command plus `--test egress --test egress_routes`. Expected: PASS.
- [ ] **Step 5: Commit** `git add` the Files list `&& git commit -m "feat(mcp): egress reads a server's 401 itself; a server that needs a sign-in leaves the agent's list and files a notice"` (footer).

---

### Task 10: Refresh inside egress (design "Refresh inside egress", D12, P5, P16)

**Anytype amendment:** `fresh_tokens`, the expired check and the `Refresher` skip bindings with method `anytype_bridge` (memory-only key, no refresh).

**Files:**
- Modify:
  - `core/pidroid-core/src/egress/secrets.rs` (`token_kind`);
  - `src/egress/mod.rs` (`fresh_tokens`, the expired check, the new errors);
  - `src/signin/refresh.rs` (the MCP key, margin and request; outcomes);
  - `src/mcp/oauth/token.rs` (the refresh form).
- Create: `core/pidroid-core/tests/signin_mcp_refresh.rs`.

**Interfaces:**
- **Consumes:** `TokenSource`, `Refresher`, `McpMeta`, `DiscoveredHttp`, `parse_token_answer`, `McpState::set_auth_state`.
- **Produces:**
  - `pub(crate) enum TokenKind { Provider(&'static BuiltinProvider, &'static OAuthMethod), Mcp { server: String } }` and `secrets::token_kind(b) -> Option<TokenKind>`. `tokens_method` stays as a wrapper for the provider arm. `fresh_tokens` and the expired check use `token_kind`.
  - The expired check: an `mcp-*` binding with an empty value → `EgressError::McpSignInNeeded("<server> needs you to sign in again in Settings → MCP servers.")`, audited.
  - `Refresher::access` for `Mcp`:
    - margin 30 s; `expires_ms == i64::MAX` never renews here;
    - an empty refresh token returns the access token as it is (D16);
    - otherwise it renews under the secret's lock, re-reading after the lock (2h's lock-and-reread).
  - The request: form `grant_type=refresh_token`, `refresh_token`, `client_id`, `resource`, to `meta.tokenEndpoint` only, through `AuthHttp::discovered(AuthScope { server_origin, local_network })` with only that origin allowed. A missing `refresh_token` in the answer keeps the old one; a missing scope keeps the granted one.
  - Outcomes:
    - `invalid_grant` → the expired shape with `meta`;
    - `invalid_client` and `unauthorized_client` → the expired shape without a `dcr` client's `clientId`, `registration` and `redirectUri` (P5);
    - each of these sets `NeedsSignIn(SignInAgain)` and refuses `McpSignInNeeded`;
    - a network failure, timeout or 5xx → `McpSignInRefreshFailed("Could not renew the <server> sign-in: <reason>. Try again.")`, with a 30 s backoff;
    - a refresh once sent completes and stores under `replace_if` (2h F1, F3).
    Audited as `McpSignInRefresh { server, outcome, issuer_host }`.
  - `pub(crate) fn Refresher::force_mcp(&self, server: &str, stale_hash: [u8; 32]) -> BoxFuture<Result<ForceOutcome, EgressError>>` with `ForceOutcome { Renewed, AlreadyNewer, NoRefresh, Refused }`, for Task 11. It renews once ignoring the margin, under the lock, only when the stored access token's hash equals `stale_hash`.

- [ ] **Step 1: Write the failing tests** (`signin_mcp_refresh.rs`; a signed-in server via Task 8's flow, `ExpiresIn` arms):
  - `renews_inside_margin`: `ExpiresIn(31)`, then one `tools/call` → one refresh, and the call reaches the server with `mcp-access-2`;
  - `outside_margin_no_renew`: `ExpiresIn(120)`;
  - `unknown_expiry_never_renews_early`: `NoExpiresIn`;
  - `one_renewal_for_concurrent_requests`: 5 parallel calls → `refreshes == 1`;
  - `rotated_refresh_stored`, and `missing_refresh_keeps_old`;
  - `dropped_request_still_stores`: the fetch is aborted mid-refresh, and the credential is still updated;
  - `invalid_grant_expires`: the next call is refused `mcp_sign_in_needed`, the state is `sign-in-again` and `meta` is kept;
  - `invalid_client_drops_dcr_client` (P5);
  - `server_error_backs_off`: one refusal `mcp_sign_in_refresh_failed`; a second call within 30 s sends no refresh;
  - `body_has_resource_and_client_id`, and `goes_only_to_stored_endpoint`: the metadata changed after sign-in is not read;
  - `two_servers_one_as` (Review Focus 3);
  - `providers_unchanged`: 2h's `signin_refresh.rs` runs unchanged.
- [ ] **Step 2: Run and confirm they fail.** `cd core && cargo nextest run -p pidroid-core --features test-hooks --test signin_mcp_refresh`. Expected: FAIL.
- [ ] **Step 3: Implement** `TokenKind`, the errors, the MCP refresh and `force_mcp`.
- [ ] **Step 4: Run** the same command plus `--test signin_refresh --test egress --test egress_routes --test mcp_egress`. Expected: PASS.
- [ ] **Step 5: Commit** `git add core/pidroid-core/src/egress/secrets.rs core/pidroid-core/src/egress/mod.rs core/pidroid-core/src/signin/refresh.rs core/pidroid-core/src/mcp/oauth/token.rs core/pidroid-core/tests/signin_mcp_refresh.rs && git commit -m "feat(egress): renew an MCP sign-in inside egress, 30 s before it expires"` (footer).

---

### Task 11: `mcp_unauthorized` and the runtime's `AuthProvider` (D7; design Approaches 4)

**Anytype amendment:** an Anytype server gets no `AuthProvider` and no `mcp_unauthorized`.

**Files:**
- Modify: `core/pidroid-core/src/mcp/host.rs`, `runtime-js/src/builtins/mcp-http/{index.ts,servers.ts}`, `runtime-js/test/mcp-http.test.mjs`, `core/pidroid-core/tests/{signin_mcp_refresh.rs,mcp_http.rs}`.

**Interfaces:**
- **Consumes:** `McpState::challenge`, `Refresher::force_mcp`, `set_auth_state`; pi-mcp's `AuthProvider` (`PM/auth-provider.d.ts`) and `StreamableHttpTransport.authorizedFetch` (`PM/transports/streamable-http.js` L343–L366).
- **Produces:**
  - Host function `mcp_unauthorized` `{ext, server}` → `{retry: boolean, text?: string}`. Rust answers from egress's record only:
    - no recorded challenge for the current generation within 60 s → `{retry:false}`;
    - a recorded 403 `insufficient_scope` → `NeedsSignIn(MoreAccess)`, `{retry:false, text}`;
    - `token_hash` differs from the stored access token's → `{retry:true}` and no refresh;
    - it matches → `force_mcp`. `Renewed` gives `{retry:true}`. `NoRefresh`, `Refused`, or a second force for the same hash (`McpState` keeps the last forced hash) give `NeedsSignIn(SignInAgain)`, `{retry:false, text}`, and the stored refresh token is kept.
    - `text` is `MCP server <server> needs the user to sign in. Ask them to open Settings → MCP servers → <server> and tap Sign in.`
  - `servers.ts`:
    - for an entry with `auth === "oauth"`, `new StreamableHttpTransport({…, authProvider})`;
    - `token()` resolves `undefined`, so the entry's placeholder header stays;
    - `onUnauthorized()` calls `mcp_unauthorized` as `mcp_status` is called, and throws `McpSignInNeededError(text)` when `retry` is false;
    - `connectFailed` and the tool error carry that text.
  - `index.ts`: `auth` read from `mcp_config` entries.

- [ ] **Step 1: Write the failing tests.**
  - `mcp-http.test.mjs`:
    - `auth_provider_only_for_oauth`;
    - `token_is_undefined`;
    - `retry_once_on_true`: a fake host answers `{retry:true}`, the fake fetch sees two requests, and the second succeeds;
    - `fails_with_text_on_false`: the tool error equals `text`;
    - `bundle_has_no_oauth_code`: the existing `build.mjs` ban still holds (`npm run build`, then check the metafile result).
  - `signin_mcp_refresh.rs`:
    - `unauthorized_without_401_never_refreshes`: JS calls `mcp_unauthorized` with no 401 recorded → `retry:false`, and `refreshes` is unchanged;
    - `stale_token_retries_without_refresh`;
    - `revoked_token_renews_once`: `Revoke` then a call → one refresh, and the call succeeds;
    - `second_401_needs_sign_in_keeps_refresh`: `Revoke` after the renewal too → `sign-in-again`, and the stored refresh token is unchanged;
    - `retry_after_401_observed_normally` (Phase 4 `BodyWatch`): a `tools/list` that answers 401, then renews and is resent by the runtime, is classified again, its 2xx answer is observed, the server is not tainted, and its read-only opt-in (turned on before the revoke) still matches its pins;
    - `insufficient_scope_never_renews`: the arm, then a call → `more-access`, `refreshes` unchanged, and the tool error has the text.
  - `mcp_http.rs` `agent_sees_sign_in_text`: a turn calling the tool of a server that needs a sign-in gets the text, and the server is not listed afterwards.
- [ ] **Step 2: Run and confirm they fail.** `cd runtime-js && npm test`; `cd core && cargo nextest run -p pidroid-core --features test-hooks --test signin_mcp_refresh --test mcp_http`. Expected: FAIL.
- [ ] **Step 3: Implement** the host function and the JS hook; rebuild the bundle (`cd runtime-js && npm run build`).
- [ ] **Step 4: Run** the same commands plus `--test mcp_conformance --test mcp_egress`. Expected: PASS.
- [ ] **Step 5: Commit** `git add core/pidroid-core/src/mcp/host.rs runtime-js/src/builtins/mcp-http/index.ts runtime-js/src/builtins/mcp-http/servers.ts runtime-js/test/mcp-http.test.mjs core/pidroid-core/tests/signin_mcp_refresh.rs core/pidroid-core/tests/mcp_http.rs` plus the rebuilt bundle files `git status` lists under `runtime-js/dist` or the core's bundled agent path `&& git commit -m "feat(mcp): after a 401 the runtime asks Rust, which renews or asks the user"` (footer).

---

### Task 12: Mid-phase run (P15)

**Files:**
- Modify: `docs/testing/user-journeys.md` ("Last runs", one line).

- [ ] **Step 1: Run** with the export: `scripts/test.sh`, then `scripts/emulator-selftest.sh ui`. Expected:
  - `test.sh` passes with its Flutter and Android steps run;
  - `ui` passes **38** of 38 (J47 is the Anytype phase's), with J32 (`mcp_server_add_and_call`) among them: J32's server still saves through the unchanged sheet, now as `auth.kind = token` in `mcp.json` v4, with Phase 4's read-only toggle turned on by the journey itself.

  A failure is fixed in the task that owns the code, as its own `fix(...)` commit, and the run is repeated.
- [ ] **Step 2: Record and commit.** `git add docs/testing/user-journeys.md && git commit -m "test: phase 5 mid-phase run"` (footer).

---

### Task 13: Flutter: authentication choice, state lines, sheets, sign-out and the notice (design "UI touchpoints", Copy, P6, P12)

**Files:**
- Modify:
  - `ui/lib/settings/{mcp_servers_page.dart,mcp_server_sheet.dart,sign_in_sheet.dart}`;
  - the Inbox notice card under `ui/lib/inbox/` (the file that renders `UiNotice`);
  - `ui/lib/gateway/{gateway.dart,rust_gateway.dart}`, `ui/test/fake_gateway.dart`;
  - `ui/test/{mcp_servers_page_test.dart,sign_in_sheet_test.dart,inbox_test.dart}`;
  - `ui/integration_test/app_test.dart`: J32's add step picks `Token` before typing the token.

**Interfaces:**
- **Consumes:** Task 8's frb calls and types; 2h's sign-in sheet (waiting, paste after 20 s, cancel) and `SignInService` path.
- **Produces:**
  - **The sheet:** `Authentication` is a segmented choice of `None`, `Token`, `Sign in`. `Token` shows the token fields as today. `Sign in` shows `Client ID` with the Copy helper.
  - **The page:**
    - state lines `Sign in needed`, `Sign in again`, `Needs more access` (from `sign_in_need`), and `Signed in at <auth_host>` beside the connection line;
    - row actions `Sign in` or `Sign in again`, and `Sign out` with the Copy dialog;
    - snackbars `Signed in to <server>.`, `Signed out of <server>.` and `Sign-in cancelled.`
  - `Future<void> startMcpSignIn(BuildContext, Gateway, String server)` in `sign_in_sheet.dart`:
    1. `Finding <server>'s sign-in page…` with `Cancel` (`cancelMcpSignInStart`);
    2. the confirm sheet `Sign in to <server> at <host>?` / `PiDroid opens <host> in your browser.` / `Continue`, `Cancel` (`Cancel` calls `cancelSignIn(id, false)`);
    3. 2h's waiting sheet with `<server>` as the provider name.
    A failure shows Rust's text.
  - **The notice card** for `McpSignInNeeded` has `Sign in`, which calls `startMcpSignIn` for `mcp_server`. It answers nothing by itself (the confirm sheet follows), so it has no arming.
  - **Phase 4 Task 8 (names from its plan; the files may not exist yet):** the confirm sheet holds `CardShield.acquire(host)` in `initState` and `release` in `dispose` (`ui/lib/trusted/shield.dart`), and wraps `Continue` and `Cancel` in `ArmedButtons` (`ui/lib/trusted/arming.dart`) with a `contentKey` built from Rust's fields (`server`, `auth_host`), not from local state. It is the one Phase 5 screen where a covered host name would send the user to a hostile sign-in page. `mcp_servers_page.dart` already holds the shield from Phase 4 (read-only toggle); keep it through this task's edits. If `arming.dart` or `shield.dart` is missing when Task 13 starts, Phase 4 Task 8 has not landed: stop and report.

- [ ] **Step 1: Write the failing widget tests:**
  - `mcp_servers_page_test.dart`:
    - `auth_choices_and_client_id`;
    - `state_lines_per_need`: the three needs and `Signed in at as.test`;
    - `sign_out_dialog_text`;
    - `sign_in_action_starts_flow`.
  - `sign_in_sheet_test.dart`:
    - `finding_then_confirm_then_waiting`: the fake gateway's `startMcpSignIn` completes after a delay; the texts in order;
    - `cancel_while_finding`;
    - `confirm_cancel_cancels_session`;
    - `confirm_continue_armed_after_delay` (a tap before `Arming.delay` does nothing; after it, `startMcpSignIn` goes on) and `confirm_sheet_holds_shield` (`FakeHost` records acquire and release, released on pop and on cancel).
  - `inbox_test.dart` `mcp_sign_in_notice_button`.
- [ ] **Step 2: Run and confirm they fail.** With the export: `cd ui && flutter test test/mcp_servers_page_test.dart test/sign_in_sheet_test.dart test/inbox_test.dart`. Expected: FAIL.
- [ ] **Step 3: Implement** the widgets, the gateway methods and J32's `Token` pick.
- [ ] **Step 4: Run** the same command, `flutter analyze`, and `flutter build apk --debug -t integration_test/app_test.dart --target-platform android-x64`. Expected: PASS, no issues, built.
- [ ] **Step 5: Commit** `git add` the Files list `&& git commit -m "feat(ui): sign in to an MCP server from Settings and from the Inbox"` (footer).

---

### Task 14: Journeys J48 and J49 (P13)

**Files:**
- Modify: `ui/integration_test/app_test.dart`, `docs/testing/user-journeys.md`.

**Interfaces:**
- **Consumes:**
  - the journey helpers J32 and J42 use: `startApp`, `goTo`, `openSettings`, `settledBack`, `snackbarGone`, `openNewConversation`, `send`, `waitAnswer`;
  - **Arming (Phase 4 Task 8):** a wait of `Arming.delay` plus one frame before each tap on the confirm sheet's `Continue` (the helper Task 8 added to `app_test.dart` for `Allow`, `Deny`, `Install` and `Always`; reuse it). The browser's `Allow` is a `DRIVE` step in Chrome and is not armed by PiDroid;
  - J42's `DRIVE` steps for `Allow` and `Return to PiDroid` (keyboard `press`: Tab, then Enter);
  - the debug ops `mockArmMcpOAuth` and `mockMcpOAuthCounts`.
- **Produces:**
  - **J48 `mcp_sign_in_and_renew`**, registered after `sign_out_both` (J45), so Chrome's first-run screens are already handled.
    - **Preconditions:** no MCP server named `signin`. The journey reads no other journey's state.
    - **Steps:**
      1. Read `mockMcpOAuthCounts`, then `mockArmMcpOAuth {arm:"expires_in", expiresIn:31}`. Every token the mock issues now expires in 31 s, which is inside the 30 s margin a second after it is issued.
      2. Settings → MCP servers → **Add server**: `Name` `signin`, `Server URL` `https://mcp.test/mcp-oauth`, `Authentication` `Sign in`; **Save**.
      3. The row's `Sign in` → the confirm sheet → `Continue` → `DRIVE` `Allow`, then `Return to PiDroid`.
      3a. **(Phase 4 Task 4, F5.)** Every MCP tool now asks by default. After `Connected · 2 tools`, open `signin`'s server view and turn on `Allow read-only tools without asking`, as J32 does; otherwise step 4's `echo` files a card.
      4. A new conversation: `pidroid-call:tool_search {"query":"signin echo"}`, then `pidroid-call:mcp__signin__echo {"text":"J48-ECHO"}`.
      5. `mockArmMcpOAuth {arm:"expires_in", expiresIn:3600}`. Settings → MCP servers → `signin` → `Sign out` → `Sign out`, then **Delete** (confirm).
    - **Expected:**
      - the confirm sheet shows `Sign in to signin at as.test?`;
      - `Signed in to signin.`; the row shows `Signed in at as.test` and `Connected · 2 tools`;
      - `Tool result: J48-ECHO` with no card (`echo` is read-only and step 3a turned the opt-in on; without it the call files a card), and no sign-in sheet or Inbox notice appears;
      - `mockMcpOAuthCounts.refreshes` grew by at least 1 since step 1 (Rust renewed inside egress);
      - `Signed out of signin.`; after Delete the row is gone.
  - **J49 `mcp_needs_sign_in_from_inbox`**, registered right after J48.
    - **Preconditions:** no MCP server named `later`.
    - **Steps:**
      1. Add `later` at `https://mcp.test/mcp-oauth`, `Authentication` `None`; **Save**; wait for the tile's state line.
      2. Open the Inbox.
      3. On the `MCP server needs you to sign in` card, tap `Sign in` → `Continue` → `DRIVE` `Allow`, then `Return to PiDroid`.
      3a. **(Phase 4 F5.)** Open `later`'s server view and turn on `Allow read-only tools without asking`, as in J48 step 3a.
      4. A new conversation: `pidroid-call:tool_search {"query":"later echo"}`, then `pidroid-call:mcp__later__echo {"text":"J49-ECHO"}`.
      5. Delete `later`.
    - **Expected:**
      - the card's body is `later needs you to sign in.`;
      - the tile showed `Sign in needed` before the sign-in;
      - after it, `Signed in to later.`, the card is gone, and `Tool result: J49-ECHO`;
      - after Delete, the Inbox is empty.
  - `user-journeys.md`:
    - J48 and J49 entries, each with Preconditions, Steps, Expected and Crosses: UI → frb `start_mcp_sign_in` → core (discovery, `AuthHttp::discovered`, the session, listener, `iss`, exchange) → Android (`SignInService`, Custom Tab, `SignInReturnActivity`) → Chrome → mock; then JS (pi-mcp with the `AuthProvider`) → egress (token substituted, refresh) → mock `/mcp-oauth`;
    - Coverage rows for J48 and J49;
    - the count line: 40.

- [ ] **Step 1: Write** J48, J49 and their `user-journeys.md` entries.
- [ ] **Step 2: Check they build.** With the export: `cd ui/android && ./gradlew :app:buildRustDebug`; `cd ui && flutter analyze && flutter build apk --debug -t integration_test/app_test.dart --target-platform android-x64`. Then `grep -c "pidroidTest('mcp_sign_in_and_renew'\|pidroidTest('mcp_needs_sign_in_from_inbox'" ui/integration_test/app_test.dart` gives 2. They first run on the emulator in Task 15.
- [ ] **Step 3: Commit** `git add ui/integration_test/app_test.dart docs/testing/user-journeys.md && git commit -m "test(android): journeys J48 and J49, MCP sign-in, renewal and sign-in from the Inbox"` (footer).

*The final whole-branch review and its fix wave run here, before Task 15.*

---

### Task 15: The phase-end full run, the records and the architecture spec

**Files:**
- Create: `docs/superpowers/plans/2026-12-07-pidroid-v2-phase5-mcp-oauth-rulings.md`.
- Modify: `docs/testing/user-journeys.md` ("Last runs"), this plan (Entry record), `docs/superpowers/specs/2026-11-24-pidroid-v2-architecture-design.md`.

- [ ] **Step 1: Run the suites.** With the export and the Rust variables: `scripts/test.sh`, then `scripts/emulator-selftest.sh ui` and `scripts/emulator-selftest.sh all` (run.cloud API 36, the runcloud CLI per `CLAUDE.md`). Expected:
  - `test.sh` passes with the Flutter and Android steps run;
  - `ui` `failed=0` of 40, with J32, J42, J43, J45, J46, J47 (`anytype_fake`, the Anytype phase), J48 (`mcp_sign_in_and_renew`) and J49 (`mcp_needs_sign_in_from_inbox`) among the passes;
  - every `all` suite OK.

  A failure is fixed and the run repeated. A flake that passes unchanged on re-run is recorded as one.
- [ ] **Step 2: Record `bootMs`.** `scripts/emulator-selftest.sh perf`: the medians of 5 cold starts, compared with 2i's record. This is a record, not a gate.
- [ ] **Step 3: Edit the architecture spec,** following the design's "Architecture spec updates":
  - §7.3 Secrets: an MCP server's credential is a token or an `mcp_oauth` sign-in; Rust signs in and renews.
  - §7.3 Network egress: the MCP sign-in's auth requests (https, public addresses, no redirects, origins from Rust's discovery only) and the 401 observation.
  - §7.7 mcp-http: drop "MCP OAuth is Later".
  - §12 Later: remove MCP OAuth; keep the wrong-AS override and confidential clients.
- [ ] **Step 4: Record.** Write the counts, durations, date and commit in `user-journeys.md` "Last runs" and in this plan's Entry record. The rulings file holds:
  - O1, D1–D17 and P1–P16, with any change made during the phase;
  - the design defects below;
  - the `bootMs` medians;
  - the design's owner items 1 and 2 (CIMD hosting, client name and page); item 3 ("Ask before every tool") is closed by Phase 4's ruling (ask by default, opt-in pinned read-only);
  - the Phase 4 refresh note's decisions (mcp.json 3, policy.db staying at 8, P11's wider `fresh` save, the confirm sheet's shield and arming).
- [ ] **Step 5: Commit** `git add docs/testing/user-journeys.md docs/superpowers/plans/2026-12-07-pidroid-v2-phase5-mcp-oauth.md docs/superpowers/plans/2026-12-07-pidroid-v2-phase5-mcp-oauth-rulings.md docs/superpowers/specs/2026-11-24-pidroid-v2-architecture-design.md && git commit -m "test(android): phase 5 full run; architecture spec follows plan 5"` (footer).

---

## Entry record

- Mid-phase run (Task 12, 2026-12-09, at 5c179f4): `scripts/test.sh` passed in 32m16s (workspace 2020 passed, remote-runtime pass 139, Flutter 486); `ui` 38 of 38 in 15m30s (J48 and J49 not yet written). Fixes: 5765417, 00e0e9e (sign-in lifecycle), 699e6ca (review round); tests 6df09b2, 5c179f4.
- Phase end (Task 15, 2026-12-09, run.cloud API 36): `scripts/test.sh` passed at c2f0780 in 27m37s (runtime-js 320, workspace 2025 passed, remote-runtime pass 139, Flutter 508); `ui` 40 of 40 at 0aa25e8 in 17m29s, J48 and J49 included; `all` 48 of 48 at 0aa25e8 in 4m33s; `perf` 6 of 6 (`bootMs` medians source 1,078.9, bytecode 879.1, preinstalled 513.8 ms); the day's `Requests: 109 of 500`. Fixes: 2d9b01e (`RemoteFactory::last_pid`, test hooks), 0aa25e8 (`UserStop` tolerates an unreadable start record); test c2f0780 (J17 logs its count). Details in the [rulings](2026-12-07-pidroid-v2-phase5-mcp-oauth-rulings.md).

## Known gaps after Phase 5

The design's Known gaps, plus:

- **CIMD is built but off** until the owner hosts a document (D1); every sign-in uses DCR or a preset id.
- **A server with a broken PRM cannot sign in**, though pi-mcp would fall back (P3).
- **DPoP-only servers show `Not reachable`** (P4).
- **Renewal on the device is proven by the mock's refresh count** inside J48, not by waiting out a real expiry (P13).

## Self-review

- **Spec coverage:**

  | Design item | Task |
  |---|---|
  | Owner question (JS flow vs port) | O1 |
  | `mcp.json` v4, `auth` kinds, versions 3, 2 and 1 refused | 2 |
  | The credential, `meta`, expired means no access, `prepare` | 2 |
  | Finding out: the 401 observation, sign-in state, `mcp_config`, the notice | 9 |
  | Discovery 1–6 | 4, 5 |
  | Client identity 1–4, CIMD conditions, DCR reuse | 6 |
  | The session: target, authorize URL, confirm, listener order with `iss`, exchange, store, end, paste | 7, 8, 13 |
  | Refresh inside egress: margin, request, outcomes | 10 |
  | After a 401: `mcp_unauthorized`, the JS `AuthProvider` | 11 |
  | Auth requests and SSRF | 3 |
  | UI touchpoints, Copy | 8, 9, 13 |
  | Tool pinning: the generation bumps on sign-in and sign-out | 8 |
  | Security: mix-up (iss, CIMD only with iss, per-install DCR, one sign-in, the AS host shown) | 6, 7, 8, 13 |
  | Token scope per server; a URL change or removal deletes | 2, 10 |
  | Testing: mocks, Rust, parity, Node, Flutter | 1, 3–11, 13 |
  | Journeys (renumbered J48–J49) | 14 |
  | Architecture spec updates, full run | 15 |

- **Type consistency:**
  - `McpAuth::{Token, OAuth}`, `McpMeta`, `Registration` (2) → 6, 8, 10.
  - `AuthScope`, `DiscoveredHttp::{allow, get_json, post}`, `AuthHttpError::NotPublic` (3) → 5, 6, 8, 10.
  - `Challenge`, `parse_www_authenticate`, `check_iss`, `pick_scope`, `step_up_scope`, `select_resource`, `canonical_resource` (4) → 5, 7, 9.
  - `Discovered`, `AsMetadata`, `SignInFail` (5) → 6, 8.
  - `ClientChoice`, `reusable_port`, `choose_client` (6) → 8.
  - `IssRule`, `Expect.iss`, `McpTokens`, `parse_token_answer` (7) → 8, 10.
  - `Target::Mcp(McpPlan)`, `start_mcp_sign_in`, `cancel_mcp_sign_in_start`, `sign_out_mcp_server`, `UiSignIn.auth_host`, the `UiMcpServer` fields (8) → 9, 13.
  - `RecordedChallenge`, `McpNeed`, `McpAuthState` (9) → 10, 11.
  - `TokenKind`, `Refresher::force_mcp`, `ForceOutcome`, `McpSignInNeeded`/`McpSignInRefreshFailed` (10) → 11.
- **Review Focus:** 1 → Task 5; 2 → Task 2; 3 → Task 10; 4 → Task 8; 5 → Task 7. The design's own Review focus: 1 → 3; 2 → 7; 3 → 6; 4 → 11; 5 → 8, 10; 6 → 2; 7 → 7, 8; 8 → 8, 9.
- **Proportion:** the plan holds decisions, signatures, values and test names; no bodies.
- **Design defects found:**
  1. **Journey ids J46–J48 collide** with 2i's J46 (P13). Renumbered J47–J48, with the design's J48 folded into J47; the Anytype phase then took J47, so they are J48–J49.
  2. **`MCP-Protocol-Version: 2026-07-28` is not what the cited code sends.** pi-mcp 1.8.0 sends `LATEST_PROTOCOL_VERSION`, `2025-11-25` (P1).
  3. **The exact issuer match breaks the no-PRM fallback** (D5 with D15). The fallback has no listed issuer string, and pi-mcp's `new URL("/", server)` adds a slash (P2).
  4. **"Use the origin when there is no PRM" left a broken PRM open.** pi-mcp falls back on any parse failure; the design's `selectResource` refusal then contradicts it (P3).
  5. **`invalid_client` kept the rejected DCR client in `meta`,** which the reuse rule would pick again (P5).
  6. **A `signed-in` value of `UiMcpServer.state` would hide the connection state** (P6).
  7. **A `DPoP` challenge would mark a server as needing a sign-in** that PiDroid cannot complete (P4).
