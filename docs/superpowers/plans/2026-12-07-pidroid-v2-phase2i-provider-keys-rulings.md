# PiDroid v2 phase 2i: rulings

Plan: [`2026-12-07-pidroid-v2-phase2i-provider-keys.md`](2026-12-07-pidroid-v2-phase2i-provider-keys.md). Spec:
[`2026-12-07-pidroid-v2-phase2i-provider-keys-design.md`](../specs/2026-12-07-pidroid-v2-phase2i-provider-keys-design.md).

## Pre-flight rulings (2026-12-07)

The controller accepted every ruling of the pre-flight scan
(`.superpowers/sdd/2026-12-07-pidroid-v2-phase2i-provider-keys/preflight.md`), F1–F23, as proposed; each is written
into the plan's "Preflight rulings" and the task it affects. F21 added Task 0 (the 2h carry); F5 set the `ui` count to
37. Cost if wrong: rework inside the affected task's review loop.

## Phase end (Task 11)

Run 2026-12-07 (plan Task 11) on run.cloud API 36 (`sdk_gphone64_x86_64`). Code at 4cf70bc (the fix wave); the
emulator runs at f2b5c90 (4cf70bc plus three test-only fixes to `ui/integration_test/app_test.dart`).

- **`scripts/test.sh`:** PASS at 4cf70bc in 20m32s (13:36–13:57 UTC), with the Flutter and Android steps:
  runtime-js 303 pass, 0 fail; `cargo fmt` clean; core without test hooks 207/207; workspace with test hooks 1617
  passed, 3 skipped (576 s); doctests ok; Flutter format and analyze clean, 413 tests passed; frb and Pigeon output
  fresh; Android unit tests and both x86_64 APKs BUILD SUCCESSFUL (4m37s); the symbol and strip checks passed. The
  earlier stop at `gateway::any_provider_request_counted` (on d23b347) is gone: fixed in 4cf70bc with `warn_at_80`.
- **Emulator `ui`:** `SELFTEST DONE passed=37 failed=0 expected=37` at f2b5c90 (run 4; 14:27–14:42 UTC, 14m26s with
  the build), all 19 drives OK, longest gap between test lines 37 s. J1 (`set_key_boots`), J37
  (`provider_second_builtin`), J38 (`provider_custom_keyless`), J46 (`provider_shared_origin`, 35.4 s), J42
  (`sign_in_openrouter`, 59.7 s), J43 (`sign_in_chatgpt`, 35.8 s) and J45 (`sign_out_both`, 28.4 s) passed.
- **Emulator `all`:** `SELFTEST DONE passed=45 failed=0 expected=45` at f2b5c90 in 3m56s (14:42–14:46 UTC), both
  drives OK, every suite's tests passed (`lifecycle/signInService` 104 ms), longest gap 9 s,
  `kill_resume_via_alarm` kill to answered 18,793 ms.
- **`bootMs`** (suite `perf`, median of 5 cold starts of this build's debug APK at f2b5c90, 14:46–14:49 UTC, 2m47s;
  a record only, spec Risk 10):

  | Measure | Median (ms) | Max (ms) | 2h milestone | 2h phase end |
  |---|---|---|---|---|
  | `boot_bytecode` | 753.4 | 756.4 | 756.3 | 756.1 |
  | `boot_bytecode_preinstalled` | 389.4 | 394.7 | 394.0 | 391.1 |
  | `boot_source` | 947.2 | 1042.0 | 949.3 | 947.5 |

- **Emulators released:** 6faecd3c-a06c-42b2-b704-e497a5a62625, c3cf025f-dd2e-4bb8-b0ce-c19a83d65393,
  39d96c72-2fc8-4408-9763-b2d6ce73d919, 259627e4-8744-4994-a594-2984ab3297e1 (`ui` runs 1–4),
  02dff5cd-c3ff-476e-8c4c-7681cdc66fe5 (`all`), bcd7d947-4d01-4c99-ac62-b50578ab6f5c (`perf`); `runcloud android
  list --json` gives `[]` afterwards.

### Failures found and fixed

All three were test faults from Task 10 (P14: no emulator run before the phase end); the product is unchanged.

