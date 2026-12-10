# PiDroid v2 Phase 6a (Permissions as paths): rulings

Plan: [`2026-12-10-pidroid-v2-phase6a-permissions.md`](2026-12-10-pidroid-v2-phase6a-permissions.md) (`PLAN`, at
`804076d`). Spec:
[`2026-12-10-pidroid-v2-phase6-permissions-and-device-sources-design.md`](../specs/2026-12-10-pidroid-v2-phase6-permissions-and-device-sources-design.md)
(`DESIGN`, at `3eef084`). Controller ledger: `.superpowers/sdd/2026-12-10-pidroid-v2-phase6a-permissions/progress.md`;
pre-flight findings H1–H30: `.superpowers/sdd/2026-12-10-pidroid-v2-phase6a-permissions/preflight.md`; task reports
and reviews beside them. Commits `804076d..` this record's commit, on `claude/fervent-cannon-lvas0s`.

Each row is question → ruling → cost if wrong. "Deferred minor" rows are review findings left for the final review
or later phases, not fixed in their task.

## Phase-end run (Task 13)

All at `9f2fb07` (Task 12's commit) plus this task's uncommitted Step 0 edits (known-limits text, the zod ignore's
review line, the 7-0 note; no code), 2026-12-10, with the PATH, `ANDROID_HOME`, `ANDROID_NDK_HOME`,
`CARGO_PROFILE_DEV_DEBUG=0` and `CARGO_INCREMENTAL=0` exported. No run failed, so no fix commit was needed and no
flake was seen.

- **`PIDROID_REQUIRE_AUDIT=1 scripts/test.sh`:** `== all steps passed ==` in 23m10s (21:31–21:54 UTC), with the
  Flutter and Android steps run. runtime-js 342/342; `cargo fmt` and the `frb_hidden` rustfmt check clean; cargo deny
  `advisories ok, bans ok, sources ok`; npm audit clean but the triaged zod ignore (its new review line printed);
  core without test hooks 1 + 227 passed; workspace with test hooks **2102 passed**, 6 skipped; the remote-runtime pass
  **148 passed**, 2 skipped; Flutter format and analyze clean, **524 tests passed**; frb and Pigeon output fresh;
  Android unit tests and both x86_64 APKs built; `gen-notices --check` current (the new known-limits text in both
  copies); release-check and its certificate cases passed. The output was not pristine: the Flutter `tap()` hit-test warning from `ui/test/catalog_test.dart:69` (pre-6a, since `afdbd3d`; the test passes), Gradle's "Deprecated Gradle features were used in this build" notice and npm's `node-domexception@1.0.0` deprecation warning (backlog below).
- **Emulator `ui`** (run.cloud API 36, emulator `b7a1241d`): `SELFTEST DONE passed=41 failed=0 expected=41` in 17m13s
  with the build (from 21:54:43 UTC), all 22 drives OK, no DRIVE-FAIL, longest gap between test lines 37 s. Among the
  passes: J3 (`approval_always_and_revoke`), J8/J8b/J23 (`web_fetch_html`), J32 (`mcp_server_add_and_call`), J47
  (`anytype_fake`), J48 (`mcp_sign_in_and_renew`), J49 (`mcp_needs_sign_in_from_inbox`) and **J50
  (`allow_for_this_conversation`, 13.2 s) on its first device run**: three `write` cards (the first conversation's,
  the second conversation's, the first conversation's again after Revoke all), the second write in the first
  conversation ran with no card, and the Settings row's status read `This conversation`, confirming Task 12's assumed
  text. W16's cards: 22 shown, 22 answered in 41 tests (Task 9: 19 and 19 in 40; J50 adds 3). J17
  (`budget_limit_and_count`) logged `Requests: 117 of 500`, under the 300-request default.
- **Emulator `all`** (emulator `dba24489`): `SELFTEST DONE passed=49 failed=0 expected=49` in 4m19s with the build,
  both drives OK, longest gap 11 s; `handlers_match_declarations` passed; `kill_resume_via_alarm` kill to answered
  18,947 ms (restart to answered 10,860 ms).
- **Emulators:** each run's emulator was deleted by the script (`b7a1241d`, `dba24489`, `perf`'s `7c320534`);
  `runcloud android list --json` printed `[]` at the end. No signing key was made by this task (the debug keystore
  only; release-check removes its own throwaway keys).

## `bootMs` (Task 13 Step 2)

`scripts/emulator-selftest.sh perf`: `SELFTEST DONE passed=6 failed=0 expected=6` in 12m40s. Medians of 5 cold
starts, against Phase 5's:

| Path | Phase 6a | Phase 5 | Change |
|---|---|---|---|
| source | 1,053.5 ms | 1,078.9 ms | −25.4 ms |
| bytecode | 868.0 ms | 879.1 ms | −11.1 ms |
| preinstalled | 506.2 ms | 513.8 ms | −7.6 ms |

