# PiDroid v2: Capability-Based Permissions, a Design Exploration

- **Date:** 2026-11-25
- **Status:** exploration for discussion with the owner. No code changes follow from it until the owner decides.
- **Asked by:** the owner, after Ruling O4: "Can we implement permissions using capabilities rather than grant databases? Or are we constrained by Pi Durable's storage interface?"
- **Related:** [architecture design](2026-11-24-pidroid-v2-architecture-design.md) §6, §7.2–7.4, §7.7–7.8, §9; [owner decisions](../decisions/2026-11-24-pidroid-v2-owner-decisions.md) OD-8, OD-13, OD-14, OD-21; the Phase 1a ledger (`.superpowers/sdd/2026-11-25-pidroid-v2-phase1a-core-foundation/progress.md`), Rulings V2, W2, B1–B3, O3–O7.

## 1. Short answer

**Pi Durable does not stop us.** Nothing Rust relies on for authority has to live in Durable's storage, and nothing should: `harness.db` is written by untrusted JS. What Durable does constrain is *where a capability can live*. Tool arguments are written by the model and journaled, so they must stay paths and URLs. Anything in the journal is attacker-controlled and outlives the process. Rust handles therefore have to be re-derived after every restart.

**Capabilities buy little inside the agent runtime.** Under OD-13 the whole runtime is one principal: every extension shares one heap, so any handle one piece of JS holds, any other piece can reach. Unforgeable handles cannot narrow authority within that heap. They help in three places:

1. **Inside Rust**, as the way paths are resolved. Folders are resolved beneath an open directory, `openat`-style, instead of by prefix matching. Readers and watches are derived from a grant and die with it. This structure removes most of the bug classes the reviews found.
2. **Between runtimes.** The agent runtime, the codemode sandbox and extension-test runtimes are separate engines that Rust creates, so Rust can give each its own authority. That is a real boundary.
3. **Per extension, as an advisory layer** (OD-14). It is partly cheap: yes for the `pidroid:*` modules and `db`, no for files and `fetch`.

**Recommendation: Option B, "grant roots".** Keep a small, positive-only grant set in Rust: folders, origins and device ops, scoped `always` or time-boxed. Resolve every path beneath a grant's root directory. Tie every derived handle to its grant. Replace the per-host-call `once` grant with a lease that lasts for one tool call. JS and Durable keep paths and URLs. Most of the change is in Rust, and the result is smaller than today's code. See §8.

## 2. Where we are

Today, untrusted JS calls host functions with absolute VFS paths and URLs. `Broker::authorize` (`core/pidroid-core/src/broker/mod.rs`) normalizes the request, looks up live grants in `policy.db` (`broker/grants.rs`), and decides allow, ask or deny. A `once` grant is consumed by an `UPDATE … SET consumed = 1` in the same transaction. Approvals (`broker/approvals.rs`, `runtime-js/src/builtins/approvals/index.ts`) park the tool call in a `beforeTool` hook on `ApprovalSignal`. The trusted UI's answer mints a grant, and Rust then delivers the signal. The permission code in the core is about 1,850 lines in `broker/`. On top of that, permission logic is threaded through `vfs/` (1,700 lines) and `egress/` (1,600 lines).

The bypasses the reviews found share two root causes:

| Finding (ledger) | Root cause |
|---|---|
| Rename or remove a parent past a deny below it (Task 9, Ruling V2) | **Negative grants nested under positive ones.** Every directory operation must look below itself (`check_below`). |
| `listFiles` lists past a deny below (Task 10, Ruling V5) | Same |
| A watch survives a later deny (Task 11, Ruling W2: a recheck on every poll) | **Derived objects not tied to the authority that made them.** Readers have the same gap ("readers outlive grant revocation", deferred). |
| A `once` grant spent on a refused call: placeholder refusal (12b), failure after authorize (Task 9), multi-target watch (Task 11) | **`once` counted in host calls,** while the user approved a *tool call*. |
| A chunked write spends a `once` grant on the first chunk (13a, Important 2) | Same. O5 removes the chunking, but not the mismatch. |
| A `once`-granted watch ends at its first poll; `Exact(None)` ask outranks a minted allow and asks again (Task 8) | Same, plus precedence rules |
| Mid-path symlink TOCTOU by an external actor (Task 9, deferred) | **Paths checked as strings, then opened from the mount root.** |

