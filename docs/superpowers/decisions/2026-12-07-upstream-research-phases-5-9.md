# Upstream research for PiDroid phases 5-9 (checked 2026-12-07)

Read-only research. Local clones used (shallow, HEAD at research time):
- `/home/user/ext/pi` = earendil-works/pi @ 7bfd08b (2026-12-05)
- `/home/user/ext/mcp-spec` = modelcontextprotocol/modelcontextprotocol @ 1df64b2 (2026-12-06)

Paths below are relative to those clones, or to `/home/user/pidroid/runtime-js/node_modules/@earendil-works/<pkg>` ("installed 1.8.0"), or to `/home/user/pidroid`.

Network limits: modelcontextprotocol.io and support.google.com did not resolve from this session, so the MCP spec was read from the GitHub source, which is the same text. The Play policy pages could not be opened (see C).

## 0. Versions

| Package | Pinned (`runtime-js/package.json`) | Latest on npm | Source |
|---|---|---|---|
| pi-ai, pi-durable, pi-mcp, pi-schema, pi-codemode, chord | 1.8.0 | 1.8.0 | `npm view`; modified 2026-12-03 |
| pi-coding-agent, pi-agent-core | not a dependency | 1.8.0 | `npm view` |

- **Nothing in this report depends on a newer release than the pin.** Pinned equals latest.
- **Unreleased on `main` after 1.8.0** (`packages/durable/CHANGELOG.md` L3-L17, `packages/mcp/CHANGELOG.md` L3-L14, `packages/coding-agent/CHANGELOG.md` L3-L16):
  - code mode `api(...)` discovery, and `discoveryCatalog(agent)` from `@earendil-works/pi-durable/codemode` (for starting a subagent with chosen APIs);
  - `isMcpInputSchemaDeclarable`.
- **Not in 1.8.0:** `Harness.deleteConversations` (see B4).
- **Latest MCP spec revision is 2026-07-28.** `docs/docs.json` L41 and L421 label it "(latest)". The `draft/` folder differs in authorization only by bumping the CIMD reference from `-00` to `-03` (`docs/specification/draft/changelog.mdx` L8). It also changes the example loopback URI to `http://[::1]` (`draft/basic/authorization/client-registration.mdx` L63).

## A. Phase 5: MCP OAuth

### A1. Spec (2026-07-28)

Paths are under `docs/specification/2026-07-28/`. Public URL pattern: `https://modelcontextprotocol.io/specification/2026-07-28/basic/authorization`.

**Scope.** Authorization is optional. It applies to HTTP transports; stdio should not use it (`basic/authorization/index.mdx` L10-L19).

**Discovery** (`basic/authorization/authorization-server-discovery.mdx`):
- The MCP server MUST implement RFC 9728 protected-resource metadata, and it MUST list `authorization_servers` (L10-L14).
- The client MUST support both discovery routes (L47):
  1. Use the `resource_metadata` URL from the `WWW-Authenticate` header on a 401.
  2. Otherwise fall back to `/.well-known/oauth-protected-resource` at the endpoint path, then at the root.
- AS metadata (the client MUST try these in order):
  - issuer with a path: RFC 8414 with path insertion, then OIDC with path insertion, then OIDC path appending;
  - issuer without a path: RFC 8414, then OIDC.
  - The `issuer` in the document MUST equal the issuer used to build the URL.
- With several authorization servers, the client picks one and keeps separate state per AS.

**Client registration** (`basic/authorization/client-registration.mdx` L9-L18). Priority order:
1. Pre-registered client info, if the client has it.
2. Client ID Metadata Documents (CIMD), when the AS metadata has `client_id_metadata_document_supported`.
3. Dynamic Client Registration (DCR) via `registration_endpoint`. **DCR is deprecated as of 2026-07-28** and kept for backward compatibility (`changelog.mdx` L93-L98; `client-registration.mdx` L130-L145).
4. Prompt the user for client details.