`runtime_spawn` 115.6–119.0 ms of each. A record, not a gate: the differences are within run-to-run noise on
run.cloud, and no path got slower.

## Mid-phase run (Task 9)

At `cd87be0` (`c116e97` adds only the record), 2026-12-10: `PIDROID_REQUIRE_AUDIT=1 scripts/test.sh` passed in 27m42s
(runtime-js 342/342, no-hooks lib 227, workspace 2091 passed and 6 skipped, remote-runtime 139 passed and 2 skipped,
Flutter 509); `ui` `SELFTEST DONE passed=40 failed=0 expected=40` in 17m01s, 22 drives OK, J17 `Requests: 109 of 500`;
`all` `SELFTEST DONE passed=49 failed=0 expected=49` in 4m16s, `kill_resume_via_alarm` kill to answered 18,926 ms.
Five fixes were needed first (rows under Task 9 below). `runcloud android list --json` was `[]` after both runs.

## Planner decisions P1–P33 and what became of them

The full text of each is in `PLAN` "Planner decisions". "Held" means built as written.

| # | Ruling (short) | During the phase |
|---|---|---|
| P1 | The path newtype is `ResourcePath` (`broker::path`) | Held |
| P2 | `broker::request::Request {verb, path, args}` replaces `CapabilityRequest`, `Capability`, `Params`, `DeviceOp` | Held. `DeviceOp` lived on as a transitional `device` enum from Task 3 to Task 4 (H9); it had to be `pub`, not `pub(crate)`, because of the `Device` trait (Task 3 minor, accepted) |
| P3 | `args` text is the canonical serialization for every root but `mcp`, which keeps its source text | Held; H7's check (no `preserve_order` in the tree) ran in Task 2 |
| P4 | The grants column is `match_kind` | Held |
| P5 | Task 3 deletes the calendar picker plumbing; Task 7 rebuilds it generically from `9392444` | Held; frb regenerated in Tasks 3 and 7 |
| P6 | `build.rs` runs typify over `device-sources.schema.json` | Held; typify 0.10.1 produced every type, the `kind` unions included, so no wire type is hand-written (Task 2) |
| P7 | Declaration additions: `text.maxBytes`, `text.cardTitle`, kind `conversationId`, `together(a, b)`, `preselect` by JSON-Pointer equality | Held. `cardTitle` includes "not starting with PiDroid", so share's `title` now refuses a `PiDroid…` title too (Task 2 decision 4) |
| P8 | Read ops only through `run_for_test` and the choices call; `device_call` refuses a read op `invalid_args {op, verb}`; lists checked whole | Held |
| P9 | `Broker::set_choices`; `broker_check` lists choices on the blocking pool before the gate's transaction | Held |
| P10 | A report naming the root conversation, or none, records no conversation; malformed ids refuse `invalid` | Held, plus Task 6 decision 2 (a valid `conversationId` with an absent or root `threadId` records no thread) |
| P11 | "Answers mint" table | Held; Task 6 added H17's refusal of "This conversation" on once-only cards |
| P12 | Deny with Once is a deny lease at the family root; a lasting Deny a deny grant there | **Changed by H20** for picker cards: a picker's Deny is always a deny lease for the call, whatever scope is selected (Tasks 7 and 10) |
| P13 | Refusal text `CapabilityRequired: <verb> <path>` / `CapabilityDenied: <reason>: <verb> <path>` | Held; a typed device error reaches JS without the `CapabilityDenied:` label (Task 7 minor, fixed in Task 8) |
| P14 | `request_grant` takes a template without placeholders | Held; an origin is asked with a `path` template, a page with a `url` template (Task 3) |
| P15 | Four `ChoiceChip`s keyed `scope-*` | Held |
| P16 | Settings → Secrets shows Rust-built `origin_paths` | Held; the host text is cut from the origin in Dart (Task 10 minor, deferred) |
| P17 | The grant sentences table | Held; see the must-triage minor under Task 3 |
| P18 | Task 13 edits the architecture spec for 6a | Done in Task 13 |
| P19 | `/device/open` is granted only below its root; no Inbox notice for its refusals | Held |
| P20 | J50 (`ui` 41); `handlers_match_declarations` (`all` 49) | Held |
| P21 | Mid-phase run at Task 9 | Done (above) |
| P22 | `DeviceRouting` tested on the JVM; the `JSONObject` wrapping by the self-test | Held; `DeviceRouting.Reply`/`securityReply` added to make H16 testable (Task 5) |
| P23 | `threadOf` returns `api.conversationId` until 7-0 | Held; the note is at the top of the 7-0 plan (Task 13) |
| P24 | `DevicePermissionOff` once a day per source | Held |
| P25 | `revoke_thread_grants(thread)` | Held |
| P26 | `RateWindows` shared across agent restarts | Held; `pub` rather than `pub(crate)` (Task 4 ruling) |
| P27 | A Once picker answer: one lease per item, no args pin | Held |
| P28 | Carried Phase 5 items | `killResumeContinued` guarded (Task 5); zod ignore re-checked (Task 13, below); the local-network line was already present |
| P29 | Typed errors cross the boundary as `DeviceError <json>` | Held |
| P30 | `share`, `notify`, `open_url` keep their texts through `deviceErrorText` until 6b | Held |
| P31 | An empty choices list is `unsupported {source}`, no card | Held |
| P32 | Result schema locations; `shown.json` closed | **Changed by H6**: `shown.json` keeps its enum and `required` and allows additional properties |
| P33 | The frame is added in approvals' `afterTool`; a test checks it stays first after every hook | Held: `frame_first_after_every_hook` passes, so the frame did not move |