Ruling O3 already removes the first root cause: a folder grant covers its whole subtree, and there are no deny or ask grants below an allowed folder. This document asks what removes the other two.

## 3. What "capability" could mean here

### 3.1 Three readings

**Object capabilities (ocap).** Authority *is* an unforgeable reference: whoever holds it can use it, and there is no ambient lookup. JS would hold handles (`dir#7`, `origin#3`) and pass them to host calls, such as `vfs_open(dir#7, "notes/a.md")`. Rust resolves everything beneath the handle, the way `openat(dirfd, rel)` does with `RESOLVE_BENEATH`. A handle is attenuated by deriving a narrower one (`dir#7/notes`, read-only), and revoked by severing it, which kills everything derived from it.

**Capability tokens.** Rust signs `{scope, ops, expiry, nonce}` with an HMAC key it keeps. JS carries the token and Rust verifies it statelessly. Tokens are bearer credentials: copying one copies the authority.

**Durable-native.** Build authority from Durable's own concepts: documents holding grants, signals as permission slips, `callers`/`modelTools` restricting which tools may be called, or a per-conversation `env`.

### 3.2 The fact that decides most of this

OD-13: *all* JS in the agent runtime is untrusted, and every extension shares one QuickJS heap. A malicious extension can patch shared prototypes, wrap Durable's registry, or read other extensions' closures. So:

- A handle held by *any* JS in the agent runtime is effectively held by *all* of it. Ocap inside the runtime cannot be more precise than "what the runtime holds", which is what the grant table already expresses.
- "Unforgeable" matters only in one case: a handle must not grant *more* than Rust gave the runtime. A per-runtime table of Rust-side indices achieves that trivially.
- Separate engines (§7.8 sandbox runtimes) are separate principals. There, capabilities are a real boundary.

### 3.3 Concrete examples

| Domain | Ocap form | Token form | What the runtime sees in Option B |
|---|---|---|---|
| Files | `root#3` = an open dirfd for `/files/notes`, ops `rw`. `vfs_open(root#3, "a.md", write)`. Readers and watches are children of `root#3`. | `cap:v1:fs:/files/notes:rw:exp=…:mac=…` passed with each path | Plain paths. Rust maps `/files/notes/a.md` to the narrowest live root containing it, then `openat2` beneath that root's dirfd. |
| Network | `origin#5` for `https://api.x.com`; `fetch(origin#5, "/v1/q")` | a token per origin | Plain `fetch(url)`. Rust looks up the origin grant on every hop, as today. |
| Secrets | The placeholder `pidroid-secret:anthropic` already behaves like a capability: useless outside its binding's header and origins. | — | Unchanged. The binding *is* the capability, so the separate `secret:<name>:inject` check can go (§5.5). |
| Model | `model#1` = provider config + budget meter | — | Unchanged: `model:<provider>` follows the configured provider, and the budget is enforced in Rust. |
| Database | The facade connection opens exactly one file (§7.4). This is already an object capability. | — | Unchanged; per-extension instances later. |
| Device | `share#9`, minted by an approval for one share of one `content://` URI | a one-time token | `device_call("share", args)`. An approval mints a lease for exactly those args (§5.3). |
| MCP | `mcp#2` per server tool | — | `mcp:<server>/<tool>` grant or lease, as today |

## 4. Constraints from Pi Durable 1.6.0

Sources: `runtime-js/node_modules/@earendil-works/pi-durable/README.md` (Persist and Resume, Signals, Tools that park, Gates before a tool runs, Code Mode, Environment, Your Own State) and `dist/harness/types.d.ts`.