CIMD details (L22-L60):
- `client_id` is an HTTPS URL with a path, such as `https://example.com/client.json`.
- The document needs `client_id`, `client_name` and `redirect_uris`.
- Its `client_id` must equal the URL exactly.
- The example lists `http://127.0.0.1:3000/callback`.

DCR details (L147-L170):
- The client MUST send `application_type`. Use `native` for mobile, desktop and localhost clients.
- Credentials are keyed by the AS `issuer` (L172-L194).

**PKCE.** The client MUST implement PKCE and MUST verify PKCE support (`code_challenge_methods_supported`) before proceeding (`basic/authorization/security-considerations.mdx` L50).

**Resource indicators.** The RFC 8707 `resource` parameter MUST be sent in both the authorization request and the token request. It is the canonical MCP server URI, and it is sent even if the AS does not advertise support (`basic/authorization/index.mdx` L217-L260).

**Token use** (`basic/authorization/index.mdx` L262-L318):
- Send `Authorization: Bearer` on every HTTP request.
- Never put the token in the query string.
- Never send a token that was not issued by the server's AS.

**Refresh** (`index.mdx` L319-L337):
- Refresh tokens MUST be kept confidential in transit and at rest.
- The client SHOULD include `refresh_token` in its `grant_types`.
- The client MAY add `offline_access` when the AS lists it in `scopes_supported`.
- The client MUST NOT assume a refresh token will be issued.

**Scopes** (`index.mdx` L97-L140, L340-L400):
- Use the `scope` from the `WWW-Authenticate` challenge first; otherwise use `scopes_supported`.
- On a 403 `insufficient_scope`, re-authorize with the union of old and new scopes, retry only a few times, and never repeat endlessly.

**New in 2026-07-28 (the `iss` rule)** (`index.mdx` L192-L215; `changelog.mdx` L38-L41):
- The client MUST record the issuer before redirecting.
- If the response has `iss`, or the AS metadata sets `authorization_response_iss_parameter_supported`, the client MUST compare it to the recorded issuer, by exact string, before redeeming the code.
- If the AS advertises support and `iss` is missing, reject the response.

**Redirect URIs for native and mobile clients** (`security-considerations.mdx` L43, L67-L101). The spec gives little, and says nothing specific about custom schemes or Android App Links:
- Redirect URIs MUST be `localhost` or HTTPS.
- They MUST be pre-registered, and the AS does an exact match.
- CIMD "cannot prevent `localhost` URL impersonation"; AS implementations SHOULD warn on localhost-only redirects and MUST display the redirect hostname.
- The only native guidance is the `application_type` rule for DCR.
- Practical consequence: a PiDroid redirect is either loopback (`http://127.0.0.1:<port>/...`) or an HTTPS callback that PiDroid controls. A custom `pidroid://` scheme does not satisfy "localhost or HTTPS". This is my inference from the MUST in L43.

### A2. What Pi offers today (installed 1.8.0, same text in `packages/mcp` on main)

Package `@earendil-works/pi-mcp` has an `./oauth` export (`package.json` exports; `README.md` L112-L185). It is adapted from MCP TS SDK 1.29.0 (README L185). It covers:
- RFC 9728 and AS discovery;
- PKCE;
- DCR;
- CIMD via `clientMetadataDocuments`;
- the `resource` parameter (`dist/oauth/flow.js` L91-L99, L199);
- RFC 9207 `iss` validation (`flow.js` L246-L250);
- `application_type` (`flow.js` L14, L135);
- refresh with one refresh shared across concurrent 401s;
- step-up for `insufficient_scope` (README L230).