## Pre-flight rulings H1–H30

All adopted by the controller on 2026-12-10, each binding over the plan text it names. Cost if wrong is in
`preflight.md`.

| # | Question | Ruling |
|---|---|---|
| H1 | `percent-encoding` is not a direct dependency | Add `percent-encoding = "=2.3.2"`, the locked version: a direct use of a crate already in the tree, not a new crate |
| H2 | A domain grant covers an attacker's trailing-dot host (`read /net/https/app.shop` vs `app.shop.`) | The `.` label boundary applies only when the request's host segment does not end in `.`; vectors for `net` and `/device/open`; Task 11 `trailing_dot_host_not_a_subdomain`. **Corrected in Task 11:** the reversed spelling `/net/https/com.example./` is the canonical path of the host `com.example.` under B3 and cannot be refused; no request accepts a trailing-dot URL (`parse_http_url` refuses it); no `example.com` grant covers a trailing-dot host, which Task 11 tests. Design defect 12 |
| H3 | `fsPath` returns `undefined` but the vector test says errors throw | An `fs` error row outside every mount expects `undefined`; other kinds throw |
| H4 | What `/device/open` encodes for a non-http(s) URI | The scheme from `url::Url::parse`; the rest is the given text after the first `:`, encoded; http(s) from the parsed URL |
| H5 | The `itemsArg` lint rule refuses the test source's own `list` op | The rule exempts `choices.op` (a directory read, B19) |
| H6 | `shown.json` closed against "the schema describes, it does not filter" | Open to additional properties; `extra` passes, `{shown:"x"}` fails. Design defect 14 |
| H7 | P3 relies on `serde_json` without `preserve_order` | Task 2 checks the feature tree |
| H8 | Task 3 misses the Android-only call sites | Task 3 fixes `jni/debug.rs`, `jni/mod.rs`, `RestoreActivity.kt`, `Native.kt`, `SelfTest.kt` and compiles Kotlin |
| H9 | `DeviceOp` between Tasks 3 and 4 | Transitional enum in `device/mod.rs`; Task 4 deletes it and the old helpers |
| H10 | Refusal texts that Dart parses | Media refusals carry the display origin or VFS path; `UiNotice.request` holds `<verb> <path>` |
| H11 | The calendar grep has legitimate hits | Exclude upstream A2UI examples, `intl-polyfill.ts`, `clock.rs` |
| H12 | frb field additions break Dart test constructions | Each task updates every construction of the type it changes |
| H13 | The 15th notice kind and `tests/ui_inbox.rs` | Task 4 updates both counts and adds `device_permission_off_notice_text` |
| H14 | `adversarial_spend.rs` uses the old device shape | Task 4 rewrites it on the new shape and asserts `rate_limited` |
| H15 | `SelfTest.kt` calls `DeviceProvider.call` | Through `DeviceSources.call` |
| H16 | `SecurityException` becomes `permission` for every source | Only for a source with a permission; else an error text; Rust maps a stray `permission` to `device_error` |
| H17 | "This conversation" on a once-only card | Not offered, and refused on answer |
| H18 | `ChoiceSource::list` errors are strings | `Result<Vec<Choice>, DeviceError>` |
| H19 | The choices call vs the rate window and the audit | Not rate-counted, no `DeviceRead` |
| H20 | A lasting picker Deny removes covered items' access | A picker's Deny is always a deny lease for the call. Design defect 13 |
| H21 | `threadOf`'s parameter cannot read `pidroid.node` | Typed with a document reader, so 7-0 changes only the body |
| H22 | New test-hooks test files need `[[test]]` entries | Tasks 6 and 7 add them |
| H23 | File structure omits `device/result.rs` | Follow Task 2's Files |
| H24 | Mocks answer `{shown:"sheet"}` | `{shown:"activity"}` |
| H25 | The frame sentence and backticks | The tool name in literal backticks |
| H26 | Spec inconsistencies for the rulings file | Design defects 12–15 below |
| H27 | The frame shows in the UI feed and the export | Accepted: the transcript records what the model saw |
| H28 | `tests/policy.rs` version literals | 10, plus `version_9_refused` |
| H29 | Task 8's Rust test list is too narrow | Task 8 runs the whole crate once |
| H30 | Uncovered `/device/test-items` entries before Task 7 | `capability_required` with no card until Task 7's picker |

