# PiDroid v2 Anytype phase: Anytype's local MCP server (design)

- **Date:** 2026-12-08. Drafted without owner review (`CLAUDE.md`, "Autonomy between phases"). The open questions have
  rulings under [Decisions](#decisions). The ones only the owner can answer are under [Owner items](#owner-items).
- **Owner request (2026-12-08):** "before you do phase 4b I'd like to add a new phase: implement support for Anytype's
  local MCP server … in https://github.com/garyp/anytype-kotlin/pull/1 … See also if this requires anything from the
  planned phase 5 work." This phase runs after Phase 4 milestone 2 (`c349226`) and before the rest of Phase 4
  ("4b") and Phase 5.
- **Owner update (2026-12-08):**
  - The release APK is at `/root/.cache/pidroid-anytype/anytype.apk` (`anytype-0.50.4-garyp.3-x86_64`, 164 MB).
  - Its signing certificate is `CN=garyp Anytype build`, SHA-256
    `d915a1e7030a0e485def273eb92e28437c7c3038c0febadfe217ebcf96340289`. PiDroid pins this value.
  - The client library is built locally from the PR source until the owner publishes it (Task 1).
  - On the license (verbatim): "yes, the license is fine for PiDroid. If needed later, I'll relicense the client
    module under its own license." PiDroid depends on and ships `api-bridge-client` under the Any Source Available
    License 1.0 (`AK/LICENSE.md`). The question is decided.
- **Upstream checked 2026-12-08.** Abbreviations:
  - `AK` = garyp/anytype-kotlin PR #1, head `5cb15275`. It is read from the read-only checkout
    `/home/user/garyp/anytype-kotlin`, branch `pr1`.
  - `INT` = `AK/docs/api-bridge/integration.md`.
  - `ABR` = `AK/docs/api-bridge/README.md`.
  - `CLI` = `AK/api-bridge-client/src/main`.
  - `SRV` = `AK/api-bridge/src/main/java/com/anytypeio/anytype/apibridge`.
  - `PM` = `runtime-js/node_modules/@earendil-works/pi-mcp/dist` (1.8.0, the pinned and latest version; see the Phase
    5 design, L18).
  - `MCPS` = the MCP specification, local clone `/home/user/ext/mcp-spec/docs/specification`.
  - `CORE` = `core/pidroid-core/src`.
  - The client library is not published yet: GitHub Packages answers 404 and there is no `api-bridge-client-v*` tag.

## Intent

Anytype (the owner's fork) can share the user's Anytype data with another app on the same phone. It serves REST and MCP
on `127.0.0.1` while a *connected app* is bound to its bridge service, and hands that app a bearer key scoped to what
the user approved on Anytype's own consent screen (`INT` §1–§3; `SRV/ApiBridgeService.kt`,
`SRV/BridgeController.kt`). This phase makes PiDroid a connected app. The agent can then search, read and (if the user
allowed it in Anytype) change Anytype objects through Anytype's MCP tools. The key stays in Rust, and the reach is
exactly one loopback URL.

## Goals

1. **Add Anytype from Settings → MCP servers.** PiDroid finds a trusted Anytype build with `findInstalled`, using the
   certificate pin. It binds, asks for approval through Anytype's consent screen, and connects.
2. **The agent uses Anytype's MCP tools** through the existing `mcp-http` built-in. Each tool is the capability
   `mcp:<server>/<tool>`, with Phase 4's ask-by-default and opt-in read-only auto-allow.
3. **It stays connected without user effort.** PiDroid keeps the binding while the agent runtime runs. After a 401, a
   refused connection or a lost binding, it gets a new port and key.
4. **Every state is explained in trusted UI:** not installed, untrusted build, approval needed, Anytype not signed in,
   failed, connected.

## Non-goals

- **Anytype's REST API (`/v2`).** MCP covers the agent's needs. REST would need a second reach and a second set of
  rules.
- **Constrained decoding with the tool manifest** (`CLI/java/io/anytype/apibridge/client/ToolManifest.kt`;
  `INT` §4). The GBNF grammars are for on-device models, which is Phase 3 (deferred). This phase neither reads nor
  ships the manifest's use. The library carries the asset, so Phase 3 can pick it up. Phase 3 should key a grammar to
  the live `tools/list` and not trust the asset alone, since the manifest matches one heart version (`INT` L136–L138).
- **More than one Anytype server.** There is one Anytype account per install, and the bridge has one key per
  (package, cert) (`SRV/Approval.kt` `KeyNames`).
- **Anytype below API 35.** PiDroid's minSdk is 36, and the bridge is disabled below 35
  (`AK/api-bridge/src/main/res/values-v35/bools.xml`).

## Anti-goals

- **The Anytype key in JS, Flutter, logs, audit rows, exports or `mcp.json`.** The runtime sees only the placeholder
  `pidroid-secret:mcp-<name>`, as for every MCP token (`CORE/mcp/host.rs` `config_fn`).
- **Broad loopback access.** This phase opens exactly `http://127.0.0.1:<port>/mcp/<tier>`, for the Anytype server
  only, while it is connected. It opens no other path on that port, no other loopback port, and no `localhost`. Other
  local servers keep today's rules: a user-configured server marked "On my local network", or a `net:` card for an IP
  literal (`CORE/egress/mod.rs` module docs, "manual").
- **The agent starting an approval.** Only a tap in trusted UI opens Anytype's consent screen. The agent learns that
  Anytype needs approval and can only tell the user (as Phase 5 D14).
- **A pin the user types.** A user cannot judge a certificate digest. The pin is a build constant.
- **Migration code.** `mcp.json` goes to version 3, and version 2 is refused (`CLAUDE.md`).

## How the bridge works (upstream facts this design relies on)

| Fact | Source |
|---|---|
| Bind with the action `io.anytype.apibridge.BIND`, set to the package. Package visibility needs a `<queries>` entry for that action. | `CLI/AndroidManifest.xml`; `AnytypeBridge.kt` L168–L190 |
| `findInstalled(ctx, certSha256)` lists the packages that expose the action and are signed with the pin. `bind()` refuses an unpinned package with `Untrusted` before anything is sent. | `AnytypeBridge.kt` L168–L173, L290–L297 |
| `connect()` sends a oneway call and gets the answer by callback within `REPLY_TIMEOUT_MS` = 50 s. The result is `Endpoint(baseUrl, apiKey)`, or `ApprovalRequired`, `NotInstalled`, `Untrusted`, or `Failed(code)` with `NOT_LOGGED_IN`, `START_FAILED`, `API_FAILED` or `INTERNAL`. | `IApiBridge.aidl`; `AnytypeBridge.kt` L114–L145, L279; `INT` L81–L88 |
| The binding is kept after `connect()`. `onServiceDisconnected` and `onBindingDied` drop it, and the next `connect()` rebinds. | `AnytypeBridge.kt` L95–L100, L195–L215 |
| Approval: start `approvalIntent()` for a result with `approvalOptions()` (share identity, API 34+). Anytype reads the caller from `Activity.initialCaller` and rejects a `callingPackage` mismatch. `RESULT_OK` means approved. | `AnytypeBridge.kt` L249–L264; `SRV/consent/CallerIdentity.kt`; `ConnectApprovalActivity.kt` L100–L105 |
| Anytype remembers a denial for 30 s, and the consent screen closes at once during that time. | `SRV/AppApprovals.kt` L52–L70; `ConnectApprovalActivity.kt` L202 |
| An approval is per Anytype account and pinned to PiDroid's package and signing cert. It holds an access level (read-only, or read and change) and a grant (all spaces, or a list). | `SRV/Approval.kt`; `SRV/CallerVerifier.kt` |
| The listener is `127.0.0.1:0`, so the port is ephemeral. The base URL is `http://127.0.0.1:<port>`. The listener closes when the last binding goes, and when the account stops. After that "any local app may take the port". | `SRV/BridgeController.kt` L148, L255, L300–L311; `SRV/Ports.kt` (`accountStops`) |
| The key is reused across connects: the newest key with the app's name is returned. A re-approval or revoke sweeps it, and a revoked key gets 401 at once. | `BridgeController.kt` L257–L270, L218–L230; `INT` L80 |
| MCP is Streamable HTTP at `/mcp/small`, `/mcp/large` and `/mcp/full`. The small tier is designed for small models. Every request needs `Authorization: Bearer <key>`. A request with any `Origin` header gets 403. | `INT` L97–L106 |
| A read-only key gets a tool error on writes. A key for some spaces gets 403 `space_not_granted` elsewhere. | `INT` L108–L116 |
| `find` returns numbered handles. They are valid only in the same MCP session, and each `find` renumbers them. `read` and the edit tools take a handle or a full object id. | `INT` L124; small-tier manifest (`CLI/assets/anytype-api-bridge/small-tools-manifest.json`), the descriptions of `find`, `read` and `set_properties` |
| Anytype has no server-to-client stream: a GET answers 405. | `AK/api-bridge-testapp/.../FlowRunner.kt` `mcpHttpClient` comment |
| Unapproved local apps can reach the port but get only 401 or 403. | `ABR` "Accepted loopback exposure" |

## Design

### Overview

```
Flutter (trusted UI) ──frb──► Rust core (main process) ──JNI HostBridge──► Kotlin AnytypeHost ──binder──► Anytype
   ▲  Pigeon: anytypeApprove                │ holds key (memory), endpoint, state
   └────────────── Kotlin MainActivity ◄────┘ egress: exactly http://127.0.0.1:<port>/mcp/<tier>
                                            ▲
                         :runtime (isolated, QuickJS): pi-mcp sees URL + placeholder only
```

The core (Rust) and the Kotlin host run in the main process. The agent runtime runs in the isolated `:runtime`
process (`ui/android/app/src/main/AndroidManifest.xml` L128–L132), so the key never crosses into it.

### Finding and pinning the trusted build

- **The pin is a build constant**, `ANYTYPE_TRUSTED_CERTS: &[&str]` in Rust (`CORE/anytype/mod.rs`, new). It holds
  one value, `d915a1e7030a0e485def273eb92e28437c7c3038c0febadfe217ebcf96340289` (owner, 2026-12-08). Rust passes the
  list to Kotlin on every call. Kotlin does not keep a copy, so there is one source of truth, and a test can check that
  Kotlin uses only what Rust passed.
- **Test-hooks builds** add the PiDroid debug certificate, read from Rust's test-hooks config (as
  `PIDROID_OPENAI_SIWC_CLIENT_ID` is read for sign-in, Phase 4 Decision 17). This lets the in-APK fake bridge (Testing)
  be found. A release build has no way to add a pin.
