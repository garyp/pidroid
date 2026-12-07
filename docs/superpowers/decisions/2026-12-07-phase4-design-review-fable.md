> Advice from a Fable subagent on the Phase 4 design draft. Advisory only: the controller rules at Phase 4 planning.

# Review of the Phase 4 design (Fable's advice, 2026-12-07)

Advice only; the owner decides. Reviewed: `docs/superpowers/specs/2026-12-07-pidroid-v2-phase4-release-readiness-design.md`
(`DESIGN`) against my triage (`docs/superpowers/decisions/2026-12-07-phase4-risk-triage-fable.md`) and the code.
Paths are relative to `/home/user/pidroid`; `CORE` = `core/pidroid-core`; `APP` = `ui/android/app`.

**Checked and not checked.** I read the whole design and the code cited below. I ran no tests and measured nothing.
I did not re-read any Android or Play page: statements about Android behaviour are the design's own reading or my
memory, and are marked "unverified". Dollar figures are rough (about 4 bytes a token, $3 to $15 per million input
tokens).

**Overall.** The design is sound and better than my triage in several places. I would change five things: move the
lifecycle probe (M5) to the front, raise the license to a blocker, make W4's no-go an owner decision that M1 alone
cannot trigger, shrink W5 to the one method that exists, and narrow the overlay filter to the time a card shows.

## 1. Ordering: what I would move

| Move | Why |
|---|---|
| **W4's M5 (lifecycle and importance) to the very front, as a one-day probe** with an empty isolated service bound from `AgentService`. | M5 is the only metric that is a true no-go, and it needs none of the transport. The design measures it only after `RemoteFactory` "turns a turn", which is most of Part B. The existing template is also wrong for this job: `CodemodeClient` binds with `BIND_AUTO_CREATE or BIND_NOT_PERCEPTIBLE` (`APP/src/main/java/app/pidroid/codemode/CodemodeClient.kt:75-77`, same in `convert/ConvertClient.kt:277-279`), which puts the child *below* the app's importance so the low-memory killer takes it first. A `RuntimeClient` "like `CodemodeClient`" (`DESIGN` L395) would inherit that. |
| **W15 license: P2 to P0 (owner decision), notices to P1.** | There is no `LICENSE` at the root (checked). Without one, strangers have no right to use the code, and an APK that bundles pi-ai, QuickJS and Flutter without their notices breaks their licenses. It also gates the SIWC open-source route (W5) and `deny.toml`. The decision costs the owner minutes; only its lead time matters. |
| **W3's fixes in parallel with W1, not third in the build order.** | They touch `CORE/src/mcp`, `ui/lib/trusted` and Kotlin; W1 touches the runtime crate. No overlap. They are the fixes most likely to matter to a real user and they need no measurement. If the work must be serial, the design's order is right (the measurement decides the largest block). |
| **W8: run `cargo deny` and `npm audit` once in the first days**, keep the gate at phase end. | The first run is where findings appear, and dependency bumps should land before the suite sets its baselines, not after. |
| **W9 with W2**, in the same change. | The manifest assertion belongs to the moment `release` stops being `.dev`. |
| **W11: P1 to an owner item.** | The pages cannot be read from a cloud session (`DESIGN` L39) and Q9 is already ruled. The design's own checklist (L576-600) *is* the review; more agent time adds nothing. |
| **Class H's "cap on every path" test with W7; class D's manifest part with W9.** | A lower cap means nothing if one path skips `admit` (`CORE/src/gateway.rs:105`). Test and constant should land together. |

Keep as they are: W1, W2, W3, W5 at P0; W6 (C, D, F, G, H) at P1; W13, W16 at P2; W17.

## 2. The five departures from my triage