## Decisions taken during the tasks

### Controller (ledger)

- **Adopt H1–H30 as proposed** → each resolves a build break, spec conflict or security defect against the spec →
  rework in the owning task, caught by review.
- **Path vectors keep the `/device/calendar` rows** → they test the path grammar for the 6b namespace, not calendar
  code → none.
- **Owner, 2026-12-10: keep JSCalendar (not ICS)** for 6b's calendar data; an `.ics` export tool is a possible later
  "file" result → none in 6a.
- **Gradle and Flutter results of Tasks 3–8 accepted from implementer reports** → the Task 9 and 13 runs reproduce
  them → a late catch.
- **From Task 10 on, implementers run `cargo check --workspace` before committing** → `pidroid-cli` went uncompiled
  from Task 3 to Task 9 → about a minute per task.
- **The two load flakes go on the owner/backlog list, not 6a scope** (Task 9) → occasional red full runs.

### Task 1: paths, verbs and matching

- IP-host grant rows no builder writes → vector field `grantRefused: true`; a lib test checks `covers` refuses them →
  none.
- Hosts with an empty label (`.example.com`, `a..b`) → refused in Rust and TS, with vectors (a leading-dot host
  reversed reads as a trailing-dot host) → a host `url` accepts is refused.
- `/device/open/https/<registrable domain>` → `parse` accepts it through the `net` subdomain builder;
  `validate_spec` decides which grants exist → none.
- `normalize_vfs` lived in `path.rs` beside `normalize_path` until Task 3 → about 8 duplicate lines for two tasks.
- `device(source, rest)`: `device("open", …)` refused, only `device_open` writes link paths → none.
- Carried to Tasks 2–4: `/device/open` opens exactly the parsed URL text the path was built from; `net` methods
  classified case-insensitively, non-token methods refused → a grant naming a different target than executed.
- Deferred minors: `grantRefused` rows' `covers` value unchecked; a TS test name wrong about a Rust refusal.
- Minor carried to Task 2: the JS paths test left a temp dir behind (the `/tmp` leak class) → cleaned in Task 2
  (closed).

### Task 2: declarations, argument kinds, the result contract, the lint

- `/device/open` target equality → the `uri` kind refuses an `http(s)` URL not in its normal form, naming the normal
  form so the model can retry → `https://a.example` (no slash) is refused.
- `validate_args` returns a typed `ArgError {arg, rule, message}` → Task 4 maps it to `invalid_args` without parsing
  text → a wider signature than planned.
- `text.min` counts characters after trimming; share `text` has `min: 1`, so a whitespace-only share is refused →
  a blank share refused (harmless).
- Open declaration fields: `required` flags, rule shapes, card fields naming arguments or rules, `{"sources": [...]}`,
  `replyBytes` 4096 for share/notify/open and 65,536 for test items; titles "Share", "Notifications", "Links" → none.
- `test-items/list.json` declares `truncated` and `notes` but does not require them (6a checks lists whole) → none.
- The lint checks every `$ref` is local and reports per file; it gained rules beyond the brief (canonical source
  paths, no argument named `op`, sane `int` ranges, rules name declared arguments, `itemPath` is `<root>/{id}`,
  template placeholders are required ids) → none.
- A Kotlin reply with any top-level `error` key is an error; a non-string `error` is `device_error` → none.
- Carried to Task 4 (done there): `device_call` runs `validate_args` before `templated_path`; the old `validate`, the
  `mod.rs` PiDroid-prefix and `check_title` copies deleted; the "agent notifications" rate text kept through
  `RateWindows`/`deviceErrorText`.
- Deferred minors: `templated_path` does not itself check URL normal form; `decl.rs` is 1,201 lines (the lint could
  split out); the byte-for-byte test covers only sorted keys; code written before tests; two small cleanups.

### Task 3: requests and grants in paths, `policy.db` 10, calendar code removed

- Copy from the implementation accepted: card lines such as "change files at /files/notes.md", fs mount-root
  "read /shared", install-card template lines capitalized → copy only.
- F21 ("no call minted a grant") excludes Deny-once leases, which a Deny mints by design → a weaker assertion (see
  minor).
- `card::grant_status` takes `offset_secs` → keeps the status line testable without the device zone.
- Transitional host op names (`intents.open`, `notify.post`) until Task 4 → none (Task 4 replaced them).
- Fix round 1: media redirect refusals keep the Inbox hint (H10); "This conversation" on a thread-less card shows
  `InvalidGrant: this card is not part of a conversation: …` without a log prefix.
- **Deferred minor, MUST TRIAGE (final review):** Settings' `grant_sentence` says "Open pages on `<host>`" for a
  non-root `/net` prefix grant, overstating its scope; `request_grant`'s result text misses sub-paths.
