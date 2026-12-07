# PiDroid v2 Phase 2i (Key by Provider) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Several providers may share one web address. Each keeps its own key, its own route and its own `model:` decision. The generator stops dropping pi-ai rows for sharing an address, so the table grows from 30 to 34 rows (`opencode`, `opencode-go`, `qwen-token-plan-individual`, `qwen-token-plan-individual-cn`), and every row still skipped names the phase that will ship it.

**Architecture:**

- **Egress picks the hop's provider from the key it carries.** The dry run of the placeholder rules already substitutes stand-in values, so it also yields the hop's provider and refuses a request that carries two providers' keys, before any value or token is read. `authorize_origin` then takes that provider's route (`model:` and `local_network` come from it alone). A keyless hop takes the most specific matching route (`routes::choose_route`).
- **"One origin, one owner" goes between providers and stays between a provider and an MCP server.** A custom save is refused only on an MCP server's origin, or with "On my local network" on a built-in row's origin. `Registry::taken_origins` becomes `provider_origins()` and serves only the MCP save.
- **The generator judges each row alone.** `REASONS.shared` and the ownership check go. A factory with no `baseUrl` of its own is judged by its chat models' origins. Skip reasons name their phase, through `builtin-overrides.json` where pi-ai's own data gives a different first failing rule.
- **Header slots go from 2 to 3** (OpenCode sends its key in `x-api-key`, `authorization: Bearer` or `x-goog-api-key`). Stored formats do not change.

**Tech Stack:** Rust 1.97.0 (`pidroid-core`, `test-support`). pi-ai **1.8.0**: the pinned version and the latest published one (`npm view @earendil-works/pi-ai version` gives `1.8.0`, modified 2026-12-03; rechecked 2026-12-07 while planning). Node test runner for `runtime-js`. Flutter 3.50.1 integration test for J46 only. No new dependency.

**Spec:** [`2026-12-07-pidroid-v2-phase2i-provider-keys-design.md`](../specs/2026-12-07-pidroid-v2-phase2i-provider-keys-design.md). It is binding: Design (the inventory A1–A17, Route choice, Custom provider save rules, Generator and table, the audit of skipped rows), Copy, Data formats, Testing and Review focus. Its J46 and J47 are replaced by the journey rulings below (Decisions P5, P6).

**Inputs:**

- `CLAUDE.md`: upstream first, dependencies, the pre-release data policy (no migration code), the testing cadence and autonomy.
- The [2h plan](2026-12-07-pidroid-v2-phase2h-sign-in.md) for the format, and the 2g rulings it carries: Decision 12 (no provider assumed in tests; rows come from the table's data) and Decision 20 (commits by path).
- The [journey audit](../../testing/2026-12-07-journey-audit.md). The owner wants journeys "primarily focused on happy paths", with corner cases in Rust or widget tests. J40 and J41 are left in place: a separate task owns the deletions the audit proposes, after the owner approves them.

---

## Decisions (owner may override)

### The spec's open questions (each adopts the spec's recommended ruling)

| # | Question | Ruling | Cost if wrong |
|---|---|---|---|
| Q1 | Key by provider, or by (provider, origin)? | By provider, with the origin still checked through the binding and the route. | None known; a later two-origin method already gets one route per origin. |
| Q2 | Which provider owns a keyless hop that several routes match? | The most specific route: longest prefix, then methods-limited, then registry order. No runtime tag. | An audit row or local-network opening names a sibling provider for a keyless request. |
| Q3 | May one request carry two providers' keys? | No: `PlaceholderMisuse`, `carries the keys of two providers`. | None known; no upstream path sends two. |
| Q4 | May a custom provider use a built-in row's origin? | Yes, but not with "On my local network". | A user who turns local network on for a vendor URL gets a refusal and turns it off. |
| Q5 | May a provider and an MCP server share an origin? | No, both ways, as today. | A proxy serving MCP and models on one host needs two hosts. |
| Q6 | May two custom providers have the same base URL? | Yes; names stay unique. | Two identical keyless entries cannot be told apart in attribution (Risk 3). |
| Q7 | Several accounts of one built-in? | Not in 2i. | A later phase adds account instances and a secrets-format bump. |
| Q8 | One shared key field for rows that share an env name? | No; each row has its own key. | A one-account OpenCode user pastes the key twice. |
| Q9 | Ship the account-settings rows (Azure, Cloudflare ×2, Vertex, Bedrock)? | No; a later phase. | Five rows wait a phase. |
| Q10 | List the rows PiDroid cannot use yet? | No. | Users do not see that a provider is planned. |
| Q11 | Ship Radius's API key alone? | No; with its sign-in in 2j. | Radius API-key users wait until 2j. |
| Q12 | Ship GitHub Copilot's API key? | No; 2j. | None in 2i. |
| Q13 | Bump the secrets format for three slots? | No; every format-3 file reads with the same meaning. | None for users. |
| Q14 | Narrow built-in routes to their models' path prefixes on shared origins? | No. | Risk 1 (a key may reach a co-tenant's path on the same server). |

### Planner decisions