APIs, from `dist/oauth/sign-in.d.ts`, `index.d.ts` and `client-settings.d.ts`:
- `startMcpSignIn(options: McpSignInOptions): Promise<McpSignInStart>`. It first tries a refresh under the store's `withRefreshLock()`. It returns `{kind:"authorized"}` or `{kind:"redirect", authorizationUrl, redirectUrl, state, scope?}`. The redirect result is plain data, so an app can persist it.
- `completeMcpSignIn({...options, authorization, response})`, where `response = {code, state, iss}`.
- `responseFromRedirectUrl(url, started)`, for a pasted redirect URL.
- `McpSignInOptions = { serverUrl, store: McpOAuthServerStore, settings, redirectUrl, clientName, clientMetadataDocuments?, challenge?, signal? }`.
- `createMcpAuthProvider()` gives an `AuthProvider` for `StreamableHttpTransport`. It throws `McpOAuthAuthorizationRequiredError` when sign-in is needed.
- Loopback helpers: `listenForLoopbackSignIn()` and `waitForLoopbackSignIn()` (both in `README.md` L183).
- Also `McpOAuthProvider`, `adaptOAuthProvider`, `authorizeMcp({refreshOnly})` and `OAuthCallbackServer`.

The `McpOAuthServerStore` interface is the extension point for durable credentials, in `client-settings.d.ts` L58.

**How pi itself uses it** (`packages/coding-agent/docs/mcp.md` L128-L200):
- Tokens live in `~/.pi/agent/mcp-auth.json`.
- `auto` registration uses CIMD at `https://pi.dev/oauth/client.json` with redirect `http://127.0.0.1:<port>/callback`.
- If the AS lacks `iss`, pi uses a per-server doc and path: `https://pi.dev/oauth/<id>/client.json` with `/callback/<id>`.
- Otherwise it falls back to DCR.
- Options: `clientRegistration` is `auto`, `dcr` or `cimd`; `callbackPort`; `authServerMetadataUrl` for servers that advertise the wrong AS.
- `src/extensions/mcp/oauth.ts` L159-L166 and L221 hold the code.

**Pi Durable has no MCP OAuth.** Durable only gives the tool namespace and `tool_search` for MCP tools (`pi-durable/README.md` L443-L470).

**pi-mcp 1.8.0 also adds the MCP 2026-07-28 stateless revision** (`pi-mcp/CHANGELOG.md` L5-L12). PiDroid's egress already allowlists `server/discover` (see A3).

### A3. How PiDroid does MCP today

- **Config store:** `core/pidroid-core/src/mcp/config.rs`.
  - `<data>/config/mcp.json`, version 1, max 16 servers.
  - A static-token `auth: {header, prefix}` field.
  - The token is the secret `mcp-<name>` (`config.rs` L142, `secret_name`), sealed in `keys/secrets.sealed`.
  - Only trusted UI writes the store.
- **JS side:** `runtime-js/src/builtins/mcp-http/{index,servers,tools,fetch,section}.ts`.
  - One extension per server, named `mcp__<server>`, with deferred tools plus Durable `tool_search`.
  - It ports pi-coding-agent's MCP extension.
  - JS sees only `pidroid-secret:mcp-<name>` placeholders.
- **Egress:** `core/pidroid-core/src/egress/mcp.rs` (1147 lines).
  - A hop to a configured endpoint skips the `net:` card, and its body is checked.
  - Allowed methods: `initialize`, `ping`, `server/discover`, `notifications/*`, and `tools/list` (observed).
  - `tools/call` is gated as capability `mcp:<server>/<tool>` (`mcp.rs` L1-L40, L50-L60).
  - The `Mcp-Method`, `Mcp-Name` and `Mcp-Param-*` headers must mirror the body.
  - A server's token is substituted only on an unpinned hop to the exact endpoint URL (`egress/mod.rs` L97-L109, L900-L960).
- **Prior decisions:** MCP OAuth was explicitly deferred as "Later" in plan 2e (`docs/superpowers/plans/2026-12-04-pidroid-v2-phase2e-mcp-http.md` L36, L105) and as a non-goal in plan 2h (`docs/superpowers/plans/2026-12-07-pidroid-v2-phase2h-sign-in.md` L856, L911).
- **No stub exists for the pi-mcp `./oauth` import:** plan 2e L102 notes the bundle never imports it, because `node:http` appears only under that export.