### 4.1 What Durable persists, and who controls it

| Persisted in `harness.db` | Written by | Trust |
|---|---|---|
| Transcript entries, including `pi.assistant` tool calls with their **arguments** | model output, committed by Durable | untrusted (the model is prompt-injectable) |
| Task records: checkpoints, park state, signal values, restart counts | Durable, extensions | untrusted |
| `api.memo()` values, extension documents (`defineDoc`), codemode `store()` | extensions, scripts | untrusted. **Extensions can hold state across restarts here.** |
| Codemode journal: each result a script received, plus a fingerprint | the codemode tool | untrusted |
| Signal values | anyone with a task id: "Nothing checks who sends a signal" | untrusted |

The storage facade hands all of this to the runtime, and §7.3 already accepts that "the runtime can rewrite its own Durable state". **So nothing in `harness.db` can carry authority.** It may carry *designations*: a path, a URL, an approval id. Rust checks those against its own state.

### 4.2 Replay and parked calls

- **A parked call runs no tool code across a restart.** On wake, or on reopen, *every `beforeTool` hook runs again from the top*, then `execute()` runs with the same journaled arguments.
- A `replay: "safe"` tool interrupted before its result was committed reruns `execute()`. An unsafe one ends `interrupted`, and `afterTool` still sees that result.
- Codemode reruns the script deterministically and feeds it the journaled results.

Consequences:

1. **Handles never need to survive a restart.** Model-written arguments contain paths, not handles. Any handle JS obtains is obtained *inside* `execute()` or the gate, and both rerun after a restart, so JS simply asks again. Numeric handles in a per-boot Rust table, re-minted from the durable grant set at boot, fit exactly. This is already how VFS readers and watches work.
2. **A handle must never enter the journal.** A codemode result containing `dir#7` would be replayed after a restart and point to nothing, or to something else. Handles stay inside one `execute()` and are never returned as tool output.
3. **Durable authority must live in Rust.** "The user approved this" must survive the window between the answer and the rerun of the gate. That needs durable Rust-side state: today's grants table, or Option B's grants and leases.

### 4.3 Handles versus signed tokens

| | Per-boot handle table | HMAC tokens in the journal |
|---|---|---|
| Survives a restart | No, and does not need to (4.2) | Yes |
| `once` / time-box | Rust state | A nonce table and the clock, **so Rust state anyway** |
| Revocation | Drop the table entry, and its children with it | A revocation list or key epoch, **so Rust state anyway** |
| Leakage | Meaningless outside the process | Bearer secrets in the transcript, the model's context and exports. The model can echo or copy them. |
| Export/restore | Nothing to export | The key stays in the Keystore and is not exported, so every journaled token dies on restore, and so do parked calls that hold one. |
| Fit with OD-21 | Invisible to standard extensions | Every tool and `ExecutionEnv` call must carry tokens |

Tokens would remove Rust state only for `always` grants, which are the easy ones. **Tokens are rejected.**

### 4.4 Durable's built-in tools take paths

`read`, `write` and `edit` call `ExecutionEnv` with paths resolved against the conversation's `cwd`. `HarnessOptions.env` receives the conversation id, the `cwd` and committed reads, but not the tool or extension. A pure-ocap design would need forks or wrappers of every built-in tool, and an `ExecutionEnv` keyed by handle. That breaks OD-21 ("standard Pi Durable extensions, no wrapper SDK").

Option B keeps the `ExecutionEnv` contract unchanged. `VfsExecutionEnv` (`runtime-js/src/vfs-env.ts`) still sends absolute paths. Rust does the root lookup and the beneath-resolution. Handles appear only where they already exist: readers, watches and the DB facade.

### 4.5 Durable-native ideas, judged