| # | Question | Ruling | Cost if wrong |
|---|---|---|---|
| P1 | How do the rows skipped by `api … not supported` get a phased reason (spec defect 4)? | `REASONS.account` becomes `account settings in a later phase`; new `REASONS.signin` = `sign-in flow in Phase 2j`. `builtin-overrides.json` skips `github-copilot`, `openai-codex`, `radius` with `signin`, and `amazon-bedrock`, `azure`, `google-vertex` with `account`. | The underlying `api … not supported` fact is no longer in the fixture; a reviewer reads it in the spec's audit table. |
| P2 | Does loading `providers.json` apply Q4 (spec defect 2)? | No. Q4 is a save rule. The loader keeps passing no outside origins (`custom.rs` L395), and only loses the custom-to-custom check. | A hand-made or restored file can hold a local-network entry on a built-in origin. Route choice 1 still keeps its flag off the built-in's keyed hops. |
| P3 | How is "the audit names the provider" tested (spec defect 3)? | Through the `model:` decision: egress tests allow `model:` for one provider only, so a hop checked as the wrong provider is refused `CapabilityDenied`. No audit field is added. | Allowed hops stay unattributed in `policy.db`; adding a provider to `AuditKind::Egress` later is an audit-row change. |
| P4 | J40's third save under Q4 (spec defect 1; "leave J40 alone")? | Keep J40 as it is and change only its third expectation to Q4's text, `On my local network can't be used with <A name>'s server`. Without that change the phase-end `ui` run fails. | One assertion to revert if the owner wanted J40 frozen and failing. |
| P5 | Add J46 (two built-ins on one address)? | Yes, as a happy path: `provider_shared_origin` keys the first two Providers-list rows that share a host, chats once on each and removes both keys. Key separation is proven in Rust (Task 8). It runs after J41 and cleans up after itself, so it does not depend on J41 staying. | About 30–45 s more per `ui` run. |
| P6 | Add J47 (two custom providers on one URL, one keyless)? | No. It is a configuration variant of J38's flow. Its checks are Rust tests in Task 8 (`customs_share_base_url`). | A device-only defect in that combination shows only on the owner's checklist. |
| P7 | Where does the two-keys rule run? | In `check_placeholders`'s dry run (stand-in values), before `fresh_tokens`, so no token is read or refreshed for a refused request. | None known. |
| P8 | A keyed hop whose own provider has no matching route? | Never falls back to another provider's route. `check_provider_keys` has already refused it; `choose_route` returns `None` for it. | None known. |
| P9 | Does the mock answer OpenCode's prefixed paths? | Yes, unchanged: `api_of` matches by suffix (`mock_provider/api.rs` L100–115). A unit test pins it (Task 9). | None. |
| P10 | Reasons that no row hits now (`several origins`, `not https`, `auth is not an env API key`)? | They keep their text with no phase; they are rules, not plans. | A reviewer asks for a phase on a reason no row uses. |
| P11 | A new row that fails the spike on QuickJS (Risk 5)? | The implementer stops and reports to the controller with the failing run; no reason is invented in the task. | A task stalls until the controller rules. |
| P12 | Flutter code? | None. The custom page already shows Rust's refusal text under the form (`custom_provider_page_test.dart` `save_error_keeps_form`), and the Providers list renders rows from data. | None. |
| P13 | Which name a refusal shows when several rows share the origin? | The first in table order (Q4's text), and the first in `provider_origins()` order (the MCP text): built-ins in table order, then customs. | A user sees one of two equally true names. |
| P14 | A mid-phase emulator run? | None (spec Constraints). The phase end runs `scripts/test.sh`, `ui` and `all`. | A device-only defect surfaces at phase end. |

---

## Global Constraints

### Carried (still binding)

- **The Global Constraints of plans 1a–2h apply unchanged:**
  - exact pins;
  - build Rust from `core/`;
  - the runcloud CLI on API 36 for the emulator, never the MCP upload tools (`CLAUDE.md`);
  - an frb API without data enums or `u64` (2i adds no frb API);
  - frb and Pigeon output are committed (2i changes neither).
- **Commits name every touched file by explicit path,** never `git add -A`. Every commit message ends with exactly:

  ```
  Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
  Claude-Session: https://claude.ai/code/session_01UCJ3BEvm8CKanFQsWqijrP
  ```
- **Testing cadence** (`CLAUDE.md`, owner 2026-12-04): each task runs only the tests named in its steps. The full `scripts/test.sh` and the emulator suites run only in Task 10.
- **Environment:**
  - Rust: `export CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0`.
  - Before any Flutter, Gradle, `scripts/test.sh` or emulator run: `export PATH=$HOME/.cache/pidroid-flutter/3.50.1/flutter/bin:$PATH ANDROID_HOME=/opt/android-sdk ANDROID_NDK_HOME=/opt/android-sdk/ndk/30.0.16248370`.
  - Disk is about 5 GB free: no second Android build tree and no `--release` Android build.
- **Test-hook tests** run as `cd core && cargo nextest run -p pidroid-core --features test-hooks --test <name>`. 2i adds no test file.
- **No provider is named in a test** (2g Decision 12). Shared rows come from the table's data: Rust `common::shared_rows()` (Task 8) and Dart `sharedOriginRows()` (Task 9).
- **Journeys follow behaviour changes:** a task that changes what a journey sees updates that journey in the same task (Task 4: J40).
- **Review order** (2f ruling 2): the final whole-branch review and its fix wave run after Task 9 and before Task 10.

### From the spec (verbatim values)

- **Rust is the only security boundary.** Egress decides reach, the key, the route and the `model:` check. JS only registers providers so that pi-ai can call them.
- **A key destination taken from runtime or model data** (anti-goal). Where a key may go still comes from Rust's table or from a custom provider saved in trusted UI. 2i adds no runtime input to that decision.
- **A provider chosen by address when a key names it** (anti-goal).
- **Workarounds around pi-ai's list** (anti-goal): no hand-picked subset, no renamed or re-pointed rows, no wrapping of a shipped factory. A row ships as pi-ai's factory builds it, or it is skipped with a reason.
- **Migration code** (anti-goal). **No stored format changes:** `keys/secrets.sealed` stays at format 3, `config/providers.json` at version 1, `policy.db` at version 7, `config/mcp.json` at version 1.
- **Dependencies:** none new (Rust, Dart, npm or Android).
- **Address-only keys stay** where the decision is about the address: `net:` grants and cards, SSRF, the budget (A4), MCP servers, `key_note_names` (A14), `auth_origins()` (A17), `origin_host` (A16).

### Values

| What | Value |
|---|---|
| `MAX_AUTH_SLOTS` | 3 (was 2) |
| Generator output from pi-ai 1.8.0 | 43 factories, **34 shipped**, **9 skipped** |
| New rows | `opencode` (OpenCode Zen), `opencode-go` (OpenCode Go), `qwen-token-plan-individual`, `qwen-token-plan-individual-cn` |
| Skipped rows and reasons (P1) | `amazon-bedrock`, `azure`, `cloudflare-ai-gateway`, `cloudflare-workers-ai`, `google-vertex`: `account settings in a later phase`; `github-copilot`, `openai-codex`, `radius`: `sign-in flow in Phase 2j`; `typesafe`: `no chat models` |
| Route specificity (keyless hop) | longest `path_prefix` (`None` = length 0), then `methods: Some` before `None`, then the order of `Registry::routes()` (built-ins in table order, then custom providers in store order) |
| Journey count | 53 before 2i; J46 added → **54** (`ui` suite) |

### Copy (exact)

| Where | Text |
|---|---|
| Custom save on an MCP server's origin (unchanged) | `MCP server <name> already uses this server; use it, or change the URL` |
| MCP save on a provider's origin (unchanged) | `<provider name> already uses this server; use it, or change the URL` |
| Custom save, local network on a built-in origin (new) | `On my local network can't be used with <row name>'s server` |
| Removed | `<provider name> already uses this server; …` for a custom save on a provider's origin |
| Egress refusal (internal, audited) | `PlaceholderMisuse: … carries the keys of two providers` |

## Review Focus

The five inputs most likely to bite a user that the spec's test list does not pin, most likely first. Each has a test in its owning task.

1. **A custom provider pointed at a built-in row's exact URL, both keyed.** The custom route has a prefix, so it is *more specific* than the built-in's; the built-in's keyed hops under that prefix must still go as the built-in, with the built-in's key, and the custom's hops with the custom's key. *Task 8: `custom_on_builtin_origin_keeps_keys_apart`.*
2. **Origin spellings in the Q4 check.** `HTTPS://Host:443/v1` and a trailing slash must normalize to the built-in's origin and be refused with local network on; a different port must not. *Task 4: `local_network_refusal_sees_normalized_origin`.*
3. **Editing an existing custom provider.** Turning local network on for an entry on a built-in origin is refused with Q4's text; editing an entry that shares its URL with another custom provider saves. *Task 4: `edit_rules_shared_origin`.*
4. **Removing the key of one of two rows on one origin while the other is in use.** The other row keeps its route and key; the removed row's placeholder is refused as off its route. *Task 8: `removing_one_shared_row_key_leaves_other`.*
5. **An MCP server added on an origin two built-in rows share.** The refusal names the first row in table order, stably. *Task 8: `mcp_on_shared_origin_names_first_row`.*

---

## File structure

| Path | Change | Task |
|---|---|---|
| `core/pidroid-core/src/egress/{mod.rs,secrets.rs}`, `core/pidroid-core/tests/{egress_routes.rs,signin_refresh.rs}` | two-keys rule, hop provider | 1 |
| `core/pidroid-core/src/egress/{routes.rs,mod.rs}`, `core/pidroid-core/tests/egress_routes.rs` | route choice | 2 |
| `core/pidroid-core/src/egress/secrets.rs`, `src/secrets/{mod.rs,file.rs}`, `core/pidroid-core/tests/{secrets.rs,adversarial_secrets.rs,providers_table.rs}` | three slots | 3 |
| `core/pidroid-core/src/providers/{custom.rs,registry.rs,mod.rs}`, `src/ui/providers.rs`, `src/app.rs`, `core/pidroid-core/tests/{providers_config.rs,providers_table.rs,mcp_config.rs}`, `ui/integration_test/app_test.dart` (J40), `docs/testing/user-journeys.md` (J40) | save and load rules | 4 |
| `runtime-js/scripts/{gen-builtins.mjs,builtin-overrides.json}`, generated `runtime-js/src/providers.generated.ts`, `runtime-js/test/fixtures/providers/{builtin-table.json,builtin-models.json,builtin-skipped.json}`, `core/pidroid-core/src/providers/builtin_table.rs`, `runtime-js/test/{gen-builtins.test.mjs,providers.test.mjs}`, `core/pidroid-core/tests/providers_table.rs` | generator and table | 5 |
| `core/pidroid-core/tests/provider_spike.rs` (only if a run needs a fixture fix) | spike of the new rows | 6 |
| `core/pidroid-core/tests/egress_routes.rs` | shared built-in origin in egress | 7 |
| `core/pidroid-core/tests/{common/mod.rs,providers_runtime.rs,providers_config.rs}` | shared origins end to end | 8 |
| `core/test-support/src/mock_provider/api.rs`, `ui/integration_test/app_test.dart` (J46), `docs/testing/user-journeys.md` | J46 | 9 |
| `docs/testing/user-journeys.md`, this plan, `docs/superpowers/plans/2026-12-07-pidroid-v2-phase2i-provider-keys-rulings.md` (new), `docs/superpowers/specs/2026-11-24-pidroid-v2-architecture-design.md` | phase end | 10 |

---

### Task 1: One provider's keys per request, and the hop's provider (A1, A2, Q3)

**Files:**
- Modify: `core/pidroid-core/src/egress/secrets.rs` (new `hop_provider`, its unit tests in `mod tests` L366+), `src/egress/mod.rs` (`check_placeholders` L1030–1058 returns the hop's provider; the call at L976 keeps it for Task 2), `core/pidroid-core/tests/egress_routes.rs`, `core/pidroid-core/tests/signin_refresh.rs`.

**Interfaces:**
- **Consumes:** `PreparedRequest`, `PreparedHeader { secret_origins, provider_key, … }`, `misuse`, `PLACEHOLDER_MARKER` (`egress/secrets.rs`).
- **Produces:**
  - `pub(super) fn hop_provider(req: &PreparedRequest) -> Result<Option<String>, EgressError>` in `egress/secrets.rs`. Over every header whose `provider_key` is `Some` (substituted on this hop or kept from an earlier one): `Ok(None)` when there is none, `Ok(Some(p))` when all name one provider `p`, else `PlaceholderMisuse` with `place` `header:<name of the first header naming a second provider>` and detail `pidroid-secret:provider-<that provider> carries the keys of two providers`. It reads no value.
  - `Egress::check_placeholders(&self, req, bindings, on_route) -> Result<Option<String>, EgressError>`: after the dry run's `check_and_substitute`, it returns `hop_provider(&dry)`. The refusal is audited through `audit_refusal`, as the other placeholder refusals are.

- [ ] **Step 1: Write the failing tests.**
  - `egress/secrets.rs` `mod tests`:
    - `hop_provider_none_one_two`: no keyed header gives `None`; two headers both `provider_key: Some("p")` give `Some("p")`; one fresh-substituted `Some("p")` and one kept `Some("q")` (with `secret_origins: Some(..)`) give `PlaceholderMisuse` whose detail holds `carries the keys of two providers` and `pidroid-secret:provider-q`, and no header value.
  - `egress_routes.rs`:
    - `two_providers_keys_refused`: routes `custom-p` (`/p/`) and `custom-q` (`/q/`) on `CUSTOM_ORIGIN`, `p`'s key in `authorization: Bearer`, `q`'s in `x-api-key`, both bound to `CUSTOM_ORIGIN`; a `POST /p/a` carrying both placeholders gives `refused(.., "PlaceholderMisuse")` holding `carries the keys of two providers`; `server.requests()` is empty; each placeholder alone on its own prefix passes (200).
  - `signin_refresh.rs`:
    - `two_keys_refused_before_refresh`: after `env()`, `sign_in(&e)` and `expire_in(&e, 60_000)` (under the refresh margin), a `fetch` carrying the OpenAI placeholder and a second provider's key placeholder (a keyed custom provider saved on the mock's origin) is refused `PlaceholderMisuse`, and the mock's `oauth_refreshes()` is unchanged.
- [ ] **Step 2: Run them and confirm they fail.** `cd core && cargo nextest run -p pidroid-core --lib egress::secrets` and `cargo nextest run -p pidroid-core --features test-hooks --test egress_routes --test signin_refresh`. Expected: FAIL (`hop_provider` not found; the two-key request is sent).
- [ ] **Step 3: Implement** `hop_provider` and the `check_placeholders` return. The caller binds the result as `keyed` and passes nothing on yet (Task 2 does).
- [ ] **Step 4: Run the tests.** The same commands plus `--test adversarial_secrets --test egress`. Expected: PASS.
- [ ] **Step 5: Commit.** `git add core/pidroid-core/src/egress/secrets.rs core/pidroid-core/src/egress/mod.rs core/pidroid-core/tests/egress_routes.rs core/pidroid-core/tests/signin_refresh.rs && git commit -m "feat(egress): a request carries one provider's keys; the dry run names the hop's provider"` (footer).

---

### Task 2: Route choice by the hop's provider, then by specificity (A1, Q1, Q2)

**Files:**
- Modify: `core/pidroid-core/src/egress/routes.rs` (new `choose_route`, unit tests), `src/egress/mod.rs` (`authorize_hop` L1126–1190 and `authorize_origin` L1199–1246 take `keyed`; the route at L1231–1234 comes from `choose_route`), `core/pidroid-core/tests/egress_routes.rs`.

**Interfaces:**
- **Consumes:** Task 1's `keyed: Option<String>` from `check_placeholders`.
- **Produces:**
  - `pub fn choose_route<'a>(routes: &'a [ModelRoute], method: &str, url: &Url, keyed: Option<&str>) -> Option<&'a ModelRoute>` in `egress/routes.rs`:
    - `keyed: Some(p)`: the first of `p`'s routes that `matches`, else `None`. Never another provider's route (P8).
    - `keyed: None`: among the matching routes, the one with the longest `path_prefix` (`None` = 0), then `methods.is_some()` before `None`, then the earlier in `routes`.
  - `authorize_hop(.., keyed: Option<&str>, ..)` and `authorize_origin(.., keyed: Option<&str>, ..)`: an unpinned hop's route is `choose_route(routes, &req.method, &req.url, keyed)`; `model:<route.provider>` and `HopOrigin.4 = route.local_network` come from it. `metered` (L1137) is unchanged (A4).

- [ ] **Step 1: Write the failing tests.**
  - `routes.rs` `mod tests`, `choose_route_order`: routes `a` (`/v1/`, methods `None`), `b` (`/v1/team/`, `None`), `c` (`/v1/team/`, `Some(["POST"])`), `d` (no prefix) on one origin:
    - keyless `POST /v1/team/x` → `c`; keyless `GET /v1/team/x` → `b`; keyless `GET /v1/x` → `a`; keyless `GET /other` → `d`;
    - two routes equal in prefix and methods → the earlier one;
    - keyed `a` on `/v1/team/x` → `a`; keyed `a` on `/other` → `None`; keyed `zz` (no route) → `None`.
  - `egress_routes.rs` (P3: `Setup.providers` allows `model:` for one provider only):
    - `keyless_hop_takes_most_specific_route`: keyless routes `custom-a` (`/v1/`) and `custom-b` (`/v1/team/`); `GET /v1/team/x` passes with `providers: [custom-b]` and is refused `CapabilityDenied` with `providers: [custom-a]`.
    - `keyed_hop_checked_as_its_provider`: `custom-a` (`/v1/`, keyed) and `custom-b` (`/v1/team/`, keyless); `a`'s key on `POST /v1/team/x` passes with `providers: [custom-a]` and carries `Bearer test-key`; with `providers: [custom-b]` it is refused `CapabilityDenied`.
    - `keyed_hop_never_takes_local_flag` (Review focus 1 of the spec): as `local_network_route_only`, origin `http://llm.lan:<port>` resolved to loopback; route `p` (no prefix, keyed, `local_network: false`) and route `q` (`/v1/`, keyless, `local_network: true`); `p`'s key on `GET /v1/models` is refused `SsrfBlocked`; the same request without a key passes (200, as `q`).
    - `redirect_to_other_prefix_drops_key`: `custom-p` (`/p/`, keyed) and `custom-q` (`/q/`, keyless); `POST /p/a` answers 307 to `/q/b`; with `providers: [custom-p, custom-q]` both hops pass and `authorizations(&server) == [Some("Bearer test-key"), None]`; with `providers: [custom-p]` the second hop is refused `CapabilityDenied`.
- [ ] **Step 2: Run them and confirm they fail.** `cd core && cargo nextest run -p pidroid-core --lib egress::routes` and `cargo nextest run -p pidroid-core --features test-hooks --test egress_routes`. Expected: FAIL.
- [ ] **Step 3: Implement** `choose_route` and thread `keyed` from the `check_placeholders` call through `authorize_hop` to `authorize_origin`. Update the doc comments of `authorize_origin` and `ModelRoute` (several routes may share an origin).
- [ ] **Step 4: Run the tests.** The same commands plus `--test egress --test mcp_egress --test web_fetch --test providers_runtime`. Expected: PASS.
- [ ] **Step 5: Commit.** `git add core/pidroid-core/src/egress/routes.rs core/pidroid-core/src/egress/mod.rs core/pidroid-core/tests/egress_routes.rs && git commit -m "feat(egress): a keyed hop takes its provider's route; a keyless hop the most specific"` (footer).

---

### Task 3: Three header slots (A15, Q13)

**Files:**
- Modify: `core/pidroid-core/src/egress/secrets.rs` (L31 `MAX_AUTH_SLOTS`, the doc at L49), `src/secrets/mod.rs` (L541–546 message unchanged in form), `src/secrets/file.rs` (doc L24 "one or two" → "one to three"), `core/pidroid-core/tests/{secrets.rs,adversarial_secrets.rs,providers_table.rs}`.

**Interfaces:**
- **Produces:** `pub const MAX_AUTH_SLOTS: usize = 3`. The one-header rule (`check_and_substitute`, "a placeholder goes in one header of a request") is unchanged.

- [ ] **Step 1: Write the failing tests.**
  - `secrets.rs`, `three_slots_stored_four_refused`: a binding with slots `x-api-key ""`, `authorization "Bearer "`, `x-goog-api-key ""` stores and lists; one with a fourth slot is refused with `needs 1-3 header slots, not 4`.
  - `adversarial_secrets.rs`, `placeholder_in_one_of_three_slots` (spec Review focus 6), on that three-slot binding:
    - the placeholder alone in each slot is substituted, `authorization` with its `Bearer ` prefix;
    - header names in another case (`X-Goog-Api-Key`) are matched;
    - in two of the three slots → `PlaceholderMisuse` holding `is sent in one header of a request`;
    - `Bearer <placeholder>` in `x-goog-api-key` (a stray prefix) → `PlaceholderMisuse` holding `is only allowed as the whole value of its bound header`.
  - `providers_table.rs`, `slots_follow_presets`: the bound becomes `(1..=MAX_AUTH_SLOTS).contains(&want.len())`.
- [ ] **Step 2: Run them and confirm they fail.** `cd core && cargo nextest run -p pidroid-core --features test-hooks --test secrets --test adversarial_secrets`. Expected: FAIL (a three-slot binding is refused).
- [ ] **Step 3: Implement** the constant and the two doc comments.
- [ ] **Step 4: Run the tests.** The same command plus `--test providers_table --test egress`. Expected: PASS.
- [ ] **Step 5: Commit.** `git add core/pidroid-core/src/egress/secrets.rs core/pidroid-core/src/secrets/mod.rs core/pidroid-core/src/secrets/file.rs core/pidroid-core/tests/secrets.rs core/pidroid-core/tests/adversarial_secrets.rs core/pidroid-core/tests/providers_table.rs && git commit -m "feat(secrets): a key may have three header slots"` (footer).

---

### Task 4: Save and load rules, `provider_origins`, and J40 (A5–A8, A13, Q4–Q6)

**Files:**
- Modify:
  - `core/pidroid-core/src/providers/custom.rs`: `parse` L395, `check` L408–451 (the provider-to-provider refusal goes; the Q4 rule comes), `taken_text` L461–465 (doc: MCP only), new `local_network_text`, `prepare` L287–293.
  - `src/providers/mod.rs`: new `builtin_owners`; the C3 sentences in the doc of `row_origins`/`builtin_origins` L43–65 go (A9).
  - `src/providers/registry.rs`: `taken_origins` L222–239 → `provider_origins`.
  - `src/ui/providers.rs` L285–300 (`save_custom`), `src/app.rs` L1801–1806 (MCP save).
  - `core/pidroid-core/tests/providers_config.rs` (`save_errors` L336–340, `collisions` L485–520, L1179), `tests/providers_table.rs` (`taken_origins_shipped` L326–335), `tests/mcp_config.rs` (unchanged; run).
  - `ui/integration_test/app_test.dart` J40 L3648–3682, `docs/testing/user-journeys.md` J40 (P4).

**Interfaces:**
- **Consumes:** `row_origins`, `BUILTINS`, `CustomProvider::origin()`.
- **Produces:**
  - `pub fn builtin_owners() -> Vec<(String, String)>` in `providers`: `(origin, row name)` for each row and each of its `row_origins`, in table order. An origin two rows share appears once per row.
  - `Registry::provider_origins(&self) -> Vec<(String, String)>`: `builtin_owners()` then every custom provider's `(origin, name)`. No `except`. Used only by the MCP save (A6, A7).
  - `CustomStore::prepare(&self, p: CustomProvider, original: Option<&str>, mcp: &[(String, String)], builtins: &[(String, String)]) -> Result<PreparedSave, ProvidersError>`.
  - `check(providers, p, original, mcp, builtins)`, after normalizing the base URL:
    1. an `mcp` entry on `p.origin()` → `invalid(taken_text(owner))` (owner `MCP server <name>`);
    2. `p.local_network` and a `builtins` entry on `p.origin()` → `invalid(local_network_text(<first such row name>))`;
    3. another custom provider's origin is no longer checked (Q6).
  - `pub(crate) fn local_network_text(row: &str) -> String` = `On my local network can't be used with {row}'s server`.
  - `parse` (load and `check_config`) calls `check(&out, p, None, &[], &[])` (P2).
  - `save_custom` passes the MCP servers' `(origin, "MCP server <name>")` as `mcp` and `builtin_owners()` as `builtins`.

- [ ] **Step 1: Write the failing tests.**
  - `providers_config.rs`:
    - `collisions` becomes `shared_origin_rules` (spec Testing, Rust config):
      - with `keyed_row()`, `provider("b", "<row origin>/v1")` (local network off) saves; the same with local network on is refused with `On my local network can't be used with <row name>'s server`;
      - `a` and `c` both `https://a.example/v1` save; `provider("d", "https://a.example/other")` saves;
      - editing `a` (`https://a.example/v2`) saves;
      - an MCP server `docs` on `https://mcp.example.com/mcp`, then `provider("e", "https://mcp.example.com/v1")` → `MCP server docs already uses this server; use it, or change the URL`; the reverse order (provider first, then MCP) is refused with `<provider name> already uses …`.
    - `save_errors` L336–340: `bad_model` on `x`'s origin is no longer refused for the origin; it gets the refusal of the next rule it breaks.
    - `providers_json_shared_origin_loads`: a `providers.json` (version 1, normalized) holding two custom providers on `https://a.example/v1` opens with `CustomStore::open` and `check_config` accepts its bytes.
    - `local_network_refusal_sees_normalized_origin` (Review Focus 2): with `keyed_row()`'s origin `https://<host>`, local network on, `HTTPS://<HOST>:443/v1/` and `https://<host>/` are refused with Q4's text; `https://<host>:8443/v1` saves.
    - `edit_rules_shared_origin` (Review Focus 3): `f` saved on `<row origin>/v1` with local network off; re-saving `f` with local network on is refused with Q4's text; `g` and `h` on one URL, then an edit of `g`'s models, saves.
    - L1179: `reg.provider_origins()` filtered to `https://x.example` equals `[("https://x.example", "x")]`.
  - `providers_table.rs`: `taken_origins_shipped` becomes `provider_origins_one_per_row`: `Registry::new(vec![], vec![]).provider_origins()` holds exactly one `(o, b.name)` for each row `b` and each `o` in `row_origins(b)`, and its distinct origins equal `builtin_origins()`.
- [ ] **Step 2: Run them and confirm they fail.** `cd core && cargo nextest run -p pidroid-core --features test-hooks --test providers_config --test providers_table`. Expected: FAIL.
- [ ] **Step 3: Implement** the functions above and update every caller (`grep -rn "taken_origins\|\.prepare(" core/pidroid-core/src core/pidroid-core/tests`).
- [ ] **Step 4: Update J40 (P4).** In `provider_custom_rules`, the third Save's expectation becomes `On my local network can't be used with ${a.name}'s server`, and its comment drops C3; nothing else in the journey changes. In `user-journeys.md` J40, the third expected text changes to match and "(C3)" becomes "(2i Q4)".
- [ ] **Step 5: Run the tests.** The same command plus `--test mcp_config --test export --test providers_runtime`, then `cd ui && flutter analyze integration_test/app_test.dart` (with the export). Expected: PASS; no analyzer issue.
- [ ] **Step 6: Commit.** `git add core/pidroid-core/src/providers/custom.rs core/pidroid-core/src/providers/mod.rs core/pidroid-core/src/providers/registry.rs core/pidroid-core/src/ui/providers.rs core/pidroid-core/src/app.rs core/pidroid-core/tests/providers_config.rs core/pidroid-core/tests/providers_table.rs ui/integration_test/app_test.dart docs/testing/user-journeys.md && git commit -m "feat(providers): providers may share an origin; MCP stays apart; no local network on a built-in's server"` (footer).

---

### Task 5: The generator, the 34-row table and the skip reasons (A10–A12, P1)

**Files:**
- Modify: `runtime-js/scripts/gen-builtins.mjs` (header L6–21, `REASONS` L52–60, `isReason` L63–69, the origins rule L139–142, the ownership check L294–298), `runtime-js/scripts/builtin-overrides.json`, `runtime-js/test/gen-builtins.test.mjs` (`rules_table` L47–102, `skips_have_reasons` L104–135, `github_copilot_skipped` L169–173), `runtime-js/test/providers.test.mjs` (`builtin_parity` L58–72), `core/pidroid-core/tests/providers_table.rs` (`origins_have_one_owner` L46–72).
- Regenerated (`npm run gen:builtins`): `runtime-js/src/providers.generated.ts`, `runtime-js/test/fixtures/providers/{builtin-table.json,builtin-models.json,builtin-skipped.json}`, `core/pidroid-core/src/providers/builtin_table.rs`.

**Interfaces:**
- **Consumes:** Task 3's `MAX_AUTH_SLOTS = 3` (OpenCode's binding has three slots).
- **Produces:**
  - `REASONS`: `none` (`no chat models`), `api(a)`, `account` = `account settings in a later phase`, `signin` = `sign-in flow in Phase 2j`, `origins`, `https`, `auth`. `shared` is removed; `isReason("origin already owned by x")` is `false`.
  - `judge`: `origins = [...(provider.baseUrl ? [provider.baseUrl] : []), ...models.map(m => m.baseUrl)].map(originOf)`; the rest unchanged.
  - `generate`: no row is skipped because of another row.
  - `builtin-overrides.json` skips (P1): `github-copilot`, `openai-codex`, `radius` → `sign-in flow in Phase 2j`; `amazon-bedrock`, `azure`, `google-vertex` → `account settings in a later phase`.
  - `builtin_table.rs`: 34 rows.