1. **J1 found no built-in row** (`ui` run 1, `Bad state: no built-in provider ships`, 3 s after the launch).
   Task 10's `journeyRows` (Preflight F7) skipped rows whose `UiProvider.modelCount` is 0, assuming it counts chat
   models "whatever the key". It is 0 for every row while the agent is stopped (`ui/providers.rs`, `ui_providers`:
   "empty while stopped"), and J1 starts with no key. Fix 1 (5eeebf4) skipped rows only while some row had a model.
2. **J37 found no row B** (run 2, `J37 needs two shipped built-ins`). The running agent's list holds only the
   providers it has (`harness-adapter.ts` `models()`: "every provider the runtime has"), so an unkeyed row reads 0
   too, and J46's two rows, keyless by design, would have been skipped as well. **Ruling:** the row helpers
   (`builtinRows`) do not filter by `modelCount` (0820324); Dart cannot tell a key-only row from an unkeyed chat row.
   It is safe: `journeyRows` takes the define rows (`ant-ling`, `baseten`) first and reaches TypeSafe only when fewer
   than two chat rows ship, and TypeSafe's origin (`https://api.typesafe.ai`) is shared by no row, so
   `sharedOriginRows` never picks it. Preflight F7's premise was wrong. Cost if wrong: if the define rows stop
   shipping, a journey could key TypeSafe and fail visibly.
3. **The suite still expected 36 tests** (run 3: `passed=37 failed=0 expected=36`, every test passed). Task 10 added
   J46 without raising `_expected`; now 37 (f2b5c90). Run 4 passed.

### Flakes

None: each failure had a cause and a test fix, and run 4 passed with all of them in.

## Decisions at phase end

The plan's Decisions stand as written, with the changes below made during the phase.

- **R1–R3** (owner rulings, second round): stand. R3 checked at phase end: `grep -c
  "pidroidTest('provider_custom_rules'" ui/integration_test/app_test.dart` gives 0. J40 keeps its catalog entry in
  `user-journeys.md`, marked not walked; the fix wave corrected its Expected (the third Save is refused under Q4,
  because "On my local network" is still on), and its coverage cite now reads `shared_origin_rules` (Preflight F19).
- **Q1–Q15, Q17–Q19:** stand.
- **Q16** (keyless, untagged hop that a route fits: refuse): **refined in Task 3.** An untagged keyless request that
  matches a model route's origin, method and path is refused `a model request names no provider`; any other untagged
  keyless request to a provider's origin (for example a web page) takes `net:`. Why: an untagged request on a model
  API path is a model request missing its tag. Cost if wrong: a `web_fetch` to a model API path is refused instead of
  asking. The fix wave (4cf70bc) made `tests/gateway.rs` name its provider, which the refinement required
  (`any_provider_request_counted`, `warn_at_80`).
- **P1–P20:** stand. P15 gained Task 2's misuse ruling (below): a placeholder inside the tag's value is
  `PlaceholderMisuse`, not `CapabilityDenied`. P20: the suite's own count at phase end is 37.
  **P18 changed at phase end (Dart half):** `journeyRows` and `sharedOriginRows` do not skip rows by `modelCount`
  (Preflight F7 reversed; Phase end, failure 2). The Rust half (`chat_rows()`, `key_only_rows()`) stands.

## Rulings during the tasks

From the SDD ledger (`progress.md`), in order. Each names its cost if wrong.

1. **Pre-2i:** park the Low note on the emulator script's fail-fast (a re-follow with `--tail 1000` can miss more than
   1000 lines of backlog); pre-existing and unlikely. Cost if wrong: a rare false quiet failure.
2. **Preflight:** accept F1–F23 as proposed (above). Cost if wrong: rework inside the affected task's review loop.
3. **Task 2:** accept moving `check_placeholders` before `token_headers` in `prepare_hop`; header indices would shift
   otherwise, and neither step fails. Cost if wrong: none to refusal order.
4. **Task 2:** a `pidroid-secret:` placeholder inside the tag's value is refused as `PlaceholderMisuse`
   (placeholders belong only in slots; defense in depth). Cost if wrong: one extra refusal path.
5. **Task 2 (deferred minor):** `is_claim_refusal` matched message text; carried into Task 3, which made the refusal
   typed. Cost if wrong: a fragile audit mapping.
