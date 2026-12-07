# PiDroid v2 Phase 5: Sign in to MCP servers with OAuth (design)

- **Date:** 2026-12-07. Drafted without owner review (`CLAUDE.md`, "Autonomy between phases"). Every open question has
  a recommended ruling under [Decisions](#decisions); the items that need the owner are under
  [Owner items](#owner-items).
- **Spec:** [architecture design](2026-11-24-pidroid-v2-architecture-design.md) §7.3: the capability table (L360),
  Secrets (L393–401, "The same binding mechanism serves MCP servers", L401), Network egress (L403–418); §7.7 mcp-http
  (L546: "MCP OAuth is Later"); §12 Later (L871: "MCP OAuth (discovery, dynamic client registration, PKCE), in Rust").
  This phase does not edit the architecture spec; [Architecture spec updates](#architecture-spec-updates) lists the
  edits for phase end.
- **Inputs:**
  - the [2h design](2026-12-07-pidroid-v2-phase2h-sign-in-design.md): the session (C14), the listener and its order
    (C12, C20), refresh in egress (C5), the paste fallback (C13), redacted `Debug` (C22), the `shortService` (C4);
  - [upstream research, section A](../decisions/2026-12-07-upstream-research-phases-5-9.md) (L19–L187);
  - [Fable's Phase 4 risk triage](../decisions/2026-12-07-phase4-risk-triage-fable.md), row 3 (read-only auto-allow,
    tool pinning), row 10 (the sign-in listener), §4 classes C, D and F;
  - plan 2e (MCP over HTTP), which deferred MCP OAuth (`plans/2026-12-04-pidroid-v2-phase2e-mcp-http.md` L36, L105).
- **Upstream checked 2026-12-07.** pi-mcp is **1.8.0** on npm, the version `runtime-js` pins, and nothing under
  `packages/mcp/src/oauth` changed on `main` after it (`packages/mcp/CHANGELOG.md` L3–L13 lists only schema and summary
  changes). The MCP specification's latest revision is **2026-07-28**; `draft/` differs in authorization only by citing
  CIMD `-03` instead of `-00` (`docs/specification/draft/changelog.mdx` L9). Abbreviations:
  - `PMO` = `runtime-js/node_modules/@earendil-works/pi-mcp/dist/oauth` (installed 1.8.0);
  - `PM` = `…/pi-mcp/dist`;
  - `SPEC` = `docs/specification/2026-07-28/basic/authorization` in modelcontextprotocol/modelcontextprotocol @ 1df64b2
    (local clone `/home/user/ext/mcp-spec`); public pages at `modelcontextprotocol.io/specification/2026-07-28/…`;
  - `PI` = earendil-works/pi @ 7bfd08b (local clone `/home/user/ext/pi`), for code on `main`;
  - `P2` = `PI/apps/p2` (pi's own Durable app on `main`, unreleased, `"private": true`);
  - `CIMD` = draft-ietf-oauth-client-id-metadata-document, read from the working group's `main` branch
    (github.com/oauth-wg/draft-ietf-oauth-client-id-metadata-document, `draft-ietf-oauth-client-id-metadata-document.md`);
    datatracker could not be reached from this session;
  - `CORE` = `core/pidroid-core/src`.

## Intent

2e connects PiDroid to MCP servers over Streamable HTTP with a static token the user pastes. Most hosted MCP servers
(Sentry, Linear, GitHub's, Notion's and the like) do not hand out such tokens: they implement MCP authorization, which
is OAuth 2.1 with discovery, client registration, PKCE and resource indicators (`SPEC/index.mdx` L10–L19, L215–L252).
Phase 5 lets the user sign in to such a server from Settings, keeps the tokens in Rust, renews them inside egress,
and asks the user to sign in again when the server says so.

The upstream implementation is pi-mcp's `./oauth` export (`PMO/flow.js`, `PMO/discovery.js`, `PMO/sign-in.js`). It
hands the tokens to the JavaScript that calls it (`PMO/provider.js`, `McpOAuthProvider.tokens()`; `PM/auth-provider.d.ts`
`AuthProvider.token()`), and its loopback server imports `node:http` (`PMO/callback.js` L1). PiDroid therefore ports
its protocol to Rust, as 2h did for pi-ai's provider flows, and keeps pi-mcp's code as the reference and as a parity
oracle in tests. pi's own Durable app makes the same split: "Session workers never spawn an MCP server or hold a
credential", and OAuth lives in the manager (`P2/docs/mcp-durable.md` L46–L47, L67–L68, L627–L629).

## Goals

1. **Sign in to an MCP server from Settings → MCP servers.** A server whose authentication is `Sign in` has a
   `Sign in` button. Rust discovers the authorization server, identifies PiDroid to it, opens its consent page in a
   Custom Tab and stores the result.
2. **Find out that a server needs sign-in, from what Rust saw.** A server with no token that answers 401 with a
   `Bearer` challenge shows `Sign in needed`. Rust reads the 401 on its way to JS; JS cannot fake it.
3. **Renewal the user never sees.** Rust renews an access token before it expires and after the server rejects it,
   inside egress, with 2h's lock-and-reread pattern.
4. **Asking again when it must.** An expired or revoked sign-in, or a server that asks for more scope
   (`insufficient_scope`), shows `Sign in again` in Settings and an Inbox notice. The agent's tool call fails with
   text that tells it to ask the user.
5. **Tokens never leave Rust.** JS, Kotlin, Flutter, logs, audit rows, exports and Diagnostics never see an access
   token, a refresh token, a code, a PKCE verifier or `state`.
6. **The 2026-07-28 rules that protect the user,** including the ones pi-mcp 1.8.0 relaxes: PKCE verified from
   metadata, `resource` always sent, the RFC 9207 `iss` check before the code is redeemed, and an exact issuer match
   (see [Where PiDroid is stricter than pi-mcp](#where-pidroid-is-stricter-than-pi-mcp)).

## Non-goals

- **stdio servers.** Android cannot run them (2e), and the spec says stdio should not use this authorization
  (`SPEC/index.mdx` L10–L19).
- **Confidential clients.** No `client_secret`, no `private_key_jwt` (`SPEC/client-registration.mdx` L42 is a MAY). A
  pre-registered client is a client id only. See D3.
- **An override for a server that advertises the wrong authorization server** (pi's `authServerMetadataUrl`,
  `PI/packages/coding-agent/docs/mcp.md` L189–L202). See D6.
- **DPoP or any token type but `Bearer`.**
- **Revoking tokens at the authorization server on sign-out** (as 2h's non-goal).
- **A sign-in the agent starts.** See anti-goals.
- **Changing what a signed-in server may do.** The JSON-RPC allowlist, the per-tool capability and the read-only
  defaults stay as 2e built them (`CORE/egress/mcp.rs` L1–L35). Pinning auto-allowed tools to what the user saw, and
  the default of "Ask before every tool", are Phase 4 rulings (Fable row 3); this phase only makes sure a sign-in
  does not slip past them ([Tool pinning and read-only defaults](#tool-pinning-and-read-only-defaults)).
- **Resources, prompts and the server-to-client stream** stay out (2e).

## Anti-goals

- **Tokens in JS.** The runtime keeps sending `Authorization: Bearer pidroid-secret:mcp-<server>`, as today
  (`CORE/mcp/host.rs` `mcp_config`). pi-mcp's `./oauth` export is never bundled.
- **Pretending to be another client.** PiDroid never uses pi's Client ID Metadata Documents at `pi.dev`, never sends
  another product's `client_name`, and never offers pi's `clientName` override ("Claude Code" in
  `PI/packages/coding-agent/docs/mcp.md` L163–L171). Upstream says the same of its own rebrands: "a rebranded build
  would show up as pi with pi's documents, so `auto` registers" (`PI/packages/coding-agent/src/extensions/mcp/oauth.ts`
  L168–L172).
- **A request whose destination JS chose.** Discovery, registration, the token exchange and refresh go only where
  Rust's discovery found, from the server URL the user typed in trusted UI. Nothing JS says widens it. The authorize
  URL is built in Rust.
- **The agent opening a consent page.** Only a tap in trusted UI starts a sign-in. The agent learns that a server
  needs one and can only tell the user.
- **A listener left open** (2h): bound to `127.0.0.1`, for the sign-in's lifetime, one matching callback.
- **Migration code** (`CLAUDE.md`). `mcp.json` goes to version 3 and refuses version 2 and older (D10; Phase 4 took 2).

## Constraints

- **Rust is the only security boundary** (§7.3). Discovery, registration, PKCE, `state`, `iss`, the listener, the
  exchange, refresh and storage run in Rust. Kotlin opens the browser and holds the `shortService`, as in 2h.
- **Dependencies.** No new crate, npm package or Android library. Everything reuses 2h's `pidroid-core` dependencies
  (`reqwest`, `url`, `sha2`, `base64`, `getrandom`, `hyper`) and androidx.browser 1.10.0.
- **Upstream first.** Each protocol step follows pi-mcp 1.8.0 and is cited per step; each place PiDroid differs is
  listed with its reason.
- **One sign-in at a time, app-wide.** 2h C14 extends to MCP: starting any sign-in ends the running one.
- **Testing cadence** (`CLAUDE.md`): focused tests per task; the full `scripts/test.sh` and the emulator journeys
  mid-phase (after the Rust flow and refresh) and at phase end.

## Approaches

### 1. Where the flow runs

- **(a) Rust, modelled on pi-mcp's `flow.js` (recommended).** Tokens stay where keys and 2h's tokens are. Egress can
  renew without a round trip. 2h's PKCE, listener, session, `AuthHttp` and `Refresher` already exist; the gaps are
  discovery, registration, `iss`, dynamic origins and a second kind of refresh key.
- (b) pi-mcp's `startMcpSignIn`/`completeMcpSignIn` in the QuickJS runtime, with a Rust-backed
  `McpOAuthServerStore`. The store's `load()` returns the tokens to JS (`PMO/provider.js` `tokens()`,
  `PMO/auth-provider.js` L48–L58), so a compromised runtime holds every refresh token. It also needs a `node:http`
  stub and `node:crypto`'s `createHash` (`PMO/client-settings.js` L6, `PMO/callback.js` L1). Rejected: it breaks the
  boundary that 2g and 2h hold.
- (c) A Kotlin OAuth library (AppAuth-Android). Not Jetpack, so the owner must approve it (`CLAUDE.md`); it does no
  RFC 9728 discovery, no CIMD and no RFC 8707 `resource` for MCP, and the tokens would sit in Kotlin. Rejected.

### 2. Client identity

The spec's order is pre-registered, then CIMD, then DCR, then asking the user (`SPEC/client-registration.mdx`
L13–L18). DCR is deprecated as of 2026-07-28 but stays for at least twelve months (L138–L151).

- **(a) Pre-registered id if the user gave one; else CIMD only when the authorization server sends `iss`; else DCR;
  else ask for a client id (recommended).** See [Client identity](#client-identity).
- (b) CIMD always when supported, as pi's `auto` does with pi.dev's documents. pi falls back, when the server does not
  send `iss`, to a document **per MCP server** (`https://pi.dev/oauth/<id>/client.json`, redirect path
  `/callback/<id>`; `PMO/client-settings.js` L49–L58) so that a code from another authorization server cannot land on
  the same redirect URI (RFC 9700 §4.4.2.2). That needs a host that serves a generated document for any server
  hash. A static document (a GitHub Pages file, say) cannot, so PiDroid cannot copy that fallback. Without `iss`, a
  single public CIMD client id is exactly what a mix-up needs ([Mix-up](#the-mix-up-attack)). Rejected as the
  default.
- (c) DCR only. Works today with no hosting, but the spec deprecates it and ASes that adopt CIMD may drop it. Kept as
  the fallback.

### 3. How the browser returns the code

- **(a) 2h's loopback listener on an ephemeral port, path `/callback` (recommended).** Redirect URIs MUST be
  `localhost` or HTTPS (`SPEC/security-considerations.mdx` L42–L43); loopback redirect URIs may use any port (CIMD
  §"Redirect URL Registration", citing RFC 9700 §4.1.3; RFC 8252 §7.3). pi uses
  `http://127.0.0.1:<port>/callback` (`PMO/client-settings.js` L86–L89).
- (b) An HTTPS App Link callback. It needs a domain PiDroid controls, a verified `assetlinks.json`, and an AS that
  accepts an https redirect for a native app; nothing in the spec asks for it. Later, if CIMD hosting appears (D1).
- (c) A `pidroid://` scheme. Not "localhost or HTTPS". Rejected.

### 4. How a 401 reaches Rust's refresh

- **(a) Rust reads the 401 in egress, and JS asks Rust to retry through pi-mcp's `AuthProvider` hook (recommended).**
  `StreamableHttpTransport` hands a 401 (or a 403 `insufficient_scope`) to `authProvider.onUnauthorized` once and
  retries the request once (`PM/transports/streamable-http.js` L336–L366; `AuthProvider` is exported from pi-mcp's
  main entry, `PM/index.d.ts` L1, not from `./oauth`). PiDroid's provider returns no token (the placeholder header
  stays) and its `onUnauthorized` calls a host function; Rust decides, from the 401 it observed itself, whether to
  renew. This is upstream's `adaptOAuthProvider`/`createMcpAuthProvider` shape (`PMO/flow.js` L329–L358,
  `PMO/auth-provider.js` L59–L66) with the decision in Rust.
- (b) Egress retries the request itself after renewing. It would resend a `tools/call` body under the same lease
  outside JS's view, and a stateful session's replay is pi-mcp's business. Rejected.
- (c) No retry: a 401 fails the call and the next one uses the renewed token. Simple, but every expiry costs the model
  a failed tool call. Rejected.

## Design

### Server configuration (`mcp.json` version 3)

`McpServer.auth` (`CORE/mcp/config.rs` L106–L121) becomes a tagged value:

```json
{"version":3,"servers":[{"name":"sentry","url":"https://mcp.sentry.dev/mcp","description":"","on":true,
  "localNetwork":false,"readOnlyAuto":false,"pins":null,"auth":{"kind":"oauth","clientId":null}}]}
```

- `{"kind":"token","header":"authorization","prefix":"Bearer "}` is 2e's static token, unchanged in meaning.
- `{"kind":"oauth","clientId":null|"<id>"}`: the server signs in. `clientId` is an optional pre-registered client id
  (D2), at most 256 visible ASCII characters.
- `null`: no authentication. Such a server can still be found to need sign-in ([Finding out](#finding-out-that-a-server-needs-sign-in)).

`CONFIG_VERSION` becomes 3 (it is 2 since Phase 4 Task 4, which added `readOnlyAuto` and `pins`); versions 2 and 1 are refused with `McpError::Version`'s "delete the data
directory" (L66–L67), as `CLAUDE.md` asks. Discovery results, client registrations and tokens are **not** in
`mcp.json`: they are in the sealed credential (next section), so export, which leaves `keys/secrets.sealed` out,
carries only "this server signs in".

### The credential

An MCP sign-in is a `Credential::Oauth(OAuthCredential)` (`CORE/secrets/mod.rs` L106–L123) under the existing secret
name `mcp-<server>` (`config.rs` L142). **The secrets format does not change** (it stays 3):

- `method: "mcp_oauth"`.
- `access`, `refresh`: `refresh` may be empty (the spec says a client "MUST NOT assume refresh tokens will be
  issued", `SPEC/index.mdx` L329).
- `expires_ms`: `now + expires_in·1000`, or `i64::MAX` when the answer has no `expires_in` (renewed only after a
  401, as pi-mcp: `PMO/auth-provider.js` L52–L54).
- `scopes`: the granted scope, or the requested one when the answer names none (RFC 6749 §5.1; `PMO/flow.js`
  L156–L158, L258–L260).
- `meta` (non-secret, shown by `Debug`): `issuer`, `tokenEndpoint`, `clientId`, `registration`
  (`preset|cimd|dcr`), `redirectUri` (the URI registered or listed for this client), `resource`, `serverUrl`.

The binding is the one 2e builds (`config.rs` L148–L160) with `method: "mcp_oauth"` and the slot fixed at
`authorization: Bearer ` (the spec's only header, `SPEC/index.mdx` L262–L271). Its origin is the server URL's, and
egress already substitutes an `mcp-*` secret only on an unpinned hop to the exact endpoint URL while the server is on
(`CORE/egress/mod.rs` L901–L907).

Two existing rules change, without a format change:

- **Expired means no access token.** `OAuthCredential::is_expired` is "refresh is empty" today
  (`secrets/mod.rs` L155–L157), and the `Refresher` refuses a credential with an empty refresh
  (`CORE/signin/refresh.rs` L137–L149). An MCP sign-in without a refresh token is usable until the server rejects it.
  Both become "access is empty". The expired shape (`secrets/mod.rs` L142–L152) empties both, so 2h's providers
  behave as before.
- **`prepare` accepts `mcp_oauth` on an `mcp-*` binding** (`secrets/mod.rs` L486–L506 checks only that the method
  matches the binding's).

### Finding out that a server needs sign-in

`McpState` (`CORE/mcp/mod.rs` L143–L174) gains, per server, the last **challenge** and a **sign-in state**:
`SignedIn`, `NeedsSignIn{reason}` or none. Only Rust writes them:

- **Egress reads the 401.** Where egress builds a response's head (`CORE/egress/mod.rs` L1424–L1459, next to the
  `tools/list` observer), a hop that is an endpoint hop (`origin.3`) and answers **401**, or **403 with
  `error="insufficient_scope"`**, has its `WWW-Authenticate` parsed in Rust, as pi-mcp does (`Bearer` or `DPoP`
  scheme; `resource_metadata`, `scope`, `error`; an empty value counts as absent: `PMO/discovery.js` L20–L45). Egress
  records `{resource_metadata, scope, error, token}` with the server's generation (2e's guard against an old URL,
  `mcp/mod.rs` L139–L142). `token` is a SHA-256 of the access token egress substituted on that hop, or none.
- **A server with no authentication** (`auth: null`) that answers 401 with a `Bearer` challenge becomes
  `NeedsSignIn{"…needs you to sign in"}`. Settings offers `Sign in`; signing in sets `auth` to `oauth`.
- **A signed-in server** that answers 401 to the current token is renewed ([Refresh](#refresh-inside-egress)); 403
  `insufficient_scope` becomes `NeedsSignIn{"…needs more access"}`, keeping the challenged scope for step-up
  (`SPEC/index.mdx` L399–L419).

A server in `NeedsSignIn`, or with `auth.kind = oauth` and no usable credential, is left out of `mcp_config`, as a
server waiting for a token is today (`runtime-js/src/builtins/mcp-http/index.ts` L10–L11), and Settings shows
`Sign in needed`. When an agent is running, the change files one `McpSignInNeeded` Inbox notice, as `McpUnreachable`
works (`mcp/mod.rs` L52–L62). After a sign-in Rust calls `mcpChanged`, so the server reconnects and its tools are
listed again.

### Discovery

`start_mcp_sign_in(server)` runs discovery afresh each time (no cached discovery: a server that moves to another AS is
found again, and `SPEC/client-registration.mdx` L187–L197 forbids reusing a client across issuers). Every request is
an [auth request](#auth-requests-and-ssrf). Steps, with pi-mcp's order:

1. **Protected resource metadata (RFC 9728).** The challenge's `resource_metadata` URL if one was recorded for this
   generation; else `/.well-known/oauth-protected-resource<path>` on the server's origin, then the root path when the
   endpoint has a path and the first answer is a 4xx or 502 (`SPEC/authorization-server-discovery.mdx` L39–L47;
   `PMO/discovery.js` L12–L19, L52–L68). Headers `Accept: application/json` and `MCP-Protocol-Version: 2026-07-28`
   (`PMO/discovery.js` L46–L51).
   - The document must be a JSON object; `resource` an https URL; `authorization_servers` a list of http(s) URLs
     (`PMO/types.js` `parseProtectedResourceMetadata`).
   - **`resource` must belong to this server:** same origin as the server URL, and the server's path starts with
     its path (`PMO/discovery.js` L141–L155, `selectResource`). Otherwise the sign-in fails.
   - No document at all: the authorization server is the server's origin, as upstream falls back
     (`PMO/discovery.js` L125) and the spec allows ("Abort or use pre-configured values", `SPEC/authorization-server-discovery.mdx` L125). See
     D5.
2. **Pick the authorization server:** the first of `authorization_servers` (`PMO/discovery.js` L125; RFC 9728 §7.6
   leaves the choice to the client). The string is kept exactly as listed: it is the **expected issuer**.
3. **Authorization server metadata.** For an issuer with a path: RFC 8414 with path insertion, OIDC with path
   insertion, then OIDC path appending; without a path: RFC 8414, then OIDC (`SPEC/authorization-server-discovery.mdx`
   L75–L92; `PMO/discovery.js` L69–L101). A 4xx or 502 tries the next URL; any other failure stops.
4. **Validate the metadata:**
   - `issuer` **identical** to the expected issuer (`SPEC/authorization-server-discovery.mdx` L94). pi-mcp trims one
     trailing slash on either side first (`PMO/discovery.js` L91–L97); PiDroid does not (D15).
   - `response_types_supported` contains `code`; `authorization_endpoint`, `token_endpoint` and, if present,
     `registration_endpoint` are https URLs (`PMO/types.js` `parseAuthorizationServerMetadata`; `PMO/flow.js`
     L67–L78).
   - **`code_challenge_methods_supported` is present and contains `S256`.** pi-mcp proceeds when the field is absent
     (`PMO/flow.js` L72–L74); the spec says a client "MUST refuse to proceed" (`SPEC/security-considerations.mdx`
     L55–L59).
5. **The resource** sent in every authorization and token request is the PRM's `resource` when there is one
   (`selectResource`), else the server's canonical URI: its URL without fragment, the trailing slash dropped unless
   the path is `/` (`SPEC/index.mdx` L217–L252). pi-mcp sends no `resource` without a PRM (`PMO/flow.js` L91–L92,
   L98–L99; `PMO/discovery.js` L141–L143); the spec says "MUST send this parameter regardless" (L252).
6. **The scope:** the recorded challenge's `scope`; else the PRM's `scopes_supported`, space-joined; else no `scope`
   (`SPEC/index.mdx` L124–L134; `PMO/flow.js` L200–L201). For a step-up, the union of the granted scope and the
   challenged one (`SPEC/index.mdx` L409–L414; `PMO/flow.js` L159–L169). `offline_access` is added when the AS lists
   it in `scopes_supported` (`SPEC/index.mdx` L328), and then `prompt=consent` is sent as pi-mcp does
   (`PMO/flow.js` L89–L90). See D11.

### Client identity

In order (`SPEC/client-registration.mdx` L13–L18):

1. **Pre-registered.** `auth.clientId` is set: use it as a public client (`token_endpoint_auth_method: none`). The
   user registered it with the redirect URI shown in the server sheet, `http://127.0.0.1/callback` (any port).
2. **CIMD.** All of these hold: the build has a document URL (`PIDROID_MCP_CIMD_URL`, `option_env!`, as 2h's SIWC
   override), the AS metadata has `client_id_metadata_document_supported: true`,
   `token_endpoint_auth_methods_supported` contains `none`, **and `authorization_response_iss_parameter_supported:
   true`**. The `client_id` is the document URL. pi applies the first two checks (`PMO/client-settings.js` L49–L53);
   the third is PiDroid's, because it cannot serve pi's per-server fallback documents (Approaches 2b). The document
   PiDroid would publish (D1):

   ```json
   {"client_id":"<the URL>","client_name":"PiDroid","client_uri":"<project page>",
    "redirect_uris":["http://127.0.0.1/callback"],"grant_types":["authorization_code","refresh_token"],
    "response_types":["code"],"token_endpoint_auth_method":"none","application_type":"native"}
   ```
   (required fields: `SPEC/client-registration.mdx` L36–L41; loopback ports: CIMD §"Redirect URL Registration";
   `refresh_token` in `grant_types`: `SPEC/index.mdx` L327).
3. **DCR**, when the metadata has a `registration_endpoint` (`SPEC/client-registration.mdx` L138–L176). POST JSON
   `{client_name:"PiDroid", redirect_uris:[<this sign-in's exact loopback URI>], grant_types:["authorization_code",
   "refresh_token"], response_types:["code"], token_endpoint_auth_method:"none", application_type:"native", scope?}`
   (`PMO/flow.js` L126–L143, L14–L25; `PMO/provider.js` `McpOAuthProvider` defaults). The answer must have a
   non-empty `client_id` (`PMO/types.js` `parseClientInformation`). A `client_secret` in the answer is dropped and the
   client is used as public (D3).
   - **Reuse.** A stored DCR client (from the server's credential, signed in or expired) is reused when its `issuer`
     is this sign-in's and its registered redirect port can be bound again, as pi prefers the stored client's port
     (`PMO/loopback.js` L9–L36). Otherwise PiDroid registers again.
4. **Otherwise** the sign-in fails with `…does not let PiDroid register. Enter a client ID in the server's settings.`
   (the spec's "prompt the user", L18, is the `Client ID` field).

### The sign-in session

2h's `SignInSession` (`CORE/signin/session.rs`) is bound to a static `BuiltinProvider` and `OAuthMethod`
(`session.rs` L104–L120). It gains a target: `Provider{row, method}` as today, or `Mcp(McpPlan)`, the result of
discovery and client identity (endpoints, expected issuer, `iss` support, client id, resource, scope, redirect). The
shared parts stay one implementation: the claim, the timeout (5 minutes, 2h's), cancel, the paste fallback, the
`watch_sign_in` stream and the end that closes the listener.

1. **`start_mcp_sign_in(server) -> UiSignIn`** (`UiSignIn` from 2h, with a new `auth_host`): ends a running sign-in
   (C14), runs discovery and client identity, generates the PKCE pair (2h's `pkce`, 32 bytes, S256), `state`
   (2h's `random_token`) and records the expected issuer with them (`SPEC/index.mdx` L192). It binds the listener on
   `127.0.0.1:0` (or the reused client's port) at path `/callback`, and builds the authorize URL from the metadata's
   `authorization_endpoint` with `response_type=code`, `client_id`, `code_challenge`, `code_challenge_method=S256`,
   `redirect_uri`, `state`, `scope?`, `prompt=consent?`, `resource` (`PMO/flow.js` L75–L93). No `nonce`: this is not
   OIDC sign-in.
2. **Confirm, then open.** Flutter shows `Sign in to <server> at <auth host>` before Kotlin opens the URL (D8). The
   host is the authorize URL's, after IDNA, shown as the card renderer shows hosts (punycode for mixed scripts).
3. **The listener** keeps 2h's limits (C12) and order (C20), with `iss` inserted. The callback check
   (`CORE/signin/listener.rs` L120–L163, `check_callback`) runs, for an MCP target:
   1. GET and the exact path, else 404, keep waiting;
   2. exactly one `state`, matching in constant time, else 400, keep waiting;
   3. **`iss`** ([RFC 9207 check](#the-iss-check)): a mismatch, or a missing `iss` when the AS advertises it, **ends
      the sign-in** as failed, with 400 and the error page, and `error`, `error_description` and `error_uri` are
      neither shown nor acted on (`SPEC/index.mdx` L213);
   4. `error`: ends the sign-in, shown only when it matches `[a-z_]{1,64}` (2h);
   5. exactly one non-empty `code`, else 400, keep waiting;
   6. claim, exchange, store, then answer 200 or 502 (2h C20).

   `Expect` (`listener.rs` L41–L51) gains `iss: Option<IssRule>`. pi-mcp's callback server checks `error` before any
   `iss` and leaves `iss` to the exchange (`PMO/callback.js` L94–L116; `PMO/flow.js` L244–L251), and its paste parser
   reads `error` before `state` (`PMO/loopback.js` L83–L94). PiDroid checks `state` and `iss` first on both paths.
4. **Exchange.** POST form to the `token_endpoint`: `grant_type=authorization_code`, `code`, `code_verifier`,
   `redirect_uri` (the one sent), `client_id`, `resource` (`PMO/flow.js` L95–L125, L144–L151; client auth `none`
   puts `client_id` in the body, L49–L60). Checks: an OAuth `error` in the body is reported whatever the status
   (`PMO/flow.js` L118–L121); `access_token` non-empty, at most 8 KiB of visible ASCII (2e's token rule,
   `config.rs` L163–L173); `token_type` equal to `bearer` ignoring case; `expires_in`, when present, a finite number
   above 0; `refresh_token` and `scope` optional (`PMO/types.js` `parseOAuthTokens`).
5. **Store** atomically, replacing the server's credential only now (2h C14), and set `auth` to `oauth` if it was
   `null`. Then `mcpChanged`, the server's generation bumps, and its tools are observed again.
6. **End**, paste and cancel: as 2h, steps 5–7. The paste path applies checks 2–5.

### Refresh inside egress

The `Refresher` (`CORE/signin/refresh.rs`) is egress's `TokenSource` (`CORE/egress/mod.rs` L246–L256). It finds a
binding's method through `tokens_method`, which knows only the built-in table (`CORE/egress/secrets.rs` L85–L100), and
`fresh_tokens` (`egress/mod.rs` L1065–L1093) asks only for such bindings. Both learn a second kind, `mcp_oauth` on an
`mcp-<server>` binding. Locks are already per secret name (`refresh.rs` L157–L164), so each server renews alone.

- **Margin: 30 s**, upstream pi-mcp's `REFRESH_SKEW_MS` (`PMO/auth-provider.js` L11), not 2h's 5 minutes: MCP access
  tokens are often short (minutes), and a 5-minute margin would renew on every request (D12).
- **The request:** form `grant_type=refresh_token`, `refresh_token`, `client_id` (from `meta`), `resource` (from
  `meta`), to `meta.tokenEndpoint` only (`PMO/flow.js` L152–L155, L95–L99). No re-discovery. A missing
  `refresh_token` in the answer keeps the old one (`PMO/flow.js` L154); a missing `scope` keeps the granted one
  (L270–L271).
- **Outcomes:** as 2h C5, with MCP copy. `invalid_grant` stores the expired shape. `invalid_client` and
  `unauthorized_client` do too: the client itself is gone (pi-mcp drops client and tokens on them, `PMO/flow.js`
  L302–L315). A network failure, timeout or 5xx refuses only the request and backs off 30 s. The refresh, once sent,
  completes and stores under `replace_if` (2h F1, F3).
- **After a 401** ([Approaches 4](#4-how-a-401-reaches-rusts-refresh)): the runtime's `AuthProvider.onUnauthorized`
  calls host function `mcp_unauthorized({ext, server})`. Rust answers from what egress recorded, never from what JS
  says:
  - no 401 recorded for this server's current generation in the last 60 s: `{retry:false}`;
  - the 401's token hash differs from the stored access token (another request renewed meanwhile): `{retry:true}`,
    without a refresh (`PMO/flow.js` L336–L339);
  - it matches and a refresh token exists: Rust renews once under the lock (forced, ignoring the margin) and answers
    `{retry:true}` on success;
  - it matches and there is none, or a forced renewal already ran for this access token, or the refresh failed for
    good: the server becomes `NeedsSignIn{"…needs you to sign in again"}` and the answer is `{retry:false, text}`.
    The stored refresh token is kept: a server that rejects good tokens must not wipe them; the next sign-in
    replaces them.
  - a 403 `insufficient_scope`: never renewed (a refresh keeps the granted scope, `PMO/auth-provider.js` L61–L64);
    `NeedsSignIn{"…needs more access"}`, `{retry:false, text}`.

  The transport retries at most once (`PM/transports/streamable-http.js` L357), so a server that keeps answering 401
  costs one renewal per access token, then a sign-in. This is the spec's "no more than a few times"
  (`SPEC/index.mdx` L419).
- **JS side** (`runtime-js/src/builtins/mcp-http/servers.ts` L211–L217): `new StreamableHttpTransport({...,
  authProvider})`, where `token()` returns `undefined` (the entry's headers keep the placeholder:
  `buildHeaders`, `PM/transports/streamable-http.js` L372–L383) and `onUnauthorized` awaits `mcp_unauthorized` and
  throws `McpSignInNeededError(text)` when `retry` is false. `connectFailed` and the tool error show that text. The
  extension sets `authProvider` only for an entry with `auth: "oauth"`, a new non-secret field of `mcp_config`.

### Auth requests and SSRF

`AuthHttp` (`CORE/egress/auth_http.rs`) reaches only the static origins of built-in methods (L89–L92), POSTs only
(L107), and uses egress's SSRF resolver (L85–L87). MCP needs GETs and origins found at runtime. It gains
`AuthHttp::discovered(...)`: a client for one sign-in or one refresh, with these rules for every request:

- **https only.** No `http`, not even loopback: authorization server endpoints MUST be https
  (`SPEC/security-considerations.mdx` L42). pi-mcp accepts http on loopback hosts (`PMO/flow.js` L10–L12, L26–L31);
  PiDroid does not, outside test-hooks builds (Testing).
- **Public addresses only, with no `localhost` exception.** The resolver's filter keeps loopback for the name
  `localhost` (`CORE/egress/ssrf.rs` L163–L175); this client uses a strict mode without that exception. An
  **IP-literal host is checked too**: reqwest never calls the resolver for one (`ssrf.rs` L3–L6), egress checks
  literals in `send` (`egress/mod.rs` L1270–L1285), and `AuthHttp` today does not (its origins are fixed). Without
  this, a hostile PRM could send discovery to `https://127.0.0.1:1455/` or a LAN router.
- **The local-network exception is narrow.** For a server marked "On my local network", requests to **that server's
  own origin** (its PRM, and an AS on the same origin) use the unfiltered resolver, as the endpoint's connect does
  (`ssrf.rs` L127–L134). Any other origin is filtered. See D9.
- **No redirects** (`egress/mod.rs` L736), 64 KiB answer cap (`auth_http.rs` L21), **15 s per request**
  (pi-mcp's `OAUTH_REQUEST_TIMEOUT_MS`, `PMO/client-settings.js` L75–L78) and a 60 s budget for all of discovery.
- **Which origins:** discovery may reach the server's origin, the challenge's `resource_metadata` URL and each
  issuer's origin; registration, exchange and refresh go only to the endpoints in validated metadata (or stored in
  `meta`). No placeholder is ever substituted on these requests: `AuthHttp` has no secret bindings.
- **No credentials, no cookies, a plain user agent** (2h C15), and `Accept: application/json`.
- Not metered; audited as `mcp_sign_in` and `mcp_sign_in_refresh` rows with the server name, the outcome and the
  issuer's host, never a value (2h C15).

### UI touchpoints

- **Settings → MCP servers** (`ui/lib/settings/mcp_servers_page.dart`): the state line gains `Sign in needed`,
  `Sign in again`, `Needs more access` and `Signed in at <auth host>`. `UiMcpServer` (`CORE/ui/api/types.rs`
  L911–L936) gains `auth_kind` (`none|token|oauth`), `auth_host: Option<String>` and the new `state` values
  `sign-in-needed`, `signed-in`.
- **The add and edit sheet** (`ui/lib/settings/mcp_server_sheet.dart`): `Authentication` is `None`, `Token` or
  `Sign in`. `Sign in` reveals an optional `Client ID` field with the helper text that names the redirect URI.
  `UiMcpServerInput` (`types.rs` L951–L965) gains `auth_kind` and `client_id`.
- **The server's row actions:** `Sign in`, `Sign in again`, `Sign out`. `Sign out` deletes the credential and keeps
  `auth.kind = oauth`.
- **The sign-in sheet** (`ui/lib/settings/sign_in_sheet.dart`, 2h): first `Finding <server>'s sign-in page…` while
  discovery runs (Cancel works), then the confirm step, then 2h's waiting sheet with paste after 20 s.
- **Inbox:** `McpSignInNeeded` notice; tapping it opens the server's row.
- **Kotlin:** none new. `openSignIn` already opens any https URL without credentials in its authority
  (`ui/android/app/src/main/java/app/pidroid/signin/SignInUrl.kt` L7–L19); `SignInService` and
  `SignInReturnActivity` are reused.
- **Agent:** a call to a server that needs sign-in fails with the Copy text; the server is not listed meanwhile, so
  the model does not keep trying it.

### Tool pinning and read-only defaults

A sign-in changes who the server thinks PiDroid is, so its `tools/list` may change (another account, more scope).
Rust bumps the server's generation on every stored sign-in and sign-out, so read-only marks are observed again
(`mcp/mod.rs` L186–L210) and any Phase 4 pin compares the new list with what the user saw (Fable row 3b). Phase 5 adds
no auto-allow of its own.

## Security

### SSRF

The new surface is that a server, and the PRM and metadata it points to, choose URLs Rust fetches. See
[Auth requests and SSRF](#auth-requests-and-ssrf). The rules close Fable's class F items for this path
(`2026-12-07-phase4-risk-triage-fable.md` §4 F: the `localhost` exception aimed at `127.0.0.1:1455`, the unfiltered
resolver for local-network servers). What remains: a hostile server can make PiDroid send a few GETs and, after the
user confirms, one registration POST and one token POST to public https URLs of its choosing. The bodies hold only
PiDroid's client metadata, a code meant for that flow, and the verifier; no PiDroid secret. Accepted.

### The mix-up attack

An attacker who controls one AS tries to get PiDroid to send it a code issued by an honest AS (RFC 9207 §1;
`SPEC/security-considerations.mdx` L63–L65). PKCE does not stop it: PiDroid would send the verifier with the code.
Defences:

1. **The `iss` check.** The expected issuer is recorded at start, from metadata validated against it
   (`SPEC/index.mdx` L192). On the callback (and on paste), before the code is sent anywhere:

   | AS advertises `authorization_response_iss_parameter_supported: true` | `iss` in the response | Action |
   |---|---|---|
   | yes | present | exact string match, else fail |
   | yes | absent | fail |
   | no or absent | present | exact string match, else fail |
   | no or absent | absent | proceed |

   (`SPEC/index.mdx` L196–L211: no case folding, port elision, trailing-slash or percent normalization after
   form-decoding; a repeated `iss` counts as a mismatch.) pi-mcp applies the same table at the exchange
   (`PMO/flow.js` L244–L251); PiDroid applies it in the listener, before `error`.
2. **CIMD only with `iss`.** A CIMD client id is public, so without `iss` an attacker AS could send the user to the
   honest AS with PiDroid's client id and the listener's redirect URI. Hence the third CIMD condition.
3. **Per-install DCR clients.** A DCR `client_id` is known only to PiDroid and the AS that issued it, and is used only
   with that issuer (`SPEC/client-registration.mdx` L187–L197).
4. **One sign-in at a time, one expected issuer, a fresh `state`.** The listener belongs to one AS.
5. **The user sees the AS host** in trusted UI before the browser opens (D8). The spec asks ASes to show the redirect
   host (`SPEC/security-considerations.mdx` L93–L101); PiDroid shows the AS.

### Token scope per server

- **One credential per server**, under `mcp-<server>`, even when two servers share an AS: per-AS state is a MUST
  (`SPEC/authorization-server-discovery.mdx` L27–L35), and pi keys credentials by server name and URL
  (`PI/packages/coding-agent/docs/mcp.md` L144).
- **Audience:** `resource` in every authorization and token request (`SPEC/security-considerations.mdx` L128–L131).
- **Where it goes:** the access token only in `Authorization: Bearer` on the exact endpoint URL while the server is
  on (`egress/mod.rs` L901–L907), never in a query (`SPEC/index.mdx` L271); the refresh token only to the stored
  token endpoint. Never a token the server's AS did not issue (L312): an `mcp_oauth` binding has no other source.
- **A URL change deletes the sign-in** (2e's `SaveEffect::url_changed`, `config.rs` L123–L130), as it deletes a token.
- **Removing a server deletes its credential;** sign-out keeps the server.

### Local attackers and the listener

2h's listener holds: loopback only, bounded, `state` first, one claim, closed at every end (Fable row 10, class D). An
ephemeral port removes 2h's fixed-port squatting for MCP. The `iss` check runs before any `error` is read, so a
same-state forgery is impossible without `state`, and a mismatched answer is never shown.

### Where PiDroid is stricter than pi-mcp

| Rule | pi-mcp 1.8.0 | PiDroid | Source |
|---|---|---|---|
| PKCE support | refuses only if the list lacks `S256` (`PMO/flow.js` L72–L74) | refuses when the list is absent too | `SPEC/security-considerations.mdx` L57–L59 |
| `resource` | omitted with no PRM (`PMO/flow.js` L91, L98; `PMO/discovery.js` L141–L143) | always sent | `SPEC/index.mdx` L252 |
| `iss` vs `error` | `error` read first (`PMO/callback.js` L99–L116) | `state`, then `iss`, then `error` | `SPEC/index.mdx` L213 |
| Paste order | `error`, then `state` (`PMO/loopback.js` L86–L91) | `state`, then `iss`, then `error` | 2h C20 |
| Issuer match | one trailing slash trimmed (`PMO/discovery.js` L93–L96) | identical | `SPEC/authorization-server-discovery.mdx` L94 |
| http endpoints | allowed on loopback (`PMO/flow.js` L26–L31) | refused | `SPEC/security-considerations.mdx` L42 |
| CIMD without `iss` | per-server document (`PMO/client-settings.js` L49–L58) | DCR instead | [Mix-up](#the-mix-up-attack) |

## Copy

| Where | Text |
|---|---|
| Authentication choices | `None`, `Token`, `Sign in` |
| Client ID helper | `Optional. A client ID you registered with the server's sign-in service for the redirect address http://127.0.0.1/callback.` |
| State lines | `Sign in needed`, `Sign in again`, `Needs more access`, `Signed in at <host>` |
| Row actions | `Sign in`, `Sign in again`, `Sign out` |
| Finding sheet | `Finding <server>'s sign-in page…`; `Cancel` |
| Confirm sheet | `Sign in to <server> at <host>?` / `PiDroid opens <host> in your browser.` / `Continue`, `Cancel` |
| Waiting sheet, pages, service notification | 2h's, with `<server>` as the provider name |
| Sign-out dialog | `Sign out of <server>? Its tools stop working until you sign in again.` |
| Snackbars | `Signed in to <server>.` / `Signed out of <server>.` / `Sign-in cancelled.` |
| Failures (`Sign-in failed: <reason>`) | `<server> does not say where to sign in` (no PRM and no metadata at the origin); `the sign-in service's details are not valid` (metadata fails a check); `the sign-in service does not support PKCE`; `<server> points to an address PiDroid does not contact` (http, private address or IP literal); `<server> does not let PiDroid register. Enter a client ID in the server's settings.`; `the answer came from another sign-in service` (`iss`); `<host> answered <error code>`; `HTTP <status>`; `timed out`; `the answer was not understood`; 2h's `no browser` and paste reasons |
| Inbox notice | `<server> needs you to sign in.` / `<server> needs more access. Sign in again to allow it.` |
| Tool error (agent) | `MCP server <server> needs the user to sign in. Ask them to open Settings → MCP servers → <server> and tap Sign in.` |
| Refused request (Rust) | `mcp_sign_in_needed`: `<server> needs you to sign in again in Settings → MCP servers.`; `mcp_sign_in_refresh_failed`: `Could not renew the <server> sign-in: <reason>. Try again.` |

## Testing

- **Mocks** in `test-support`:
  - the MCP mock (`core/test-support/src/mcp.rs`) gains OAuth mode: 401 with a configurable `WWW-Authenticate`
    (with or without `resource_metadata` and `scope`), 403 `insufficient_scope`, a PRM at either well-known path or
    none, and acceptance of the mock AS's tokens for its `resource` only;
  - a mock AS next to 2h's (`core/test-support/src/mock_provider/oauth.rs`): RFC 8414 and OIDC metadata at the three
    paths, issuer with and without a path, `iss` on or off or wrong, CIMD on or off, DCR, an authorize page with
    `Allow`, token and refresh grants that check PKCE, `resource`, `client_id` and the redirect URI, rotating refresh
    tokens, `expires_in` present or absent, and armable failures (`invalid_grant`, `invalid_client`, 5xx, stall,
    wrong `token_type`).
  - **test-hooks only:** `AuthHttp`'s origin rewrites (`auth_http.rs` L74–L95) map `https://mcp.test` and
    `https://as.test` to the mocks, as 2h does for its hosts; a release build has no rewrites and no http.
- **Rust (focused `cargo nextest`):**
  - discovery order and fallbacks; the challenge's `resource_metadata` first; `selectResource` accept and refuse;
    the issuer match (exact, a trailing slash refused, a path issuer); PKCE absent or without `S256` refused;
    `resource` with and without a PRM; scope selection and step-up union; `offline_access` only when listed;
  - client identity: preset; CIMD chosen only with all four conditions; DCR body (`application_type: native`,
    `none`, exact redirect); `client_secret` dropped; DCR reuse on the same issuer and port, new registration
    otherwise; the "enter a client ID" failure;
  - the `iss` table, all four rows, plus a repeated `iss` and a percent-encoded or trailing-slash variant; a
    mismatched `iss` with `error=` neither shows nor uses the error; the same on paste;
  - SSRF: http, `localhost`, `127.0.0.1`, `[::1]`, `10.x`, `169.254.169.254`, a name resolving to a private address,
    a redirect from metadata, an oversized answer, a stall past 15 s; a local-network server's own origin allowed and
    another origin refused;
  - refresh: 30 s margin; unknown expiry renews only after a 401; one renewal for concurrent requests; a rotated
    refresh token stored; a dropped request still stores; `invalid_grant` and `invalid_client` expire; 5xx backs
    off; `resource` and `client_id` in the body;
  - `mcp_unauthorized`: no recorded 401 gives `retry:false` with no refresh (JS cannot force one); a stale token
    gives `retry:true` with no refresh; a current token renews once; a second 401 on the renewed token gives
    `NeedsSignIn` and keeps the refresh token; 403 `insufficient_scope` never renews;
  - egress: the 401 is recorded only for an endpoint hop of the current generation; a 401 elsewhere on the origin is
    not; the token goes only to the exact endpoint; an expired MCP sign-in is refused `mcp_sign_in_needed`;
  - storage: `mcp.json` v3 round trip, with `readOnlyAuto` and `pins` kept, and v2 and v1 refused; a URL change and a removal delete the credential; export holds
    `auth.kind` and no token; the expired-means-no-access rule for both providers and MCP;
  - redacted `Debug` on every new type (2h C22, `debug_output_redacts_tokens` extended) and the no-token-exposure
    scan (2h) over `ui_*` results, audit rows, logs, notices, `mcp_config` and error text.
- **Parity with pi-mcp (Node, `npm test`):** a vectors file shared with Rust
  (`core/pidroid-core/tests/fixtures/mcp-oauth-vectors.json`) of `WWW-Authenticate` headers, discovery URL lists,
  `selectResource` cases and step-up scopes. `runtime-js/test/mcp-oauth-parity.test.mjs` runs pi-mcp's own
  `parseWwwAuthenticate`, `buildAuthorizationServerDiscoveryUrls`, `selectResource` and `stepUpScope` on them (in
  Node, not the bundle) and checks the expected outputs; the Rust test checks the same file. Rows where PiDroid is
  stricter are marked and asserted as differences, so a pi-mcp change shows up.
- **Node (`npm test`):** the mcp-http extension passes an `authProvider` only for `auth: "oauth"`; `token()` returns
  `undefined`; a 401 calls `mcp_unauthorized` once and retries once on `retry:true`; `retry:false` fails the call
  with the text; the bundle imports nothing from `@earendil-works/pi-mcp/oauth` and no `node:http`.
- **Flutter widget tests:** the Authentication choices and Client ID field; state lines; the finding, confirm and
  waiting sheets; sign-out dialog; the Inbox notice.
- **Emulator journeys** (`docs/testing/user-journeys.md`, after J45), happy paths only, against the mocks:
  - **J46. Sign in to an MCP server.** Settings → MCP servers → add `https://mcp.test/mcp` with `Sign in` → `Sign in`
    → confirm `as.test` → `Allow` → `Return to PiDroid`. Expected: `Signed in to <server>.`, `Signed in at as.test`,
    and a turn whose MCP tool answer holds `auth ok`.
  - **J47. A server that turns out to need sign-in.** Add the server with `None`; start a turn. Expected: the Inbox
    shows `<server> needs you to sign in.`; signing in from the notice lists its tools, and a turn answers `auth ok`.
  - **J48. Renewal without asking.** The mock issues `expires_in=60`. Wait past the margin, then send. Expected: the
    answer holds `auth ok` and no sign-in sheet or notice appears.

## Review focus

1. Every auth request: https, strict resolver, IP literals, no redirects, caps, the local-network exception only for
   the server's own origin.
2. The listener order for MCP: path, `state`, `iss`, `error`, `code`; paste the same.
3. CIMD's four conditions; never pi.dev; DCR's body and reuse rule.
4. `mcp_unauthorized` cannot be used by JS to force refreshes or to mark a server signed out.
5. `resource` and `client_id` on every token request; refresh only to the stored endpoint.
6. The expired-means-no-access change across 2h's call sites (`Registry::status`, `SecretStore::list`, the
   `Refresher`, egress's `expired` check at `egress/mod.rs` L980).
7. Token exposure: `meta` holds no secret; `Debug`; errors never carry a body.
8. Generation bumps on sign-in and sign-out, so no observation or challenge from before lands after.

## Known gaps

- **An AS that matches loopback redirect URIs exactly, port included,** rejects CIMD's port-less document and a reused
  DCR client on a new port. DCR registers the exact port per sign-in, which covers it; CIMD does not.
- **A server that advertises the wrong AS** cannot be fixed by the user (D6).
- **Revocation shows only at the next 401.**
- **The freezer, Chrome's Local Network Access and work-profile loopback** are as 2h's known gaps.
- **A token reaches everything the server's API allows** for its scope; PiDroid's per-tool capability still gates
  each call.

## Architecture spec updates

At phase end, not now:

- §7.3 Secrets: an MCP server's credential is a token or an `mcp_oauth` sign-in; Rust signs in and renews.
- §7.3 Network egress: auth requests for MCP sign-in (https, public, no redirects) and the 401 observation.
- §7.7 mcp-http: drop "MCP OAuth is Later".
- §12 Later: remove MCP OAuth; keep the wrong-AS override and confidential clients.

## Left to the planner

- Task order. Suggested: the mocks; `AuthHttp::discovered`; discovery and the parity vectors; client identity; the
  session's MCP target and the `iss` check; `mcp.json` v3 and the credential; the 401 observation and
  `mcp_unauthorized`; refresh; mid-phase run; Flutter; journeys; full run.
- Whether `McpPlan` lives in `signin/` or `mcp/`.

## Decisions

Each is the spec writer's recommendation, for the controller to rule on.

D1. **CIMD ships in code, off until a document is hosted; DCR is the working default.**
   - **Question:** CIMD needs an https document PiDroid controls (`SPEC/client-registration.mdx` L36–L41). There is
     no PiDroid domain today. Ship CIMD, DCR, or both?
   - **Ruling:** build the CIMD path behind `PIDROID_MCP_CIMD_URL` (unset by default) and use DCR until the owner
     hosts the document shown in [Client identity](#client-identity) (Owner item 1).
   - **Why:** DCR is deprecated but supported for at least twelve months (L140–L151), and is what most ASes accept
     today; CIMD is the spec's future. Building both now costs one branch.
   - **Cost if wrong:** an AS that drops DCR before the document exists needs a pre-registered client id.
D2. **A pre-registered client id is a field in the server sheet.**
   - **Question:** the spec's priority 1 and 4 (L13–L18).
   - **Ruling:** optional `Client ID`, public client, redirect `http://127.0.0.1/callback` on any port; it overrides
     CIMD and DCR (pi's `oauth.clientId`, `PI/packages/coding-agent/docs/mcp.md` L146–L161).
   - **Cost if wrong:** an AS that pins the port cannot be used with a pre-registered id.
D3. **No client secrets.**
   - **Question:** pi supports `client_secret_basic`/`_post` (`PMO/flow.js` L32–L60). Store a secret?
   - **Ruling:** no. A secret in a phone app is not confidential (RFC 8252 §8.5), `meta` is non-secret by design, and a
     new secret field would bump the secrets format. A DCR answer's `client_secret` is dropped.
   - **Cost if wrong:** servers whose AS only accepts confidential clients cannot be used; a later phase adds a sealed
     field with a format bump.
D4. **The flow runs in Rust; pi-mcp's `./oauth` is a reference and a test oracle only.** (Approaches 1.)
D5. **No PRM: use the server's origin as the AS, as pi-mcp does.**
   - **Question:** the spec says servers MUST serve a PRM (`SPEC/authorization-server-discovery.mdx` L13–L15) and a
     client may abort (L125). Abort or fall back?
   - **Ruling:** fall back (`PMO/discovery.js` L125). The AS is then the server's own origin, no new party, and
     `resource` is still sent.
   - **Cost if wrong:** none in security; a few servers sign in that a strict client would refuse.
D6. **No `authServerMetadataUrl` override.** It lets the user point a server at any AS; pi trusts it "as configured"
   (`PI/packages/coding-agent/docs/mcp.md` L189–L202). It is a sharp tool for a rare misconfiguration. **Cost if
   wrong:** such a server cannot be used until its operator fixes it.
D7. **401 handling: Rust observes, JS asks, Rust decides; one forced renewal per access token.** (Refresh, Approaches
   4.) **Why:** upstream's retry-once shape without trusting JS. **Cost if wrong:** a flapping server shows
   `Sign in again` sooner than it should; the refresh token is kept, so one tap fixes it.
D8. **Confirm the AS host before opening the browser.**
   - **Question:** the authorize URL's host comes from server-controlled metadata. Open at once, as 2h does for fixed
     hosts?
   - **Ruling:** one confirm step in trusted UI naming the host. **Why:** a hostile server can choose a look-alike
     host; trusted UI is where PiDroid states facts. **Cost if wrong:** one extra tap per sign-in.
D9. **Authorization server endpoints are always https; the local-network flag lifts the address filter only for the
   server's own origin.**
   - **Question:** a self-hosted server on the LAN may have its AS on the LAN.
   - **Ruling:** allowed when the AS shares the server's origin and that origin is https; a LAN AS on another origin
     or on http is refused. **Why:** `SPEC/security-considerations.mdx` L42, and the local-network flag was granted
     for one URL (2e decision 11). **Cost if wrong:** some home-lab setups need the AS behind the same origin.
D10. **`mcp.json` goes to version 3; version 2 and older are refused.** (`CLAUDE.md`.) The secrets format stays 3.
D11. **`offline_access` is added when the AS lists it.** pi does not add it; the spec allows it
   (`SPEC/index.mdx` L328). **Why:** without a refresh token, a phone user signs in again every token lifetime.
   **Cost if wrong:** some consent screens list "offline access"; an AS that refuses the scope fails the sign-in,
   which a retry without it would fix (planner may add that retry).
D12. **MCP renews 30 s before expiry, not 5 minutes.** (`PMO/auth-provider.js` L11.) **Cost if wrong:** a slow
   network can send a token that expires in flight; the 401 path renews it.
D13. **An `iss` mismatch ends the sign-in.** The response carried the right `state`, so it belongs to this sign-in
   and is wrong; waiting would only hide it. **Cost if wrong:** none known.
D14. **A sign-in that the server needs is never started by the agent.** Notice plus tool error text, as P2 tells the
   model to ask the user (`P2/docs/mcp-durable.md` L633–L635). **Cost if wrong:** one more step for the user.
D15. **Issuer comparison is exact.** pi-mcp trims a trailing slash (`PMO/discovery.js` L93–L96) because its own URL
   parsing adds one to bare origins; Rust keeps the listed string, so the reason does not apply. **Cost if wrong:** a
   server whose PRM and AS disagree by a slash fails; adopting pi's trim keeps the host check and is a one-line
   change.
D16. **Expired means no access token, for every `oauth` credential.** (The credential.) **Cost if wrong:** a provider
   credential with access and no refresh would now count as usable; 2h's exchange always stores a refresh token, so
   none exists.
D17. **Read-only defaults and pins are Phase 4's.** Phase 4 Task 4 ruled that a new server asks before every tool and
   that "Allow read-only tools without asking" is an opt-in on the server page, pinned to tool and instructions digests.
   A sign-in bumps the generation so the pins are compared with the signed-in list; Phase 5 adds no auto-allow. A save
   that changes the auth kind or client id clears the opt-in and pins, as a URL change does (plan P11).

## Owner items

1. **CIMD hosting.** Please choose an https location PiDroid controls (a project domain, or a GitHub Pages file under
   the project) for `client.json` as shown in [Client identity](#client-identity). Until then builds use DCR (D1).
2. **Client name.** DCR and CIMD send `client_name: "PiDroid"` and, for CIMD, a `client_uri`. Please confirm the name
   and the project page URL.
3. ~~**Ask before every tool** for signed-in servers (D17)~~: closed by Phase 4 Task 4 (ask by default, opt-in read-only auto-allow).