- [ ] **Step 1: Write the failing tests.**
  - `gen-builtins.test.mjs`:
    - `rules_table`: "no base URL of its own" with one-origin models now ships with that origin; a new case "no base URL, models on two origins" → `several origins` (spec Review focus 5); the account-placeholder case → `account settings in a later phase`.
    - `skips_have_reasons`: the shared-origins assertions (L114–121) go; it asserts `SKIPPED` equals exactly the nine `{id, reason}` pairs of the Values table, in id order, and that no reason matches `/origin already owned/`.
    - `new_rows_ship`: `opencode`, `opencode-go`, `qwen-token-plan-individual`, `qwen-token-plan-individual-cn` are in `TABLE`; `opencode`'s `apis` are the four of `SUPPORTED_APIS` but `mistral-conversations`, and its `origin` is `https://opencode.ai`; `TABLE.length === 34`.
    - `github_copilot_skipped`: the reason is `sign-in flow in Phase 2j`.
    - `isReason`: accepts `REASONS.signin` and `REASONS.account`, refuses `origin already owned by qwen-token-plan`.
  - `providers.test.mjs` `builtin_parity`: the factory origin is compared only when `provider.baseUrl` is set; every chat model's origin is still compared.
  - `providers_table.rs`: `origins_have_one_owner` becomes `shared_origins_have_distinct_bindings` (A12): for each two rows whose `row_origins` intersect, `id`, `secret_name(id)` and the placeholder differ, and each row's `builtin_binding` names its own secret; at least one such pair exists.