- **Grants as Durable documents:** no. They would sit in untrusted storage.
- **Signals as permission:** no. The sender is unchecked. Today's design already treats a signal as a wake-up only, and so does Option B.
- **`callers`, `modelTools`, `deferred`:** useful as *advisory* narrowing (codemode may not call X) and as approval-fatigue control. They are never authority.
- **A per-conversation `env`:** could give each conversation its own roots. The conversation id comes from JS, so this is advisory too, and it would also conflict with §7.3's "no conversation tag in v1".

### 4.6 Codemode, the sandbox runtime and extensions

- **Codemode (Phase 2, §7.8 Option B):** a separate native QuickJS runtime on its own thread. Its only authority is the tool relay. Every `tools.x()` becomes a nested tool call in the agent runtime and passes through the same gate. Inside a nested call, a missing capability fails and never parks (§7.3 step 7). **The sandbox holds zero capabilities.** That is ocap by construction, enforced by Rust, because Rust installs the sandbox's host functions.
- **Scratch computation:** if it ever needs files, give it one derived root, for example `/workspace/scratch/<run>` read-write. This is a real capability: a separate engine with no other host functions.
- **Extension tests:** mocked `pidroid:*` modules, plus a temporary root.
- **Extensions in the agent runtime:** one principal (§3.2). See §7.4 for OD-14.

## 5. Approvals in Option B

### 5.1 Flow (unchanged where it matters)

```text
tool call ──beforeTool gate──► Rust: broker_check(task, tool, declared requests)
                                 │ allow → run       deny → block      ask → approval row
                                 ▼
             park on ApprovalSignal(approvalId)   (Durable task record: a designation only)
                                 │
 trusted card ──approval channel──► Rust: answer(approvalId, allow, scope)
                                 │   scope always / 1h → mint a GRANT  (durable, Rust)
                                 │   scope once        → mint a LEASE  (durable, Rust)
                                 ▼
             Rust delivers the signal → gate reruns → Rust sees the grant or lease → execute()
             host calls inside execute() are matched against grants and leases by Rust
             afterTool → broker_task_ended(task) → the leases of that task end
```

The gate is flow control, and the signal is a wake-up. Authority is created only on the approval channel and lives only in Rust, as today.

### 5.2 Where minted authority lives

`policy.db` keeps two small tables, or the equivalent in one sealed file if the owner wants O7's treatment for these too (open question 3):

```text
grant(id, runtime, kind, target, ops, expires_ms?, source)   -- positive only
    kind: folder | origin | device | mcp | model
    target: "/files/notes" | "https://api.x.com" | "share" | "srv/tool"
    runtime: agent | sandbox:<kind>                -- per-runtime views (§4.6)
    ext: NULL in v1; extension name later (advisory, OD-14)
lease(id, approval_id, task_id, request_json, expires_ms)
```

At boot, Rust reads the grants and opens one dirfd per live folder grant, plus one per mount for the mount defaults. Those are the **roots**. Readers, watches and database connections are **derived handles**. Each records the id of the root it was opened through.

Modes stay as *configuration per capability*, not as rows: the §7.3 defaults table, with the user able to set `fs:/files:write` to deny, or an origin to "never ask". Under O3 a deny never sits under an allow of the same capability, so the evaluation is:

```text
mode(cap) == deny               → Denied
some live grant covers request  → Allowed  (folder: the narrowest root containing the path)
some live lease == request      → Allowed
mode(cap) == allow              → Allowed  (mount default; the mount's own root)
otherwise                       → Required (ask)
```

There is no precedence between grants, and no "any deny wins" search.

### 5.3 `once` becomes a call lease

The card asks about a *tool call*: "write `/files/a.md`". So `once` should mean that tool call, not one host call.

