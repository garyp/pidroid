# PiDroid v2 Phase 2h: Sign in to AI providers (design)

- **Date:** 2026-12-07. Written and adopted without owner review (`CLAUDE.md`, "Autonomy between phases"). Every open
  question is decided below. The controller's calls are C1–C10 and the spec writer's calls are C11 onward. The items
  that need the owner are listed under [Owner items](#owner-items).
- **Spec:** [architecture design](2026-11-24-pidroid-v2-architecture-design.md) §7.1 (foreground service, L252–254),
  §7.3 Secrets (L393–401, the bullet "OAuth (Later)"), Network egress (L403–418), §11 Follow-up built-ins (L839–847).
  This phase does not edit the architecture spec. [Architecture spec updates](#architecture-spec-updates) lists the
  edits for phase end.
- **Inputs:** the [2g design](2026-12-06-pidroid-v2-phase2g-providers-design.md):
  - "OAuth readiness" (L535–625): credential kinds, auth methods per row, a binding's method, refresh in Rust, and the
    statuses and APIs;
  - C20 (OAuth-ready formats), C21 (no provider is special), C3 (one origin, one owner), C22 (key notes on `net:`
    cards), C25 (the Rust test model server) and C26 (redirects only on the same server).
- **Upstream checked 2026-12-07:** pi-ai is still **1.8.0** on npm (`dist-tags.latest`, published 2026-12-03), the
  version runtime-js pins. Upstream `main` has an empty `[Unreleased]` and the same OAuth constants (`packages/ai/
  CHANGELOG.md` L3). Abbreviations:
  - `OA` = `runtime-js/node_modules/@earendil-works/pi-ai/dist/auth/oauth`;
  - `PIAI` = `…/pi-ai/dist`;
  - `UPCL` = upstream `packages/ai/CHANGELOG.md` on `main`.

  androidx.browser is **1.10.0**, released 2026-03-25; no later version is listed in
  `dl.google.com/android/maven2/androidx/browser/browser/maven-metadata.xml`.

## Intent

2g made every format and API ready for OAuth but shipped only API keys. 2h adds sign-in for the two providers whose
sign-in is built for third-party apps:

- **OpenRouter:** its PKCE flow gives the user a normal API key that they control (`OA/openrouter.js` L1–8).
- **OpenAI, "Sign in with ChatGPT" (SIWC):** an OAuth token that bills the user's ChatGPT Plus or Pro plan and is
  sent to `api.openai.com` (`OA/openai-chatgpt.js` L1–6).

The upstream flows are Node-only (`node:http`, `node:crypto`), and they put tokens in JS. 2h therefore ports their
protocol to Rust and opens the browser from Kotlin. As in 2g, tokens live only in Rust.

## Goals

1. **Sign in from the provider page.** The page's `Sign in` section, laid out in 2g, lists `Sign in with
   OpenRouter` on the OpenRouter page and `Sign in with ChatGPT` on the OpenAI page (C2). An `API key` row is still
   listed on both pages. A Custom Tab opens the provider's consent page, and the result is stored in Rust.
2. **Statuses that tell the truth.** Rust now reports `SignedIn` (`Signed in`) and `Expired` (`Sign in again`). A
   provider that has expired is not usable, and its conversations open the required picker with a reason.
3. **Refresh that the user never sees.** Rust refreshes a ChatGPT token inside egress before it expires (C5).
4. **Sign out** with `remove_provider_credential`, the 2g call.
5. **Tokens never leave Rust.** JS, Kotlin, Flutter, logs and audit rows never see an access token, a refresh token,
   the PKCE verifier or an OpenRouter key.

## Non-goals

- **Sign-in flows whose terms forbid it or are unclear** (C3): Anthropic Claude Pro/Max, OpenAI Codex (legacy),
  GitHub Copilot through VS Code's client id, Kimi, Meta, Radius and xAI.
- **Device-code and copy-code flows.** Neither shipped flow uses them. The `OAuthFlow` variants from 2g stay defined
  and unused.
- **MCP server OAuth.** It is a separate spec (§7.3 "OAuth (Later)").
- **An account label.** `UiProvider.account_label` stays `None` (C16).
- **Revoking tokens at the provider on sign-out.** Upstream's `/logout` deletes the credential locally too
  (pi-coding-agent `docs/providers.md` L14–18).
- **On-device models (Phase 3) and the virtual-model router** (C10).

## Anti-goals

- **Tokens in JS.** The runtime sees only `pidroid-secret:provider-<id>`, as it does for keys (2g C20 item 4).
- **Pretending to be another client.** PiDroid never sends another product's client id, user agent or identity
  headers, and never rewrites prompts or tool names to look like another product (C3).
- **A listener left open.** The loopback listener exists only while a sign-in is running. It is bound to
  `127.0.0.1` only and handles exactly one matching callback. When the sign-in ends, it closes the listener and every
  connection it accepted (C4, C12).
- **A token destination taken from runtime or server data.** Where a token or key may go comes only from the Rust
  table (2g anti-goal), and so do the authorize and token URLs.
- **Migration code** (`CLAUDE.md`). No stored format changes (C8).

## Constraints

- **Rust is the only security boundary** (§7.3). PKCE, `state`, the listener, the token exchange, refresh and
  storage all run in Rust. Kotlin only opens the browser and keeps the process alive. It receives the authorize URL,
  which holds `state` and the PKCE challenge but never the verifier.
- **Dependencies.**
  - **Rust:** no new crate. `sha2`, `base64`, `getrandom`, `reqwest`, `url` and `tokio` are already dependencies of
    `pidroid-core`. `hyper`, `hyper-util` and `http-body-util` are already workspace dependencies (`core/Cargo.toml`
    L36–38, used by `test-support`), so `pidroid-core` adds `hyper.workspace = true`, `hyper-util.workspace = true`
    and `http-body-util.workspace = true` (C23).
  - **Android:** `androidx.browser:browser:1.10.0` (Jetpack, which `CLAUDE.md` allows).
  - **Dart and npm:** nothing new.
- **Upstream first.** Each flow's wire protocol is upstream's, cited per constant. The redirect, port, path, scopes,
  parameters, body encoding and checks are the same as in `OA/openai-chatgpt.js` and `OA/openrouter.js`. PKCE is
  upstream's: a 32-byte verifier and an S256 challenge (`OA/pkce.js` L19–30). The 1.8.0 fix that closes every
  callback connection is ported too (UPCL L29; `OA/callback-server.js` L136–144). For both methods the listener
  follows upstream's shared callback server (`OA/callback-server.js` L43–77), as C20 sets out. These differences are
  deliberate:
  - PiDroid stores the real expiry and applies one 5-minute margin, where upstream stores the expiry minus
    3 minutes (`OA/openai-chatgpt.js` L25–26, L151; `PIAI/auth/resolve.js` L96–116);
  - PiDroid sends its own `agent_name_hint`, `PiDroid` (C2);
  - for SIWC, the listener follows the shared server rather than SIWC's own server in `OA/openai-chatgpt.js`
    L73–101. SIWC's server reads `?error=` before it checks `state` (L80–85), and it answers 200 before the exchange
    (L95–96, L233–235). PiDroid checks `state` first, `?error=` included, and runs the exchange before it answers
    (C20).
- **Testing cadence** (`CLAUDE.md`). Each task runs its focused tests. The full `scripts/test.sh` and the emulator
  journeys run once mid-phase, after the Rust flows and refresh, and again at phase end. No real account or key is
  used: all tests run against the mock (C9).

## Approaches

### 1. Where the flows run

- **(a) Rust for the protocol, Kotlin for the browser (chosen, C4).** Tokens stay in the one place that already holds
  keys, and egress can refresh a token without a round trip.
- (b) Run pi-ai's flows in the JS runtime with Node shims. The runtime is untrusted and would hold the refresh token.
  2g's anti-goals rule this out.
- (c) AppAuth-Android in Kotlin. It is a third-party library that is not Jetpack, so the owner would have to approve
  it. Tokens would sit in Kotlin, and Rust would still need its own refresh. It also does not support SIWC's dynamic
  `client_id` returned in the callback (`OA/openai-chatgpt.js` L39–42) without custom code. Rejected.

### 2. How the browser returns the code

- **(a) A loopback listener in Rust (chosen).** SIWC's redirect is fixed at `http://127.0.0.1:1455/auth/callback`
  (`OA/openai-chatgpt.js` L19–22). OpenRouter's redirect is any loopback port with a random path
  (`OA/openrouter.js` L104–114). AnythingLLM's Android app runs SIWC this way: a loopback listener plus a Custom Tab
  (github.com/Mintplex-Labs/anythingllm-mobile/pull/121).
- (b) Auth Tab (`AuthTabIntent`, androidx.browser 1.10.0) with a custom scheme or a verified https redirect. SIWC's
  registration does not accept one (developer.chrome.com/docs/android/custom-tabs/guide-auth-tab). Rejected.
- (c) The user pastes the redirect URL. This is upstream's fallback (`OA/openai-chatgpt.js` L44–60, L223–233), and
  PiDroid keeps it only as a fallback (C13). On its own it is a poor experience on a phone.

### 3. Keeping the process alive while the browser is in front

On Android 14 and later, a cached process is frozen about 10 s after it becomes cached
(source.android.com/docs/core/perf/cached-apps-freezer). A listener in a frozen process cannot answer Chrome.

- **(a) A `shortService` foreground service for the sign-in (chosen, C4).** It needs no extra permission beyond the
  `FOREGROUND_SERVICE` permission the app already holds, it is started while the activity is visible, and it is meant
  for short critical work.
- (b) Reuse `AgentService`. Its `specialUse` subtype says "Runs the user's on-device AI agent tasks" (manifest), and
  Rust's wake plan owns its start and stop (§7.1). Rejected: it would mix two owners.
- (c) No service: rely on the kernel queueing the connection until the user returns, plus paste. Chrome may time out
  first. Rejected as the main path, but kept as the fallback when (a) times out.

## Design

### Methods in the table (Rust)

`providers/builtin.rs`'s `OAuthMethod` grows code-only fields. The table is static Rust, so nothing stored changes.
The fields are:

- `id`, `label`;
- `result: Key | Tokens`;
- `client_id: Option<&'static str>`;
- `authorize_url`, `token_url`;
- `scopes`, `required_scope: Option<&str>`;
- `extra_params`, `resource: Option<&str>`;
- `token_body: Form | Json`;
- `redirect: Loopback { port: Fixed(u16) | Any, path, random_suffix: bool }`;
- `origins`, `auths`: each the same as the row's API-key method.

The method constants live in a hand-written module, `providers/oauth.rs`, with an upstream citation on each line.
`gen-builtins.mjs` appends `AuthMethod::OAuth(oauth::<NAME>)` for the rows that a new `oauth` map in
`scripts/builtin-overrides.json` lists (C11).

| | `openrouter_oauth` (OpenRouter row) | `chatgpt` (OpenAI row) |
|---|---|---|
| Label | `Sign in with OpenRouter` | `Sign in with ChatGPT` (`OA/openai-chatgpt.js` L255) |
| Result | `Key`, stored as `api_key` (C1) | `Tokens`, stored as `oauth` |
| Authorize | `https://openrouter.ai/auth?callback_url&code_challenge&code_challenge_method=S256` (`OA/openrouter.js` L16, L116–121) | `https://auth.openai.com/api/accounts/authorize` with `client_id`, `agent_name_hint=PiDroid`, `ext_agent_host_id=urn:uuid:<install id>`, `response_type=code`, `redirect_uri`, `resource`, `scope`, `state`, `code_challenge`, `S256`, `nonce` (L16, L204–217) |
| Exchange | `POST https://openrouter.ai/api/v1/auth/keys`, JSON `{code, code_verifier, code_challenge_method}`, 30 s timeout; the answer must have a `key` string (L17, L19, L52–95) | `POST https://auth.openai.com/api/accounts/oauth/token`, form `grant_type=authorization_code, client_id=<issued>, code, code_verifier, redirect_uri, resource` (L17, L156–164); the answer must hold `id_token`, `access_token`, `refresh_token`, `scope` including `chatgpt.tokens.use.direct`, and `expires_in` > 0 (L136–170) |
| Redirect | `http://127.0.0.1:<any>/oauth/callback/<random UUID>`; no `state` (L105–110) | `http://127.0.0.1:1455/auth/callback`, a fixed port; the callback must carry `code`, a matching `state` and the issued `client_id` (L19–22, L30–43) |
| Client id | none | upstream's fixed `dynamic_agent_client` (L13, L206), which the build variable `PIDROID_OPENAI_SIWC_CLIENT_ID` can override (C2); the issued id is stored in `meta.clientId` |
| Refresh | none: the key does not expire (L96–101) | form `grant_type=refresh_token, client_id=<issued>, refresh_token, resource` (L172–184) |
| Origins and slots | `https://openrouter.ai`, both 2g slots (C1 of 2g) | `https://api.openai.com`, `Authorization: Bearer` (`PIAI/providers/openai.js` L12–23: `toAuth` gives `apiKey`) |

### Sign-in session (Rust)

A new `signin` module in `pidroid-core` runs **one sign-in at a time per app**. Starting a new sign-in cancels the
running one (C14). A sign-in goes through these steps:

1. **`start_sign_in(provider, method) -> UiSignIn {id, url, provider_name, method_label, expires_at_ms}`.**
   - Rust checks that the method is listed. Both shipped methods are always listed (C2).
   - Rust generates the PKCE verifier and challenge, `state` (32 random bytes, base64url) and `nonce`.
   - Rust binds the listener, builds the authorize URL from the table and returns it. Kotlin opens the URL.
   - If port 1455 is busy, the call fails with the Copy text. Upstream fails the same way (L197–203).
2. **The listener** (C12, C20) is hyper http1 on `127.0.0.1`. It checks each request in the order of upstream's
   shared server (`OA/callback-server.js` L43–77):
   1. A method other than GET, or a path other than the exact one, gets **404**, and the sign-in keeps waiting
      (L44–46). For OpenRouter the exact path includes the random suffix.
   2. For SIWC, a `state` that is missing or does not match gets **400**, and the sign-in keeps waiting (L50–53).
      This check comes before everything else, `?error=` included, so a forged `?error=` with no `state` cannot end
      a sign-in. OpenRouter sends no `state`; its random path stands in for it.
   3. A callback that arrives after one has been claimed gets 409 (L54–57).
   4. An `error` parameter ends the sign-in as failed and gets 400 (L58–63). Its value is shown only when it matches
      `[a-z_]{1,64}`, so a Free plan shows `not_eligible`.
   5. A missing `code` gets 400, and the sign-in keeps waiting (L64–68). For SIWC, a missing issued `client_id` also
      gets 400 (`OA/openai-chatgpt.js` L39–41).
   6. Otherwise the callback is claimed, and step 3 runs **while the browser waits**. A successful exchange is
      answered with **200** and the success page; a failed one with **502** and the failure page (L69–77). Then the
      listener stops accepting.
3. **Exchange** runs in Rust's sign-in client (C15). The exchange checks (table) are applied. Any failure is reported
   as `HTTP <status>` or an OAuth `error` code. A response body is never shown or logged, because it can echo a
   token. With the paste fallback (step 7) there is no browser waiting, so no page is sent.
4. **Store, atomically replacing any stored credential of that provider:**
   - OpenRouter is stored as `Credential::ApiKey`, with the binding method `openrouter_oauth`. The key must pass
     `set_provider_key`'s key rule.
   - SIWC is stored as `Credential::Oauth{method:"chatgpt", access, refresh, expiresMs: now + expires_in·1000,
     scopes, meta:{clientId}}`.

   Then 2g's live apply runs: the bindings, routes, broker and the runtime's `setProviders` (2g C4).
5. **The end.** On success, failure, `cancel_sign_in(id)`, a 5-minute timeout (upstream OpenRouter's
   `LOGIN_TIMEOUT_MS`, L18) or app shutdown:
   - the listener is dropped, and every accepted connection is closed;
   - the verifier and `state` are zeroized;
   - Kotlin's service is stopped.

   Code that has been sent always finishes: an exchange already sent is not abandoned on cancel. But a cancel during
   the exchange wins (amended at the final review, rulings I1): the exchange may finish, nothing is stored, the
   sign-in ends `Cancelled`, and the old credential stays. A new start and shutdown cancel the same way. UPCL L391's
   rule (store what was sent) is about refresh, where dropping a sent request loses a rotated refresh token; a first
   exchange has no such cost.
6. **Progress** reaches Flutter through `watch_sign_in(id, sink: StreamSink<UiSignInState>)`. The states are
   `Waiting`, `Exchanging`, `Done`, `Failed{reason}`, `Cancelled` and `TimedOut`. The stream follows the house
   pattern (`watch_status`, `ui/api/mod.rs` L346).
7. **`finish_sign_in(id, callback_url)`** is the paste fallback (C13). Rust parses the URL, requires the redirect's
   exact origin and path (the random path for OpenRouter), applies the same `state` and `client_id` checks, and then
   runs step 3.

The **install id** (`ext_agent_host_id`) is a UUID v4 that Rust makes on the first SIWC sign-in and keeps in
`policy.db`'s key-value `settings` table as `install_id`. The schema does not change (C8, C17).

### Refresh inside egress (Rust)

This implements 2g C20 item 4 (C5). Before egress substitutes the placeholder of an `oauth` credential, it handles
these cases:

- **`expiresMs - now < 5 min`:** egress takes that provider's refresh lock (a `tokio::sync::Mutex` per provider).
  Under the lock it reads the credential again, because another request may have refreshed it already. If it still
  needs a refresh, egress posts the refresh request, seals the new access token, the rotated refresh token (or the old
  one if none came back) and the new expiry with the store's atomic replace, and then substitutes. The refresh runs as
  a task that is not cancelled when the request that triggered it is dropped (UPCL L391).
- **An `invalid_grant` answer** (HTTP 400 or 401 with `error=invalid_grant`): the credential is sealed again with
  empty `access` and `refresh` and `expiresMs: 0`. The old tokens are zeroized.
  - An `oauth` credential with an empty `refresh` is **Expired**. It is not usable, its status is `Sign in again`,
    and the request is refused with `sign_in_expired`.
  - A conversation that uses that provider opens the required picker with the reason in the Copy table.
- **A network failure, a timeout or a 5xx:** only this request is refused (`sign_in_refresh_failed`), and the status
  stays `SignedIn`. That provider's refreshes back off for 30 s (C15).
- **Substitution** follows 2g, except that it now accepts `oauth`. The value is the access token, and it goes only in
  the binding's slots (`Authorization: Bearer`) toward `https://api.openai.com`. A placeholder anywhere else is still
  `PlaceholderMisuse`.

### Registry and secrets changes (Rust, C21)

2g's registry knows only `api_key` bindings. 2h changes it in four places. **None of them changes a stored format**:
the secrets file stays at format 3, and the sealed `{binding, credential}` entries keep their shape (C8).

- **`Registry::new`** (`providers/registry.rs` L86–89) compares a stored binding with `builtin_binding`
  (`providers/mod.rs` L50–57), which is built only from the row's `api_key` method. It must accept a credential whose
  binding matches **any** of the row's methods (its method id, origins and slots). Otherwise a signed-in credential
  is ignored.
- **`Registry::status`** (L148–155) must produce `SignedIn` for a usable credential of an OAuth-kind method, and
  `Expired` for an `oauth` credential with an empty `refresh`.
- **`SecretStore::list`** (`secrets/mod.rs` L250–258) returns `(SecretBinding, CredentialKind)`. It must also tell
  whether an `oauth` credential is expired, for example with a `CredentialState { kind, expired }`. It still returns
  no value.
- **Validation** (`secrets/mod.rs`, the value check at L377) refuses an empty value. It must accept the expired shape:
  an `oauth` credential with empty `access` and `refresh` and `expiresMs: 0`. An `api_key` with an empty key is still
  refused.

### Origins and routes (C3 of 2g)

Both shipped methods use the same origin as their row's API-key method, so a route follows the active method with no
change.

- **`chatgpt.com` is never an origin in 2h.** SIWC sends tokens to `api.openai.com` (`OA/openai-chatgpt.js` L1–6,
  L18). `chatgpt.com/backend-api` belongs only to Codex (legacy), which 2h does not ship.
- **Rule for later methods.** A provider's taken origins (`Registry::taken_origins`, `builtin_origins`) become the
  union of every listed method's origins, so a later method on a new origin cannot be shared with a custom provider
  or an MCP server.
- **Auth hosts are not routes.** `auth.openai.com` is neither a provider origin nor a route, and it has no binding.
  Only Rust's sign-in client calls it. A runtime request there needs a `net:` card and carries no credential.

### Runtime side (JS, C19)

An `oauth` credential cannot be handed to pi-ai as it stands. pi-ai's `resolveStoredOAuth` calls `oauth.toAuth`
through `lazyOAuth` (`PIAI/auth/helpers.js` L38–51). `lazyOAuth` dynamically imports `openai-chatgpt.js`
(`OA/load.js` L18–21, L37–40), which is Node-only (`node:http`, `node:crypto`). pi-ai also refreshes in JS when
`expires` is less than 5 minutes away (`PIAI/auth/resolve.js` L96–105), and PiDroid's `ProviderSet.modify` throws
`READ_ONLY` (`runtime-js/src/providers.ts` L102, L131–132). The adapter therefore does three things:

- **Register stub flows through upstream's bundle hook.** At boot the adapter calls
  `registerBundledOAuthFlowLoaders` (`OA/load.js` L22–26). This is the hook pi-ai's own bundled builds use
  (`PIAI/lazy-oauth.js` L1–11; `PIAI/bun-oauth.js` L4–13). Every loader returns a PiDroid stub, so no
  `auth/oauth/*.js` module is ever imported.
  - The stub for the shipped oauth method (`openaiChatGPT`) has `toAuth(credential)` return
    `{apiKey: credential.access}`, which is the placeholder. It is the same shape as upstream's `toAuth`
    (`OA/openai-chatgpt.js` L258–260), so the placeholder is sent as the bearer key.
  - Its `login` and `refresh` throw `sign-in and refresh run in Settings → Providers`.
  - The stubs for every other flow throw on every call, because no other flow ships.
- **Report the credential with a far-future expiry.** `Registry::boot_providers` adds a non-secret field
  `credential: "api_key" | "oauth"` to each keyed provider. `ProviderSet` reports an `oauth` provider as
  `{type: "oauth", access: <placeholder>, refresh: "", expires: Number.MAX_SAFE_INTEGER}`, so pi-ai's expiry check
  never fires and pi-ai never tries a JS refresh. Rust owns refresh (C5).
- **Let pi-ai keep its own model filter.** Because the credential's `type` is `oauth`, pi-ai filters OpenAI's
  classifier models by itself (`PIAI/providers/openai.js` L22–23).

No headers or account id are needed. This satisfies 2g's last OAuth bullet (C6).

### Android host (Kotlin)

- **`openSignIn(url, title)` (Pigeon).**
  - It starts `SignInService` (`foregroundServiceType="shortService"`) while the activity is visible. The service's
    notification reads `Signing in to <provider>…`.
  - It then launches `CustomTabsIntent` (androidx.browser 1.10.0). With no Custom Tabs browser it falls back to
    `ACTION_VIEW`, and with no browser at all it reports `no_browser`.
- **`endSignIn()`** stops the service. `SignInService.onTimeout` (Android's shortService limit, about 3 minutes) stops
  the service and leaves the listener running (C4).
- **The way back to the app.** Android 15 and later block background activity starts (AnythingLLM PR above). The
  success page therefore has a `Return to PiDroid` link to `pidroid://sign-in-done`.
  - A new `SignInReturnActivity` handles that link. It has no UI, is exported and has the `BROWSABLE` category.
  - It starts `MainActivity` with `NEW_TASK | CLEAR_TOP | SINGLE_TOP`, which closes the tab if the tab is in PiDroid's
    task, and then finishes. `NEW_TASK` (fix round 1): the activity is exported, so without it an app that fires the link
    without `NEW_TASK` would get a second `MainActivity` and Flutter engine inside its own task (task hijacking).
  - It ignores any data in the intent, so any page may link to it without harm (C18).
- Kotlin never sees a token. The authorize URL has only `state` and the challenge.

### Flutter

- The `Sign in` section on `BuiltinProviderPage` (`ui/lib/settings/providers_page.dart` L274) lists the method rows
  in table order, with `API key` last. When a stored credential uses a method, that row shows the status and a
  `Sign out` (or `Remove key`) action.
- **Starting a sign-in** while a credential of another method is stored opens a replace dialog first. The old
  credential is replaced only when the new sign-in succeeds (C14).
- **While waiting,** a sheet shows `Waiting for <provider> in your browser…`, a `Cancel` button, and after 20 s
  `Browser didn't come back?`, which opens a field for pasting the address (C13).
- `UiProviderStatus.SignedIn` and `Expired` get their Rust texts. The OpenRouter sign-out dialog says that the key
  stays on the OpenRouter account.

## Copy

| Where | Text |
|---|---|
| Method rows | `Sign in with ChatGPT`, `Sign in with OpenRouter`, `API key` |
| Statuses (Rust) | `Signed in`, `Sign in again` (2g, `registry.rs` L44–55) |
| ChatGPT helper | `Uses your ChatGPT Plus or Pro plan. Requests go to api.openai.com.` |
| OpenRouter helper | `Creates an OpenRouter key on your account and stores it here.` |
| Replace dialog | `Replace the saved <name> <key/sign-in> with this one? The old one is deleted when sign-in succeeds.` / `Continue`, `Cancel` |
| Waiting sheet | `Waiting for <provider> in your browser…`; `Cancel`; `Browser didn't come back?`; field `Paste the address from the browser`; `Continue` |
| Success page (Rust HTML, no script) | `PiDroid is signed in to <provider>. You can close this tab.` and link `Return to PiDroid` |
| Error page | `Sign-in did not finish. Return to PiDroid to try again.` |
| Snackbars | `Signed in to <provider>.` / `Signed out of <provider>.` / `Sign-in cancelled.` |
| Failures (Rust `failed`) | `Sign-in failed: <reason>`, where reason is one of `timed out`, `<provider> answered <error code>`, `HTTP <status>`, `the answer was not understood`, `the plan lacks API access (chatgpt.tokens.use.direct)`, `port 1455 is in use by another app; close it and try again`, `no browser`, `the pasted address is not this sign-in's` |
| Sign-out dialogs | `Sign out of <name>? Conversations that use <name> will ask you to choose another model.`; OpenRouter adds `The key stays on your OpenRouter account; delete it at openrouter.ai/keys if you no longer need it.` |
| Required picker (Rust) | `This conversation's provider needs you to sign in again.` / `The default model's provider needs you to sign in again.` |
| Refused request (Rust) | `sign_in_expired`: `<name> needs you to sign in again in Settings → Providers.`; `sign_in_refresh_failed`: `Could not renew the <name> sign-in: <reason>. Try again.` |
| Service notification | `Signing in to <provider>…` |

## Testing

- **Mock OAuth server** (C9) in `test-support`'s `mock_provider`, on the C25 origin. It serves:
  - `GET /api/accounts/authorize`: a page with `Allow` and `Deny` buttons that redirects to `redirect_uri` with
    `code`, `state` and the test issued client id;
  - `POST /api/accounts/oauth/token`: the authorization-code and refresh grants;
  - `GET /auth` and `POST /api/v1/auth/keys` for OpenRouter.

  It has armable failures: `invalid_grant`, `not_eligible`, a missing scope, a missing `id_token`, a 5xx and a stall.
  It also has counters for exchanges and refreshes, and it checks PKCE (the S256 of the verifier must equal the
  challenge).
- **Test-hooks builds** use the test client id `pidroid-test-client` and point `auth.openai.com` and `openrouter.ai`
  at the mock through `builtin_mock_rewrites` (`jni/mod.rs` L122), which now also takes the methods' auth hosts. In
  the authorize URL that Chrome opens, the mock origin replaces the real one. Desktop tests may bind the fixed port to
  0.
- **Rust (focused `cargo nextest`):**
  - PKCE: a vector from RFC 7636 Appendix B, and a 43-character verifier.
  - `state` (C20): a mismatch or a missing value gets 400 and the sign-in goes on; the right value completes it.
    `signin_error_without_matching_state_is_ignored`: `?error=access_denied` with no `state`, then with a wrong
    `state`, each gets 400 and leaves the sign-in waiting; a valid callback afterwards still completes it.
  - Listener: a method other than GET and a wrong path each get 404 and the sign-in goes on; the request limits; a
    second callback after success is refused because the listener is closed; every connection is closed at the end;
    a busy port 1455 gives the Copy text.
  - Exchange before the page (C20): the browser's request is answered only after the exchange. A good exchange gives
    200 and the success page; a failed exchange (the mock's 5xx, a missing scope) gives 502 and the failure page.
  - The 5-minute timeout (`tokio::time::pause`), cancel, and cancel during an exchange (it finishes, but
    nothing is stored, it ends `Cancelled`, and the old credential stays).
  - Exchange checks: no `id_token`, a missing scope, `expires_in` ≤ 0, no issued `client_id`, and an OpenRouter
    answer without `key`.
  - Refresh:
    - under the margin it refreshes first;
    - two concurrent requests cause one refresh;
    - a dropped request still stores the rotation;
    - an answer with no `refresh_token` keeps the old one;
    - `invalid_grant` leads to Expired, the picker reason and `sign_in_expired`;
    - a 5xx refuses one request only, and the 30 s backoff applies.
  - Substitution of an `oauth` placeholder: only in `Authorization` toward `api.openai.com`; off-origin and in the
    body it is refused.
  - Client id (C2): by default the authorize URL carries `client_id=dynamic_agent_client`; a build with
    `PIDROID_OPENAI_SIWC_CLIENT_ID` carries that value instead; refresh always uses the issued id.
  - Registry (C21): a signed-in credential is accepted by `Registry::new` and reported `SignedIn`; the expired shape
    passes validation and is reported `Expired`; `SecretStore::list` reports `expired` with no value.
  - **Redacted `Debug`** (C22): `debug_output_redacts_tokens` formats with `{:?}` and `{:#?}` every type that holds a
    token (`Credential`, `OAuthCredential`, the sign-in session, the token and refresh answers), each holding a known
    marker string, and asserts that the marker is absent from the output.
  - Paste: the right URL works; a wrong origin, path or `state` is refused.
  - **No token exposure:** after sign-in and refresh, no `ui_*` result, audit row, log line, error text, boot config
    or runtime call contains the mock's token strings.
- **Node (`npm test`):**
  - `oauth_stub_flows_load_no_node_module` (C19), in `runtime-js/test/providers.test.mjs`, runs with a Node module
    hook (`module.register`) that records every module it resolves. It boots OpenAI with `credential: "oauth"`
    and runs a turn against a loopback mock. It asserts that:
    - the request's `Authorization` header is `Bearer <placeholder>`, so the stub's `toAuth` was used;
    - no `auth/oauth/*` module and no `node:` module was imported;
    - no refresh was attempted;
    - the classifier models are hidden.
  - Calling the stub's `login` or `refresh` throws.
  - No token-shaped value reaches the adapter.
- **Flutter widget tests:**
  - method rows per status;
  - the replace dialog;
  - the waiting sheet, with cancel and paste;
  - the sign-out dialogs, including OpenRouter's extra line;
  - `Sign in again` in the picker.
- **Kotlin JVM:**
  - `SignInReturnActivity` ignores extras and data;
  - `SignInService` stops on `endSignIn` and on `onTimeout`.
- **Emulator journeys** (`docs/testing/user-journeys.md`; J41 is the last). A real browser opens the mock's pages:
  - **J42. Sign in with OpenRouter.** Settings → Providers → OpenRouter → `Sign in with OpenRouter` → `Allow` →
    `Return to PiDroid`. Expected: `Signed in to OpenRouter.`, status `Signed in`, and a turn whose answer holds
    `auth ok`.
  - **J43. Sign in with ChatGPT.** The same steps on OpenAI. One run cancels from the waiting sheet first
    (`Sign-in cancelled.`, and the port is free again); then it signs in, and a turn answers with `auth ok`.
  - **J44. Expiry, then sign in again.** The mock issues `expires_in=60` and has `invalid_grant` armed for the next
    refresh. Send. Expected: the required picker shows `…needs you to sign in again.`, the status is `Sign in again`,
    and signing in again restores `Signed in` and the turn.
  - **J45. Sign out.** Sign out of both providers. Expected: `No key`; their conversations open the required
    picker.

## Review focus

1. **The listener.**
   - It binds only to `127.0.0.1`.
   - It closes at every exit (success, error, cancel, timeout, panic, shutdown), along with every connection.
   - It handles keep-alive and preconnect sockets (UPCL L29).
   - It is bounded under a flood from another app.
2. **`state`, the random path and the issued `client_id`:** compared in constant time; empty, repeated or
   percent-encoded values; a callback with two `state` parameters.
3. **Token exposure:**
   - response bodies in error texts;
   - `Debug` on every type that holds a token, existing ones included: `OAuthCredential` derives `Debug` today
     (`secrets/mod.rs` L84) and would print both tokens (C22; test `debug_output_redacts_tokens`);
   - audit details and Diagnostics;
   - the authorize URL in logs;
   - the zeroizing of the verifier and old tokens.
4. **Refresh races:** two requests at the margin; a sign-out during a refresh (the refresh must not bring the
   credential back); a sign-in that replaces the credential during a refresh; process death between send and seal.
5. **Error classification:** `invalid_grant` compared with other 400s, 401s, 5xx, timeouts and malformed JSON.
   Only `invalid_grant` expires a credential.
6. **Egress:** an `oauth` placeholder in a slot of another binding, toward `auth.openai.com`, or in a redirect hop
   (2g's stripping across origins still applies).
7. **Usability:** an Expired credential everywhere 2g asks whether a provider has a usable credential (picker, boot
   gate, broker list, the default model).
8. **Kotlin:** the `shortService` start rules (it must start from the foreground); `onTimeout` must stop within
   Android's grace; the return activity's exported surface.
9. **Build configuration:** a release build sends `dynamic_agent_client` unless `PIDROID_OPENAI_SIWC_CLIENT_ID`
   overrides it, and no test id leaks into a release.
10. **Callback order** (C20): a callback without a matching `state` never ends a sign-in, `?error=` included; a wrong
    path gets 404; the browser waits for the exchange.
11. **Registry changes** (C21): a credential with a method the row does not list is ignored, and no change alters the
    stored format.

## Known gaps

- **A token revoked at the provider shows up only at the next refresh.** A 401 from `api.openai.com` reaches chat as a
  provider error and does not expire the credential (C15).
- **The freezer and Chrome's Local Network Access are unverified on real devices.** Chrome's LNA does not list
  top-level navigation to loopback (developer.chrome.com/blog/local-network-access), and the emulator journeys cover
  one Chrome. Paste is the fallback.
- **Android 17 blocks loopback across profiles.** A browser in a work profile cannot reach PiDroid's listener
  (developer.android.com/work/versions/android-17); paste covers that case. Whether loopback is exempt from
  `ACCESS_LOCAL_NETWORK` for targetSdk 37 is reported only by secondary sources, so the journeys check it.
- **The OpenRouter key outlives sign-out** on the user's account (Copy says so).
- **A sign-in cancelled during its exchange can leave an unused key or grant at the provider.** The exchange finishes
  but its result is dropped (step 5, rulings I1); for OpenRouter that is a key on the user's account they never see.
- **A token reaches the provider's whole API,** the same as a key (2g Known gaps).
- **Only one sign-in can run at a time.**

## Architecture spec updates

At phase end, the architecture spec gets these edits. None is made now.

- §7.3 Secrets: the bullet "OAuth (Later)" says that 2h ships OpenRouter and Sign in with ChatGPT and that Rust
  refreshes inside egress. "Providers" names sign-in next to API keys.
- §11 Follow-up built-ins: a line "provider sign-in (plan 2h)".
- §13 decision index: C1–C5.

## Left to the planner

- Task order. A suggested order: method table and parity; PKCE and listener; the sign-in session and APIs; the
  OpenRouter exchange; the SIWC exchange; refresh in egress; the mock (desktop tests use it from the start);
  mid-phase run; Kotlin; Flutter; journeys; full run.
- Exact hyper server wiring, and whether the listener shares the core's tokio runtime. A dedicated task is suggested
  so that shutdown is clean.

## Decisions

### Controller's calls, for the owner

C1. **Ship OpenRouter sign-in and Sign in with ChatGPT; store OpenRouter's result as a key.**
   - **Question:** which flows ship, and how is OpenRouter's result stored?
   - **Decision:** two methods ship: `openrouter_oauth` and `chatgpt`. OpenRouter's result is stored as
     `Credential::ApiKey`, with `binding.method = "openrouter_oauth"`. Its status is `Signed in` because the method's
     kind is OAuth, and it never refreshes or expires.
   - **Why:** both flows are built for third-party apps (recon §3). OpenRouter returns a permanent key
     (`OA/openrouter.js` L96–101), so storing it as an `oauth` kind would add a fake expiry and a fake refresh.
     2g's substitution already handles `api_key`.
   - **Cost if wrong:** if OpenRouter's keys start to expire, the credential moves to `oauth`. Secrets format 3
     already holds that shape.
C2. **The ChatGPT client id defaults to upstream's `dynamic_agent_client`** (revised after the builder check).
   - **Question:** which `client_id` does PiDroid send?
   - **Decision:** the initial `client_id` is upstream's fixed literal `dynamic_agent_client` (`OA/openai-chatgpt.js`
     L13, L206).
     - The build variable `PIDROID_OPENAI_SIWC_CLIENT_ID` (`option_env!`) overrides it, for an id that OpenAI assigns
       under a commercial trial.
     - The method is therefore listed by default.
     - OpenAI issues a per-sign-in id in the callback, which is stored in `meta.clientId` and used for refresh
       (L39–42, L172–184).
     - `agent_name_hint` is `PiDroid`.
     - Tests use `pidroid-test-client` against the mock.
   - **Change from the first draft:** the first draft had no default. A build without the variable did not list the
     method, and `start_sign_in` refused it. Now a build without the variable lists the method and sends
     `dynamic_agent_client`, as upstream pi does.
   - **Why:** this is upstream's own fixed value for OpenAI's dynamic registration. It is not another product's
     client id, and until the owner confirms otherwise the shipped behavior matches upstream pi (Owner item 1).
   - **Cost if wrong:** if PiDroid does not qualify for OpenAI's open-source self-serve use, builds offer a method
     that OpenAI may refuse. The fix is to drop the default or set a trial id.
C3. **Flows that are prohibited or unclear do not ship. No other product's client id. Anthropic stays API-key only.**
   - **Question:** pi-ai 1.8.0 has nine flows (`OA/load.js` L36–76). Which ones may PiDroid ship?
   - **Decision:** none of the following ship:
     - Anthropic Claude Pro/Max is prohibited. The terms say: "Anthropic does not permit third-party developers to
       offer Claude.ai login into their own applications" (code.claude.com/docs/en/legal-and-compliance). pi-ai also
       impersonates Claude Code (`PIAI/api/anthropic-messages.js` L874–908, L1024–1031).
     - Codex (legacy), Copilot through VS Code's client id, Kimi, Meta and Radius borrow another client or are pi's
       own gateway.
     - xAI is unclear, and it is an owner item.

     Anthropic keeps one method, `API key` (2g C21: no provider is special).
   - **Why:** terms and honesty. A borrowed identity can get the user's account suspended.
   - **Cost if wrong:** users with only a subscription for those providers cannot use it in PiDroid. A permitted
     flow can be added later as one table method.
C4. **The flows run in Rust and Kotlin, with a loopback listener and a `shortService`.**
   - **Question:** where do the flows run, how does the code return, and does the process stay alive?
   - **Decision:**
     - Rust runs PKCE, `state`, the listener, the exchange and refresh.
     - Kotlin opens a Custom Tab (androidx.browser 1.10.0) and holds a `shortService` foreground service for the
       sign-in.
     - The listener is on `127.0.0.1:<the method's port>` only for the sign-in's lifetime. It accepts one callback
       that matches, then closes.
     - The success page links back to the app.
     - The sign-in times out after 5 minutes and can be cancelled with `cancel_sign_in`.
     - When the service's own time limit ends (about 3 minutes), the listener stays open, and paste is the fallback.
   - **Why:**
     - On Android 14 and later, a cached process is frozen about 10 s after it becomes cached
       (source.android.com/docs/core/perf/cached-apps-freezer). With the tab in front, PiDroid may become cached.
     - `shortService` needs no new permission and is meant for exactly this kind of short work.
     - `AgentService` belongs to Rust's wake plan, and its subtype describes agent work (Approaches 3).
   - **Cost if wrong:** a slow sign-in longer than about 3 minutes may need the user to return to PiDroid or paste the
     address, and a notification shows during the sign-in.
C5. **Refresh in Rust inside egress (2g C20 item 4).**
   - **Question:** when and how is a ChatGPT token refreshed?
   - **Decision:** as in [Refresh inside egress](#refresh-inside-egress-rust):
     - a 5-minute margin;
     - one refresh per provider at a time, with the expiry checked again under the lock;
     - an atomic seal;
     - a refresh that has been sent always completes;
     - `invalid_grant` marks the credential Expired and gives the required-picker reason;
     - a network failure refuses only the request.
   - **Why:** JS must never hold a refresh token, and upstream uses the same policy (`PIAI/auth/resolve.js` L96–116).
   - **Cost if wrong:** a token that expires mid-stream fails that turn, and Durable retries it after a refresh.
C6. **JS never sees tokens; routes follow the active method; one origin, one owner.**
   - **Question:** what does the runtime get, and does SIWC break 2g's C3?
   - **Decision:**
     - The runtime gets the placeholder and `credential: "oauth"`.
     - SIWC's auth shape is `apiKey`, so there are no extra headers or account id.
     - Egress substitutes only in the method's slots and only toward the method's origins.
     - SIWC uses `api.openai.com`, the OpenAI row's origin, so C3 holds as it is.
     - `chatgpt.com` (Codex) is not used.
     - Taken origins become the union over all methods.
   - **Why:** this is upstream's shape (`OA/openai-chatgpt.js` L258–260; `PIAI/providers/openai.js` L12–23).
   - **Cost if wrong:** a later method on a new origin needs the union rule, which is already in place.
C7. **APIs.**
   - **Question:** which calls does 2h add?
   - **Decision:**
     - `start_sign_in(provider, method) -> UiSignIn`;
     - `watch_sign_in(id, sink)` (spec writer's addition: Flutter must learn the outcome);
     - `finish_sign_in(id, callback_url)` (the paste fallback, C13);
     - `cancel_sign_in(id)`;
     - `remove_provider_credential` signs out.

     `SignedIn` and `Expired` are now produced, and the `Sign in` section lists the methods.
   - **Why:** these are 2g's planned shapes (2g L596–603) plus the stream that the async outcome needs.
   - **Cost if wrong:** one more call to remove.
C8. **No stored format bump.**
   - **Question:** does 2h change a stored format?
   - **Decision:** no.
     - Secrets format 3 already holds `oauth` with `meta`.
     - Expired is written in the existing fields: `refresh` is empty.
     - `install_id` is a row in `policy.db`'s key-value `settings` table, so the schema does not change.
     - The method table is code.
   - **Why:** 2g C20 aimed for exactly this.
   - **Cost if wrong:** if a field is missing, secrets go to format 4, with the refusal text and no migration
     (`CLAUDE.md`).
C9. **Testing uses a mock OAuth server in `test-support`.**
   - **Question:** how are the flows tested without real accounts?
   - **Decision:** add the mock OAuth server ([Testing](#testing)), desktop tests for every path, and journeys
     J42–J45. No real account or key is ever used.
   - **Why:** 2g C25 put the mock in one Rust crate that both the tests and the debug APK use.
   - **Cost if wrong:** the mock can drift from OpenAI's real behavior. The owner's first real sign-in is the check.
C10. **Out of scope:** Phase 3 on-device models, the virtual-model router, and device-code flows (none ships).
   - **Cost if wrong:** each is a later phase. Device code slots into `OAuthFlow::DeviceCode` with no format change.

The builder check of the first draft raised C19–C23 (and revised C2). Each is the controller's call, for the owner.

C19. **The JS side of an `oauth` credential uses stub flows registered through upstream's bundle hook.**
   - **Decision:** the adapter calls `registerBundledOAuthFlowLoaders` (`OA/load.js` L22–26), as in
     [Runtime side](#runtime-side-js-c19).
     - The `openaiChatGPT` stub's `toAuth` returns the placeholder as the bearer key.
     - Every `login` and `refresh` throws.
     - `ProviderSet` reports `expires: Number.MAX_SAFE_INTEGER`.

     The Node test `oauth_stub_flows_load_no_node_module` proves that the stub is used and that no Node-only module
     loads.
   - **Why:** without this, `lazyOAuth` imports Node-only `openai-chatgpt.js` and pi-ai tries a JS refresh
     (`PIAI/auth/helpers.js` L38–51; `PIAI/auth/resolve.js` L96–105).
   - **Cost if wrong:** a pi-ai upgrade that renames the hook or its loader keys breaks OpenAI sign-in at boot. The
     Node test catches it.
C20. **The listener follows upstream's shared callback server: path, then `state`, then the exchange, then the
   page.**
   - **Decision:**
     - A method other than GET, or a wrong path, gets 404.
     - For SIWC, a missing or mismatched `state` gets 400 and the sign-in keeps waiting. This check covers `?error=`
       too.
     - The token exchange runs before the browser gets an answer: 200 with the success page, or 502 with the failure
       page (`OA/callback-server.js` L43–77).

     This differs from SIWC's own server in `OA/openai-chatgpt.js` L73–101, and Constraints lists the difference.
   - **Why:** a request that does not prove it belongs to this sign-in must not end it, and the page must tell the
     truth about the result.
   - **Cost if wrong:** the browser waits up to the exchange timeout (30 s) before it shows a page.
C21. **The registry and the secret store learn the new credential states without a format change.**
   - **Decision:** the four changes in [Registry and secrets changes](#registry-and-secrets-changes-rust-c21):
     - `Registry::new` accepts a binding of any listed method;
     - `status()` produces `SignedIn` and `Expired`;
     - `SecretStore::list` reports an expired credential without returning its value;
     - validation accepts the expired shape.
   - **Why:** 2g's code only recognises `api_key` bindings, so without these changes a signed-in credential would be
     dropped or refused.
   - **Cost if wrong:** a missed call site treats a signed-in provider as having no key, which the J42–J44 journeys
     would show.
C22. **Every type that holds a token has a redacting `Debug`, existing types included.**
   - **Decision:** `Credential`, `OAuthCredential` (which derives `Debug` today, `secrets/mod.rs` L84), the sign-in
     session and the token answer types implement `Debug` by hand and print `<redacted>` for every token, the key,
     the PKCE verifier and `state`. Test `debug_output_redacts_tokens`; Review focus 3.
   - **Why:** one `{:?}` in a log or error message would leak a token.
   - **Cost if wrong:** debugging output is less useful, which is a small cost.
C23. **`pidroid-core` adds `hyper`, `hyper-util` and `http-body-util` from the workspace.**
   - **Decision:** all three are already workspace dependencies (`core/Cargo.toml` L36–38), so no crate is new to the
     workspace.
   - **Why:** the listener needs hyper's server, the tokio adapter and body helpers.
   - **Cost if wrong:** `pidroid-core` compiles three more crates, which it already has through `test-support`.

### Spec writer's calls

C11. **Method constants are hand-written Rust, and the generator only attaches them.** pi-ai's flows are code, not
   catalog data. A parity test greps the pi-ai dist files for each constant (URL, port, path, scope), so a pi-ai
   upgrade that changes one fails the build. **Cost if wrong:** a grep fixture to maintain.
C12. **Listener limits:**
   - at most 32 requests per sign-in, after which the sign-in fails;
   - a request head of at most 8 KiB;
   - 10 s to read each connection;
   - no body;
   - IPv4 loopback only;
   - static HTML with no script and `Cache-Control: no-store`.

   **Cost if wrong:** a browser that preconnects many times could use up the 32 requests; the cap can be raised.
C13. **The paste fallback ships.** Upstream races the callback against a pasted URL (`OA/openai-chatgpt.js`
   L223–233; `OA/openrouter.js` L1–8), and on a phone it covers the freezer, a work-profile browser and an LNA prompt.
   **Cost if wrong:** one more input to validate (Review focus 2).
C14. **One sign-in at a time; a replacement happens only on success.** Starting a sign-in cancels the running one.
   The stored credential changes only when the new one is complete. **Cost if wrong:** two providers cannot be signed
   in to in parallel, which is rare.
C15. **Rust's sign-in client is not metered.**
   - Token and refresh requests are made by Rust through egress's pinned HTTP client (SSRF rules, no redirects
     followed, 30 s timeout).
   - They are not runtime traffic, so they are not counted in the model budget. They are audited as
     `sign_in`/`sign_in_refresh` rows without values.
   - A failed refresh backs off 30 s per provider.
   - A 401 from the model API does not expire the credential.

   **Cost if wrong:** a broken provider gets one refresh attempt every 30 s.
C16. **No account label.** pi-ai does not read the `id_token`'s profile data (`OA/openai-chatgpt.js` L165–166).
   Reading it would mean parsing a JWT for personal data that PiDroid does not need. **Cost if wrong:** the user
   cannot see which ChatGPT account is signed in. `account_label` exists for later use.
C17. **`install_id` is one value per install, in `policy.db` settings.** SIWC requires a stable UUID for each
   installation (L185–191). It is not secret. A restore clears `policy.db`'s `settings` table (`export.rs` L812), so
   a restored install makes a fresh id at its next ChatGPT sign-in; two installs never present one id (corrected by
   the plan's pre-flight ruling F19, plan Decision 20). **Cost if wrong:** OpenAI sees a restored device as a new
   installation.
C18. **Return to the app through `pidroid://sign-in-done`, handled by an activity with no UI that ignores data.**
   **Cost if wrong:** any page can bring PiDroid to the front, which does no harm. If the tab is not in PiDroid's task,
   it stays open behind PiDroid.

## Owner items

1. **OpenAI registration.** Please confirm that PiDroid qualifies for OpenAI's self-serve SIWC program for open-source
   apps. Until you confirm, builds send upstream's `dynamic_agent_client`, exactly as upstream pi does. If PiDroid
   needs the commercial trial instead, set `PIDROID_OPENAI_SIWC_CLIENT_ID` to the trial id (C2).
2. **xAI.** xAI announced subscription sign-in for some partners (x.ai/news/grok-opencode, a secondary source), but
   no public terms for third-party clients or for registering a client were found. Shipping it needs xAI's
   permission and PiDroid's own client.
3. **Anthropic subscriptions are not possible.** Anthropic's terms prohibit Claude.ai login in third-party apps.
   Anthropic stays API-key only (C3).
4. **The foreground service.** A `shortService` with a `Signing in…` notification for at most about 3 minutes (C4).
   The alternatives are reusing `AgentService` or having no service.
5. **Optional later:** GitHub Copilot through PiDroid's own GitHub OAuth App and the documented Copilot SDK (recon
   §3). That needs a GitHub OAuth App registration.