- [ ] **Step 2: Run them and confirm they fail.** `cd runtime-js && node --test test/gen-builtins.test.mjs test/providers.test.mjs`; `cd core && cargo nextest run -p pidroid-core --features test-hooks --test providers_table`. Expected: FAIL.
- [ ] **Step 3: Implement** the generator change, the overrides and the header comment (C3 removed; the phased reasons explained), then `cd runtime-js && npm run gen:builtins`.
- [ ] **Step 4: Run the tests.** The same commands, plus `node scripts/gen-builtins.mjs --check`, `npm run build && node --test test/bundle.test.mjs test/generated.test.mjs`, and `cd core && cargo nextest run -p pidroid-core --lib` and `--features test-hooks --test providers_config --test provider_neutral --test lazy_chunks`. Expected: PASS. Record the `bundle.test.mjs` size line (`dist/agent: <n> bytes in <m> files`) from a build before Step 3 and from this one in the task report: a record, not a gate (C23, Risk 8).
- [ ] **Step 5: Commit.** `git add runtime-js/scripts/gen-builtins.mjs runtime-js/scripts/builtin-overrides.json runtime-js/src/providers.generated.ts runtime-js/test/fixtures/providers/builtin-table.json runtime-js/test/fixtures/providers/builtin-models.json runtime-js/test/fixtures/providers/builtin-skipped.json core/pidroid-core/src/providers/builtin_table.rs runtime-js/test/gen-builtins.test.mjs runtime-js/test/providers.test.mjs core/pidroid-core/tests/providers_table.rs && git commit -m "feat(providers): ship pi-ai rows that share an address; skip reasons name their phase"` (footer).