- A lease matches **exactly** the card's parameters (an exact path, method and URL, or device args), like today's `Exact` target.
- It ends when its task ends: on `afterTool` through `broker_task_ended`, which Ruling B2 already wires up, and on abort or cancel. It also ends at a hard TTL, as a backstop against a runtime that never reports the end (open question 2; a strawman is 10 minutes).
- Within its life it covers every host call matching its parameters: chunked writes, a retry inside `execute()`, a write followed by a rename onto the same path, and redirect hops already covered by B3's rules.
- A refused or failed host call spends nothing, because nothing is spent.

Rust cannot verify which task a host call belongs to, since the runtime is one principal. So a lease is usable by any JS while it lives, as a `once` grant is today. **The exposure moves from "one host call, any time until used" to "matching calls for the life of one tool call, at most the TTL".** For an exact path or URL, that is the trade the owner should confirm.

### 5.4 Time-boxing, attenuation and revocation

- **Time-box:** `expires_ms` on the grant. An expired grant closes its root and its derived handles. The `ManualClock` tests carry over.
- **Attenuation** is a Rust-side operation used by trusted code only. Examples: the loader giving an extension's module instance a sub-root (later), and sandbox creation giving scratch code `/workspace/scratch/<run>`. JS never attenuates. Attenuation by JS would be advisory at best (§3.2), and it is not needed in v1.
- **Revocation:** revoking a grant marks its root dead. Every derived handle checks its root's liveness on its next use: a reader read, a watch poll or event, a DB statement. It then fails with `permission_denied`, and the event is audited once. This replaces W2's per-poll re-authorization and closes the "readers outlive revocation" gap with one mechanism. Mount-default roots are revoked by changing the mode.

### 5.5 What the user sees

Settings → Access lists what is outstanding, from Rust data:

| Runtime | Grant | Ops / scope | Expires | Live handles | |
|---|---|---|---|---|---|
| Agent | `/files/notes` | read, write · always | — | 2 readers, 1 watch | Revoke |
| Agent | `https://api.x.com` | always | — | — | Revoke |
| Agent | lease: write `/files/a.md` | once (call `apr_3f…`) | 9 min | — | Cancel |
| Sandbox: codemode | — | relay only | — | — | — |

Revoking takes effect at the next use of anything derived from the grant. The audit log (§7.3) records the mint, each use with its grant or lease id, and the revocation.

Secrets drop their separate `secret:<name>:inject` check (`egress/mod.rs`, `authorize(&inject)`): the binding already says where a secret may go, and the default grant is "allow toward the binding's origins", so the check only duplicates the binding.

## 6. Options

### Option A: full object capabilities

JS holds handles for folders, origins and device ops. Host APIs take `(handle, relative)`. Approvals deliver new handles to the parked call. Per-extension handle sets are passed into each module instance.

- **Fit:** poor.
  - Durable's tools and `ExecutionEnv` take paths (4.4).
  - pi-ai and extensions call global `fetch(url)`.
  - Handles cannot ride in the journal (4.2), so an approval's handle has to be re-fetched after every restart by a lookup keyed by approval id. That lookup is a grant table under another name.
  - It breaks OD-21 portability.
- **Security gain:** none inside the agent runtime (3.2). The same gain between runtimes is available in Option B.
- **Migration:** a rewrite of `vfs-env.ts`, the tool declarations in `approvals.ts`, a `fetch` wrapper, forks or wrappers of the built-in tools, every host-call signature, and the conformance tests. Weeks, plus ongoing divergence from upstream Durable.
- **Complexity:** high, and it lands in JS, which we do not trust anyway.

### Option B: grant roots (hybrid), recommended

This is §5: a positive-only grant set in Rust, per-runtime views, roots as open dirfds, paths resolved beneath roots, derived handles tied to their root, and `once` as a call lease. JS keeps paths and URLs.