- **Finding:** `AnytypeHost.find(pins)` calls `AnytypeBridge.findInstalled(ctx, pin)` once per pin, and once without
  a pin. The answer to Rust is `{trusted: [pkg], untrusted: [pkg]}`. `untrusted` lists packages that expose the bind
  action but are signed with no pin, and exists only for the "Untrusted" message. Nothing is bound to them.
- **The package is stored** in the server entry (`io.anytype.app` for the fork's release build). On every bind,
  Kotlin constructs `AnytypeBridge(ctx, pkg, expectedCertSha256 = <the pin that matched>)`, so the library checks the
  signature again at bind (`AnytypeBridge.kt` L168–L173). An app that later replaces the package with another signer
  gets `Untrusted`.

### The client library or the raw AIDL

**Ruling: the library**, `io.anytype.apibridge:api-bridge-client:0.50.4` (owner, 2026-12-08), wrapped by a small
PiDroid seam.

- Kotlin talks to `interface AnytypePort { find; connect; close; approvalIntent; approvalOptions }`. Production
  implements it with `AnytypeBridge`. Unit tests implement it with a fake. Nothing else in PiDroid imports the library.
  If the raw AIDL path is ever needed (`INT` L90–L92), only `AnytypePort`'s implementation changes: the three
  AIDL files and `ApiEndpoint` (package `io.anytype.apibridge`, so the binder descriptor matches) plus about 200
  lines modelled on `AnytypeBridge.kt`.
- **Why the library over the AIDL:**
  - it is the owner's upstream capability (`CLAUDE.md`, "Check upstream before building");
  - its binder lifecycle has subtle points that it already handles and tests: one binding on the main thread, release
    on a dead binder, the reply timeout, and stale callbacks (`AnytypeBridge.kt` L40–L60 class docs);
  - it adds `<queries>` and `INTERNET` through manifest merge.
- **What it costs:**
  - `kotlinx-coroutines-core` and `-android` become dependencies (`AK/api-bridge-client/build.gradle`). They are the
    de facto Kotlin standard, but new to PiDroid, which uses no coroutines today (`ui/android/app/build.gradle.kts`).
  - It needs a GitHub Packages credential, or a local build (Task 1).
  - Its license is the Any Source Available License 1.0. The owner accepted it for PiDroid (2026-12-08).
- **Resolution (Task 1):**
  - `settings.gradle.kts` adds `maven("https://maven.pkg.github.com/garyp/anytype-kotlin")`, limited by
    `content { includeGroup("io.anytype.apibridge") }`. Credentials come from `gpr.user` and `gpr.key` when set. In a
    cloud session, the proxy injects the credential for `maven.pkg.github.com`.
  - After it comes a local `maven(uri(providers.gradleProperty("pidroid.anytypeMavenRepo")
    .orElse("${System.getProperty("user.home")}/.cache/pidroid-anytype/m2")))`, with the same group filter.
  - `scripts/anytype-client.sh` (committed) builds that local repo. It fetches `garyp/anytype-kotlin` at the pinned
    commit `5cb15275` into `~/.cache/pidroid-anytype/src`, or reads the local checkout when it is given. It copies
    `api-bridge-client/src` into a scratch standalone Gradle build (AGP and Kotlin as PiDroid pins them, AIDL on,
    `kotlinx-coroutines`, `androidx.core`, `minSdk 35`). It publishes
    `io.anytype.apibridge:api-bridge-client:0.50.4` with `maven-publish` to `~/.cache/pidroid-anytype/m2`.
  - Neither the AAR nor the sources are committed or vendored. `consumer-rules.pro` comes with the AAR, and it keeps
    the AIDL stubs' names for R8 (`AK/api-bridge-client/consumer-rules.pro`).
  - The script runs the library's own unit tests, `AnytypeBridgeTest` and `ToolManifestTest`. They need Robolectric,
    which stays in the scratch build only. If that is too heavy, the script skips them and says so.
- Once the owner publishes the library, the fallback repo stays harmless. The plan's phase end records whether it
  can be removed.

### Server configuration: `mcp.json` version 3

`McpServer.auth` (`CORE/mcp/config.rs` L106–L121, today `Option<McpAuth{header,prefix}>`) becomes the tagged enum
that Phase 5 planned (Phase 5 plan Task 2). This phase adds the enum with the `token` and `anytype` kinds, and `url`
becomes optional:

```json
{"version":3,"servers":[
  {"name":"docs","url":"https://mcp.example.com/mcp","description":"","on":true,"localNetwork":false,
   "readOnlyAuto":false,"pins":null,"auth":{"kind":"token","header":"authorization","prefix":"Bearer "}},
  {"name":"anytype","url":null,"description":"<prefilled, see Copy>","on":true,"localNetwork":false,
   "readOnlyAuto":false,"pins":null,"auth":{"kind":"anytype","package":"io.anytype.app","tier":"small"}}]}
```

**Rules `check` adds:**
- `url` is `null` exactly when `auth.kind == "anytype"`.
- `localNetwork` is `false` for Anytype, since its reach is implied by its kind.
- At most one Anytype server.
- `package` is a valid Android package name of at most 255 bytes.
- `tier` is one of `small`, `large` and `full`.
- The name follows the usual rules and is prefilled `anytype`.
- `TOKEN_RULE` and `URL_TAKEN` do not apply to an Anytype entry.

**`SaveEffect`:** a change of `package` or `tier` counts as `auth_changed`, which is the name Phase 5 P11 gives the
field. It is defined here, and the save is *fresh*: the server's `mcp:<name>/*` grants, read-only opt-in and pins go,
as for a URL change. Another tier has other tools, and another package is another install. Description and on/off
edits keep everything.

**Not in `mcp.json`:** the pin (a build constant), the port and the key (runtime only).

**Export and restore:** the entry exports as it is. On another phone, Anytype needs the user's approval again, which
is the normal `approval-needed` state.

### Where the key lives

**Ruling: memory only, in Rust.** It is not sealed.

- The bridge hands out the key on every `connect()`, and the binding is needed anyway, since Anytype serves only while
  bound. So a stored key would save nothing.
- The key is stable across connects, because Anytype reuses it (`BridgeController.kt` L257–L263). It changes on
  re-approval or revoke. `INT` L155 says "the port and the key can change", so PiDroid treats every `connect()` result
  as new.
- Memory-only means no backup, export or sealed copy of the key. There is also no format change to
  `keys/secrets.sealed`.

How it works:

- `EgressSecrets` (`CORE/egress/mod.rs` L360–L404) gains an **ephemeral layer**: `set_ephemeral(binding, value)` and
  `clear_ephemeral(name)`. `replace` and `replace_with` (the sealed store's reloads) leave the layer alone. A sealed
  binding with the same name is refused, so the two layers never collide.
- The binding is named `mcp-<name>`, with origins `["http://127.0.0.1:<port>"]`, the slot `authorization` / `Bearer `,
  and `method: "anytype_bridge"`.
- Today's rule applies: an `mcp-*` secret is substituted only on an unpinned hop to that exact endpoint URL while the
  server is on (`CORE/egress/mod.rs` module docs, "MCP endpoints").
- The key's `Debug` is redacted, as 2h C22 does for tokens. It crosses JNI once per connect, as a Java `String`
  returned to Rust, and is never logged. Kotlin keeps it only for that return (the library's `Endpoint.toString`
  already redacts it, `AnytypeBridge.kt` L31–L33).
- The ephemeral layer is cleared on `stopMcp`/runtime close, on unbind, on any loss event (next sections), and when the
  server is turned off or deleted.

### Connection state machine (Rust, `CORE/anytype/mod.rs`)

`AnytypeLink` holds one state per Anytype server. Only Rust writes it, and Settings shows it:

| State | Meaning | UI line | Leaves by |
|---|---|---|---|
| `Idle` | Not bound (runtime not running, or the server is off) | the usual off or idle line | runtime start or a tap → `Connecting` |
| `Connecting` | A `connect()` is in flight. There is one per server (single flight). | `Connecting…` | the result |
| `Ready{port, generation}` | The endpoint and key are installed | Phase 2e's `Connected · N tools` | loss → `Reconnecting` |
| `Reconnecting{attempt}` | The key was dropped and a reconnect is scheduled (backoff 1 s, 5 s, 30 s, then every 30 s, at most 10 tries) | `Reconnecting…` | result |
| `ApprovalNeeded` | `APPROVAL_REQUIRED` | `Allow PiDroid in Anytype` + button | the approval result → `Connecting` |
| `NotSignedIn` | `NOT_LOGGED_IN` | `Open Anytype and sign in` + `Open Anytype` | `Reconnect` |
| `NotInstalled` / `Untrusted` | From `find`/`bind` | the Copy table | `Reconnect` after installing |
| `Failed{code}` | `START_FAILED`, `API_FAILED`, `INTERNAL`, timeout, or retries used up | `Anytype could not connect (<code>)` + `Reconnect` | `Reconnect` |

- **In `Ready`**, `McpState` holds the endpoint `http://127.0.0.1:<port>/mcp/<tier>`, built by Rust. The base URL from
  the bridge must parse as exactly `http://127.0.0.1:<port>`: no user info, no path other than empty or `/`, no query,
  and a port from 1024 to 65535. Anything else is `Failed{INTERNAL}` ("malformed endpoint"). So a compromised bridge
  cannot point the key at another host.
- **`mcp_config`** (`CORE/mcp/host.rs` L64–L113) lists the Anytype server only in `Ready`, as a token server whose
  token is missing is left out today (L93). It adds two non-secret hints: `"kind": "anytype"` and
  `"sessionScoped": true`.
- **Every transition** into or out of `Ready` calls `replace_endpoints` (`CORE/mcp/mod.rs` L761) and pushes
  `mcpChanged`, so the runtime connects, drops or replaces the connection (`runtime-js/src/builtins/mcp-http/index.ts`
  `apply`, L230).
- **A port change** is a URL change for `McpState`: the generation is bumped and the observed tools are cleared, so the
  next `tools/list` is observed afresh. It is **not** a store change, so grants, `readOnlyAuto` and `pins` (keyed by
  server name) survive. The new `tools/list` is compared with the pins, as Phase 4 Task 4 defines. A changed tool drops
  the opt-in and files `McpChanged`.
- **No agent-visible error text carries the code's detail.** The runtime gets "Anytype is not connected: <state line>".

### Keeping the binding

Anytype serves only while an app is bound (`INT` L151–L154).

**Ruling:** PiDroid is bound while the agent runtime runs and the Anytype server is on. It also binds while Settings
runs a `Connect`, `Reconnect` or approval for it.

- `McpState::runtime_started` (`CORE/mcp/mod.rs` L703) starts `Connecting` in the background. It does not block
  `mcp_config`. When the result arrives, Rust pushes `mcpChanged`.
- `stopMcp`/runtime close calls `AnytypeHost.close()` and clears the key.
- The App closing an idle agent (Phase 4 milestone 2 notes) unbinds too. Anytype then closes its listener. The next
  start connects again, and the port may change.
- Why not "bound while the app process lives": `BIND_AUTO_CREATE` keeps Anytype's process (and heart) alive and raised
  in importance (`AnytypeBridge.kt` L190–L197). That should cost battery only while PiDroid can use it.

### Loss and reconnect

Each of these events drops the key and the endpoint **first**, then reconnects:

1. **A lost binding.** `AnytypeHost` wraps the library and keeps its own `ServiceConnection`-level signal. The library
   hides its connection, so Kotlin learns of a loss when the next `connect()` fails, or from
   `onServiceDisconnected`/`onBindingDied` via `bindService` on the same intent with `0` flags as a death watch.
   *Plan check:* see whether a plain `IBinder.linkToDeath` is reachable through the library. If not, the watch binding
   is the fallback. Kotlin calls `Native.anytypeLost(server)`.
2. **A 401 at the endpoint.** Egress reads the status of every endpoint hop. This phase adds a small observer for
   Anytype endpoint hops only, next to the body watcher (`CORE/egress/mod.rs`, where a response head is built). Phase 5
   Task 9 later generalises it (see [Phase 5](#phase-5-relationship)).
3. **A refused or reset connection** at the endpoint (`EgressError::Network` on connect). This happens when the
   listener is closed, for example after the account stopped.
4. **A port check before each MCP session.** When egress classifies an `initialize` to the Anytype endpoint, Rust
   first calls `connect()`, which takes milliseconds when warm (`BridgeController.kt` L95–L148, a cached address). If
   the port or key changed, Rust refuses the hop with `AnytypeReconnecting`, installs the new endpoint and pushes
   `mcpChanged`.

**Why the drop comes first:** after the account stops, "any local app may take the port" (`SRV/Ports.kt`). A hop sent
after the loss must not carry the key to a squatter. With the endpoint gone, the old URL is just an IP-literal hop, and
egress refuses it (next section).

**On reconnect:**
- `APPROVAL_REQUIRED` (the user revoked PiDroid in Anytype) → `ApprovalNeeded`, and one Inbox notice,
  `AnytypeApprovalNeeded`, while an agent runs.
- `NOT_LOGGED_IN` → `NotSignedIn`, no retries.
- Other failures retry on the backoff.
- The retry loop stops when the runtime stops.

**The squatter residual** (see Risks): a squatter that binds the port while PiDroid is mid-session (after a logout,
before PiDroid notices) receives the key on the next request. Item 4 shrinks the window to one MCP session. Closing it
needs Anytype's help (Owner item 3a).

### Egress: exactly one loopback URL

`Endpoint` (`CORE/mcp/mod.rs` L125–L138) gains `kind: EndpointKind { Http, Anytype { addr: SocketAddr } }`.

- **The endpoint hop.** A hop whose URL is exactly the Anytype endpoint while `Ready` is classified as any MCP endpoint
  hop (`CORE/egress/mcp.rs`): the JSON-RPC allowlist, `tools/call` as `mcp:<name>/<tool>`, the mirror headers and the
  observers all apply unchanged.
  - Its connect goes to exactly `addr` (127.0.0.1, the port) through a client built for that one address. It is not
    the LAN client (`CORE/egress/mod.rs` L1813) and not `SsrfResolver::unfiltered` (`ssrf.rs` L129).
  - `HopOrigin` gains the flag; `check_literal` (L1400) lets exactly that socket address through.
- **Anything else on that origin** is refused with `CapabilityDenied`: "PiDroid reaches Anytype only through its MCP
  connection". There is no `net:` card. This covers another path (for example `/v2`), another query, a trailing `/`, a
  redirect hop, and the old port after a loss.
  - It differs from 2e's "elsewhere on a configured server's origin" rule, which allows `net:` there. The Anytype port
    holds the user's notes, and a keyless request gets only 401 there, so nothing is lost.
  - Other loopback ports are unchanged.
- **Redirects.** A 3xx from the Anytype endpoint is not followed. Anytype never redirects, and Phase 4's
  `/mcp`→`/mcp/` allowance is for `Http` endpoints only.
- **No `Origin` header.** Nothing in PiDroid's path sends one today:
  - pi-mcp's transport sets only its options' headers, `Mcp-Session-Id`, `MCP-Protocol-Version` and `Authorization`
    (`PM/transports/streamable-http.js` `buildHeaders`, L372–L383), plus the stateless mirror headers (L270).
  - The QuickJS fetch shim adds none (`core/runtime/src/shims/globals.js`: no `origin` header is set).
  - reqwest adds none by default.

  Egress still **drops** any JS-supplied `origin` or `referer` header on an Anytype endpoint hop. A test asserts that
  the fake server never sees one: an extension that adds `Origin` would only get 403, but dropping it keeps the
  failure mode out of the agent's way.
- **Collisions.** A user-configured `Http` server whose origin equals the live Anytype origin (a coincidence of
  ephemeral ports) is treated as off while Anytype is `Ready`. Its hops get the refusal above, and its row says "This
  address is in use by Anytype". The save rules cannot catch this, since the port is dynamic.
- **Cleartext.** Rust's reqwest uses its own sockets, so Android's network security config does not apply to it. PiDroid
  needs no `network_security_config` change. `INT` L38–L46 asks for one because Kotlin HTTP stacks honour it. An
  emulator check confirms this (Testing).

### Approval from trusted UI

- The server page in `ApprovalNeeded` shows `Allow PiDroid in Anytype`, behind the Phase 4 `ArmedButton` and the
  overlay shield that the MCP server page already holds (Phase 4 Decision 15).
- Flutter calls the Pigeon host call `anytypeApprove(server)`. `MainActivity` launches
  `approvalIntent()` with `approvalOptions().toBundle()` through an `ActivityResultLauncher` registered at creation.
  It must be `startActivityForResult`: Anytype rejects a caller whose `callingPackage` does not match the shared
  identity (`CallerIdentity.kt`).
- The result (`RESULT_OK` or not) goes back to Flutter. Flutter calls the frb call `App::anytype_approval_done(server,
  ok)`. Rust never trusts the result: it runs `connect()` in either case, and the bridge's answer decides the state.
- Anytype's consent screen arms its own Allow button and hides overlays (`AK/api-bridge/src/main/AndroidManifest.xml`,
  `HIDE_OVERLAY_WINDOWS`; `ConnectApprovalActivity.kt` "armed"). PiDroid adds nothing there.
- **Cooldown.** Within 30 s of a denial, Anytype closes the screen at once (`DENIAL_COOLDOWN_MS`). If the result
  arrives under 1 s after launch, PiDroid says "Anytype did not show its approval. Wait half a minute and try again."
- `Manage in Anytype` opens Anytype's Connected apps: `Intent(ACTION_APPLICATION_PREFERENCES).setPackage(pkg)`, which
  `ConnectedAppsActivity` answers (`AK/api-bridge/src/main/AndroidManifest.xml`).
- `NotSignedIn` offers `Open Anytype`, the package's launch intent.
- The agent: a call while not `Ready` fails with the Copy text. The server is not listed meanwhile (D14-style).

### The Anytype key's scope and Phase 4's rules

- **What the user picks in Anytype** (read-only or read and change; all spaces or some) bounds what the key can do.
  PiDroid cannot see it: the bridge reports only code, base URL and key (`CLI/java/io/anytype/apibridge/ApiEndpoint.kt`).
  So PiDroid treats every key as possibly read-and-change.
- **Phase 4 applies unchanged.** Every tool asks by default. "Allow read-only tools without asking" is an opt-in pinned
  to tool and instructions digests. Approval cards show the real arguments (W3 C4).
- Anytype's scope is a second gate under PiDroid's, never a replacement: a read-only key still asks before `create`,
  which then fails with Anytype's tool error.
- **The page text** under the server: "Anytype decides which spaces PiDroid can see and whether it can change them.
  PiDroid also asks before each change." Plus `Manage in Anytype`.
- **Read-only marks.** The opt-in needs tools that Anytype marks `readOnlyHint`. *Plan check:* record the real small
  tier's `tools/list` on the emulator (Task 8) and note which tools carry the hint. If none does, the toggle shows
  Phase 4's "no read-only tools" state, and Owner item 3c asks Anytype to add hints to `spaces`, `find`, `read` and
  `describe`.

### Handles and MCP sessions

`find` handles live in one MCP session, and each `find` renumbers them (`INT` L124; manifest `find`). PiDroid's
`mcp-http` keeps one session per connection, and a new session starts when:
- the connection is replaced (config change: the port moved, `Reconnect`);
- the runtime restarts;
- pi-mcp hits a 404 expired session.

Today `McpConnection.callTool` retries a call once on `McpSessionExpiredError`, on a new session
(`runtime-js/src/builtins/mcp-http/servers.ts` L134). For Anytype that retry could run `read {object:"2"}` in a session
where handle 2 means nothing, or something else after a concurrent `find`. **Rulings:**

- For an entry with `sessionScoped: true`, the expired-session retry is off. The call fails with: "The Anytype
  connection restarted, so the numbers from earlier find results no longer work. Run find again, or use full object
  ids."
- The Anytype server's prefilled description (sent to the model in the `mcp_servers` section) says: "Handle numbers
  from find last only until the next find or reconnect. For changes, pass the full object id so the approval shows
  which object."
- Neither is a security check. Rust cannot see what a handle names. The approval card shows the argument text, and a
  bare handle is a known readability gap (Known gaps). Parallel `find` and `read` calls in one turn race on the
  numbering. That is Anytype's design, and the description warns of it.
- pi-mcp sessions otherwise work as today. `openGetStream: false` (`servers.ts` L215) matches Anytype's 405 GET.

### MCP tier

**Ruling:** `small` by default. The user can pick it on the Anytype server page under "Tool set": `Small (recommended)`,
`Large` or `Full`.
- `small` is designed for agents: eight tools with compact handles (`INT` L99–L100; the manifest lists `spaces`,
  `find`, `read`, `describe`, `create`, `set_properties`, `add_blocks` and `edit_text`).
- MCP tools are deferred behind `tool_search` anyway (`mcp-http/index.ts` header), so a bigger tier costs little
  prompt. Large and full may help strong cloud models.
- A tier change is `auth_changed` (fresh: grants, opt-in and pins go).

### Kotlin host (`ui/android/app/src/main/java/app/pidroid/anytype/`)

- `AnytypePort` (the seam), `LibraryAnytypePort` (the library), `AnytypeHost` (one per process; the binding and the
  death watch).
- `HostBridge` gains:
  - `anytypeFind(pinsJson): String`;
  - `anytypeConnect(pkg, pin, timeoutMs): AnytypeReply`, which is blocking, called by Rust on a blocking thread as
    `convert` is (`core/HostBridge.kt` L81). Kotlin runs `runBlocking { withTimeoutOrNull { bridge.connect() } }` off
    the main thread. The library itself switches to main;
  - `anytypeClose(pkg)`.
- `AnytypeReply` is `{code: Int, baseUrl: String?, apiKey: String?}`. Kotlin turns each `BridgeException` into a code:
  `0` ok, `5` approval, `100` not installed, `101` untrusted, otherwise `Failed.code`, and timeout `4`.
- `Native.anytypeLost(pkg)` is the new `external fun`.
- `MainActivity` registers the approval launcher. The Pigeon `HostApi` gains `anytypeApprove(pkg)` and
  `anytypeOpen(pkg, kind)` (`launch` or `manage`).
- **Manifest:** the library's `<queries>` merges in. The release-manifest assertion (Phase 4 Task 13) adds: no exported
  component with action `io.anytype.apibridge.BIND`. Only the debug test-hooks fake has one.

### Flutter

- **Settings → MCP servers** gets `Add Anytype` beside `Add server`. It calls `App::anytype_find()`:
  - when nothing trusted is found, a sheet explains `NotInstalled` or `Untrusted`;
  - one trusted package adds the entry with the defaults;
  - two trusted packages (for example the release and a dev build signed alike) show a picker.
- **The server page** for an Anytype server shows the state line, the action button for the state (`Allow PiDroid in
  Anytype`, `Open Anytype`, `Reconnect`), `Manage in Anytype`, "Tool set", and Phase 4's read-only toggle. It has no
  URL or token fields.
- `UiMcpServer` (`CORE/ui/api/types.rs`) gains `kind` (`http` or `anytype`), `anytype_state: Option<String>`,
  `tier: Option<String>` and `package: Option<String>`. Phase 5 adds `auth_kind` later (Phase 5 relationship).

## Phase 5 relationship

**What this phase needs from Phase 5: nothing.** No OAuth, no discovery, no listener. Anytype's "auth" is the bridge.

**What this phase takes first, so Phase 5 must change its plan:**

1. **`mcp.json` version.** This phase takes **v3**: the tagged `auth` enum with `token` and `anytype`, and `url:
   null` for Anytype.
   - Phase 5 D10 becomes "**v4**; v3 and older refused".
   - Phase 5 Task 2 adds only `OAuth { client_id }` to the existing enum and keeps `anytype`.
   - Its tests shift: `previous_versions_refused` covers v3, v2 and v1; the "unsupported" probe is `Version(5)`;
     `v3_round_trip` becomes `v4_round_trip` and includes an Anytype entry.
2. **`SaveEffect.auth_changed`** exists after this phase (tier or package change, fresh). Phase 5 P11 extends it to a
   kind or client id change and drops its own definition.
3. **The 401 observer.** This phase observes 401 and connection failures at **Anytype** endpoint hops only, into
   `AnytypeLink`. Phase 5 Task 9 generalises it into its challenge recording, and must exclude `kind: anytype`:
   - an Anytype 401 means "reconnect the bridge", never `NeedsSignIn`;
   - an Anytype server never gets an `AuthProvider` or `mcp_unauthorized` (Phase 5 Task 11);
   - Phase 5's "server with `auth: null` answering a Bearer 401" rule never matches it, since its auth is not null.
4. **`EgressSecrets` ephemeral layer.** Phase 5's `fresh_tokens` and `Refresher` (Task 10) must skip bindings with
   method `anytype_bridge`: there is no refresh, and the bridge is the renewal.
5. **UI types.** Phase 5's `UiMcpServer.auth_kind` gains `anytype`. The sheet's `Authentication` choice never offers
   `anytype`, since Anytype is added through `Add Anytype` only.
6. **Journeys and counts.** This phase takes **J47** and brings the `ui` count from 37 to **38**. Phase 5 P13's journeys
   become **J48 and J49**, and its count becomes **40**.
7. **`policy.db`** stays at version 8 (Phase 5 P14's reasoning: notice kinds are stored as names), so Phase 5 is
   unaffected.

**What Phase 5 does not affect here:** Phase 5's `AuthHttp::discovered` strict SSRF client never reaches loopback.
This phase's single-address client is separate, and it is reachable only from an Anytype `Ready` endpoint.

## Data format changes

| Store | Change | Older data |
|---|---|---|
| `config/mcp.json` | v2 → **v3**: `auth` becomes tagged (`kind`), `url` is nullable, `anytype` kind added | v2 and v1 refused: "mcp.json version N is not supported; delete the data directory" (`McpError::Version`, unchanged text) |
| `keys/secrets.sealed` | none (the key is memory-only) | — |
| `policy.db` | none: `NoticeKind::AnytypeApprovalNeeded` stored by name | — |
| export archive | carries the v3 `mcp.json` | an archive with a v2 `mcp.json` is refused at restore by the same check (`check_config`, `CORE/mcp/config.rs`) |

## Copy

| Where | Text |
|---|---|
| Not installed | "Anytype with connected apps is not installed. PiDroid works with Anytype builds that include the connected-apps bridge (Android 15 or newer)." |
| Untrusted | "An app that offers the Anytype bridge is installed, but it is not signed by a build PiDroid trusts, so PiDroid will not connect to it." |
| Approval needed | "Allow PiDroid in Anytype" (button); line: "Anytype has not allowed PiDroid yet." |
| Cooldown | "Anytype did not show its approval. Wait half a minute and try again." |
| Not signed in | "Open Anytype and sign in, then tap Reconnect." |
| Failed | "Anytype could not connect (<code name>). Tap Reconnect." |
| Scope note | "Anytype decides which spaces PiDroid can see and whether it can change them. PiDroid also asks before each change." |
| Collision | "This address is in use by Anytype." |
| Agent, not connected | "Anytype is not connected: <state line>. Ask the user to check Settings → MCP servers." |
| Agent, session restarted | "The Anytype connection restarted, so the numbers from earlier find results no longer work. Run find again, or use full object ids." |
| Inbox notice | "Anytype needs your approval again. Open Settings → MCP servers." |
| Prefilled description | "The user's Anytype notes. Handle numbers from find last only until the next find or reconnect; for changes pass the full object id." |

## Testing

All tests run as focused targets per task (`CLAUDE.md`, "Testing cadence"). Phase 4 Decision 29 applies: the new host
calls get a class A exit test and a class E decoder test.

**Rust** (`core/pidroid-core/tests/anytype.rs`, new; plus `mcp_config.rs` and `mcp_egress.rs`):
- `core/test-support` gains:
  - a `FakeAnytypeHost` behind the `AnytypeHost` trait, scripted to answer each code, change port or key, report loss,
    and record calls;
  - `McpTestServer` gains `reject_origin` (403 when any `Origin` header is present), `restart_on_new_port()`, `stop()`
    and `set_bearer()`. It already binds `127.0.0.1:0` and has `require_bearer` (`core/test-support/src/mcp.rs`
    L25–L45, L67–L68).
- **Config:** v3 round trip with both kinds; v2 refused; the Anytype rules; a tier or package change is fresh; a
  description edit is not.
- **Key never leaves Rust:** the key string never appears in:
  - `mcp_config`'s output;
  - any `fetch_open` or `fetch_read` reply;
  - status or notice text;
  - audit rows;
  - the export archive;
  - `Debug` output.
- **Reach:**
  - exact endpoint OK;
  - `/v2/spaces`, `/mcp/full` (another tier), `?x`, a trailing `/` and the old port after a loss are refused with no
    card;
  - another loopback port follows the old rules;
  - a 3xx is not followed;
  - the key goes only to the endpoint;
  - an injected `Origin` header is stripped, and `reject_origin` never fires.
- **Lifecycle:**
  - each connect code → its state, and listed or not in `mcp_config`;
  - a 401 → key dropped before the response reaches JS, then reconnect, new port, `mcpChanged`;
  - a refused connect → the same;
  - a binding loss → key dropped before the next hop;
  - the `initialize` port check;
  - single flight;
  - backoff stops at `NotSignedIn` and on runtime stop;
  - pins and grants survive a port change, and a changed tool after reconnect drops the opt-in (Phase 4 rule);
  - a malformed base URL (`http://10.0.0.1:80`, `http://127.0.0.1:80/x`, `https://…`, user info) → `Failed`.
- **Class A:** an injected tool result telling the agent to fetch `http://127.0.0.1:<anytype port>/v2/…` gets no
  reach.

**runtime-js** (`npm test`): `sessionScoped` turns off the expired-session retry and gives the Copy text. A non-scoped
server still retries once.

**Kotlin** (JUnit, no new test dependency):
- `AnytypeHost` against a fake `AnytypePort`: exception → code mapping, timeout, close, lost → `Native` callback
  (behind a seam);
- the pins passed from Rust are the ones checked.

**Flutter** (widget tests): each state's line and button; `Add Anytype` with zero, one or two packages; the tier change
confirms that grants reset.

**Emulator** (run.cloud, Android 16 / API 36; Anytype needs API 35+, and the fork patches heart for x86_64, `ABR`
"x86_64 emulators"):
- **J47 `anytype_fake` (automated, `ui` suite).** The debug APK with test hooks contains a fake bridge, in the debug
  source set only:
  - an exported service on the BIND action;
  - an approval activity that returns `RESULT_OK` after an armed tap;
  - an in-process loopback MCP server started through the test hooks.

  The test-hooks pin is PiDroid's debug certificate, so `findInstalled` finds PiDroid itself. The journey goes: Add
  Anytype → `Allow` → connected → the agent (mock model) calls `find` then `read` → reconnect after the fake rotates
  its port. This exercises binding, the pin, the approval result path and the loopback reach on a real device without
  Anytype's UI. It also confirms that cleartext loopback from Rust needs no network security config.
- **Real Anytype (phase end, agent-driven).** Upload `/root/.cache/pidroid-anytype/anytype.apk` with
  `runcloud asset push` (`CLAUDE.md`, run.cloud), install it and PiDroid's debug APK, then drive both with run.cloud
  tap and type tools:
  1. create a local-only Anytype account;
  2. in PiDroid, Add Anytype → `Allow PiDroid in Anytype` → Anytype's consent (read and change, all spaces);
  3. the agent lists spaces, creates a page, finds it and reads it back, as `FlowRunner.kt` does;
  4. record the real small tier's `tools/list` (which tools carry `readOnlyHint`);
  5. revoke in Anytype's Connected apps → PiDroid shows `ApprovalNeeded` after the next call's 401.

  The APK's certificate is checked with `apksigner verify --print-certs` against the pin before the run. If the
  emulator cannot run heart (seen as Anytype crashing at account creation), the run is recorded as blocked and the
  owner's device run (checklist item) covers it.

## Risks

1. **Port squatting after an Anytype logout (medium likelihood × high impact, narrowed).** The listener closes when
   the account stops (`SRV/Ports.kt`). A local app that binds that port before PiDroid notices receives the bearer key
   on PiDroid's next request. The key is reused after the user signs in again (`BridgeController.kt` L257–L263), so it
   stays useful to the attacker.
   - *PiDroid's mitigations:* drop the key on any loss signal before the next hop; the `initialize` port check (the
     window is one MCP session); unbind when idle.
   - *Closing it* needs a bridge change (Owner item 3a).
2. **Wrong-object edits through stale handles.** These are mitigated by turning off the session retry and by the
   description. A bare handle on a card is still unreadable (Known gaps).
3. **Library lifecycle edge cases hidden from PiDroid** (the library does not expose its binding). Loss detection uses
   a second watch binding if `linkToDeath` is unreachable. A missed loss still ends at the next 401 or refused connect.
4. *(Closed: the owner accepted the library's license, 2026-12-08.)*
5. **Heart on x86_64 emulators** relies on the fork's libc patch (`ABR`). The fake-bridge journey does not depend on
   it.
6. **Battery and memory** while bound: Anytype and heart stay alive. This is bounded by tying the binding to the
   runtime.

## Known gaps

- PiDroid cannot show the key's access level or space grant until the bridge reports them (Owner item 3b).
- An approval card for an edit that uses a handle shows only the number.
- REST is not available to the agent.

## Decisions

Each line gives the question and the ruling.

A1. **Library or raw AIDL?** The library, behind `AnytypePort`; built locally until published (owner, 2026-12-08).
A1a. **May PiDroid ship the library under the Any Source Available License 1.0?** Yes. Decided by the owner
     (2026-12-08): "the license is fine for PiDroid". The owner may relicense the client module later. The third-party
     notices (Phase 4 Decision 27) list it with its license.
A2. **Where does the pin come from?** A Rust build constant holding the owner's certificate, `d915a1e7…0289`. Test-hooks
    builds add the debug certificate. There is no user-entered pin.
A3. **Where does the key live?** In Rust memory only (an `EgressSecrets` ephemeral layer), never sealed.
A4. **How is Anytype configured?** As an MCP server with `auth.kind = "anytype"` (`package`, `tier`) and `url: null`.
    The URL is dynamic, kept in `McpState` only.
A5. **Which `mcp.json` version?** v3 now. Phase 5 moves to v4.
A6. **How much loopback?** Exactly the live endpoint URL, connected to one socket address. Everything else on that
    origin is refused with no card. Nothing else changes.
A7. **`Origin` header?** None is sent today (cited). Egress strips one if JS adds it.
A8. **When to bind?** While the runtime runs and the server is on, plus Settings actions.
A9. **Reconnect triggers?** A lost binding, a 401, a refused or reset connect, and the per-session port check. The key
    is dropped first.
A10. **Session-expiry retry for Anytype?** Off. The agent is told to run `find` again.
A11. **Tier?** Small by default; the user can pick another; a change is fresh.
A12. **Approval result trusted?** No. Rust always asks the bridge again.
A13. **Port and key change: keep grants and pins?** Yes. They are keyed by server name. The generation bump makes the
     pins compare against the new `tools/list`.
A14. **Phase 5 changes** as listed above (v4, `auth_changed`, the 401 observer excludes Anytype, `Refresher` skips
     `anytype_bridge`, J48/J49).
A15. **Journey?** J47 with an in-APK fake bridge (automated), plus an agent-driven real-Anytype run at phase end.

## Owner items

1. *(Decided 2026-12-08: the license is fine; see A1a.)*
2. **Publishing.** When will `api-bridge-client-v0.50.4` (or later) be published to GitHub Packages? Until then,
   builds use the local Maven repo from `scripts/anytype-client.sh`.
3. **Bridge additions (optional; PiDroid works without them):**
   - a. A signal when the listener closes (a callback registered over the binding), or key rotation on account stop.
     Either closes the squatting residual (Risk 1).
   - b. The approval's access level and space grant in `ApiEndpoint` (a `VERSION` 4), so PiDroid can show them.
   - c. `readOnlyHint` annotations on heart's read-only small-tier tools, so Phase 4's opt-in can apply.
   - d. Object ids in `find`'s handles, so the agent can pass ids to edits.
4. **Other Anytype builds.** Only your fork's certificate is trusted. Should an official anyproto build be trusted if
   it ever ships the bridge? That would mean adding its certificate. And should a dev build signed with another key be
   trusted?
