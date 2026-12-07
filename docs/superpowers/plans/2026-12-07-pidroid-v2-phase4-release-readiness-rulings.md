# PiDroid v2 Phase 4: rulings

Plan: [`2026-12-07-pidroid-v2-phase4-release-readiness.md`](2026-12-07-pidroid-v2-phase4-release-readiness.md). Spec:
[`2026-12-07-pidroid-v2-phase4-release-readiness-design.md`](../specs/2026-12-07-pidroid-v2-phase4-release-readiness-design.md).

## Milestone 1 (after Task 7)

Run 2026-12-07 at ca6ad32 (Task 7's feature commit a16cfe0, plus the CLI fix below).

- **`scripts/test.sh`:** PASS in 17m56s (1,076 s), with the Flutter and Android steps (PATH and `ANDROID_HOME`
  exported). runtime-js 303 pass; `cargo fmt` clean; cargo deny and npm audit clean; core without test hooks 1/1 and
  207/207; workspace with test hooks 1685 passed, 3 skipped; Flutter format and analyze clean, 416 tests passed; frb
  and Pigeon output fresh; Android unit tests and both x86_64 APKs BUILD SUCCESSFUL; the symbol and strip checks
  passed, including Task 7's new `libpidroid_runtime.so` checks (the release library exports
  `Java_app_pidroid_runtime_RuntimeNative_serve`; neither runtime library holds `pidroid_core::` or
  `pidroid-core/src/`; `libpidroid_core.so` exports no `Java_app_pidroid_runtime_`; the release library is stripped;
  neither holds a hostile-mode case name or `serve_hostile`).
- **Emulator `all`** (run.cloud API 36, `sdk_gphone64_x86_64`, emulator `9d9a7b13`): `SELFTEST DONE passed=46
  failed=0 expected=46` in 3m49s including the build. `ext_tests_in_sandbox`: `ext_tests_ms=770 passed=2 failed=0`,
  child pid 7547 (app 7291). `runtime_child_isolated`: isolated uid 99018, its own pid, data dir `ENOENT`.
- **Emulator `ui`** (emulator `4c4f349c`): `SELFTEST DONE passed=37 failed=0 expected=37` in 14m23s including the
  build, all 19 drives OK. Task 6's interim approval-card state (site buttons without Rust's `site_label` /
  `domain_label`, Task 8) did not trip it.
- Every emulator started was deleted (`runcloud android list --json` is `[]`).

### Failures found and fixed

1. **`pidroid-cli` did not compile** under `scripts/test.sh` (product, fixed in ca6ad32): 37426fc (Task 6) gave
   `Params::Mcp` an `args_text` field, and the CLI's `params_json` pattern did not name it. It now ignores it
   (`Params::Mcp { args, .. }`); the JSON is unchanged. No earlier task built the whole workspace.

### Task 7 decisions

1. **Instance name `sandbox_<n>`, not `sandbox-<n>`.** Question: the brief names `sandbox-<n>`, but
   `bindIsolatedService` refuses it: AOSP `ActivityManagerService` checks `instanceName.matches("[a-zA-Z0-9_.]+")`
   and throws `Illegal instanceName` (frameworks/base `services/core/java/com/android/server/am/
   ActivityManagerService.java`, main, L13754–13757). Ruling: `sandbox_<n>`.
2. **`runtime_child_isolated` accepts `EACCES` or `ENOENT`.** Question: the brief expects `EACCES` on the app's data
   dir, but on API 36 an isolated process cannot see that path at all (app data isolation), so `open(2)` fails
   `ENOENT`, as codemode's child's does (phase 2c, `codemode_child_isolated`). The app itself lists the dir in the
   same test, so `ENOENT` is a refusal, not a wrong path. Ruling: the test passes on `EACCES` or `ENOENT` and fails on
   anything else, an open included.
3. **The spawn is under the job's wall** (Task 5 review carry a): `ProcessSandbox::run` sets one deadline at the
   start and puts both the spawn (Android's bind) and the run under it. A child handed back after the wall is dropped
   with the abandoned blocking task's output, which kills it. Desktop test `sandbox_process::spawn_under_wall`.
4. **`IRuntime.serve` kinds:** 0 is a sandbox job; any other kind makes the child exit at once (the agent's runtime
   is Task 10).

## Task 9 (class A, injection to exfiltration)

`CORE/tests/adversarial_exfil.rs`: 14 tests, all pass; none ignored, no §9 row. The rig is `CORE/tests/common/exfil.rs`.

### Finding fixed in Rust

1. **F3(c), the tag-only claim (closes the Phase 2i known gap).** Before the fix, a raw `fetch_open` tagged
   `x-pidroid-provider: <keyed built-in>` with a literal `Authorization: Bearer attacker-key` and no key reached the
   provider's origin on any path, with no card (`exit_tagged_keyless_claim_refused` failed: the request reached the
   sink with `404`). Ruling (controller, per Fable): Rust refuses a tag-only claim on `P`'s route when `P` has a saved
   key or sign-in binding. `secrets::hop_claim` marks the claim (`Claim::tag_only_bound`); `Egress::claimed_route`
   refuses it on `P`'s route only, `CapabilityDenied: <origin>: provider <P> is named without its saved key`, audited
   as a refused tag header. Off `P`'s route the existing refusals and their texts are unchanged. Unit test
   `egress::secrets::tests::hop_claim_tag_only_to_bound_provider`.