### A4. What Phase 2h already has (`core/pidroid-core/src/signin/`) and what is reusable

| Piece | File | Reuse for MCP OAuth |
|---|---|---|
| PKCE, `random_token`, `uuid_v4` | `pkce.rs` | Direct. |
| Loopback listener | `listener.rs` | Mostly. See below. |
| Session state machine (start, watch, finish, cancel, paste fallback, single claim) | `session.rs` | Pattern, plus most code. |
| Token refresh in egress: `Refresher` with per-provider lock, backoff, `replace_if`, audit | `refresh.rs` L1-L62 | Pattern. Needs an MCP key. |
| `TokenSource` trait | `egress/mod.rs` L246-L256 | Direct: `access(binding)` returns a token. |
| `OAuthCredential {method, access, refresh, expires_ms, account, scopes, meta}` | `secrets/mod.rs` L112-L123 | Direct. `meta` can hold `clientId`, `issuer`, `resource`, `tokenEndpoint`. |
| Token POST client `AuthHttp` | `egress/auth_http.rs` | Gap. See below. |

**Listener (`listener.rs`)**
- It binds `127.0.0.1:<port>`, where 0 means any port (L196-L232).
- It already has hostile-request handling: path and `state` checks, a one-time claim, a request cap, a connection cap.
- ChatGPT uses `RedirectPort::Fixed(1455)` (`providers/oauth.rs` L77); OpenRouter uses `Any` (L39).
- MCP should use an ephemeral port, as RFC 8252 loopback expects.
- It does not check `iss` today. That check is new work (A1, the `iss` rule).

**`AuthHttp` gaps**
- Its allowed origins are the static `auth_origins()` list of built-in providers (`auth_http.rs` L89, L5).
- MCP needs per-server dynamic origins: the AS and token endpoints discovered at runtime.
- Those requests must keep the SSRF-filtering resolver, no redirects, a response size cap and a timeout.
- `.well-known` GETs are new too, because AuthHttp only does POST today.
- This is the main new security surface to design.

**Refresher gap.** Today it is keyed by `BuiltinProvider` and `OAuthMethod`. It needs a second key type for an MCP server whose AS and client id are discovered.

**Fit with the secrets design**
- The Rust-only token rule matches `mcp.json` today (JS never holds the token).
- Running pi-mcp's `startMcpSignIn` inside the QuickJS runtime would put tokens in JS. It would also need a store bridge and `node:http`. That violates the existing boundary, in my judgment.
- Recommendation: a Rust implementation, with pi-mcp's `dist/oauth/flow.js` as the reference for discovery, `iss`, step-up and CIMD fallback. Keep pi-mcp's JS only as a conformance oracle.
- The custom-vs-upstream rule says to justify this: upstream pi-mcp is JS and Node-bound (the callback server imports `node:http`, per plan 2e L102), and it hands tokens to JS.

**Open decisions for Phase 5**
- **CIMD hosting.**
  - CIMD needs a PiDroid-hosted HTTPS document listing exact `redirect_uris`. Pi uses `pi.dev/oauth/client.json` and a per-server path variant.
  - Exact-match loopback URIs conflict with an ephemeral port. Pi deals with this per server, with `callbackPort`, a fixed `/callback` path, or the per-server variant. Check what ASes do with a loopback port that differs from the document's.
  - If the owner has no domain, fall back to DCR with `application_type: "native"`. DCR is deprecated but still the most widely supported.
- **Pre-registered client:** the spec's priority 1 matches an owner-supplied `clientId` in `mcp.json`, as pi's `oauth.clientId`.
- **Android lifecycle (inference, not from upstream):** the listener must stay alive while the browser is in front. Plan 2h's foreground-service and wake machinery should cover that; confirm.
- **Pick the redirect shape early:** loopback listener now, with an optional HTTPS App Link later if a CIMD doc can list only HTTPS.

## B. Phases 7-9: subagents, per-message actions (fork, copy, retry), and scheduling