- **Fit:** good. It matches §7.3's model ("every side effect is a capability checked against grants Rust stores") and reads it literally. It keeps OD-13, OD-21 and O3. Spec edits: §7.3 step 4 (`once` = the call), the defaults table (drop `secret:*:inject`), and §7.4 (resolution beneath roots).
- **Migration from the current code** (Rust core only; the JS side is unchanged):
  - `broker/grants.rs`: positive grants, no `Target::Exact` precedence or `decide()` ranking; leases replace `consumed`.
  - `broker/mod.rs`: `evaluate` becomes the five-line rule above; `covered_by` checks lease or grant liveness.
  - `broker/approvals.rs`: `answer()` mints a grant or a lease; `broker_task_ended` ends leases.
  - `vfs/path.rs` and `vfs/ops.rs`: `validated_path` and `check_below` give way to the root lookup plus `openat2(RESOLVE_BENEATH | RESOLVE_NO_SYMLINKS)`, via `rustix` or `cap-std`, with a component-wise `O_NOFOLLOW` fallback.
  - `vfs/watch.rs`, `vfs/readers.rs`: a root id plus a liveness check replace W2's recheck.
  - `egress/mod.rs`: drop the inject check; leases instead of spent `once` grants.

  Net code shrinks. Estimate: 3–5 implementer tasks, comparable to the O3 rework the plan already has to do, plus tests rewritten around leases.
- **Complexity:** lower than today. There are no negative grants, no below-checks, no consumption races, and one revocation mechanism.
- **Risk:** whether `openat2` passes Android's app seccomp filter on API 36 is unverified (open question 5). The fallback resolves one component at a time with `O_NOFOLLOW`, which `cap-std` already implements.

### Option C: keep simple folder grants (O3 as ruled)

Remove `check_below` and nested precedence, keep `policy.db` grants with a `once` consumed per host call, and keep W2's per-poll watch recheck and the prefix checks on canonical strings.

- **Fit:** good. It is what the spec says today.
- **Migration:** smallest. It is the O3 rework only.
- **Complexity:** medium. The `once` mismatch stays, and each new host function must remember to spend or not spend a `once` correctly. That is the class of bug reviews keep finding. Derived handles still need per-feature revocation logic (watch: W2; readers: none yet). The symlink TOCTOU stays deferred.

### Side by side

| | A: full ocap | B: grant roots | C: folder grants |
|---|---|---|---|
| Durable/OD-21 fit | Poor | Good | Good |
| Changes JS | Much | None | None |
| Rust code vs today | Rewritten | Smaller | Slightly smaller |
| Migration | Weeks | 3–5 tasks | ~1–2 tasks (O3) |
| Negative grants below an allow | None | None | None (O3) |
| `once` semantics | Handle per approval | Call lease | Per host call |
| Revoke derived handles | By construction | By construction | Per feature |
| Symlink TOCTOU | Closed | Closed | Open (deferred) |
| Per-runtime authority (codemode) | Yes | Yes | Must be added |
| Per-extension (OD-14) | Advisory | Advisory, a later column | Advisory, later |

## 7. What gets simpler and what gets harder

### 7.1 The bug classes

| Bug class | B | C |
|---|---|---|
| Rename or remove a parent past a deny below | Gone: no denies below; an operation needs one root containing both ends | Gone with O3 |
| Listings past a deny | Gone | Gone with O3 |
| Watches and readers outliving revocation | Gone: liveness of the root on each use | Watches: W2 recheck; readers: open |
| `once` spent by refused or failed calls | Gone: leases are not spent | Remains; each call site must order its checks correctly |
| Chunked or multi-call tools spending `once` | Gone | O5 fixes writes; any other multi-call tool repeats the bug |
| A minted grant losing to an `Exact` ask | Gone: no precedence | Mostly gone with O3 |
| Mid-path symlink race | Closed by `openat2` | Deferred |

**Harder in B:**

- Lease lifetime is a new concept: it needs a TTL and the end-of-task wiring.
- "Narrowest root containing the path" must be computed on canonical paths. Mount roots always exist, so there is always an answer.
- Opened dirfds count against the per-process fd limit: one per live folder grant. Folder grants are few, but a cap is needed (strawman: 64).

### 7.2 Audit

