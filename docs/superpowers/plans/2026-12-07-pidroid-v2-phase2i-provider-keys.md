# PiDroid v2 Phase 2i (Key by Provider) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Every model request names its provider, and several providers may share one web address. Each keeps its own key, its own route and its own `model:` decision. The generator judges every model a pi-ai factory lists and stops dropping rows for sharing an address, so the table grows from 30 to 35 rows (`opencode`, `opencode-go`, `qwen-token-plan-individual`, `qwen-token-plan-individual-cn`, `typesafe`), every shipped row's classifier and image models work in codemode, and every row still skipped names the phase that will ship it.

**Architecture:**

- **A request names its provider.** A keyed hop is its key's provider. A keyless hop carries `x-pidroid-provider: <provider id>`, which pi-ai sends from each custom model's `headers` (pi-ai 1.8.0 README L1456; `dist/models.js` L355–361, L450). Egress reads the claim in the placeholder dry run, refuses a missing, unknown, ill-fitting or conflicting one (and a request with two providers' keys) before any value or token is read, strips the tag, and takes the named provider's route (`model:` and `local_network` come from it alone). No route is chosen by address.
- **"One origin, one owner" goes between providers and stays between a provider and an MCP server.** A custom save is refused only on an MCP server's origin, or with "On my local network" on a built-in row's origin. `Registry::taken_origins` becomes `provider_origins()` and serves only the MCP save.
- **The generator judges each row alone, by all its models.** `REASONS.shared` and the ownership check go; `judge` reads `getAllModels()`; four classifier and image APIs join `SUPPORTED_APIS` with Bearer presets in Rust. Skip reasons name their phase, through `builtin-overrides.json` where pi-ai's own data gives a different first failing rule.
- **Header slots go from 2 to 3** (OpenCode sends its key in `x-api-key`, `authorization: Bearer` or `x-goog-api-key`). Stored formats do not change; one row's binding (Vercel AI Gateway) gains a slot.

**Tech Stack:** Rust 1.97.0 (`pidroid-core`, `test-support`). pi-ai **1.8.0**: the pinned version and the latest published one (`npm view @earendil-works/pi-ai version` gives `1.8.0`, modified 2026-12-03; rechecked 2026-12-07 while planning and again for the header carrier). Node test runner for `runtime-js`. Flutter 3.50.1 integration test for J46 only. No new dependency.

**Spec:** [`2026-12-07-pidroid-v2-phase2i-provider-keys-design.md`](../specs/2026-12-07-pidroid-v2-phase2i-provider-keys-design.md). It is binding: Design (the request provider and its claim table, the inventory A1–A22, Route choice, Custom provider save rules, Models of every type, Generator and table, the audit of skipped rows), Copy, Data formats, Testing and Review focus.

**Inputs:**

- `CLAUDE.md`: upstream first, dependencies, the pre-release data policy (no migration code), the testing cadence and autonomy.
- The [2h plan](2026-12-07-pidroid-v2-phase2h-sign-in.md) for the format, and the 2g rulings it carries: Decision 12 (no provider assumed in tests; rows come from the table's data) and Decision 20 (commits by path).
- The [journey audit](../../testing/2026-12-07-journey-audit.md) and the owner's approval of its cleanup: J40 (`provider_custom_rules`) is dropped and J41 (`provider_custom_only`) moves to lower-level tests, by another agent. 2i edits neither. Journeys stay happy-path only.

---

## Decisions (owner may override)

### Owner rulings (2026-12-07, second round)

| # | Ruling | Cost if wrong |
|---|---|---|
| R1 | A request carries its provider: a key's placeholder names it; a keyless request sends `x-pidroid-provider` from the model's `headers`. Rust checks it (configured, fits the hop, agrees with any key), strips it, and refuses a missing, unknown, ill-fitting or conflicting tag. The "most specific route" attribution is dropped. | A lying runtime has a keyless request audited as a sibling on the same URL (spec Risk 3); keys never move. |
| R2 | TypeSafe ships as a key-only row; every shipped row's classifier and image models work (presets, spike); the chat picker still lists chat models only. | A row with no chat model confuses a user who expects one (spec Q17). |
| R3 | J40 is dropped and J41 moved by the approved journey cleanup; 2i does not edit them; J46 depends on neither; journeys stay happy-path only. | If J40 is still in the suite at phase end, its third Save fails under Q4 (P4). |

### The spec's open questions (each adopts the spec's ruling)

| # | Question | Ruling | Cost if wrong |
|---|---|---|---|
| Q1 | Key by provider, or by (provider, origin)? | By provider, with the origin still checked through the binding and the route. | None known; a later two-origin method already gets one route per origin. |
| Q2 | Which provider owns a keyless hop? | The one its tag names, once checked (R1). No specificity, no order. | A keyless request is audited as the sibling the runtime named. |
| Q3 | May one request carry two providers' keys? | No: `PlaceholderMisuse`, `carries the keys of two providers`. | None known; no upstream path sends two. |
| Q4 | May a custom provider use a built-in row's origin? | Yes, but not with "On my local network". | A user who turns local network on for a vendor URL gets a refusal and turns it off. |
| Q5 | May a provider and an MCP server share an origin? | No, both ways, as today. | A proxy serving MCP and models on one host needs two hosts. |
| Q6 | May two custom providers have the same base URL? | Yes; names (and so tags) stay unique. | None known. |
| Q7 | Several accounts of one built-in? | Not in 2i. | A later phase adds account instances and a secrets-format bump. |
| Q8 | One shared key field for rows that share an env name? | No; each row has its own key. | A one-account OpenCode user pastes the key twice. |
| Q9 | Ship the account-settings rows (Azure, Cloudflare ×2, Vertex, Bedrock)? | No; a later phase. | Five rows wait a phase. |
| Q10 | List the rows PiDroid cannot use yet? | No. | Users do not see that a provider is planned. |
| Q11 | Ship Radius's API key alone? | No; with its sign-in in 2j. | Radius API-key users wait until 2j. |
| Q12 | Ship GitHub Copilot's API key? | No; 2j. | None in 2i. |
| Q13 | Bump the secrets format for three slots? | No; every format-3 file reads with the same meaning. | None for users. |
| Q14 | Narrow built-in routes to their models' path prefixes on shared origins? | No. | Spec Risk 1 (a key may reach a co-tenant's path on the same server). |
| Q15 | Tag carrier and name? | `Model.headers` on PiDroid's custom models; `x-pidroid-provider: <provider id>`. Provider-level `headers` is never sent by pi-ai 1.8.0. | A JS-only move to another carrier. |
| Q16 | Keyless, untagged hop that a route fits: refuse or `net:`? | Refuse (R1). | A `web_fetch` of a provider's public page on a route origin (`https://openrouter.ai/models`) fails instead of asking `net:` (spec Risk 4). |
| Q17 | A provider with no chat models? | A key-only row; nothing in the picker; its models reach codemode. | See R2. |
| Q18 | Support shipped rows' classifier and image APIs? | Yes: four Bearer presets and a codemode spike each. | An API that fails on QuickJS is listed but fails its call. |
| Q19 | Bump the secrets format because Vercel AI Gateway's binding gains a slot? | No; its 2h key no longer counts and is entered again. | A test device re-enters one key. |

### Planner decisions

| # | Question | Ruling | Cost if wrong |
|---|---|---|---|
| P1 | How do rows whose first failing rule is not phased get a phased reason? | `REASONS.account` becomes `account settings in a later phase`; new `REASONS.signin` = `sign-in flow in Phase 2j`. `builtin-overrides.json` skips `github-copilot`, `openai-codex`, `radius` with `signin`, and `amazon-bedrock`, `azure`, `cloudflare-workers-ai`, `google-vertex` with `account` (the all-models judge now reports `api cloudflare-workers-ai-system-one not supported` first for Workers AI). `cloudflare-ai-gateway` reaches `account` by the rules. | The underlying `api … not supported` fact is no longer in the fixture; a reviewer reads it in the spec's audit table. |
| P2 | Does loading `providers.json` apply Q4? | No. Q4 is a save rule. The loader keeps passing no outside origins (`custom.rs` L395), and only loses the custom-to-custom check. | A hand-made or restored file can hold a local-network entry on a built-in origin. A keyed built-in hop still never takes that route. |
| P3 | How is "checked as provider P" tested? | Through the `model:` decision: egress tests allow `model:` for one provider only, so a hop checked as the wrong provider is refused `CapabilityDenied`. No audit field is added. | Allowed hops stay unattributed in `policy.db`; adding a provider to `AuditKind::Egress` later is an audit-row change. |
| P4 | J40's third Save under Q4? | Not edited (R3). Task 11 expects J40 gone from the `ui` suite; if it is still there, the implementer stops and reports instead of editing it. | One phase-end stop if the cleanup lands late. |
| P5 | J46 (two built-ins on one address)? | A self-contained happy path: `provider_shared_origin` keys the first two Providers-list rows that share a host, chats once on each, removes both keys. It requires that neither row has a key when it starts (else `StateError`), reads no other journey's state and leaves none behind but its own two conversations. Key separation is proven in Rust (Tasks 8, 9). | About 30–45 s more per `ui` run. |
| P6 | J47 (two custom providers on one URL, one keyless)? | Not a journey. Its checks are Rust tests in Task 9 (`customs_share_base_url`). | A device-only defect in that combination shows only on the owner's checklist. |
| P7 | Where do the claim checks run? | In `check_placeholders`'s dry run (stand-in values), before `fresh_tokens`, so no token is read or refreshed for a refused request. | None known. |
| P8 | A claimed provider with no route that fits the hop? | Never falls back to another provider's route; `choose_route` returns `None` and the hop is refused. | None known. |
| P9 | Does the mock answer OpenCode's prefixed paths and the non-chat APIs? | Prefixed chat paths: yes, unchanged (`api_of` matches by suffix, `mock_provider/api.rs` L100–115); pinned by a unit test. Non-chat: new `Api` variants matched by suffix (`/systemone`, `/decisions`, `/images`) and, for chat images, `/chat/completions` with `"stream": false` and a `modalities` array in the body (Task 7). | None. |
| P10 | Reasons that no row hits now (`several origins`, `not https`, `auth is not an env API key`, `no models`)? | They keep their text with no phase; they are rules, not plans. | A reviewer asks for a phase on a reason no row uses. |
| P11 | A new row or API that fails the spike on QuickJS (spec Risk 7)? | The implementer stops and reports to the controller with the failing run; no reason is invented in the task. | A task stalls until the controller rules. |
| P12 | Flutter code? | None. The custom page already shows Rust's refusal text under the form (`custom_provider_page_test.dart` `save_error_keeps_form`), and the Providers list renders rows from data. | None. |
| P13 | Which name a refusal shows when several rows share the origin? | The first in table order (Q4's text), and the first in `provider_origins()` order (the MCP text): built-ins in table order, then customs. | A user sees one of two equally true names. |
| P14 | A mid-phase emulator run? | None (spec Constraints). The phase end runs `scripts/test.sh`, `ui` and `all`. | A device-only defect surfaces at phase end. |
| P15 | Error kind of the tag refusals? | `EgressError::CapabilityDenied` with the spec's Copy detail (`<origin>: provider <tag> …`), audited through `audit_refusal`. No new kind. | Tag refusals are told from `model:` denials only by their text. |
| P16 | Task order for the tag? | Senders first (Task 1: runtime, Fetch models, the test provider), then Rust's check (Task 2), so every task leaves the suite green: an unstripped tag before Task 2 is an extra header the mocks ignore. | None known. |
| P17 | How does the claim survive redirects? | `PreparedRequest` gains `provider_tag: Option<String>`, set when the dry run removes the tag header on the first hop and kept on every later hop of the request; each hop is checked against it. | A struct field to remove if the claim moves elsewhere. |
| P18 | Rows without a chat model in tests? | `tests/common` gains `chat_rows()` (rows with a chat API) and `key_only_rows()`; `row_models` returns chat models first. Every loop or pick that runs a chat turn on a row uses `chat_rows()` (found with `grep -rn "builtin_rows()\|row_models(" core/pidroid-core/tests`). The Dart `journeyRows` and `sharedOriginRows` skip rows the model picker lists nothing for. | A missed loop fails loudly on `typesafe`, which is easy to fix. |
| P19 | A row API with no preset? | A table test (`every_row_api_has_preset`) fails; `auth_slots` stays a `filter_map` with a doc comment pointing at the test. | None known. |
| P20 | Journey count? | J46 adds one to whatever the approved cleanup leaves: **52** if exactly J40 and J41 leave the `ui` suite (53 − 2 + 1). Task 11 reads the count from the suite, not from this plan. | A miscount in the record only. |

---

## Global Constraints

### Carried (still binding)

- **The Global Constraints of plans 1a–2h apply unchanged:**
  - exact pins;
  - build Rust from `core/`;
  - the runcloud CLI on API 36 for the emulator, never the MCP upload tools (`CLAUDE.md`);
  - an frb API without data enums or `u64` (2i adds no frb API);
  - frb and Pigeon output are committed (2i changes neither).
- **Commits name every touched file by explicit path,** never `git add -A`. Other agents work on this branch: never stage a file a task does not list. Every commit message ends with exactly:

  ```
  Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
  Claude-Session: https://claude.ai/code/session_01UCJ3BEvm8CKanFQsWqijrP
  ```
- **Testing cadence** (`CLAUDE.md`, owner 2026-12-04): each task runs only the tests named in its steps. The full `scripts/test.sh` and the emulator suites run only in Task 11.
- **Environment:**
  - Rust: `export CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0`.
  - Before any Flutter, Gradle, `scripts/test.sh` or emulator run: `export PATH=$HOME/.cache/pidroid-flutter/3.50.1/flutter/bin:$PATH ANDROID_HOME=/opt/android-sdk ANDROID_NDK_HOME=/opt/android-sdk/ndk/30.0.16248370`.
  - Disk is about 5 GB free: no second Android build tree and no `--release` Android build.
- **Test-hook tests** run as `cd core && cargo nextest run -p pidroid-core --features test-hooks --test <name>`. 2i adds no test file.
- **No provider is named in a test** (2g Decision 12). Rows come from the table's data: Rust `common::shared_rows()`, `chat_rows()`, `key_only_rows()` and Dart `sharedOriginRows()`.
- **Journeys:** happy paths only (R3). 2i does not edit J40 or J41.
- **Review order** (2f ruling 2): the final whole-branch review and its fix wave run after Task 10 and before Task 11.

### From the spec (verbatim values)

- **Rust is the only security boundary.** Egress decides reach, the key, the route and the `model:` check. JS only registers providers so that pi-ai can call them, and names the provider of a keyless request, which Rust verifies.
- **A key destination taken from runtime or model data** (anti-goal). The runtime's provider tag only chooses among the routes the user configured for the request's origin; it never adds a destination, and a key still goes only on its own provider's route.
- **A provider chosen by address** (anti-goal). Neither a keyed nor a keyless model request is attributed by matching its URL against routes.
- **Workarounds around pi-ai's list** (anti-goal): no hand-picked subset, no renamed or re-pointed rows, no wrapping of a shipped factory. A row ships as pi-ai's factory builds it, or it is skipped with a reason.
- **Migration code** (anti-goal). **No stored format changes:** `keys/secrets.sealed` stays at format 3, `config/providers.json` at version 1, `policy.db` at version 7, `config/mcp.json` at version 1.
- **Dependencies:** none new (Rust, Dart, npm or Android).
- **Address-only keys stay** where the decision is about the address: `net:` grants and cards, SSRF, the budget (A4), MCP servers, `key_note_names` (A14), `auth_origins()` (A17), `origin_host` (A16).

### Values

| What | Value |
|---|---|
| Tag header | `x-pidroid-provider` (matched in any case); value: the pi-ai provider id (`custom-<name>` for custom providers) |
| `MAX_AUTH_SLOTS` | 3 (was 2) |
| New presets (all `authorization`, `Bearer `) | `typesafe-system-one`, `openai-decisions`, `openrouter-images`, `openrouter-chat-images` |
| `SUPPORTED_APIS` | the five chat APIs plus the four above |
| Generator output from pi-ai 1.8.0 | 43 factories, **35 shipped**, **8 skipped** |
| New rows | `opencode` (OpenCode Zen), `opencode-go` (OpenCode Go), `qwen-token-plan-individual`, `qwen-token-plan-individual-cn`, `typesafe` (TypeSafe, key-only) |
| Rows whose `apis` gain non-chat APIs | `baseten`, `openai`, `openrouter`, `vercel-ai-gateway` (only Vercel's binding changes: `x-api-key` plus `authorization: Bearer `) |
| Skipped rows and reasons (P1) | `amazon-bedrock`, `azure`, `cloudflare-ai-gateway`, `cloudflare-workers-ai`, `google-vertex`: `account settings in a later phase`; `github-copilot`, `openai-codex`, `radius`: `sign-in flow in Phase 2j` |
| Route of a claimed provider `P` | the first of `P`'s routes, in `Registry::routes()` order, that `matches(method, url)` |
| Journey count | the cleanup's count plus J46 (P20) |

### Copy (exact)

| Where | Text |
|---|---|
| Custom save on an MCP server's origin (unchanged) | `MCP server <name> already uses this server; use it, or change the URL` |
| MCP save on a provider's origin (unchanged) | `<provider name> already uses this server; use it, or change the URL` |
| Custom save, local network on a built-in origin (new) | `On my local network can't be used with <row name>'s server` |
| Removed | `<provider name> already uses this server; …` for a custom save on a provider's origin |
| Egress refusal, two keys (internal, audited) | `PlaceholderMisuse: … carries the keys of two providers` |
| Egress refusals, tag (internal, audited, `CapabilityDenied: <origin>: …`) | `a model request names no provider`; `names two providers`; `provider <tag> is not configured`; `provider <tag> has no route for this request`; `provider <tag> does not match the key of <key provider>` |

## Review Focus

The inputs most likely to bite a user that the spec's test list does not pin, most likely first. Each has a test in its owning task.

1. **A custom provider pointed at a built-in row's exact URL, both keyed.** The built-in's hops must go as the built-in, with the built-in's key, and the custom's hops with the custom's key and tag. *Task 9: `custom_on_builtin_origin_keeps_keys_apart`.*
2. **A tag in another case or repeated.** `X-PiDroid-Provider` is read and stripped; two tag headers, or `a, b` in one, are refused. *Task 2: `tag_case_and_repeats`.*
3. **Origin spellings in the Q4 check.** `HTTPS://Host:443/v1` and a trailing slash must normalize to the built-in's origin and be refused with local network on; a different port must not. *Task 5: `local_network_refusal_sees_normalized_origin`.*
4. **Editing an existing custom provider.** Turning local network on for an entry on a built-in origin is refused with Q4's text; editing an entry that shares its URL with another custom provider saves. *Task 5: `edit_rules_shared_origin`.*
5. **Removing the key of one of two rows on one origin while the other is in use.** The other row keeps its route and key; the removed row's request is refused before it is sent. *Task 9: `removing_one_shared_row_key_leaves_other`.*
6. **An MCP server added on an origin two built-in rows share.** The refusal names the first row in table order, stably. *Task 9: `mcp_on_shared_origin_names_first_row`.*
7. **A key-only row keyed while no default model is set.** The picker still lists nothing from it and the app still says `No default model yet…`. *Task 9: `key_only_row_never_chats`.*

---

## File structure

| Path | Change | Task |
|---|---|---|
| `runtime-js/src/{providers.ts,harness-adapter.ts}`, `runtime-js/test/providers.test.mjs`, `core/pidroid-core/src/providers/fetch.rs`, `core/pidroid-core/tests/providers_fetch.rs` | the tag's senders | 1 |
| `core/pidroid-core/src/egress/{mod.rs,secrets.rs}`, `core/pidroid-core/tests/{egress_routes.rs,signin_refresh.rs}` | the claim: two-keys rule, tag check and strip | 2 |
| `core/pidroid-core/src/egress/{routes.rs,mod.rs}`, `core/pidroid-core/tests/egress_routes.rs` | route choice by the claim | 3 |
| `core/pidroid-core/src/egress/secrets.rs`, `src/secrets/{mod.rs,file.rs,presets.rs}`, `src/providers/builtin.rs`, `core/pidroid-core/tests/{secrets.rs,adversarial_secrets.rs,providers_table.rs}` | three slots, four presets | 4 |
| `core/pidroid-core/src/providers/{custom.rs,registry.rs,mod.rs}`, `src/ui/providers.rs`, `src/app.rs`, `core/pidroid-core/tests/{providers_config.rs,providers_table.rs,mcp_config.rs}` | save and load rules | 5 |
| `runtime-js/scripts/{gen-builtins.mjs,builtin-overrides.json}`, generated `runtime-js/src/providers.generated.ts`, `runtime-js/test/fixtures/providers/{builtin-table.json,builtin-models.json,builtin-skipped.json}`, `core/pidroid-core/src/providers/builtin_table.rs`, `runtime-js/test/{gen-builtins.test.mjs,providers.test.mjs}`, `core/pidroid-core/tests/{providers_table.rs,common/mod.rs}` and each test file the P18 grep finds | generator and table, test helpers | 6 |
| `core/test-support/src/mock_provider/api.rs`, `core/pidroid-core/tests/{provider_spike.rs,codemode.rs}` | spikes: new rows, non-chat APIs | 7 |
| `core/pidroid-core/tests/egress_routes.rs` | shared built-in origin in egress | 8 |
| `core/pidroid-core/tests/{common/mod.rs,providers_runtime.rs,providers_config.rs,codemode.rs}` | shared origins and the key-only row through the app | 9 |
| `ui/integration_test/app_test.dart` (J46), `docs/testing/user-journeys.md` | J46 | 10 |
| `docs/testing/user-journeys.md`, this plan, `docs/superpowers/plans/2026-12-07-pidroid-v2-phase2i-provider-keys-rulings.md` (new), `docs/superpowers/specs/2026-11-24-pidroid-v2-architecture-design.md` | phase end | 11 |

---

### Task 1: The tag's senders (R1, A18–A20, Q15)

**Files:**
- Modify: `runtime-js/src/providers.ts` (`customModel` L38–51, its doc comment), `runtime-js/src/harness-adapter.ts` (`debugTarget` L1492–1501, `debugProviderPost` L1503–1513), `runtime-js/test/providers.test.mjs`, `core/pidroid-core/src/providers/fetch.rs` (`fetch_models` L83–105, the module doc), `core/pidroid-core/tests/providers_fetch.rs`.

**Interfaces:**
- **Produces:**
  - `export const PROVIDER_TAG = "x-pidroid-provider"` in `providers.ts`.
  - `customModel(providerId, baseUrl, m)` returns the same model plus `headers: { [PROVIDER_TAG]: providerId }`. The doc comment says it differs from upstream's `modelFromJson` defaults in this one field, citing README L1456.
  - `debugTarget()` also returns `tag: ref.provider`; `debugProviderPost` sends `{ [PROVIDER_TAG]: t.tag }` with its other headers.
  - `pub const PROVIDER_TAG: &str = "x-pidroid-provider"` in `egress` (re-exported for `fetch.rs` and Task 2); `fetch_models` sends `(PROVIDER_TAG, p.id())` on every hop, with the placeholder slot when there is one.

- [ ] **Step 1: Write the failing tests.**
  - `providers.test.mjs`:
    - `custom_model_defaults_match_upstream`: unchanged field by field, except `headers` equals `{ "x-pidroid-provider": "<id>" }`.
    - `custom_model_carries_tag`: for a keyed and a keyless `customProvider`, registered in a `ProviderSet`, `await set.models.getAuth(model)` gives `auth.headers` holding `x-pidroid-provider: <id>`; the keyless one also keeps `Authorization: null` (README L392–400).
  - `providers_fetch.rs`, `fetch_sends_tag`: a keyless and a keyed custom provider on one `ScriptedServer`; each fetch's request carries `x-pidroid-provider: custom-<name>` (the egress of this task does not strip it yet).
- [ ] **Step 2: Run them and confirm they fail.** `cd runtime-js && node --test test/providers.test.mjs`; `cd core && cargo nextest run -p pidroid-core --features test-hooks --test providers_fetch`. Expected: FAIL.
- [ ] **Step 3: Implement** the constants, `customModel`'s headers, the test provider's tag and `fetch_models`'s header.
- [ ] **Step 4: Run the tests.** The same commands plus `cd runtime-js && npm run build && node --test test/bundle.test.mjs`, and `cd core && cargo nextest run -p pidroid-core --features test-hooks --test providers_runtime --test codemode`. Expected: PASS (an unstripped tag is an extra header the mocks ignore, P16).
- [ ] **Step 5: Commit.** `git add runtime-js/src/providers.ts runtime-js/src/harness-adapter.ts runtime-js/test/providers.test.mjs core/pidroid-core/src/providers/fetch.rs core/pidroid-core/src/egress/mod.rs core/pidroid-core/tests/providers_fetch.rs && git commit -m "feat(providers): custom models and fetch-models name their provider in a tag"` (footer).

---

### Task 2: The claim: one provider's keys, a checked tag (A1, A2, Q3, Q16, R1)

**Files:**
- Modify: `core/pidroid-core/src/egress/secrets.rs` (`PreparedRequest` L192–198 gains `provider_tag`; new `hop_claim`; unit tests in `mod tests` L366+), `src/egress/mod.rs` (`check_placeholders` L1030–1058 strips the tag and returns the claim; the call at L976 keeps it for Task 3), `core/pidroid-core/tests/egress_routes.rs`, `core/pidroid-core/tests/signin_refresh.rs`.

**Interfaces:**
- **Consumes:** `PreparedRequest`, `PreparedHeader { secret_origins, provider_key, … }`, `misuse`, Task 1's `PROVIDER_TAG`.
- **Produces:**
  - `PreparedRequest.provider_tag: Option<String>` (P17): set from the tag header when the first hop's dry run removes it; a later hop keeps it. A request built with the tag header on a later hop (a redirect cannot add headers; a new request is a first hop) is read the same way.
  - `pub(super) struct Claim { pub key: Option<String>, pub tag: Option<String> }` and `pub(super) fn hop_claim(req: &mut PreparedRequest) -> Result<Claim, EgressError>` in `egress/secrets.rs`. It removes every header named `x-pidroid-provider` (any case) into `provider_tag`, then:
    - two tag headers, an empty value, or a value with `,` or whitespace → `CapabilityDenied("<origin>: names two providers")`;
    - over every header whose `provider_key` is `Some`: all one provider `K` → `key: Some(K)`; two providers → `PlaceholderMisuse` with `place` `header:<name of the first header naming a second provider>` and detail `pidroid-secret:provider-<that provider> carries the keys of two providers`;
    - `key: Some(K)` and `tag: Some(T)`, `T ≠ K` → `CapabilityDenied("<origin>: provider <T> does not match the key of <K>")`.
    It reads no value.
  - `Egress::check_placeholders(&self, req, bindings, on_route) -> Result<Claim, EgressError>`: runs `hop_claim` on `req` itself (so the strip is real), then the dry run as today. Refusals are audited through `audit_refusal`.

- [ ] **Step 1: Write the failing tests.**
  - `egress/secrets.rs` `mod tests`:
    - `hop_claim_keys`: no keyed header gives `key: None`; two headers both `provider_key: Some("p")` give `Some("p")`; one fresh `Some("p")` and one kept `Some("q")` give `PlaceholderMisuse` holding `carries the keys of two providers` and `pidroid-secret:provider-q`, and no header value.
    - `hop_claim_tag`: `X-PiDroid-Provider: custom-a` gives `tag: Some("custom-a")` and the header is gone from `req.headers`; a second hop with `provider_tag` already set and no header keeps it; two headers, `""` and `"a, b"` are refused `names two providers`; key `p` with tag `p` passes; key `p` with tag `q` is refused `provider q does not match the key of p`.
  - `egress_routes.rs`:
    - `two_providers_keys_refused`: routes `custom-p` (`/p/`) and `custom-q` (`/q/`) on `CUSTOM_ORIGIN`, `p`'s key in `authorization: Bearer`, `q`'s in `x-api-key`; a `POST /p/a` carrying both placeholders gives `refused(.., "PlaceholderMisuse")` holding `carries the keys of two providers`; `server.requests()` is empty; each placeholder alone, with its own tag, on its own prefix passes (200).
    - `tag_case_and_repeats` (Review Focus 2): a keyless `custom-p` request with `X-PiDroid-Provider: custom-p` passes and the server's request has no `x-pidroid-provider` header in any case; with two tag headers it is refused and the server saw nothing.
  - `signin_refresh.rs`:
    - `two_keys_refused_before_refresh`: after `env()`, `sign_in(&e)` and `expire_in(&e, 60_000)` (under the refresh margin), a `fetch` carrying the OpenAI placeholder and a second provider's key placeholder (a keyed custom provider saved on the mock's origin) is refused `PlaceholderMisuse`, and the mock's `oauth_refreshes()` is unchanged.
    - `conflicting_tag_refused_before_refresh`: the same set-up, the OpenAI placeholder with tag `custom-x` is refused `does not match the key of`, and `oauth_refreshes()` is unchanged.
- [ ] **Step 2: Run them and confirm they fail.** `cd core && cargo nextest run -p pidroid-core --lib egress::secrets` and `cargo nextest run -p pidroid-core --features test-hooks --test egress_routes --test signin_refresh`. Expected: FAIL.
- [ ] **Step 3: Implement** `provider_tag`, `Claim`, `hop_claim` and the `check_placeholders` return. The caller binds the result as `claim` and passes nothing on yet (Task 3 does). Every `PreparedRequest { .. }` literal gains `provider_tag: None` (`grep -rn "PreparedRequest {" core/pidroid-core/src core/pidroid-core/tests`).
- [ ] **Step 4: Run the tests.** The same commands plus `--test adversarial_secrets --test egress --test providers_fetch --test providers_runtime`. Expected: PASS.
- [ ] **Step 5: Commit.** `git add core/pidroid-core/src/egress/secrets.rs core/pidroid-core/src/egress/mod.rs core/pidroid-core/tests/egress_routes.rs core/pidroid-core/tests/signin_refresh.rs` plus each file Step 3's grep touched, `&& git commit -m "feat(egress): a request names one provider, by its key or a checked tag, which never leaves"` (footer).

---

### Task 3: Route choice by the claim (A1, Q1, Q2, Q16, P8)

**Files:**
- Modify: `core/pidroid-core/src/egress/routes.rs` (new `choose_route`, unit tests), `src/egress/mod.rs` (`authorize_hop` L1126–1190 and `authorize_origin` L1199–1246 take the claim; the route at L1231–1234 comes from `choose_route`), `core/pidroid-core/tests/egress_routes.rs`.

**Interfaces:**
- **Consumes:** Task 2's `Claim`.
- **Produces:**
  - `pub fn choose_route<'a>(routes: &'a [ModelRoute], method: &str, url: &Url, provider: &str) -> Option<&'a ModelRoute>` in `egress/routes.rs`: the first of `provider`'s routes that `matches`, else `None`. It never returns another provider's route.
  - `authorize_hop(.., claim: &Claim, ..)` and `authorize_origin(.., claim: &Claim, ..)`, for an unpinned hop:
    - `P = claim.key.or(claim.tag)`;
    - `P` is `Some` and `choose_route` finds a route → `model:P`, `HopOrigin.4 = route.local_network`;
    - `P` is `Some`, no route: `P` has no route in `routes` at all → `CapabilityDenied("<origin>: provider <P> is not configured")`; else `… provider <P> has no route for this request`;
    - `P` is `None` and some route `matches` → `CapabilityDenied("<origin>: a model request names no provider")`;
    - `P` is `None` and no route matches → the `net:` rule, as today.
  - For a pinned hop, a `Some` tag is refused `has no route for this request`; otherwise unchanged. `metered` (L1137) is unchanged (A4).

- [ ] **Step 1: Write the failing tests.**
  - `routes.rs` `mod tests`, `choose_route_by_provider`: routes `a` (`/v1/`), `b` (`/v1/team/`), `c` (`/v1/team/`, `Some(["POST"])`) on one origin, and `a2` (`a` on a second origin): `a` on `POST /v1/team/x` → `a`; `c` on `GET /v1/team/x` → `None`; `a` on the second origin → `a2`; `zz` → `None`.
  - `egress_routes.rs` (P3: `Setup.providers` allows `model:` for one provider only):
    - `keyless_hop_checked_as_its_tag`: keyless routes `custom-a` (`/v1/`) and `custom-b` (`/v1/team/`); `GET /v1/team/x` tagged `custom-a` passes with `providers: [custom-a]` and is refused `CapabilityDenied` with `providers: [custom-b]`; tagged `custom-b`, the reverse.
    - `keyless_untagged_refused`: the same routes; an untagged `GET /v1/x` is refused `a model request names no provider`, and the server saw nothing; an untagged `GET` to an origin no route has goes by `net:` as before.
    - `tag_refusals`: tag `custom-zz` → `is not configured`; tag `custom-a` on `/other` (outside its prefix) → `has no route for this request`; tag `custom-a` on a non-route origin → `has no route for this request`.
    - `keyed_hop_checked_as_its_provider`: `custom-a` (`/v1/`, keyed) and `custom-b` (`/v1/team/`, keyless); `a`'s key on `POST /v1/team/x` with no tag passes with `providers: [custom-a]` and carries `Bearer test-key`; with `providers: [custom-b]` it is refused `CapabilityDenied`.
    - `keyed_hop_never_takes_local_flag` (spec Review focus 1): as `local_network_route_only`, origin `http://llm.lan:<port>` resolved to loopback; route `p` (no prefix, keyed, `local_network: false`) and route `q` (`/v1/`, keyless, `local_network: true`); `p`'s key on `GET /v1/models` is refused `SsrfBlocked`; the same request keyless with tag `q` passes (200).
    - `redirect_off_route_refused`: `custom-p` (`/p/`, keyed) and `custom-q` (`/q/`, keyless); `POST /p/a`, tagged `custom-p`, answers 307 to `/q/b`; the second hop is refused `provider custom-p has no route for this request`, and the server saw one request, with `Bearer test-key`.
- [ ] **Step 2: Run them and confirm they fail.** `cd core && cargo nextest run -p pidroid-core --lib egress::routes` and `cargo nextest run -p pidroid-core --features test-hooks --test egress_routes`. Expected: FAIL.
- [ ] **Step 3: Implement** `choose_route` and thread the claim from `check_placeholders` through `authorize_hop` to `authorize_origin`. Update the doc comments of `authorize_origin` and `ModelRoute` (several routes may share an origin; a hop names its provider).
- [ ] **Step 4: Run the tests.** The same commands plus `--test egress --test mcp_egress --test web_fetch --test media --test providers_runtime --test providers_fetch --test codemode --test signin_app`. Expected: PASS. A test that fetched a route URL keyless and untagged (a `web_fetch` or media test on a provider's origin) now gets the Q16 refusal: change its URL to a non-route origin if the test is not about routes; if it is, stop and report (it is a Q16 case the controller rules on).
- [ ] **Step 5: Commit.** `git add core/pidroid-core/src/egress/routes.rs core/pidroid-core/src/egress/mod.rs core/pidroid-core/tests/egress_routes.rs` plus any test file Step 4 changed, `&& git commit -m "feat(egress): a hop takes the route of the provider it names, never one chosen by address"` (footer).

---

### Task 4: Three header slots and four presets (A15, A22, Q13, Q18)

**Files:**
- Modify: `core/pidroid-core/src/egress/secrets.rs` (L31 `MAX_AUTH_SLOTS`, the doc at L49), `src/secrets/mod.rs` (L541–546 message unchanged in form), `src/secrets/file.rs` (doc L24 "one or two" → "one to three"), `src/secrets/presets.rs` (`ApiPreset` L6–30, `slot` L33–46), `src/providers/builtin.rs` (`auth_slots` doc L129, P19), `core/pidroid-core/tests/{secrets.rs,adversarial_secrets.rs,providers_table.rs}`.

**Interfaces:**
- **Produces:**
  - `pub const MAX_AUTH_SLOTS: usize = 3`. The one-header rule (`check_and_substitute`, "a placeholder goes in one header of a request") is unchanged.
  - `ApiPreset::{TypesafeSystemOne, OpenAiDecisions, OpenRouterImages, OpenRouterChatImages}`, each `from_api` by its pi-ai name, each `slot()` `("authorization", "Bearer ")` (pi-ai `dist/api/json-request.js` L48).

- [ ] **Step 1: Write the failing tests.**
  - `secrets.rs`, `three_slots_stored_four_refused`: a binding with slots `x-api-key ""`, `authorization "Bearer "`, `x-goog-api-key ""` stores and lists; one with a fourth slot is refused with `needs 1-3 header slots, not 4`.
  - `adversarial_secrets.rs`, `placeholder_in_one_of_three_slots` (spec Review focus 6), on that three-slot binding:
    - the placeholder alone in each slot is substituted, `authorization` with its `Bearer ` prefix;
    - header names in another case (`X-Goog-Api-Key`) are matched;
    - in two of the three slots → `PlaceholderMisuse` holding `is sent in one header of a request`;
    - `Bearer <placeholder>` in `x-goog-api-key` (a stray prefix) → `PlaceholderMisuse` holding `is only allowed as the whole value of its bound header`.
  - `providers_table.rs`:
    - `slots_follow_presets`: the bound becomes `(1..=MAX_AUTH_SLOTS).contains(&want.len())`.
    - `non_chat_presets_bearer`: each of the four names maps to a preset whose slot is `authorization` / `Bearer `.
- [ ] **Step 2: Run them and confirm they fail.** `cd core && cargo nextest run -p pidroid-core --features test-hooks --test secrets --test adversarial_secrets --test providers_table`. Expected: FAIL.
- [ ] **Step 3: Implement** the constant, the presets and the doc comments.
- [ ] **Step 4: Run the tests.** The same command plus `--test egress`. Expected: PASS.
- [ ] **Step 5: Commit.** `git add core/pidroid-core/src/egress/secrets.rs core/pidroid-core/src/secrets/mod.rs core/pidroid-core/src/secrets/file.rs core/pidroid-core/src/secrets/presets.rs core/pidroid-core/src/providers/builtin.rs core/pidroid-core/tests/secrets.rs core/pidroid-core/tests/adversarial_secrets.rs core/pidroid-core/tests/providers_table.rs && git commit -m "feat(secrets): three header slots; presets for classifier and image APIs"` (footer).

---

### Task 5: Save and load rules, `provider_origins` (A5–A8, A13, Q4–Q6)

**Files:**
- Modify:
  - `core/pidroid-core/src/providers/custom.rs`: `parse` L395, `check` L408–451 (the provider-to-provider refusal goes; the Q4 rule comes), `taken_text` L461–465 (doc: MCP only), new `local_network_text`, `prepare` L287–293.
  - `src/providers/mod.rs`: new `builtin_owners`; the C3 sentences in the doc of `row_origins`/`builtin_origins` L43–65 go (A9).
  - `src/providers/registry.rs`: `taken_origins` L222–239 → `provider_origins`.
  - `src/ui/providers.rs` L285–300 (`save_custom`), `src/app.rs` L1801–1806 (MCP save).
  - `core/pidroid-core/tests/providers_config.rs` (`save_errors` L336–340, `collisions` L485–520, L1179), `tests/providers_table.rs` (`taken_origins_shipped` L326–335), `tests/mcp_config.rs` (unchanged; run).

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
    - `local_network_refusal_sees_normalized_origin` (Review Focus 3): with `keyed_row()`'s origin `https://<host>`, local network on, `HTTPS://<HOST>:443/v1/` and `https://<host>/` are refused with Q4's text; `https://<host>:8443/v1` saves.
    - `edit_rules_shared_origin` (Review Focus 4): `f` saved on `<row origin>/v1` with local network off; re-saving `f` with local network on is refused with Q4's text; `g` and `h` on one URL, then an edit of `g`'s models, saves.
    - L1179: `reg.provider_origins()` filtered to `https://x.example` equals `[("https://x.example", "x")]`.
  - `providers_table.rs`: `taken_origins_shipped` becomes `provider_origins_one_per_row`: `Registry::new(vec![], vec![]).provider_origins()` holds exactly one `(o, b.name)` for each row `b` and each `o` in `row_origins(b)`, and its distinct origins equal `builtin_origins()`.
- [ ] **Step 2: Run them and confirm they fail.** `cd core && cargo nextest run -p pidroid-core --features test-hooks --test providers_config --test providers_table`. Expected: FAIL.
- [ ] **Step 3: Implement** the functions above and update every caller (`grep -rn "taken_origins\|\.prepare(" core/pidroid-core/src core/pidroid-core/tests`).
- [ ] **Step 4: Run the tests.** The same command plus `--test mcp_config --test export --test providers_runtime`. Expected: PASS.
- [ ] **Step 5: Commit.** `git add core/pidroid-core/src/providers/custom.rs core/pidroid-core/src/providers/mod.rs core/pidroid-core/src/providers/registry.rs core/pidroid-core/src/ui/providers.rs core/pidroid-core/src/app.rs core/pidroid-core/tests/providers_config.rs core/pidroid-core/tests/providers_table.rs && git commit -m "feat(providers): providers may share an origin; MCP stays apart; no local network on a built-in's server"` (footer).

---

### Task 6: The generator, the 35-row table, the skip reasons and the test helpers (A10–A12, A21, P1, P18)

**Files:**
- Modify: `runtime-js/scripts/gen-builtins.mjs` (header L6–22, `SUPPORTED_APIS` L47–53, `REASONS` L56–64, `isReason` L67–73, `judge` L128–155, `modelsPerApi` L193–200, the ownership check L294–298), `runtime-js/scripts/builtin-overrides.json`, `runtime-js/test/gen-builtins.test.mjs` (`rules_table` L47–102, `skips_have_reasons` L104–135, `github_copilot_skipped` L169–173), `runtime-js/test/providers.test.mjs` (`builtin_parity` L58–72), `core/pidroid-core/tests/providers_table.rs` (`origins_have_one_owner` L46–72), `core/pidroid-core/tests/common/mod.rs` (`RowModel`, `row_models`, new `chat_rows`, `key_only_rows`), and every test file the P18 grep finds.
- Regenerated (`npm run gen:builtins`): `runtime-js/src/providers.generated.ts`, `runtime-js/test/fixtures/providers/{builtin-table.json,builtin-models.json,builtin-skipped.json}`, `core/pidroid-core/src/providers/builtin_table.rs`.

**Interfaces:**
- **Consumes:** Task 4's `MAX_AUTH_SLOTS = 3` and presets (OpenCode's binding has three slots; Vercel's two).
- **Produces:**
  - `SUPPORTED_APIS`: the Values table's nine.
  - `REASONS`: `none` (`no models`), `api(a)`, `account` = `account settings in a later phase`, `signin` = `sign-in flow in Phase 2j`, `origins`, `https`, `auth`. `shared` is removed; `isReason("origin already owned by x")` is `false`.
  - `judge`: `const models = provider.getAllModels?.() ?? provider.getModels()`; every model's `api` checked; `origins = [...(provider.baseUrl ? [provider.baseUrl] : []), ...models.map(m => m.baseUrl)].map(originOf)`; `apis` from every model, sorted; the rest unchanged.
  - `modelsPerApi`: one model per API of every type, `{ api, type, id, baseUrl, images }` (`type` from pi-ai's `getModelType`, `chat` when absent), chat entries first, then classifier, then image, each group in catalog order.
  - `generate`: no row is skipped because of another row.
  - `builtin-overrides.json` skips (P1): `github-copilot`, `openai-codex`, `radius` → `sign-in flow in Phase 2j`; `amazon-bedrock`, `azure`, `cloudflare-workers-ai`, `google-vertex` → `account settings in a later phase`.
  - `builtin_table.rs`: 35 rows.
  - Rust `tests/common`: `RowModel.kind: String`; `row_models(id)` in fixture order (chat first); `pub fn chat_rows() -> Vec<Row>` (rows with at least one `chat` model); `pub fn key_only_rows() -> Vec<Row>` (rows with none).

- [ ] **Step 1: Write the failing tests.**
  - `gen-builtins.test.mjs`:
    - `rules_table`: "no base URL of its own" with one-origin models now ships with that origin; "no base URL, models on two origins" → `several origins` (spec Review focus 5); a provider whose chat models are supported but whose classifier's API is not → `api <that api> not supported`; a classifier-only provider on a supported API ships; a provider with no models → `no models`; the account-placeholder case → `account settings in a later phase`.
    - `skips_have_reasons`: the shared-origins assertions (L114–121) go; it asserts `SKIPPED` equals exactly the eight `{id, reason}` pairs of the Values table, in id order, and that no reason matches `/origin already owned/`.
    - `new_rows_ship`: the five new rows are in `TABLE`; `opencode`'s `apis` are `anthropic-messages`, `google-generative-ai`, `openai-completions`, `openai-responses`, `typesafe-system-one` and its `origin` is `https://opencode.ai`; `typesafe`'s `apis` are `["typesafe-system-one"]`, its `origin` `https://api.typesafe.ai`, its `env` `TYPESAFE_API_KEY`; `TABLE.length === 35`.
    - `non_chat_apis_listed`: each row's `apis` equals the sorted set of its factory's `getAllModels()` APIs; `MODELS` lists one entry per API with its `type`, chat first.
    - `github_copilot_skipped`: the reason is `sign-in flow in Phase 2j`.
    - `isReason`: accepts `REASONS.signin` and `REASONS.account`, refuses `origin already owned by qwen-token-plan`.
  - `providers.test.mjs` `builtin_parity`: the factory origin is compared only when `provider.baseUrl` is set; every model's origin, of every type, is still compared.
  - `providers_table.rs`:
    - `origins_have_one_owner` becomes `shared_origins_have_distinct_bindings` (A12): for each two rows whose `row_origins` intersect, `id`, `secret_name(id)` and the placeholder differ, and each row's `builtin_binding` names its own secret; at least one such pair exists.
    - `every_row_api_has_preset` (P19): every `api_key().apis` entry of every row has an `ApiPreset`.
    - `key_only_rows_exist`: `key_only_rows()` is not empty and each such row's `apis` has no chat API.
- [ ] **Step 2: Run them and confirm they fail.** `cd runtime-js && node --test test/gen-builtins.test.mjs test/providers.test.mjs`; `cd core && cargo nextest run -p pidroid-core --features test-hooks --test providers_table`. Expected: FAIL.
- [ ] **Step 3: Implement** the generator change, the overrides and the header comment (C3 removed; all model types judged; the phased reasons explained), then `cd runtime-js && npm run gen:builtins`.
- [ ] **Step 4: Apply P18.** `grep -rn "builtin_rows()\|row_models(" core/pidroid-core/tests` and, for each loop or pick that runs a chat turn on a row (`provider_spike.rs` L690, `providers_runtime.rs` L227 and the `row_models(..).remove(0)` picks), use `chat_rows()`; `spike_each_row` iterates `chat_rows()` and only the `chat` models (Task 7 covers the rest), keeping its one-model-per-API assertion over all models. In `ui/integration_test/app_test.dart` `journeyRows` (L1002–1020), skip rows the model picker lists nothing for. Nothing else in a journey changes.
- [ ] **Step 5: Run the tests.** The same commands, plus `node scripts/gen-builtins.mjs --check`, `npm run build && node --test test/bundle.test.mjs test/generated.test.mjs`, and `cd core && cargo nextest run -p pidroid-core --lib` and `--features test-hooks --test providers_config --test provider_neutral --test lazy_chunks --test providers_runtime --test models --test app --test signin_app --test signin_refresh --test provider_spike`. Expected: PASS. Record the `bundle.test.mjs` size line (`dist/agent: <n> bytes in <m> files`) from a build before Step 3 and from this one in the task report: a record, not a gate (C23, spec Risk 10).
- [ ] **Step 6: Commit.** `git add runtime-js/scripts/gen-builtins.mjs runtime-js/scripts/builtin-overrides.json runtime-js/src/providers.generated.ts runtime-js/test/fixtures/providers/builtin-table.json runtime-js/test/fixtures/providers/builtin-models.json runtime-js/test/fixtures/providers/builtin-skipped.json core/pidroid-core/src/providers/builtin_table.rs runtime-js/test/gen-builtins.test.mjs runtime-js/test/providers.test.mjs core/pidroid-core/tests/providers_table.rs core/pidroid-core/tests/common/mod.rs ui/integration_test/app_test.dart` plus each test file Step 4 changed, `&& git commit -m "feat(providers): ship pi-ai rows that share an address or have no chat model; judge every model; skip reasons name their phase"` (footer).

---

### Task 7: The spikes: new rows and non-chat APIs (Q18, P9, P11)

**Files:**
- Modify: `core/test-support/src/mock_provider/api.rs` (new `Api` variants, `api_of`, `#[cfg(test)] mod tests`), `core/pidroid-core/tests/codemode.rs` (new `classify_each_row`), `core/pidroid-core/tests/provider_spike.rs` only if a run shows a defect in the spike's own path or fixture handling (not in the row).

**Interfaces:**
- **Consumes:** Task 6's table and `builtin-models.json` (with `type`); `spike_each_row` (`provider_spike.rs` L713–778); `codemode.rs`'s scripted-server set-up for `models.classify` (L364–580).
- **Produces:**
  - `Api::{TypesafeSystemOne, OpenAiDecisions, OpenRouterImages, OpenRouterChatImages}` in `mock_provider/api.rs`: `api_of` gives them for `POST` paths ending `/systemone`, `/decisions`, `/images`, and for `/chat/completions` when the body has `"stream": false` and a `modalities` array (`api_of_body(method, path, body)`; the chat-only `api_of` keeps its signature). Each answers a minimal valid reply: System One `{ answers: {<id>: …}, usage }`, Decisions the `answers` shape of `openai-decisions.js` L60–120, images `{ data: [{ b64_json }] }`, chat images a `choices[0].message.images` entry; `auth` checks `authorization: Bearer <KEY>`.
  - `classify_each_row` in `codemode.rs`: for each row of the table and each non-chat entry of `row_models`, the row keyed with `TEST_KEY`, its origin rewritten to one mock; a codemode script calls `models.classify()` (classifier) or `models.generateImages()` (image) on that model; it resolves with `stopReason: "stop"`, the mock saw one request on the API's path with `authorization: Bearer test-key` and the key nowhere else, and no other origin was reached. Lines print as `classify <row>/<api> <model> pass`.

- [ ] **Step 1: Write the mock's tests.** `api_of_prefixed_paths`: `AnthropicMessages` for `/inference/anthropic/v1/messages` and `/inference/go/anthropic/v1/messages`; `OpenAiCompletions` for `/inference/openai/v1/chat/completions`; `OpenAiResponses` for `/inference/go/openai/v1/responses`; `GoogleGenerativeAi` for `/inference/google/v1beta/models/m:streamGenerateContent`. `api_of_non_chat`: the four new variants from their paths and bodies; a streaming `/chat/completions` body stays `OpenAiCompletions`.
- [ ] **Step 2: Run them and confirm the new one fails.** `cd core && cargo nextest run -p test-support api_of`. Expected: `api_of_prefixed_paths` PASS (no change), `api_of_non_chat` FAIL.
- [ ] **Step 3: Implement** the variants and replies; then write `classify_each_row`.
- [ ] **Step 4: Run the spikes.** `cd core && cargo nextest run -p test-support api_of`, `cargo nextest run -p pidroid-core --features test-hooks --test provider_spike spike_each_row --no-capture` and `--test codemode classify_each_row --no-capture`. Expected: PASS; `spike opencode/<api>` and `spike opencode-go/<api>` lines for the four chat APIs and one line each for the two Qwen Individual rows (the run count is the old count plus 10); `classify` lines for `baseten`, `openai`, `opencode`, `opencode-go`, `openrouter` (three APIs), `typesafe` and `vercel-ai-gateway`.
- [ ] **Step 5: If a row or API fails,** stop and report the failing line and its cause to the controller (P11). Do not skip the row, drop the API or change the runtime in this task.
- [ ] **Step 6: Commit.** `git add core/test-support/src/mock_provider/api.rs core/pidroid-core/tests/codemode.rs && git commit -m "test(providers): spike every row's classifier and image APIs through codemode"` (footer). Record the passing lines in the task report.

---

### Task 8: Two built-in rows on one origin in egress (spec Testing, Rust egress 1)

**Files:**
- Modify: `core/pidroid-core/tests/egress_routes.rs`.

**Interfaces:**
- **Consumes:** Task 3's route choice, Task 6's table, `builtin_route`, `builtin_binding` (`providers/mod.rs` L95–135).
- **Produces:** the test-local helper `fn shared_builtins() -> Option<(&'static BuiltinProvider, &'static BuiltinProvider)>`: the first two `BUILTINS` rows whose `api_key().origin` is equal, in table order (rows are data, 2g Decision 12).

- [ ] **Step 1: Write the tests** (the behaviour exists from Tasks 1–6; these pin it on real rows):
  - `shared_builtin_origin_keys_apart`: with both rows' `builtin_route`s and `builtin_binding`s (values `key-x`, `key-y`), the origin rewritten to one `ScriptedServer`, and `providers` listing both:
    - a request carrying row X's placeholder in X's first slot reaches the server with `key-x` in that slot and no `key-y` anywhere; the same for Y;
    - with `providers: [X]` only, Y's keyed request is refused `CapabilityDenied` and X's passes (the `model:` decision is the row's own, P3);
    - X's key with tag Y is refused `does not match the key of`;
    - one request carrying both placeholders → `PlaceholderMisuse`, and the server saw nothing for it.
- [ ] **Step 2: Run them.** `cd core && cargo nextest run -p pidroid-core --features test-hooks --test egress_routes`. Expected: PASS. A failure is a defect in Task 2 or 3: fix it there, by path.
- [ ] **Step 3: Commit.** `git add core/pidroid-core/tests/egress_routes.rs && git commit -m "test(egress): two built-in rows on one origin keep their keys and model decisions"` (footer).

---

### Task 9: Shared origins and the key-only row through the app (spec Testing; J47's checks; Review Focus 1, 5, 6, 7)

**Files:**
- Modify: `core/pidroid-core/tests/common/mod.rs` (new `shared_rows`), `core/pidroid-core/tests/providers_runtime.rs`, `core/pidroid-core/tests/providers_config.rs`, `core/pidroid-core/tests/codemode.rs`.

**Interfaces:**
- **Consumes:** `App::set_provider_key`, `App::save_custom_provider`, `App::remove_provider_credential`, `App::save_mcp_server`, `App::fetch_provider_models`, the helpers `row_server`, `rewrite`, `chat`, `pick`, `custom`, `keyed_requests` in `providers_runtime.rs`; Task 6's `chat_rows`, `key_only_rows`.
- **Produces:** `pub fn shared_rows() -> Option<(Row, Row)>` in `tests/common/mod.rs`: the first two `chat_rows()` with the same `origin`, in table order.

- [ ] **Step 1: Write the failing tests** (they fail until the helper exists, then pin Tasks 1–6 through `App`):
  - `providers_runtime.rs`:
    - `shared_origin_rows_keep_their_keys`: both `shared_rows()` rows keyed with `test-key` through `set_provider_key`, their origin rewritten to one mock; a conversation on each row's first model answers; each row's request carries the key only in that row's slot for its API, and every request of the two conversations is attributed by path to its own row's model base path.
    - `customs_share_base_url` (J47's checks, P6): `one` (keyless) and `two` (keyed, `test-key`), both `http://llm.test/v1` with local network on and one model each; one conversation each answers; `two`'s request carries `Bearer test-key`; `one`'s carries no `authorization` header; neither carries `x-pidroid-provider`; Fetch models on `one` lists the mock's models.
    - `custom_on_builtin_origin_keeps_keys_apart` (Review Focus 1): `keyed_row()` keyed with `test-key`; a custom provider `mine` on `<row origin>/<row model base path>` with key `custom-key`, local network off; a conversation on each: the row's requests carry `test-key` in the row's slot and never `custom-key`; `mine`'s carry `Bearer custom-key` and never `test-key`.
    - `removing_one_shared_row_key_leaves_other` (Review Focus 5): both `shared_rows()` keyed; `remove_provider_credential` on the first; a new turn on the second answers with its key; a turn on the first fails with the existing no-key reason, and the mock sees no request from it.
    - `key_only_row_never_chats` (Review Focus 7, R2): each `key_only_rows()` row keyed with no default model set: the picker's models hold none of the row's, and starting a conversation still gives `No default model yet. Choose a model for this conversation.`
  - `codemode.rs`, `key_only_row_classifier_available`: each `key_only_rows()` row keyed; a script's `models.getAvailableOfType("classifier", "<row id>")` lists the row's classifier from `row_models`; with the key removed it lists nothing.
  - `providers_config.rs`, `mcp_on_shared_origin_names_first_row` (Review Focus 6): `save_mcp_server` on `<shared_rows().0.origin>/mcp` is refused with `<first row name> already uses this server; use it, or change the URL`, twice, with the same name.
- [ ] **Step 2: Run them.** `cd core && cargo nextest run -p pidroid-core --features test-hooks --test providers_runtime --test providers_config --test codemode`. Expected: FAIL before `shared_rows` exists, then PASS. A behaviour failure is a defect in Tasks 1–6: fix it in the owning file, by path.
- [ ] **Step 3: Commit.** `git add core/pidroid-core/tests/common/mod.rs core/pidroid-core/tests/providers_runtime.rs core/pidroid-core/tests/providers_config.rs core/pidroid-core/tests/codemode.rs && git commit -m "test(providers): shared origins and key-only rows through the app"` (footer).

---

### Task 10: J46, two built-ins on one address (P5, P20)

**Files:**
- Modify: `ui/integration_test/app_test.dart`, `docs/testing/user-journeys.md`.

**Interfaces:**
- **Consumes:** the journey helpers `startApp`, `openSettings`, `openProvider`, `settledBack`, `snackbarGone`, `listedModels`, `openNewConversation`, `openModelPicker`, `pickModel`, `closeSheet`, `statsBadge`, `send`, `waitAnswer`, `removeBuiltinKey`; `UiProvider.originHost`, `UiProvider.hasKey`.
- **Produces:**
  - `Future<(UiProvider, UiProvider)> sharedOriginRows(Gateway g)` in `app_test.dart`: the first two built-in rows, in `g.providers()` order, with the same `originHost`, skipping rows the picker lists nothing for (P18); a `StateError('no two built-in rows share an address')` when there are none.
  - Journey **J46** `provider_shared_origin`, registered immediately before `sign_in_openrouter` (J42), whatever precedes it after the journey cleanup:
    - **Preconditions:** neither row has a key (else `StateError('J46 needs both rows keyless')`). Nothing else: it reads no state another journey leaves.
    - **Steps:** for each of the two rows: Settings → Providers → the row → `API key` `test-key` → `Save key`; back. Then, for each row: a new conversation, its first listed model (the search-and-pick of J37), send `hi`. Then each row → `Remove key` → `Remove`.
    - **Expected:** `Key saved.` twice; both rows' pages show `Sent only to <the same host>.`; each answer holds `auth ok` and its stats badge is that row's name; afterwards neither row has a key, and the default model is what it was before J46 (picks are per conversation).
  - `user-journeys.md`: a J46 entry (Preconditions: neither shared row keyed; Steps; Expected; Crosses: UI → frb `set_provider_key`, `remove_provider_credential` → core egress (the key names the provider) → JS → mock) and the journey count (P20).

- [ ] **Step 1: Write** `sharedOriginRows`, J46 and its `user-journeys.md` entry. If the journey cleanup has already changed `user-journeys.md` or `app_test.dart`, build on the file as it is now; do not touch J40 or J41.
- [ ] **Step 2: Check they build.** With the export: `cd ui/android && ./gradlew :app:buildRustDebug`; `cd ui && flutter analyze && flutter build apk --debug -t integration_test/app_test.dart --target-platform android-x64`; `grep -c "pidroidTest('provider_shared_origin'" ui/integration_test/app_test.dart` gives 1. J46 first runs on the emulator in Task 11.
- [ ] **Step 3: Commit.** `git add ui/integration_test/app_test.dart docs/testing/user-journeys.md && git commit -m "test(android): journey J46, two built-in providers on one address"` (footer).

*The final whole-branch review and its fix wave run here, before Task 11.*

---

### Task 11: The phase-end full run, the records and the architecture spec

**Files:**
- Create: `docs/superpowers/plans/2026-12-07-pidroid-v2-phase2i-provider-keys-rulings.md`.
- Modify: `docs/testing/user-journeys.md` ("Last runs"), this plan (Entry record), `docs/superpowers/specs/2026-11-24-pidroid-v2-architecture-design.md`.

- [ ] **Step 1: Check the journey cleanup landed.** `grep -c "pidroidTest('provider_custom_rules'" ui/integration_test/app_test.dart` gives 0. If it gives 1, stop and report (P4).
- [ ] **Step 2: Run the suites.** With the export and the Rust variables: `scripts/test.sh`, then `scripts/emulator-selftest.sh ui` and `scripts/emulator-selftest.sh all` (run.cloud API 36, the runcloud CLI per `CLAUDE.md`). Expected:
  - `scripts/test.sh` passes with the Flutter and Android steps run;
  - `ui` `failed=0` of the suite's count (P20), with J37–J39 and J46 (`provider_shared_origin`) among the passes;
  - `all` has every suite OK.

  A failure is fixed and the run repeated; a flake that passes unchanged on re-run is recorded as one.
- [ ] **Step 3: Record `bootMs`.** `scripts/emulator-selftest.sh perf`: the medians of 5 cold starts (bytecode, pre-installed, source), compared with 2h's milestone 756.3 / 394.0 / 949.3 ms. A record, not a gate (spec Risk 10).
- [ ] **Step 4: Edit the architecture spec** (the spec's "Architecture spec updates"):
  - §7.3 Secrets (L396): "one or two header slots" becomes "one to three header slots".
  - §7.3 Network egress: add "A model request names its provider: by the key it carries, or, keyless, by a provider tag that Rust checks against the configured routes and strips. Several providers may share an origin; a provider's key goes only on its own route, and a request carries at most one provider's key. A provider and an MCP server never share an origin."
- [ ] **Step 5: Record.** Write the counts, durations, date and commit in the "Last runs" paragraph of `user-journeys.md` and this plan's Entry record. The rulings file holds: the Decisions above (R1–R3, Q1–Q19, P1–P20) with any change made during the phase, the spec defects below, the bundle size from Task 6, the spike and classify lines from Task 7, the `bootMs` medians, and the spec's owner items 1–3.
- [ ] **Step 6: Commit.** `git add docs/testing/user-journeys.md docs/superpowers/plans/2026-12-07-pidroid-v2-phase2i-provider-keys.md docs/superpowers/plans/2026-12-07-pidroid-v2-phase2i-provider-keys-rulings.md docs/superpowers/specs/2026-11-24-pidroid-v2-architecture-design.md && git commit -m "test(android): phase 2i full run; architecture spec follows plan 2i"` (footer).

---

## Entry record

- Phase end (Task 11): *to be filled.*

---

## Known gaps after 2i

The spec's Known gaps, plus:

- **No audit row names the provider of an allowed hop** (P3). Attribution exists only as the `model:` decision.
- **A `providers.json` restored or written by hand may hold a local-network entry on a built-in origin** (P2). A keyed built-in hop still takes only its own route.
- **Key separation between rows on one origin is proven on the desktop only** (Tasks 8, 9); J46 proves on the device that both rows work.
- **Classifier and image calls are proven on the desktop only** (Tasks 7, 9). No journey runs a real row's classifier.

## Self-review

- **Spec coverage:**

  | Spec item | Task |
  |---|---|
  | The request names its provider: senders (A18–A20) | 1 |
  | The claim table: two keys, tag checks, strip, redirects | 2, 3 |
  | A1 route choice by the claim; Route choice 1–4 | 3 |
  | A2 key only on own route (stays) + the two-keys rule (Q3) | 2 |
  | A3, A4, A14, A16, A17 (stay) | none needed; Global Constraints |
  | A5–A8 save rules, `provider_origins`, MCP kept apart, Copy | 5 |
  | A9 doc comment | 5 |
  | A10, A11, A21 generator; reasons with phases; overrides; 35 rows; parity | 6 |
  | A12 `shared_origins_have_distinct_bindings` | 6 |
  | A13 `collisions` flipped (J40 not edited, R3) | 5 |
  | A15 three slots (Q13); A22 four presets (Q18) | 4 |
  | Models of every type; TypeSafe key-only row (Q17) | 6, 7, 9 |
  | Audit of skipped rows (8 skipped) | 6 |
  | Runtime: five factory imports, tag, bundle size recorded | 1, 6 |
  | Spike of the new rows and of every non-chat API | 7 |
  | Rust egress tests of the spec's Testing | 2, 3, 8, 9 |
  | Rust config tests, `providers.json` with a shared origin loads | 5 |
  | Runtime and generator tests (`npm test`) | 1, 6 |
  | Journeys: J46 (happy path, self-contained); J47 replaced by Rust tests | 10, 9 |
  | Data formats unchanged; Vercel's binding (Q19) | Global Constraints; 6 |
  | Architecture spec updates, full run | 11 |
  | Flutter: 35 rows, the new refusal shown | no code change (P12) |

- **Step scan:** each code step names the file, the signature and the spec's values; each test step names its assertions with the Copy texts. The only near-bodies are `judge`'s two expressions, which fix the A11 and A21 rules exactly.
- **Type consistency:**
  - Task 1 → 2: `PROVIDER_TAG` (TS and Rust).
  - Task 2 → 3: `Claim { key, tag }`, `hop_claim(&mut PreparedRequest) -> Result<Claim, EgressError>`, `PreparedRequest.provider_tag`; `check_placeholders` returns `Claim`.
  - Task 3: `choose_route(&[ModelRoute], &str, &Url, &str) -> Option<&ModelRoute>`.
  - Task 4 → 6: `MAX_AUTH_SLOTS = 3`; four `ApiPreset` variants.
  - Task 5 → 9: `builtin_owners() -> Vec<(String, String)>`, `Registry::provider_origins()`, `CustomStore::prepare(p, original, mcp, builtins)`, `local_network_text`.
  - Task 6 → 7, 8, 9, 10: the 35-row table; `REASONS.signin`, `REASONS.account`; `RowModel.kind`, `chat_rows()`, `key_only_rows()`.
  - Task 7: `Api` variants, `api_of_body`. Task 8: `shared_builtins()` (test-local). Task 9: `common::shared_rows()`. Task 10: `sharedOriginRows()`.
- **Review Focus:** 1 → Task 9; 2 → Task 2; 3 → Task 5; 4 → Task 5; 5 → Task 9; 6 → Task 9; 7 → Task 9. The spec's own Review focus: 1 → Tasks 2, 3; 2 → Task 2; 3 → Task 3; 4 → Task 5 (and `mcp_config`); 5 → Task 6; 6 → Task 4; 7 → Tasks 4, 9.
- **Proportion:** the plan holds decisions, signatures, values, Copy and test names; no implementation bodies.
- **Spec defects found** (first draft; the revised spec fixes 1–5):
  1. **J40's update was wrong.** The first spec said the third Save shows `Provider saved.`, but J40 keeps "On my local network" on, so under Q4 it is refused. Moot: J40 is dropped (R3).
  2. **A5 misstated the load path.** `parse` calls `check(&out, p, None, &[])` (`custom.rs` L395): loading never checked built-in or MCP origins. Adding Q4 at load could turn a valid file corrupt when a pi-ai upgrade adds a row on a user's origin (P2).
  3. **No audit names the provider.** `AuditKind::Egress` holds method, origin, status and bytes; attribution is tested through the `model:` decision (P3).
  4. **Phased skip reasons conflicted with the rule order** (P1).
  5. **J46 named OpenCode** against 2g Decision 12; the plan picks the pair from data (P5).
  6. **The first draft's "TypeSafe classifier chunk" was wrong:** `typesafe-system-one` and the other three non-chat APIs are already chunks of the 2h bundle (`dist/agent.meta.json`), through `openrouter`, `baseten`, `vercel-ai-gateway` and `openai`.
  7. **Shipped rows' non-chat models were unjudged and, for Vercel AI Gateway, refused by egress** (spec A21, A22).