- Deferred minors: the F21 filter should assert the excluded Deny-once grants' shape; stale doc links in
  `broker/site.rs`; `anytype_refusal` audits an unvalidated JS verb; `refuse_socket` always audits `read`, even for a
  `POST` hop; `Request::device` validates args twice; test gaps (notice rules' minted prefix and scopes, answers
  minting `write /ui/surfaces`, card lines for an fs mount root and `/device/test-items`); most broker and egress tests
  were written after the code.

### Task 4: `device_call` on the declarations

- An unknown device source fails `invalid_args {arg: "path", rule: "source"}` (brief said `op`) → none.
- `RateWindows` and `AgentConfig.rate_windows` are `pub` → forced by the public config field; wider API surface.
- JS `capability_denied` text is "Not allowed" (B46 carries no reason) → terser copy.
- `decl.rs`/`result.rs` on the commit list but untouched → the list was a superset → none.
- The Kotlin/JNI path was only compiled until Task 9's run → a late catch (none found).
- Permission-off notice: title is the source's title, body its `noticeText`; `DeviceRead` is written per provider
  call even when it fails (rows 0).
- Deferred minors: `fs_error` maps VFS refusals by text prefix (fails closed; a typed `FsError` would be sturdier);
  `device_call` validates args twice; "1 minutes" in the rate text; an unused fixture and an unasserted comment; the
  interim Kotlin table (replaced in Task 5).

### Task 5: Kotlin handlers and the self-test

- Notify with notifications off reaches Rust as `device_error` "PiDroid's notifications are turned off", not
  `permission_off` (H16: notify declares no permission) → not a typed code.
- No host test for the JNI debug op (`jni` is Android-only); the self-test covers it → none (passed in Task 9).
- Cannot-verify (controller): the self-test run went to Task 9; the Rust side of the `{"error":"permission"}`
  mapping is Task 4 code, reviewed → a late catch (none: `handlers_match_declarations` passed in Tasks 9 and 13).
- Fix round 1: `SelfTest` read the declaration's JSON `null` permission as `"null"` (fixed `4cc92a3`).
- Deferred minors: the P28 warning "start records could not be read" also fires on a legitimately empty list;
  `DeviceRoutingTest`'s `assertFalse(h.ran)` is vacuous.

### Task 6: "This conversation"

- Tests drive `broker_check` through the test hook `Broker::broker_check_for_test` → no agent per case.
- An absent or root `threadId` with a valid `conversationId` → no thread, not `invalid` → none.
- `GrantSet` holds the thread root in `conversation`; card answers still write only `ApprovalAnswered` → none.
- "This conversation" on share refused with the once-only text → none.
- Fix round 1: `covered_by` checks redirect hops in the call's thread, so a thread's deny wins on a hop and a
  conversation allow covers hops; an ended token leaves a hop uncovered.
- Deferred minors: `audit_carries_thread`'s `GrantSet` check exercises Task 3 code only; H17 catches
  Deny(Conversation) on share but accepts Deny(1 hour or Always) (the UI sends Deny Once only); `stampTool` awaits
  `threadOf` on every execute (a cost after 7-0); rustfmt-only hunks mixed into a security diff.

### Task 7: the generic picker

- Gate failures (list failure, none allowed) use verdict `invalid` with the `DeviceError` text, not a new verdict →
  no exhaustive-match churn in `app.rs`.
- A grant label differing from the option title is stored as a non-standard `x-label` on the option → a key outside
  MCP's elicitation schema (see minor).
- After a pick, the run set is the named items covered now → none.
- `Covered.scope` is stored as display text ("Allowed · 1 hour"; "Allowed · Once" is new copy) → copy only.
- Cannot-verify (controller): the Dart picker widget is Task 10's; the frb regeneration was checked by Task 9's full
  run → a late catch (none: frb fresh in Tasks 9 and 13).
- **Deferred minor, MUST FIX BEFORE 6b:** `maxPick` is applied before covered items are removed, so a source whose
  first `maxPick` entries are covered offers nothing more. The calendar (6b) is the first real choices source.
- Deferred minors: `items_pass` lists through Kotlin before learning an equivalent card is pending (one wasted list
  call, no rate spend, no duplicate card); two `gate_with` fallbacks refuse with generic text; `x-label` is
  non-standard; test coverage gaps; move item logic out of `broker/mod.rs` (file growth).

### Task 8: untrusted content

- `web_fetch` declares its trait in `approvals.ts` (the built-in is built as an installed extension and cannot import
  it) → the installed copy `web_fetch2` is unframed.