---

### Task 6: The spike for the four new rows

**Files:**
- Modify: none expected. `core/pidroid-core/tests/provider_spike.rs` only if a run shows a defect in the spike's own path or fixture handling (not in the row).

**Interfaces:**
- **Consumes:** Task 5's table and `builtin-models.json`; `spike_each_row` (`provider_spike.rs` L713–778), which already reads the table, builds each API's path from the model's base URL (so OpenCode's `/inference/anthropic`, `/inference/google/v1beta`, `/inference/openai/v1` and their `/inference/go/…` forms), checks the key only in the API's slot and never in the path or query (L336–341).

- [ ] **Step 1: Run the spike.** `cd core && cargo nextest run -p pidroid-core --features test-hooks --test provider_spike spike_each_row --no-capture`. Expected: PASS, with `spike opencode/<api>` and `spike opencode-go/<api>` lines for `anthropic-messages`, `google-generative-ai`, `openai-completions` and `openai-responses`, and one line each for the two Qwen Individual rows; the run count is the old count plus 10.
- [ ] **Step 2: If a new row fails,** stop and report the failing line and its cause to the controller (P11). Do not skip the row or change the runtime in this task.
- [ ] **Step 3: Record** the passing lines for the four rows in the task report. No commit unless Step 2 led to an approved spike fix (`git add core/pidroid-core/tests/provider_spike.rs && git commit -m "test(providers): spike fix for prefixed provider paths"`, footer).