6. **Task 3:** refine Q16 (above). Cost if wrong: a `web_fetch` to a model API path is refused instead of asking.
7. **Task 3:** `adversarial_secrets::lookalikes_never_leak` sends `x-pidroid-provider: <id>` on each request, which
   keeps the test on the route origin where the key is bound. Cost if wrong: none.
8. **Task 3:** accept `authorize_origin` taking the resolved route (the claim is resolved before MCP
   classification); stronger. Cost if wrong: none.
9. **Task 3:** a tagged request whose provider has no route is refused `is not configured`, never `net:`; the tag
   names a provider. Cost if wrong: none.
10. **Task 3:** the two-keys refusal stays audited at its own key header, which says more than the tag place. Cost if
    wrong: an audit query by tag place misses it.
11. **Task 3:** add a test for the pinned-hop tag refusal before review (done, 4ae0f35). Cost if wrong: none.
12. **Task 4:** two tests not seen RED were accepted; the reviewer traced that both fail on the old constant. Cost if
    wrong: a vacuous test.
13. **Task 5:** A9 checked by grep in `providers/mod.rs` (no C3 text). Cost if wrong: none.
14. **Task 7:** upstream wire shapes accepted on the implementer's mutation evidence plus cited file:line; the final
    review rechecked them. Cost if wrong: a spike that passes on a wrong shape.
15. **Task 10:** Flutter's `failed to produce an .apk` after `assembleDebug` is the known path-lookup quirk; the APK
    exists. Cost if wrong: Task 11's build fails visibly (it did not: see Phase end).
16. **Regression fixed outside a task (74e611c):** `a2ui::tests::ui_fixtures_pass_shape_checks` failed after d0a2392
    removed `hello_surface.json`; the fixture list drops it. Cost if wrong: none.

## Spec defects found while planning

The revised spec fixed 1–5.

1. **J40's update was wrong.** The first spec said the third Save shows `Provider saved.`, but J40 keeps "On my local
   network" on, so under Q4 it is refused. Moot: J40 left the suite (R3).
2. **A5 misstated the load path.** `parse` calls `check(&out, p, None, &[])`: loading never checked built-in or MCP
   origins. Adding Q4 at load could turn a valid file corrupt when a pi-ai upgrade adds a row on a user's origin (P2).
3. **No audit names the provider.** `AuditKind::Egress` holds method, origin, status and bytes; attribution is tested
   through the `model:` decision (P3).
4. **Phased skip reasons conflicted with the rule order** (P1).
5. **J46 named OpenCode** against 2g Decision 12; the plan picks the pair from data (P5).
6. **The first draft's "TypeSafe classifier chunk" was wrong:** `typesafe-system-one` and the other three non-chat
   APIs were already chunks of the 2h bundle (`dist/agent.meta.json`), through `openrouter`, `baseten`,
   `vercel-ai-gateway` and `openai`.
7. **Shipped rows' non-chat models were unjudged and, for Vercel AI Gateway, refused by egress** (spec A21, A22).

## Records

- **Bundle size (Task 6):** `dist/agent/` before 7,239,053 bytes in 35 files; after 7,335,878 bytes in 35 files.
- **Spikes (Task 7):** `spike_each_row` 42 of 42 pass; `classify_each_row` 9 of 9, covering `baseten`,
  `openai` (`openai-decisions`), `opencode`, `opencode-go`, `openrouter` ×3, `typesafe` and `vercel-ai-gateway`.
- **`bootMs`:** medians 753.4 / 389.4 / 947.2 ms (bytecode / pre-installed / source); see Phase end.

## Task 0: the 2h carry

Done in 0597b57 (review clean):

- the I1 race narrowed: `store_sign_in` checks the cancel right before `put_credential`, with no await between
  (`cancel_before_store_stores_nothing`);
- the 2h owner call on "an exchange that finishes after the agent shut down" marked superseded by 2h ruling 11;
- the `signin/session.rs` module doc's race window corrected;
- the architecture spec §7.3 Storage line no longer says `oauth` is "not yet written"; the "Decisions stand as
  written" line notes Decision 18's Copy addition.