- **Installed extensions cannot declare `untrustedContent`, nor use `declareCapabilities`** (they declare requests
  only through `pidroid.capabilities`) → recorded as a known limit (PLAN "Known gaps", `known-limits.md` "Extensions
  and skills"); revisit with extension isolation; cost: an installed extension relaying third-party text is
  unframed.
- Frame only a non-empty `output`, so PiDroid's own refusals are never labelled external content → none.
- `UNTRUSTED_FRAME` ends with a blank line, and `web_fetch`'s note budget grew to fit it → none.
- Only a typed device error that parses loses the `CapabilityDenied:` label; a malformed one keeps it (fails safe).
- Deferred minors: `undeclared_never_framed` is partly vacuous for notify; `DEVICE_ERROR_PREFIX` duplicates `PREFIX`
  (`device.ts` L33, `approvals.ts` L369); the MCP note survives the frame by bytes, not lines; `frame_survives_cut`'s
  byte check for `web_fetch`.

### Task 9: mid-phase run

- `gen-notices --check` failed (Task 2 added `jsonschema` without regenerating notices) → regenerated (`0c773a5`).
- Yanked `serde` 1.0.229 and `p521` 0.14.0 (also RUSTSEC-2026-0662) → bumped to `serde` 1.0.230 and `p521` 0.14.1,
  not ignored (`b151829`) → serde 1.0.230 was two days old.
- `frb_hidden` modules left unformatted by Tasks 1–7 → `rustfmt --edition 2021` (`8eb5c91`).
- `pidroid-cli` had not compiled since Task 3 (no task named it) → ported here (`cd87be0`): `grants set <verb> <path>
  (allow|ask|deny) [--exact] [--scope 1h|always]`, list and restore shapes mirror `Grant`; no conversation grants from
  the CLI → a user-visible change to a dev tool (owner item below).
- J32, J48, J49 compared MCP results that now carry the frame → `framedResult` in `app_test.dart` (`8abc827`).
- H27 confirmed: no journey or Markdown-export test compares a framed result whole.
- Deferred minors: `approvals list` lacks a thread flag; CLI tests miss `--scope conversation` and deny `--exact`;
  `framedResult` hard-codes the frame; the flakes need tracked follow-ups.

### Task 10: Flutter

- `no_revoke_wording`: the design's binding help lines ("until you revoke it") win over the brief's test wording →
  none if the design copy stands.
- Fix round 1 (H20): a picker card sends Deny as Once; when a lasting scope is selected on a picker, the card adds
  "Deny applies only to this request." → one extra line of copy. A thread title on the trusted Settings page is one
  line (spoofing-shaped minor folded in).
- `ApprovalCard.onPick` (three call sites); `ChoicePicker.enabled` until the card arms; covered items listed first;
  thread blocks in Rust's order, title fallback when blank; Secrets host cut from `scheme://` in Dart;
  `lasting_note` is `None` on a local-network hop.
- Goldens regenerated by the design change → reviewed visually on the emulator run → a visual glitch caught late.
- Deferred minors: the grants page swallows conversation-stream errors; the tick set is held twice; the Secrets host
  is derived in Dart.
- Deferred minor → Task 13: `dart format --set-exit-if-changed lib test` trips on the generated `host_api.g.dart`.
  `scripts/test.sh` already excludes generated files (`find … -not -name '*.g.dart'`), so only ad hoc commands were
  wrong; this record's commands exclude them.

### Task 11: adversarial cases

- The reversed trailing-dot spelling cannot be refused (H2 correction above); the test asserts the boundary instead.
- `%2e%2e`/`%2F` in `fs` are literal file names (the VFS never decodes), so the percent cases sit where a parser
  decodes (`net`, `/device/open`).
- `forged_thread_from_js` records both halves: the model cannot put the ids in a tool's arguments (schemas refuse
  unknown fields), and the accepted limit (a runtime-side `broker_check` with another thread gets that thread's
  grant).
- `cases()` gets no test-source case (a read op through `device_call` is `invalid_args`).
- Fix round 1: the reversed trailing-dot case now reaches the path check; four small fixes.
- Deferred minors: picker helpers copied into `adversarial_approvals.rs` (move to `tests/common`);
  `adversarial_boundary.rs` is about 2,100 lines (split the path tricks later).

### Task 12: J50

- The Settings block is found by `ValueKey('thread-<id>')`; the row's `This conversation` status was assumed from
  `broker/mod.rs` → confirmed by Task 13's emulator run (below).
- Cannot-verify (controller): the card chip text `This conversation` is confirmed by Task 13's emulator run → a late
  catch (confirmed: J50 passed).
- Deferred minors: long lines in `app_test.dart` (`scripts/test.sh` formats `lib`, `test` and `pigeons`, not
  `integration_test`); the J50 block heading text is not asserted; the J50 doc's step order.

### Task 13: phase end

- **The zod audit ignore** (`scripts/test.sh`): `npm view @a2ui/web_core version dependencies.zod` → 0.17.0, `^3.25.76`;
  `npm view @a2ui/agent version dependencies.zod` → 0.3.0, no direct zod (it depends on `@a2ui/web_core ^0.17.0`);
  zod's fix is only in 4.x (latest 4.6.7). No fixed path → the ignore stays, "Review at the end of Phase 7
  (triaged 2026-12-07; rechecked 2026-12-10: still no fixed path)".