- **B:** every allowed use names its grant or lease id; every derived-handle failure names the revoked root. "What did this approval authorize?" is answered by one id join.
- **C:** the same for direct calls (`Authorized.grant_id` exists). Derived handles are untraceable.
- **Both:** the `ext` column remains advisory.

### 7.3 Export and restore

- **B:** export `always` grants (as P6 already does) and nothing else. Leases, roots and handles are per-call or per-boot, and restore re-opens the roots.
- **C:** the same.
- **Tokens (rejected):** would have broken every parked call at restore.

### 7.4 Multiple extensions (OD-14)

- **Nearly free for `pidroid:*` and `db`.** The loader creates each extension's module instance and binds its host functions with the extension name in a Rust closure. Adding an `ext` column to grants and a per-extension view there costs little.
- **Not free for files and network.** Built-in tools reach files through a shared `ExecutionEnv` whose factory never learns the tool or extension (4.4), and `fetch` is global. Per-extension scoping there needs the gate to tag the call with the tool's extension and pass the tag along. That is JS-supplied, hence advisory.
- **Advisory either way,** because of the shared heap. B makes the advisory layer a column and a filter, not a new mechanism.

### 7.5 Codemode

- **B:** each sandbox runtime has its own view: empty for codemode, one scratch root for scratch code, a temporary root for tests. Nested calls go through the agent runtime's gate and leases. A nested call never parks; it fails with `CapabilityRequired`.
- **C:** the same behaviour, but "the sandbox has no grants" is a property of which host functions the sandbox gets, not of the policy model. Scratch code with file access would need a new special case.

## 8. Recommendation

**Adopt Option B, staged so that each step is useful alone:**

1. **Positive-only grants and the simplified evaluation.** This is the O3 rework, written in B's shape.
2. **`once` as a call lease.** It replaces `consumed`, and the 13a write fix stops depending on O5.
3. **Roots and beneath-resolution.** Dirfds plus `openat2`, and derived handles tied to their root. This replaces W2 and `check_below`.
4. **Per-runtime views.** Only when the Phase 2 sandbox arrives.
5. **The `ext` column.** Only when OD-14's advisory layer is wanted.

Steps 1–3 replace Tasks 8, 9 and 11's permission logic in the plan-1a rework and unblock 13b (`request_grant`) and 14 (grant CLI) in their final shape. If the owner wants the least change now, take step 1 alone (that is Option C) and revisit 2–3 before Phase 2. The cost of waiting is more `once` and revocation fixes in the meantime.

Do not adopt tokens or JS-held handles. Durable's journal is untrusted, the runtime is one principal, and standard extensions expect paths. Together these mean a capability can be real only inside Rust and between runtimes.

## 9. Open questions for the owner

1. **Is "capabilities inside Rust, paths at the JS boundary" what you meant?** Or did you want JS-visible handles, Option A, for a reason this document misses, such as portability of extensions to other hosts?
2. **`once` = one tool call.** Do you accept that an approved call may make several matching host calls until it ends? What hard TTL should a lease have (strawman: 10 minutes)? Should a parked-and-approved call that never runs lose its lease at the TTL, or at the next restart?
3. **Where do grants and leases live?** Keep them in `policy.db` beside audit and approvals (least change). Or move them to one sealed file like secrets (O7) and keep `policy.db` for the audit log only?
4. **Folder grants: which ops?** Read-only and read-write only, or separate `create`/`delete`? (Strawman: read and read-write.)
5. **`openat2` on device.** Should we verify on the run.cloud API 36 emulator before committing to it, or build on `cap-std`'s fallback from the start?
6. **Origin "never ask".** Is a deny for an origin a real deny, or only "stop showing me cards" (a `Required` that never creates an approval)? The two differ only in audit wording and the Inbox notice.
7. **Per-extension views (OD-14).** Is it worth reserving the `ext` column now, so the advisory layer is a filter later? Or leave it until there is a second third-party extension?