**Item 6 deferred again:** no app-level test pins the MCP connected-before-finish race (2h final review T14). The brief
made it optional (only if it fit in about 40 lines next to the MCP app tests), and Task 0 did not add it. The unit
test `egress::mcp::tests::observer_finish_bumps_changes` still covers the fix. Cost if wrong: an app-level regression of that race shows only in J32.

Deferred minors of Task 0: the 300 ms sleep in `cancel_before_store_stores_nothing` (a test-hooks `Notify` would make
it deterministic; it can pass trivially but never fails falsely) and a weak `assert_ne` status assertion.

## Carried notes

- **UX note for the v2-list UI review (from 2h):** after Cancel on the required picker, the refusal snackbar covers
  Send.
- **Journey-id collisions (Preflight F21):** the Phase 5 design draft's J46–J48 collide with 2i's J46
  (`provider_shared_origin`), and the Phase 6 draft's J26–J28 with existing journeys. Renumber when those phases are
  planned.

## Owner items (spec)

1. **Anthropic's Claude subscription sign-in is permanently out** (terms, 2h rulings). Claude stays an API-key row.
2. **A later phase for providers with account settings** (Q9): Azure, Cloudflare ×2, Vertex (API key) and Bedrock
   (bearer token). The owner decides whether and when.
3. **The rulings that change user-visible behaviour:** Q4 (custom entries on vendor URLs), Q5 (MCP still apart), Q7
   (no second built-in account), Q8 (one key per row), Q16 (non-model fetches on a provider's model route are
   refused; refined in Task 3), Q17 (TypeSafe as a key-only row), Q19 (a Vercel AI Gateway key is entered again).

Copy and error messages need no owner approval (owner direction, 2026-12-07), so no Copy item is listed.

## Final review and close (2026-12-07)

The final whole-branch review (BASE 9e34dcf, HEAD d23b347) found no Critical findings. The fix wave (0d748b9, 8fb8944,
4cf70bc) fixed:

- **I1:** no test of a tagged request to a configured MCP endpoint; now
  `mcp_egress.rs::tagged_request_to_endpoint_refused_before_mcp` pins the tag check before MCP classification.
- **I2:** no test of the tag on a redirect hop; now `egress_routes.rs::tag_not_sent_on_redirect_hop`.
- **M1:** stale C3 ("one origin, one owner") docs swept; J40's Expected corrected.
- **M2:** the `authorize_origin` route doc.
- **F1 (found by a full run):** `gateway::any_provider_request_counted` and `warn_at_80` sent an untagged keyless model
  request, which Q16 refuses; the test helper now names its provider (4cf70bc).

Parked:

- Ruling: **M3** parked: the tag's value is unbounded and is echoed in refusal text that reaches only JS; the refusal
  text is already bounded by the request's size. Cost if wrong: a long JS-facing error string.
- Ruling: **M5** parked: no test covers a keyed untagged hop redirected onto another provider's route on the same
  origin; only custom path-prefix providers reach it, and the key-drop rule covers it. Cost if wrong: an untested
  refusal path.
- Ruling: **M6** (style) stays.

Known gaps:

- Ruling: **M4** recorded as a known gap. When an MCP config and a provider config overlap, for example after a pi-ai
  upgrade adds a row on the MCP server's origin, the MCP endpoint is refused `a model request names no provider`. It
  fails closed. Cost if wrong: an MCP server stops working after a pi-ai upgrade until the user changes its URL.
- **Known gap: a tag-only claim to a keyed provider.** A keyless request tagged `x-pidroid-provider: <P>` whose URL
  fits P's route is authorized by `model:<P>`, and no card is shown; built-in routes fit any path. Nothing requires
  the key, so an injected script could tag a request for a keyed built-in provider, send its own literal credential,
  and the data would go into another account on that provider's origin. The reach is not new: 2h matched by address.
  It will be narrowed in Phase 4 Task 9 (preflight F3, on Fable's advice): a tag-only claim is refused when the named
  provider has a key or sign-in binding.
  **Closed in Phase 4 Task 9:** a tag-only claim on the route of a provider with a key or sign-in binding is refused
  (`provider <P> is named without its saved key`); a keyless custom provider's tag alone still names it (Known limits).

The plan's "Known gaps after 2i" hold as written, with the two gaps above added.