### B1. Forking and conversation trees in Pi Durable 1.8.0 (installed `pi-durable`)

**The model** (`README.md` L92-L113, L876-L883):
- A conversation is a transcript of immutable entries.
- `conversation.fork(at: EntryId, options: ConversationCreateOptions, context): Promise<Conversation>` (`dist/harness/types.d.ts` L898).
- `harness.createConversation({ownership}, ctx)` creates one.
- A fork sees its parent's entries up to and including `at`, then continues independently. It keeps the parent's agent as of that entry and gets a fresh provider session identity.
- `ConversationRecord = { id, parent?: {conversationId, at}, owner?: {conversationId, taskId} }` (`dist/types.d.ts` L417-L429). **The tree is therefore stored data**: branch edges are `parent`, ownership edges are `owner`.
- In a commit: `tx.forkConversation(parentId, at, {ownership})` (`dist/types.d.ts` L965; example `test/examples/02-forks.ts` L36), `tx.createConversation`, and `tx.scanConversations({ownerTaskId}, limit)` (`dist/session/transaction.d.ts` L98).
- Read-only helpers:
  - `conversation.entries(query, limit, cursor, ctx)` is fork-aware history.
  - `conversation.context(ctx, {at})` gives the model context as of an entry (`dist/harness/types.d.ts` L889-L895).
- Per-document fork behaviour is declared on `defineDoc`: `fork: "initial" | "current" | "asOf"` (`README.md` L988; `02-forks.ts` L16).
- `HarnessOptions.conversationCreated` runs in every create or fork commit (`dist/session/session.d.ts` L177).
- **Context edits:** `ContextEdit` omits or replaces an entry's contribution to model context (`dist/types.d.ts` L440-L451). This is an immutable overlay, useful for "hide this message" without a fork.

**What PiDroid already uses**
- `runtime-js/src/harness-adapter.ts` L1273-L1282: a test-only fork at the newest entry.
- `runtime-js/src/builtins/conversation-meta/index.ts`: a session document listing conversations. It is registered in `conversationCreated`, and task-owned (subagent) conversations are skipped (L7-L8, L132).

**Mapping the per-message actions**
- **Fork from a message:** `conversation.fork(entryId, {ownership:{kind:"ownerless"}})`. Direct.
- **Retry or regenerate:** no dedicated API. Fork at the entry before the assistant reply (or the user entry) and submit again, or re-submit the same input on a fork.
- **Edit and resend:** the same, with new content. Pi's coding agent does exactly this in `/tree` and `/fork` (`packages/coding-agent/docs/sessions.md` L38-L48).
- **Copy:** no durable primitive. It is a UI-only action over entries.

**Pi coding-agent comparison** (`packages/coding-agent`, not a PiDroid dependency):
- Its sessions are a single append-only tree file: `SessionManager.branch(id)`, `branchWithSummary()`, `createBranchedSession(leafId)`, `forkFrom(sourcePath, targetCwd, ...)` (`src/core/session-manager.ts` L1618, L1639, L1671, L1852).
- `/tree` moves within one session, `/fork` makes a new session from an earlier user message, and `/clone` copies the active branch (`docs/sessions.md` L36-L48).
- Branch summaries can carry the abandoned path into the new branch (L48).
- Durable's native model is "fork = new conversation", which is closer to `/fork`. There is no in-session leaf pointer in Durable.
- Only Durable is relevant to PiDroid. `@earendil-works/pi-agent-core` is the older agent loop and is not used.

### B2. Subagents and results returning to the parent