| Departure | Call | Reasoning |
|---|---|---|
| **W1 is not cheap** | **Accept, with a caveat on size.** | I was wrong that the codemode child can host it: the crate "must never depend on pidroid-core" (`core/codemode/Cargo.toml:12`) and the job loads the agent bundle (`CORE/src/ext/tests.rs:195`; `CORE/src/runtime/sandbox.rs:130`). But the split is thin: `runtime/`, `shims/` and `boundary.rs` are about 3,100 lines and refer to the rest of the core only for the bundle constants (`crate::agent::BUNDLE_*`, e.g. `runtime/mod.rs:294,346`; `runtime/quickjs.rs:694`), and `ext/tests.rs:192` is the only production `SandboxJob`. The cost is the Android service, the build script and the symbol checks, not the Rust move. |
| **Package id is settled** | **Accept.** | My mistake: OD-10 fixed it and `applicationId = "app.pidroid"` is already there (`APP/build.gradle.kts:95`). One addition: v1's keystore is public on `main` (`src-tauri/android/debug.keystore`, confirmed in the tree) and v1 used the same id, so the owner should register the name early. How developer verification treats an older public key for the same name is unverified. |
| **Daily cap 300, not 200** | **Accept.** | The request count is not the spend control; bytes are (`gateway.rs:105-122`; response bytes at `CORE/src/egress/mod.rs:488`). At a 100k-token context, 100 MiB binds after about 250 requests, so 200 against 300 changes little. Note what 100 MiB still allows: roughly 25 million tokens, tens to a few hundred dollars a day by model. The first-run line should not read as a promise about money. |
| **Cut diff: explicit "install without seeing N lines"** | **Accept; I withdraw "refuse".** | Install control is integrity, not security (`SPEC` L336), and a refusal blocks honest large extensions. Two amendments: (a) the skill card has the same cut (`ui/lib/trusted/skill_card.dart:107,149`) and skills are prompt content, so it needs the same rule; (b) today "Show all" only opens the lines already sent (`ui/lib/trusted/extension_card.dart:152-157`), so the user has no way to read the rest. Say so in Known limits. |
| **Per-method owner allowance for another product's id** | **Accept the rule; push back on the scope.** | The owner's later direction (2h rulings L126-133) overrides my "own id or compile out". But only one such method exists today: `oauth.rs` has one `client_id: Some(...)` (`CORE/src/providers/oauth.rs:54`), SIWC, and 2j is not planned yet. Phase 4 needs one decision on one method, not a three-value field and an allow-list checker. Build those with 2j. |

## 3. Open questions: rulings I would change

No change: Q1, Q2, Q3, Q6, Q9, Q10, Q12.

- **Q4 (sign-in identity).** Keep the allowance rule; drop `upstream_dynamic` as a class. Nothing in the repository
  shows that `dynamic_agent_client` is an id OpenAI issues for open clients; the code calls it "upstream's
  dynamic-registration id" (`oauth.rs:13-17`). A softer-sounding class invites allowing it without reading the
  terms. Two classes: PiDroid's own id, or not. Enforce the allowance in Rust (the method is absent from the table),
  not by hiding it in the UI, and record the terms link and date with each allowance.
- **Q5 (the split).** Three changes; details in section 5. (a) M1 alone never gives no-go. (b) No-go is the owner's
  call, as `SPEC` L799 says for narrow misses, not the table's. (c) M5 runs first.
- **Q7 (data policy).** Keep the ruling, change the test. A fixture of the *previous* Durable version tests data that
  no user has (`CLAUDE.md`). Instead capture a data-dir fixture at the release tag; that is what every later
  migration must open. Build only the backup-before-open now.
- **Q8 (cut diff).** Extend to the skill card (section 2).
- **Q10 (MCP default).** Add the server's `instructions` to what is pinned and shown on the server page. They reach
  the system prompt with no card (`runtime-js/src/builtins/mcp-http/index.ts:121-148`), and a change to them is the
  same rug pull as a changed tool description.
- **Q11 (arming and overlays).** Two changes:
  - Set `filterTouchesWhenObscured` only while a trusted card shows, as the design already does for
    `setHideOverlayWindows`. Set on the whole Flutter view (`DESIGN` L218) it drops every touch under any overlay
    (screen filters, bubbles) and, by the design's own reading (L33-34, unverified), blocks accessibility services
    that are not declared as tools from the whole app.
  - Re-arm only when the content changes without the user's tap. As written (L215-217), picking a duration disarms
    the buttons for 600 ms.