---

### Task 7: Two built-in rows on one origin in egress (spec Testing, Rust egress 1)

**Files:**
- Modify: `core/pidroid-core/tests/egress_routes.rs`.

**Interfaces:**
- **Consumes:** Task 2's route choice, Task 5's table, `builtin_route`, `builtin_binding` (`providers/mod.rs` L95–135).
- **Produces:** the test-local helper `fn shared_builtins() -> Option<(&'static BuiltinProvider, &'static BuiltinProvider)>`: the first two `BUILTINS` rows whose `api_key().origin` is equal, in table order (rows are data, 2g Decision 12).

- [ ] **Step 1: Write the tests** (the behaviour exists from Tasks 1–5; these pin it on real rows):
  - `shared_builtin_origin_keys_apart`: with both rows' `builtin_route`s and `builtin_binding`s (values `key-x`, `key-y`), the origin rewritten to one `ScriptedServer`, and `providers` listing both:
    - a request carrying row X's placeholder in X's first slot reaches the server with `key-x` in that slot and no `key-y` anywhere; the same for Y;
    - with `providers: [X]` only, Y's keyed request is refused `CapabilityDenied` and X's passes (the `model:` decision is the row's own, P3);
    - one request carrying both placeholders → `PlaceholderMisuse`, and the server saw nothing for it.
- [ ] **Step 2: Run them.** `cd core && cargo nextest run -p pidroid-core --features test-hooks --test egress_routes`. Expected: PASS. A failure is a defect in Task 1 or 2: fix it there, by path.
- [ ] **Step 3: Commit.** `git add core/pidroid-core/tests/egress_routes.rs && git commit -m "test(egress): two built-in rows on one origin keep their keys and model decisions"` (footer).

---

### Task 8: Shared origins end to end in the app (spec Testing, Rust egress 3; J47's checks; Review Focus 1, 4, 5)

**Files:**
- Modify: `core/pidroid-core/tests/common/mod.rs` (new `shared_rows`), `core/pidroid-core/tests/providers_runtime.rs`, `core/pidroid-core/tests/providers_config.rs`.

**Interfaces:**
- **Consumes:** `App::set_provider_key`, `App::save_custom_provider`, `App::remove_provider_credential`, `App::save_mcp_server`, the helpers `row_server`, `rewrite`, `chat`, `pick`, `custom`, `keyed_requests` in `providers_runtime.rs`.
- **Produces:** `pub fn shared_rows() -> Option<(Row, Row)>` in `tests/common/mod.rs`: the first two `builtin_rows()` with the same `origin`, in table order.

- [ ] **Step 1: Write the failing tests** (they fail until the helper exists, then pin Tasks 1–5 through `App`):
  - `providers_runtime.rs`:
    - `shared_origin_rows_keep_their_keys`: both `shared_rows()` rows keyed with `test-key` through `set_provider_key`, their origin rewritten to one mock; a conversation on each row's first model answers; each row's request carries the key only in that row's slot for its API, and every request of the two conversations is attributed by path to its own row's model base path.
    - `customs_share_base_url` (J47's checks, P6): `one` (keyless) and `two` (keyed, `test-key`), both `http://llm.test/v1` with local network on and one model each; one conversation each; `two`'s request carries `Bearer test-key`; `one`'s carries no `authorization` header.
    - `custom_on_builtin_origin_keeps_keys_apart` (Review Focus 1): `keyed_row()` keyed with `test-key`; a custom provider `mine` on `<row origin>/<row model base path>` with key `custom-key`, local network off; a conversation on each: the row's requests carry `test-key` in the row's slot and never `custom-key`; `mine`'s carry `Bearer custom-key` and never `test-key`.
    - `removing_one_shared_row_key_leaves_other` (Review Focus 4): both `shared_rows()` keyed; `remove_provider_credential` on the first; a new turn on the second answers with its key; a turn on the first fails with the existing no-key reason, and the mock sees no request from it.
  - `providers_config.rs`:
    - `mcp_on_shared_origin_names_first_row` (Review Focus 5): `save_mcp_server` on `<shared_rows().0.origin>/mcp` is refused with `<first row name> already uses this server; use it, or change the URL`, twice, with the same name.
- [ ] **Step 2: Run them.** `cd core && cargo nextest run -p pidroid-core --features test-hooks --test providers_runtime --test providers_config`. Expected: FAIL before `shared_rows` exists, then PASS. A behaviour failure is a defect in Tasks 1–5: fix it in the owning file, by path.
- [ ] **Step 3: Commit.** `git add core/pidroid-core/tests/common/mod.rs core/pidroid-core/tests/providers_runtime.rs core/pidroid-core/tests/providers_config.rs && git commit -m "test(providers): shared origins through the app: built-ins, customs and an MCP refusal"` (footer).

---

### Task 9: J46, two built-ins on one address (P5, P9)

**Files:**
- Modify: `core/test-support/src/mock_provider/api.rs` (a `#[cfg(test)] mod tests`), `ui/integration_test/app_test.dart`, `docs/testing/user-journeys.md`.

**Interfaces:**
- **Consumes:** the journey helpers `startApp`, `openSettings`, `openProvider`, `settledBack`, `snackbarGone`, `listedModels`, `openNewConversation`, `openModelPicker`, `pickModel`, `closeSheet`, `statsBadge`, `send`, `waitAnswer`, `removeBuiltinKey`; `UiProvider.originHost`.
- **Produces:**
  - `Future<(UiProvider, UiProvider)> sharedOriginRows(Gateway g)` in `app_test.dart`: the first two built-in rows, in `g.providers()` order, with the same `originHost`; a `StateError('no two built-in rows share an address')` when there are none.
  - Journey **J46** `provider_shared_origin`, registered after `provider_custom_only` (J41) and before `sign_in_openrouter` (J42):
    - **Steps:** for each of the two rows: Settings → Providers → the row → `API key` `test-key` → `Save key`; back. Then, for each row: a new conversation, its first listed model (the search-and-pick of J37), send `hi`. Then each row → `Remove key` → `Remove`.
    - **Expected:** `Key saved.` twice; both rows' pages show `Sent only to <the same host>.`; each answer holds `auth ok` and its stats badge is that row's name; afterwards neither row has a key (the state J41 left, so J42 onward is unchanged).
  - `user-journeys.md`: a J46 entry (Preconditions: the J41 data dir; Steps; Expected; Crosses: UI → frb `set_provider_key`, `remove_provider_credential` → core egress route choice → JS → mock) and the journey count 54.

- [ ] **Step 1: Write the mock's test.** `api_of_prefixed_paths`: `api_of("POST", p)` gives `AnthropicMessages` for `/inference/anthropic/v1/messages` and `/inference/go/anthropic/v1/messages`; `OpenAiCompletions` for `/inference/openai/v1/chat/completions`; `OpenAiResponses` for `/inference/go/openai/v1/responses`; `GoogleGenerativeAi` for `/inference/google/v1beta/models/m:streamGenerateContent`.
- [ ] **Step 2: Run it.** `cd core && cargo nextest run -p test-support api_of_prefixed_paths`. Expected: PASS (P9: no mock change).
- [ ] **Step 3: Write** `sharedOriginRows`, J46 and its `user-journeys.md` entry.
- [ ] **Step 4: Check they build.** With the export: `cd ui/android && ./gradlew :app:buildRustDebug`; `cd ui && flutter analyze && flutter build apk --debug -t integration_test/app_test.dart --target-platform android-x64`; `grep -c "pidroidTest('provider_shared_origin'" ui/integration_test/app_test.dart` gives 1. J46 first runs on the emulator in Task 10.
- [ ] **Step 5: Commit.** `git add core/test-support/src/mock_provider/api.rs ui/integration_test/app_test.dart docs/testing/user-journeys.md && git commit -m "test(android): journey J46, two built-in providers on one address"` (footer).

*The final whole-branch review and its fix wave run here, before Task 10.*

---

### Task 10: The phase-end full run, the records and the architecture spec

**Files:**
- Create: `docs/superpowers/plans/2026-12-07-pidroid-v2-phase2i-provider-keys-rulings.md`.
- Modify: `docs/testing/user-journeys.md` ("Last runs"), this plan (Entry record), `docs/superpowers/specs/2026-11-24-pidroid-v2-architecture-design.md`.

- [ ] **Step 1: Run the suites.** With the export and the Rust variables: `scripts/test.sh`, then `scripts/emulator-selftest.sh ui` and `scripts/emulator-selftest.sh all` (run.cloud API 36, the runcloud CLI per `CLAUDE.md`). Expected:
  - `scripts/test.sh` passes with the Flutter and Android steps run;
  - `ui` `failed=0` of **54**, with J37–J41 and J46 (`provider_shared_origin`) among the passes, and J40 passing with the Q4 text;
  - `all` has every suite OK.

  A failure is fixed and the run repeated; a flake that passes unchanged on re-run is recorded as one.
- [ ] **Step 2: Record `bootMs`.** `scripts/emulator-selftest.sh perf`: the medians of 5 cold starts (bytecode, pre-installed, source), compared with 2h's milestone 756.3 / 394.0 / 949.3 ms. A record, not a gate (Risk 8).
- [ ] **Step 3: Edit the architecture spec** (the spec's "Architecture spec updates"):
  - §7.3 Secrets (L396): "one or two header slots" becomes "one to three header slots".
  - §7.3 Network egress: add "Several providers may share an origin; a provider's key goes only on its own route, a hop carrying a key is checked as its provider, and a request carries at most one provider's key. A provider and an MCP server never share an origin."
- [ ] **Step 4: Record.** Write the counts, durations, date and commit in the "Last runs" paragraph of `user-journeys.md` and this plan's Entry record. The rulings file holds: the Decisions above (Q1–Q14, P1–P14) with any change made during the phase, the spec defects below, the bundle size from Task 5, the spike lines from Task 6, the `bootMs` medians, and the spec's owner items 1–3. It also notes that J40 and J41 are unchanged apart from P4, pending the owner's ruling on the journey audit.
- [ ] **Step 5: Commit.** `git add docs/testing/user-journeys.md docs/superpowers/plans/2026-12-07-pidroid-v2-phase2i-provider-keys.md docs/superpowers/plans/2026-12-07-pidroid-v2-phase2i-provider-keys-rulings.md docs/superpowers/specs/2026-11-24-pidroid-v2-architecture-design.md && git commit -m "test(android): phase 2i full run; architecture spec follows plan 2i"` (footer).

---

## Entry record

- Phase end (Task 10): *to be filled.*

---

## Known gaps after 2i

The spec's Known gaps, plus:

- **No audit row names the provider of an allowed hop** (P3). Attribution exists only as the `model:` decision.
- **A `providers.json` restored or written by hand may hold a local-network entry on a built-in origin** (P2). Route choice keeps that flag off the built-in's keyed hops.
- **Key separation between rows on one origin is proven on the desktop only** (Tasks 7, 8); J46 proves on the device that both rows work.

## Self-review

- **Spec coverage:**

  | Spec item | Task |
  |---|---|
  | A1 route choice by key, then specificity; Route choice 1–4 | 1, 2 |
  | A2 key only on own route (stays) + the two-keys rule (Q3) | 1 |
  | A3, A4, A14, A16, A17 (stay) | none needed; Global Constraints |
  | A5–A8 save rules, `provider_origins`, MCP kept apart, Copy | 4 |
  | A9 doc comment | 4 |
  | A10, A11 generator; reasons with phases; overrides; 34 rows; parity | 5 |
  | A12 `shared_origins_have_distinct_bindings` | 5 |
  | A13 `collisions` flipped, J40 | 4 |
  | A15 three slots (Q13) | 3 |
  | Audit of skipped rows (9 skipped) | 5 |
  | Runtime: four factory imports, bundle size recorded | 5 |
  | Spike of the new rows, google with no key in the query | 6 |
  | Rust egress tests 1–6 of the spec's Testing | 7 (1), 1 (2), 8 (3), 2 (4–6) |
  | Rust config tests, `providers.json` with a shared origin loads | 4 |
  | Generator tests (`npm test`) | 5 |
  | Journeys: J40 updated, J46 (happy path), J47 replaced by Rust tests | 4, 9, 8 |
  | Data formats unchanged | Global Constraints; no task bumps a version |
  | Architecture spec updates, full run | 10 |
  | Flutter: 34 rows, the new refusal shown | no code change (P12) |

- **Step scan:** each code step names the file, the signature and the spec's values; each test step names its assertions with the Copy texts. The only near-body is `judge`'s origins expression, which fixes the A11 rule exactly.
- **Type consistency:**
  - Task 1 → 2: `hop_provider(&PreparedRequest) -> Result<Option<String>, EgressError>`; `check_placeholders` returns `Option<String>`, passed as `keyed: Option<&str>`.
  - Task 2: `choose_route(&[ModelRoute], &str, &Url, Option<&str>) -> Option<&ModelRoute>`.
  - Task 3 → 5: `MAX_AUTH_SLOTS = 3`.
  - Task 4 → 8: `builtin_owners() -> Vec<(String, String)>`, `Registry::provider_origins()`, `CustomStore::prepare(p, original, mcp, builtins)`, `local_network_text`.
  - Task 5 → 6, 7, 8, 9: the 34-row table; `REASONS.signin`, `REASONS.account`.
  - Task 7: `shared_builtins()` (test-local). Task 8: `common::shared_rows()`. Task 9: `sharedOriginRows()`.
- **Review Focus:** 1 → Task 8; 2 → Task 4; 3 → Task 4; 4 → Task 8; 5 → Task 8. The spec's own Review focus: 1 → Task 2; 2 → Task 1; 3 → Task 2; 4 → Task 4 (and `mcp_config`); 5 → Task 5; 6 → Task 3.
- **Proportion:** the plan holds decisions, signatures, values, Copy and test names; no implementation bodies.
- **Spec defects found:**
  1. **J40's update is wrong.** The spec says the third Save shows `Provider saved.`, but J40 turns "On my local network" on before its second Save and keeps it on, so under Q4 the third Save is refused with `On my local network can't be used with <A>'s server` (P4).
  2. **A5 misstates the load path.** `parse` calls `check(&out, p, None, &[])` (`custom.rs` L395): loading never checked built-in or MCP origins, only custom against custom. "Loading applies the same rules" would add Q4 at load, which could turn a valid file corrupt when a pi-ai upgrade adds a row on a user's origin (P2).
  3. **No audit names the provider.** `AuditKind::Egress` holds method, origin, status and bytes; an allowed `model:` check writes no row. The spec's "the audit's `model:` names that row" (Testing) and "checked and audited as the wrong provider" (A1) cannot be tested as written; attribution is tested through the `model:` decision (P3).
  4. **Phased skip reasons conflict with the rule order.** The generator's first failing rule gives `azure`, `google-vertex`, `amazon-bedrock`, `openai-codex` and `radius` the reason `api … not supported`, which the spec keeps "as today", while its audit gives them phase verdicts and its Goal 4 wants every skip to name a phase (P1).
  5. **J46 names OpenCode** against 2g Decision 12 (no provider assumed in tests); the plan picks the pair from data (P5).