Durable README L885-L930 and examples in `packages/durable/test/examples/`:
- **Ownership:** a child conversation is created in `api.commit()` with `ownership:{kind:"task", taskId: api.taskId}`, then driven with `api.conversation(id, ctx)` and `.submit(request, ctx)`, followed by `.wait(ctx)`. Aborting the call aborts the child, and the parent is idle only when the child is.
- **`21-subagent-foreground.ts`** (178 lines): the tool above, returning the child's answer.
- **`43-subagent-waits.ts`** (126 lines): the tool parks instead of holding a process. Submit to the child with `notify:{taskId: api.taskId, key}` and park on `SubmissionSettled.key(key)`; the child's settled record is the signal value (README L395-L436, L431).
- **`22-subagent-background.ts`** (368 lines): persistent background subagents behind one tool. It spawns, messages (steer or follow-up), waits, stops and lists them. Each child is owned by a background anchor task (`{background:true}`), so the parent's abort and idle waits never reach it. A reporter task posts each answer back into the parent conversation as a follow-up input, with request ids that make restarts idempotent.
- **Tool parks** (README L395-L436): `{kind:"sleep", signals?, until?, checkpoint?}` or `{kind:"wait", on, policy}`. After a wake, `execute()` reruns with `api.wake` and `api.checkpoint`.
- **Parallel children:** `api.executeTool(name, args, ctx, {key, wait:false})` returns `{taskId, result}`.
- **Child task trees** (`README.md` L932-L957): `ownership:{kind:"task"}` tasks, `waiting` state with `policy: "allSettled" | "failFast" | "any"`, and bottom-up abort.
- `harness.watchTaskGraph(ctx)` reports the live task tree (README L959-L974).
- **Choosing which APIs the child sees (unreleased):** `discoveryCatalog(agent)` from `pi-durable/codemode` (durable CHANGELOG, Unreleased).
- **Pi's own subagent** is an extension that shells out to separate pi processes (`packages/coding-agent/examples/extensions/subagent/`). It does not use Durable and is not a model for PiDroid.
- All of this is in 1.8.0, with no newer-version dependency.

### B3. Durable timers, signals and wake-ups

- **Sleep:** a task phase ends with `runtime.sleepUntil(until, checkpoint, ctx)` (`dist/types.d.ts` L327), or commits `{status:"sleeping", until, checkpoint}` (README L140-L170). The sleep is stored, survives restarts, and holds no process.
- **Not mid-phase:** "There is no sleep in the middle of a phase"; work after the wait goes in the next phase.
- **No cron, no recurrence:** a grep of the installed `dist/*.d.ts` finds no cron or recurrence API. Recurring means the task re-arms itself in its final phase (my inference from README L140-L170).
- **Signals:**
  - `defineSignal({name, version, schema})`; a sleeping state `{signals:[Sig.key("k")], until?}`.
  - Delivery: `harness.signal(taskId, Sig, key, value, ctx)` returns `delivered | duplicate | invalid | closed | not_found` (README L214-L262). PiDroid already uses this for approvals (`runtime-js/src/approvals.ts` L263).
  - One wait per key; early signals are kept.
- **Host wake:**
  - `HarnessOptions.onWake(wake: {active, at?})` makes the host arm the alarm instead of Durable arming a timer.
  - `harness.wake()` reports the earliest sleep, and `harness.resume()` is called when the alarm fires (README L172-L212).
  - PiDroid is already this host: `runtime-js/src/wake.ts` and `core/pidroid-core/src/waker.rs` (GRACE_MS 120 s, HEARTBEAT_MS 60 s, AWAKE_CAP_MS 1 h), with a `USE_EXACT_ALARM` manifest permission (`ui/android/app/src/main/AndroidManifest.xml` L11).
- **Clock:** sleep deadlines are stored on `now`, so every process on one storage must use the same clock (README L170).
- **Not built-in:** delivering a scheduled prompt to a conversation. That is an app task: sleep, then `conversation.submit({type:"input", content, requestId})`. A fixed request id makes the delivery idempotent. A submission can also notify a task (`notify`) and be created inside a commit (`34-submit-in-commit.ts`).
- Examples: `38-signals.ts` (83 lines), `39-ask-a-person.ts`, `40-tool-waits-for-webhook.ts`, `41-tool-polls.ts`.
- All in 1.8.0.

### B4. Conversation deletion (earendil-works/pi#11026, PR #12562)