- **Known limits** (both copies, `gen-notices`): a permission applies to every tool, and "This conversation" limits it
  against the AI only; allowing a site lets the AI open its pages and send data in a page address, while changes ask
  separately; allowing changes at an address covers every kind of change there; an installed extension cannot mark
  its tools' output as outside content.
- **The architecture spec** follows 6a (P18): §7.3 (verbs, paths, the namespace table, grants and precedence,
  Approvals with the four scopes, the picker and attribution, What is given up, Secrets, Audit), §7.7 (the trait and
  the frame), §7.9 (device sources), §9 (rows P6-1 to P6-3), §10, §12.

- Review (fix round 1, docs only): the architecture spec said Rust "refuses Durable's hidden root conversation";
  the code (`call_ids`, `broker/approvals.rs`) records no conversation and no thread for it (P10, design defect 5),
  so §7.3 and §9 P6-1 now say that. Also: stale capability strings in the glossary, §7.4 and a historical §9 row;
  the allow rule restated as `check_spec` has it (refused anywhere under an `fs` mount whose default is deny for the
  verb); ledger items added here; the runs' non-pristine output recorded.
- **No failure, no flake** in any of the four runs, so no `fix(...)` commit. J50's Settings status text
  (`This conversation`) and the card chip were confirmed on the device (Task 12's cannot-verify ruling closed); the
  regenerated goldens (Task 10's cannot-verify ruling) were not separately inspected, but the `ui` journeys that tap
  the four-chip card and the picker-free cards all passed.
- **`dart format` on generated files** (Task 10 minor): no ad hoc `dart format` was run in this task; `scripts/test.sh`
  already excludes `lib/src/rust` and `*.g.dart`, so no `fix(...)` commit was needed there.

## Final review fix wave

The whole-branch review (`.superpowers/sdd/2026-12-10-pidroid-v2-phase6a-permissions/final-review.md`, 804076d..e2d5e7b)
found one Important and seven Minor issues; the controller ruled on each and all were fixed. Fix report:
`final-fix-report.md` beside the review.

| # | Question | Ruling | Cost if wrong |
|---|---|---|---|
| I1 | `maxPick` cut the picker's list before covered items were removed, so once the first `maxPick` items were covered no later item could ever be granted (Review Focus 1 and `odd_choice_lists` pinned the wrong rule). What is `maxPick`? | It limits how many items one answer may pick (the elicitation schema's `maxItems`), not the list length. The list is read up to its `maxRows`; covered items are removed before any limit; at most `maxPick` items start ticked; the card (`choice_picker.dart`) disables further ticks at the limit, with the line "You can choose up to N items." ("You can choose 1 item.") when the list is longer; Rust refuses an answer with more than `maxPick` picks (`choose at most N items`). `UiApproval.max_pick` (0 on other cards) carries it to the card. Plan Review Focus 1 and the `device::choices` line corrected. | A source with a large list shows a long card; 6b's calendar caps it at `maxRows`. |
| M1 | Settings described a non-root `/net` prefix grant as the whole host. | Below the site root the sentence names the URL: "Open pages at `<url>` and below", "Send requests that can change things at `<url>` and below". `request_grant`'s result: " If they allowed only that page, it and the pages below it are allowed; other URLs still need approval." | Copy only. |
| M2 | `DeviceRead` rows carried no conversation or thread. | They carry the live call's (`Broker::call_attribution`). | None. |
| M3 | A picker card answered from the notification would allow items the user never saw. | A picker card's notification offers no Allow: `notification_json` sends `onceAllowed` (and `siteAllowed`) false for it, so only Deny shows; the user allows on the card. | One more tap to allow a picker card. |
| M4 | "This conversation" on `request_grant` cards, which ask for hooks and background tasks that no `conversation` grant covers. | Hidden (`conversation_allowed` false), as Once is; an answer with that scope is refused ("request_grant asks for hooks and background tasks, which a This conversation grant never covers: allow it for 1 hour or always."). | A user who wanted a conversation-only grant from `request_grant` cannot have one; it would never have applied. |
| M5 | `request_grant` for a once-only source (share) filed a card no answer could allow. | Refused at the gate, verdict `invalid`, detail "`<source>` is allowed one use at a time, on its card: request_grant cannot ask for it". | None. |
| M6 | `refuse_socket` audited `read` with no attribution for every hop. | It audits the hop's verb (`GET`/`HEAD` read, else call, case-insensitive) and the live call's conversation and thread. | None. |
| M7 | Leftovers. | `broker/site.rs` module doc no longer names `Target::Subdomains` or `net:` origins; "try again in 1 minute" is singular; `scripts/test.sh` formats `ui/integration_test` too (generated files still excluded). | None. |

## Design defects found

1. "Architecture spec updates" are placed at the end of 6b, while 6a changes §7.3 completely (P18).
2. The grants column `match` is an SQLite keyword (P4).
3. The declaration fields cannot express share's byte cap, notify's title rule and conversation id, share's `title`
   dependency or notify's rate text (P7).
4. The lint requires `notes` on every list, while notes and list checks are 6b (P8, P32).
5. "Refuses Durable's hidden root conversation" would refuse hooks and background calls (P10).
6. "Source text, compacted" cannot give equal text from the gate and the host call for non-MCP args (P3).
7. The design's notice and lasting rules omit today's `card_only` for open links (P19).
8. B47 (device-backed tools return pure JSON) conflicts with "Share, notify and open", whose built-ins keep their
   texts in 6a (P30).
9. An empty choices list has no defined outcome (P31).
10. The frame's hook runs before `fit-images`, `image-budget` and `stamp`, which may change `output` after it (P33).
11. The design's typed errors name no transport over the host-call boundary (P29).
12. The `.` label boundary let a domain grant cover a trailing-dot host, a different registrable name (H2, as
    corrected in Task 11): the boundary applies only when the request's host does not end in `.`.
13. A lasting picker Deny (P12) would be a deny grant at the family root, revoking covered items, against B34's
    "the picker only adds" (H20): a picker's Deny is always a lease.
14. P32's closed `shown.json` contradicts "the result schema describes, it does not filter" (H6).
15. "The 6a/6b line" lists flow steps "1–6 and 8", while "The result contract" (step 7) is 6a; the plan builds 1–8
    without lists (H26).

## Owner items and backlog

- **The `pidroid.app` vendor domain** (B44; DESIGN "Owner questions" 1): the owner approved it on 2026-12-10 and will
  likely acquire the domain; switch before public release if not. Carried for 6b, whose calendar schemas use it.
- **The Play channel** (DESIGN "Owner questions" 2): decides how soon the `READ_CALENDAR` Play items need checking.
  Carried for 6b.
- **ical4j vs a hand-written RRULE parser** (owner, 2026-12-10): 6b checks ical4j's size and Android 16 compatibility
  first.
- **`pidroid-cli` interface change** (Task 9): `grants set <verb> <path> (allow|ask|deny) [--exact] [--scope
  1h|always]`; `--path` removed; list and restore output in verb/path fields. A dev tool, but its shape changed
  without a plan task.
- **Flake: `mcp_config::token_binding_origin_and_header`** (load only). `McpState::report` (`core/pidroid-core/src/
  mcp/mod.rs`) records a runtime status with no generation check against `forget`'s generation bump, so a stale
  "failed" status naming the placeholder can show briefly. Fix: generation-aware status reports (JS and Rust).
- **Flake: anytype `lifecycle::revoke_files_approval_notice_once`** (load only; cause unverified). Likely a first
  connect before the link was ready with nothing re-triggering it.
- **`dart format --set-exit-if-changed lib test`** trips on the generated `host_api.g.dart` (Task 10): exclude
  generated files in ad hoc commands; `scripts/test.sh` already does.
- ~~**Task 7 minor: `maxPick` before covered — MUST FIX BEFORE 6b.**~~ Fixed in the final review fix wave (I1).
- **Non-pristine test output** (Task 13 run): the Flutter `tap()` hit-test warning from `ui/test/catalog_test.dart:69` (pre-6a, since `afdbd3d`; the test passes), Gradle's "Deprecated Gradle features were used in this build" notice and npm's `node-domexception@1.0.0` deprecation warning. None fails a run; the first is a test that taps an
  offset its widget does not hit (fix the test's tap target); the other two need upstream or build-script updates.
- ~~**Task 3 minor: `grant_sentence` "Open pages on `<host>`" for a non-root `/net` prefix grant — MUST TRIAGE.**~~
  Fixed in the final review fix wave (M1).
- **Restore drops "This conversation" grants** with 1 hour ones (`export.rs` keeps only `always`); the final review
  left it to the controller. Ruling: accepted, as a restore is a fresh start; the owner may want conversation grants
  kept since conversations are. Cost if wrong: the user re-allows per conversation after a restore.
- **Flake: anytype `tier_change_while_ready_moves_endpoint`** (load only; final fix wave run). Passes alone and in
  two full reruns.
- **`/device/open` grant sentence below a site root** ("Open links on `<host>` in other apps") overstates the grant
  the same way M1 did for `/net`. Deferred to 6b, which gives open links typed wrappers. Cost: broader Settings
  wording than the grant until then.
- **Picker notifications posted by an older build** could still send "Allow once" (default ticks, now capped). No
  older builds exist (pre-release policy), so no Rust refusal was added.
- Re-review minors (deferred): `maxPick` 0 would disable every picker row (fails safe; declarations always carry a
  limit); `HostBridge.kt:56` doc comment omits `siteAllowed`.