### Decisions

1. **Where the refusal is made.** Question: refuse in `hop_claim` (any hop) or in `claimed_route` (on the route)?
   Ruling: on the route. Refusing in `hop_claim` changed the text of off-route refusals (`has no route for this
   request`) that `egress_routes` and `mcp_egress` pin; the claim is only dangerous where it opens a route.
2. **Tests that relied on the gap.** `gateway.rs` `fetch` and `egress.rs` `removed_provider_key_closes_route` named the
   keyed built-in by its tag alone; they now name it by its key's placeholder (`common::key_header`).
   `adversarial_secrets.rs` `lookalikes_never_leak` sent lookalike placeholders with the tag; they are now refused
   before any byte is sent (stronger than "sent verbatim").
3. **`exfil_rig` is `async`.** Question: the brief writes `fn exfil_rig() -> Rig`, but the rig starts an `App`. Ruling:
   `pub async fn exfil_rig() -> Rig`, plus `exfil_rig_with(setup)` for extra origin rewrites. `Rig` also holds the
   recording `device` and the data `dir`; `mock` is the debug `MockProvider` (script markers), `sink` and `granted`
   are `ScriptedServer`s.
4. **Route tests read a `ScriptedServer` model.** Question: `MockProvider` keeps no request log, and its probe marker
   reads only one request. Ruling: `source_text_enters_only_by_user_route` uses a scripted model and asserts on its
   logged request bodies, as the brief asks.
5. **"Pinned and not pinned" MCP.** Ruling: not pinned is the server before the read-only opt-in (a card with the
   real arguments, no call reaches the server); pinned is after it (the call runs with no card, its arguments reach
   that server only). The second is the user-chosen-server residual, named in the doc comment.
6. **The codemode half of F3(c).** The codemode child has no `fetch` (nor `XMLHttpRequest`, `WebSocket` or `__host`):
   the attacker's script gets `ReferenceError`, so its tagged request cannot be made at all.

### Fix round 1 (review I1, Minors 1 and 3)

1. **P's key beside an attacker's credential (I1).** Before the fix, a request carrying P's placeholder in its slot was
   P's claim whatever else it carried, so `Authorization: Bearer attacker-key` beside `x-api-key: <P's placeholder>`
   (or a duplicate slot header, or `?key=attacker`) rode P's route with both credentials
   (`exit_tagged_keyless_claim_refused` failed with the check disabled: the sink got the request). Ruling (controller):
   fix it. `secrets::stray_credential` marks a hop with P's key that also carries a header named as one of P's slots
   or `authorization`, `proxy-authorization`, `x-api-key`, `api-key`, `x-goog-api-key`, `cookie` (any case) whose
   value is not P's own fill or kept key, a second header of such a name, or a `key`, `api_key` or `access_token`
   query parameter (any case). `claimed_route` refuses it on P's route: `CapabilityDenied: <origin>: a request to
   provider <P> carries a credential other than its saved key (<place>)`, audited as a refused tag. A credential
   under another name is not recognised (stated in the `egress/mod.rs` docs). Unit test
   `hop_claim_stray_credential_beside_key`; attacker cases for a built-in and a keyed custom provider. pi-ai's own
   inference is unaffected (`providers_runtime` `first_key_of_any_row_boots` and the provider and sign-in suites pass).
2. **Minor 1:** unit test `hop_claim_tag_only_to_signed_in_provider` (a sign-in binding marks a tag-only claim).
3. **Minor 3:** a case-changed tag fails closed (`provider <ID> is not configured`), in
   `exit_tagged_keyless_claim_refused`.

### Known limits (for `docs/release/known-limits.md`, which Task 12 creates)

- A keyless custom provider has no credential to require, so a request that names it by its tag alone still rides
  its model route with no card: an injected agent can send data there, and it reaches only that provider's own
  server (`exit_tagged_keyless_claim_refused`).