Checked via WebFetch of the GitHub pages, 2026-12-07.
- **Issue #11026** ("pi-durable: permanently delete a conversation from storage"; labels `durable` and `inprogress`; opened 2026-10-16; **open**). It asks for something like `harness.deleteConversation(id, ctx)` that refuses or aborts while a run is active, evicts live state, and removes entries, documents, inbox and scheduler state. The thread accepts erasing descendant forks and owned subagent conversations if documented, and wants idempotent repeat deletes. The "closing state" commits `37a76e7` and `a48670d` are linked from the issue.
- **PR #12562** ("feat(durable)!: delete conversations for good"; **open, not merged**). As described on the page, it adds:
  - `Harness.deleteConversations(ids, context)`, which aborts live work and then removes the conversations, their forks and the conversations their tasks own;
  - `DeletionRefused` with `refusal.kind`;
  - `ConversationDeleting`, thrown for new submissions, tasks or forks while a deletion is closing;
  - `inspect().deleting`;
  - `StorageWrite {type:"conversation.delete", id}`, which `observeCommits()` also carries;
  - the opt-in flag `Storage.deletesConversations?: true`, and a `parentConversationId` index;
  - a `secureDelete` SQLite option.
- Later commits on the branch delete forks together with their parent rather than refusing them. StoreStorage deletion is left to follow-up PR #12582.
- **Installed 1.8.0 has none of it.** No `deleteConversation` or `ConversationDeleting` appears in `dist/*.d.ts`, and none in `packages/durable/src` on main.
- **Consequence:** deleting a message branch, a subagent child or a scheduled run's conversation is not possible yet. PiDroid can only hide such conversations (as `conversation-meta` does). Plan the tree around deletion semantics "delete a node, its forks, its owned children" so it lines up when #12562 lands. Per the CLAUDE.md data policy, do not write a custom SQL purge; use the upstream API once released.
- Not in the issue thread: a cascading delete across fork descendants from an arbitrary message. That is the "forks are deleted with their parent" rule in the PR description.

### B5. One shared foundation (proposal)

The owner's hypothesis holds up against Durable's model. Everything is a **conversation node** in the tree Durable already stores, connected by two edge types, plus tasks that make and feed nodes:

| Feature | Durable primitive | Edge in `ConversationRecord` |
|---|---|---|
| Fork from a message | `conversation.fork(entryId, {ownership:{kind:"ownerless"}})` | `parent = {conversationId, at}` |
| Retry or edit | fork at the entry before the reply, then `submit()` | `parent` |
| Copy | UI over `entries()` | none |
| Subagent (foreground or parked) | `createConversation({ownership:{kind:"task", taskId}})` + `submit({notify})` + park on `SubmissionSettled` (examples 21 and 43) | `owner = {conversationId, taskId}` |
| Background subagent | same, under a `{background:true}` anchor task; reporter task submits the answer to the parent (example 22) | `owner` |
| Scheduled run (Phase 9) | a task: `sleepUntil` then `submit()` into a target, or into a fresh child or fork | `owner` (if the task owns the target) or `parent` |
| Delete | `deleteConversations` (unreleased, PR #12562) | removes `parent` descendants and `owner` descendants |

Shared pieces to build once in PiDroid:
1. **Tree view model.** One Rust/JS projection of `ConversationRecord.parent` and `.owner`, plus `conversation-meta` rows. It needs a `kind` (branch, subagent, scheduled) and a `visible` flag, which fixes the current gap that task-owned conversations are skipped from the list.
2. **One "submit with idempotent request id" helper.** Request ids of the form `<kind>:<taskId>` or `<kind>:<entryId>` make retries, restarts and scheduled deliveries safe. Examples 21, 22 and 43 all do this.
3. **One return path to the parent.** `notify` plus `SubmissionSettled` for foreground waits; a reporter task posting a follow-up input for background work and for scheduled results.
4. **One wake path.** Scheduled sleeps use the existing `onWake`, `waker.rs` and `USE_EXACT_ALARM` machinery. Subagent waits on a user reuse `isWaitingOnUser`. Note the existing rule "a sleep due within 2 minutes is not a park" (`runtime-js/src/wake.ts` L12).
5. **One deletion semantics,** adopted when #12562 ships (see B4).

Phase order suggested by the dependencies: per-message fork and retry (pure `fork()`), then subagents (ownership and parks), then scheduling (sleep tasks that reuse the subagent return path). Deletion is a cross-cutting dependency on the unreleased PR.

**Risks to weigh**
- PR #12562 is open, and its API may change before release (the PR page says "later commits changed some of this").
- A fork keeps the parent's agent as of that entry, so a fork from a message made under another model keeps that model, and the user could be surprised. This is my reading of README L883.
- There is no upstream recurrence primitive, so recurring schedules are PiDroid's own task design, to be justified in the Phase 9 plan.

## C. Calendar (Phase 6)

**Android CalendarContract** (https://developer.android.com/identity/providers/calendar-provider, "User permissions" section):
- To read calendar data an app must declare `android.permission.READ_CALENDAR`; to write it also needs `WRITE_CALENDAR`. These are runtime ("dangerous") permissions, requested at run time. The doc covers only the manifest declaration, so the runtime request is from general Android knowledge, not from that page.
- **Instances table:** query `CalendarContract.Instances` with a start and end time range, appended as ids to `Instances.CONTENT_BY_DAY_URI` or `CONTENT_URI`. This expands recurring events into occurrences, so it is the right table for "what is on my calendar this week". `Events` holds the base events (CalendarContract reference page, overview; doc section "Query the Instances table").
- **Intent route, no permission needed:** the Calendar app can handle insert, view and edit through intents, with no `READ_CALENDAR` or `WRITE_CALENDAR` ("your application doesn't need to request permissions", doc intro). This works for "add this event" through `Intent.ACTION_INSERT` with `Events.CONTENT_URI` (doc section "Using an intent to insert an event"). It cannot be used to read the schedule.
- `ACCOUNT_TYPE_LOCAL`, `EXTRA_EVENT_BEGIN_TIME` and `EXTRA_EVENT_END_TIME` are in the CalendarContract reference (https://developer.android.com/reference/android/provider/CalendarContract).
- PiDroid's manifest today has no calendar permission (`ui/android/app/src/main/AndroidManifest.xml` L5-L13: INTERNET, foreground service, WAKE_LOCK, USE_EXACT_ALARM, RECEIVE_BOOT_COMPLETED, POST_NOTIFICATIONS).

**Play policy.** I could not open support.google.com, so these points are not verified against the policy text:
- A web search (secondary results, not the policy itself) says the User Data policy requires an in-app prominent disclosure and consent before a sensitive permission request, separate from the privacy policy and the Data Safety form. It found no explicit statement that calendar data is a "restricted" permission.
- It found a 2026 restricted-permission declaration process for READ_CONTACTS only. No equivalent for READ_CALENDAR was found.
- Verify the current Play Console Permissions Declaration and the User Data policy (https://support.google.com/googleplay/android-developer/answer/9888170) before release. Also check whether `USE_EXACT_ALARM` (already in the manifest) is permitted for PiDroid's use. I did not verify that policy.

**Examples to follow in pi or Durable:** none.
- A grep of `packages/*/src`, `docs` and `examples` finds no calendar tool.
- The only hits are test fixtures (`packages/coding-agent/test/fixtures/skills-collision/*/calendar/SKILL.md`), `packages/evals/evals/codemode-tools.eval.ts` and an unrelated `packages/ai` test.
- The nearest pattern is a host-provided tool behind the existing capability broker: a read-only calendar tool for the agent, gated the way `mcp:<server>/<tool>` is (`egress/mcp.rs` L24-L32), with the Kotlin side doing the `ContentResolver` query.
- Calendar data would be personal data going to the model provider, so it should get a broker grant card (my judgment, consistent with the repo's existing broker rules).