## 4. Over-scoped, and missing

**Over-scoped for a release with no users yet**

- **W5's machinery** (section 2): one method exists.
- **Class A as a matrix.** Nine sources times twelve exits reads as about a hundred cases. By the design's own
  anti-goal (L93-95) the mock model plays the injected model, so the source cannot change what Rust does. One test
  per exit, plus a few tests that a source's text enters the prompt only by a route the user chose, covers the same
  properties.
- **W10's previous-version fixture** (Q7 above).
- **W11 as agent work** (section 1).
- **The M3 and M4 gates** (section 5): guidelines under OD-18, treated as go conditions.

**Missing**

1. **When the release happens.** The design says Phase 4 "makes it fit to hand to strangers" but not whether the
   release follows Phase 4 or comes after Phases 5-10. If it comes later, W7's first-run text, W10, Known limits and
   the format freeze are early, and the suite goes stale. This is the first thing I would ask the owner.
2. **A suite rule for Phases 5-10, not only Phase 11.** Each phase that adds a host call, a capability or a device
   provider adds its class A exit and class E decoder test in that phase.
3. **The shipped artifact is never run.** `scripts/emulator-selftest.sh:92` builds only the debug APK; `scripts/test.sh:163-173`
   builds a release APK and inspects it but does not install it. With arm64-only releases (W2 step 6) the signed APK
   first runs on a stranger's phone unless the owner's Pixel checklist has a smoke run. Add it.
4. **An update test.** Install build n, create data, install build n+1 over it with the same key, and check the data
   opens. W2 and W10 both depend on this and nothing tests it. It runs on the emulator with a throwaway key.
5. **A private channel for vulnerability reports** (`SECURITY.md`, GitHub private reporting). W8 names a pinned
   issue, which is public. There is no `SECURITY.md` and no `.github` directory (checked).
6. **Child deaths that are not faults.** See section 5, point 4.

Checked and fine: backups are off (`APP/src/main/AndroidManifest.xml:36-37`; `res/xml/data_extraction_rules.xml`
excludes every domain), and the exported allow-list in W9 matches the manifest (L44, L74).

## 5. W4's go/no-go threshold

**The shape is right** (bands, batching before a verdict, provisional until the Pixel). 100 ms against my 150 ms is
fine: it matches `SPEC` L251, and above it the Pixel decides, not the table. Five problems:

1. **M1 measures the workload, not the split.** Turn T has 300 chunks; a real long reply has thousands, and the added
   time scales with crossings. 50 ms spread over a streamed reply of several seconds is also invisible to the user.
   Report the cost per crossing and add a long-reply turn. Gate on M2, on time to first token (not in the list) and
   on M5. M1 should send the work to batching, never to no-go.
2. **The table has holes.** M3 over +150 ms but Home under 1 s, and M4 over 60 MB, match no row. The baseline also
   already misses the spec's 300 ms boot guideline (394 ms; `SPEC` L799). I did not verify whether Home waits for the
   runtime at all; if it renders from stored surfaces without it, M3 says nothing about Home.
3. **M2's p95 difference is noisy** on a shared cloud emulator with two runs. Require the median and the p95 to
   agree, in both runs, before reading it as a miss.
4. **M5 is too weak and one rule is wrong.** Ten minutes with the screen off does not reach Doze; force it
   (`dumpsys deviceidle force-idle`). And the design counts every child death toward `restartLimit` "as today"
   (L397-398). That limit is 10 (`runtime-js/src/harness-adapter.ts:187`) and exists for tasks that crash the
   runtime. An isolated child killed by Android while idle is not a fault; ten of them would stop a healthy task.
   Deaths with no turn in flight must not count.
5. **The stakes are uneven.** A no-go ships an in-process runtime to strangers until Phase 11, with every key in
   reach of an engine bug. The misses that lead there are guidelines (OD-18). So: only an M5 failure on the Pixel is
   an automatic no-go; every other miss goes to the owner with the numbers.

One honest note on cost: the probe needs most of Part B's transport, so "measure, then decide" is closer to "build
two thirds, then decide". That is acceptable, and it is another reason to run M5 before the rest.
