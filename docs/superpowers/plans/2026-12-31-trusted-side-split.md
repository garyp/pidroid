# Trusted Side Split and First Slices Implementation Plan (pid-v8co)

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking. Also superpowers:test-driven-development for each task and superpowers:requesting-code-review before each merge.

**Goal:** Everything that decides a permission runs behind one message interface, first in a Rust crate of its own, then in the trusted JavaScript process.

**Architecture:** The kernel (`pidroid-core`) turns what happens into an event of plain data. The trusted side reads through kernel services and answers with a verdict and the writes to make. The kernel checks that nothing moved meanwhile, commits, and acts. Step 1 (tasks 1 to 6) builds this in Rust; step 2 (tasks 7 to 12) puts JavaScript behind the same messages and deletes the Rust.

**Tech Stack:** Rust (serde, rusqlite), TypeScript on QuickJS in the isolated `:trusted` process.

**Spec:** `docs/superpowers/specs/2026-12-28-trusted-side-design.md` (sections 4, 5, 6, 8), with `docs/superpowers/references/2026-12-29-trusted-side-paper-review.md`. "Design 4.x" below means that spec.

Read at 4f54459a. Nothing was run. Paths without a root are under `core/pidroid-core/src/`. Tasks 1 to 5 are planned in detail. Tasks 7 to 12 are planned at task level, because their detail depends on the messages as built; each gets its own plan after task 5. Task 6 waits for features that change its code.

## 1. Decisions for the architect

**What is built**

1. **Two new crates.** `core/trusted-iface` (`pidroid-trusted-iface`: messages, normalized paths and their matching; depends on serde and serde_json only) and `core/trusted` (`pidroid-trusted`: the trusted side; depends on the first, serde, serde_json and sha2, for card ids). `pidroid-core` depends on both and calls the second through one trait. Neither depends on `pidroid-core`; `tests/crate_rules.rs` proves it.
2. **Reads and writes are SQL statements with parameters**, not a typed function per query. The trusted side is trusted, so a list of allowed queries would defend against nothing (design section 5), and with statements a later change to the trusted code needs no kernel change. An SQLite authorizer, in every build, keeps the kernel's schema and transaction out of reach of a mistake: a read may select, read and call functions; a write may also insert, update and delete rows, but not in SQLite's own `sqlite_*` tables. Everything else is refused (`COMMIT`, `SAVEPOINT`, `ATTACH`, `PRAGMA`, `CREATE`, `DROP`, …). A read must also be read-only by SQLite's own check, because `VACUUM` never reaches an authorizer; as a write it fails inside the commit's transaction. Nearest existing mechanism: the `sql_*` host functions (`storage/mod.rs`); not reused, because they serve the untrusted side's own databases and refuse `policy.db` by design.
3. **`asks`, `audit` and `notices` stay the kernel's.** A reply names what to add ("file this card", "add this notice") and the kernel does it with its existing code: cards and notices in the commit, audit rows right after it, where one that fails is logged, as today. An audit row can be tied to a once-a-day notice, and is then written only if the notice was added. `asks` serves dialogs and reviews too, so one owner is simpler than an owner for each kind.
4. **The revision is raised by SQLite's update hook** on `grants` and `approvals`, so no write can forget it. The hook misses a `DELETE` without `WHERE` (SQLite's truncate optimization), so the authorizer answers "ignore" to a delete on these two tables, which SQLite documents as turning that optimization off. The hook's other gaps do not matter here: a replace still reports the row it writes, and both tables have rowids. The facts counter is raised by the setters listed in Task 2.
5. **An event that lost three tries runs alone.** Every commit of a reply takes a lock shared; from its fourth try an event holds that lock alone from reading the counters to its commit, so no other reply can overtake it. Up to 100 cards may wait at once (`MAX_PENDING`), so a fixed number of overlapping tries would refuse calls that get a card today. A list Android gave for a picker is kept for the later tries, and is never fetched alone: an event that needs one it does not have gives the lock back, fetches it and tries again. So a slow picker holds nobody. The kernel's own writes (a call's end, a rebind) never wait for the lock and can still cost a try; after 16 tries in all the answer is "not available", which protects time. No event happens inside another in this plan. Task 6 and pid-grnp, which may bring that, must first say how an inner event passes the lock.
6. **Events block their caller.** They are called from the blocking pool, never with a kernel lock held. Task 4 moves the few calls egress makes directly on an async thread.
7. **Main has one decider at a time.** The JavaScript is written and checked against the recordings without being used, then one pull request switches to it and deletes the Rust. There is no fallback from one to the other: two live copies of an approval rule would drift.

**Alternatives weighed**

| Question | Taken | Not taken, and what it would give |
|---|---|---|
| How rows are read and written | Statements (decision 2) | A typed function per query: checked by the compiler, but about 20 kernel functions now and a new one for each new rule. Rows sent with each event: no calls back, but the kernel would have to know what each decision reads |
| How overlapping decisions are kept right | A revision and asking again, as the design says; alone after three lost tries (decision 5) | Asking again only, up to a fixed number: no lock, but it refuses calls once more of them overlap than the number, and with 100 the work grows with the square. One lock around every event: simpler, but a slow event holds every approval from the first try |
| How JavaScript arrives | Written unused, then one switch (decision 7) | A switch per event kind: smaller steps, but design section 6 keeps a request, its answer and its end together. A build flag with both: two deciders to keep equal |

**Where I think the design asks for more than is needed**

| Design | This plan | Why |
|---|---|---|
| Step 1 splits all policy, reviews included | Reviews (Task 6) wait for pid-1m5w and pid-cpwh; nothing in step 2 waits for them | The gain of splitting first was that 2.7.0's features would be written on the right side. They are being written now, so splitting reviews first would only make both sides redo work |
| 4.1: replies carry effects; an effect's outcome is an event | Added in Task 6 | No permission event has an effect: waking a call, telling the screen and delivering an answer follow from the commit |
| Services: tables, files, clock, network | `Query`, `Parse`, `Choices`. The time comes with the event | No permission event reads a file or fetches. pid-grnp holds both, with their findings |
| MCP server policy moves | Nothing to move | The one decision, that a read-only tool needs no card, is in the default mode and moves in Task 4 from a fact. The rest is the user's switch and blocking a server at once, which 4.7 gives the kernel |
| Schedule checks move | Nothing to move | They are parsing and time zones, which 4.6 gives the kernel. The decision is an ordinary request |
| Appendix B: a user job's start and end are events | A field of the live call | Kernel code computes the scope from what the user typed. Only matching a request with it decides, and that moves in Task 4 |
| Appendix B: undelivered answers, mark delivered | Kernel only | Delivery decides nothing |
| Exchanges include overlaps, aborts and early ends | Kernel tests with a scripted trusted side | They test the kernel, which stays Rust. An exchange is one event and its reply |
| Exchanges record the revision | Left out | The trusted side never receives it |

**Shortcuts I considered and refused**

- Letting quiet checks (`allows`, `check`) skip the seam to save messages: a second evaluator in the kernel.
- Moving the files first and adding messages later: the crate boundary would look done while the kernel still called decision code directly.
- Sending SQL rows to the kernel to parse addresses in the trusted crate "for now": two parsers (4.6). `Parse` is there from Task 3.

## 2. Order, releases and other threads

- **Size of the window.** Only files in `broker/` move. Old paths keep working through re-exports (`pub use`), as `lib.rs` does for `pidroid-runtime`, so the other 64 files that import `broker::…` do not change. Tasks 4 and 5 are prepared together and merged back to back: that is the window. In it, other threads hold changes to `broker/{mod,approvals,grants,job,capability}.rs`.

| Thread | Shared files | Order |
|---|---|---|
| pid-94ud (user's words) | `agent.rs`, `ui_runs.rs`, `ui/conversation.rs`, `export.rs`, `storage/mod.rs` | Tasks 1 to 5 change a few lines of `agent.rs` where the broker is made; whoever lands second rebases. **Task 10 waits for it**: both change how the agent starts |
| pid-ye08 (pull request button) | `broker/job.rs`; its design adds a broker rule that keeps other leases out of a job folder | That rule is a decision. If its PR 3 lands before Task 4, Task 4 moves it. If after, it is written in `core/trusted` |
| pid-h045 (settings pages), pid-oe8z | `agent.rs`, `ui/app.rs`, `ui/api/`; pid-oe8z changes user jobs | No file moves under them. pid-oe8z is 2.8.0 and follows Task 4 |
| pid-ucax (storage full) | `gateway.rs`, `egress/mod.rs` | Small. It lands before Task 1, or Task 1 rebases |
| pid-w5oz (MCP tool list) | `mcp/` | None |
| pid-1m5w, pid-cpwh | `review/`, `ui/review.rs`, `skills.rs` | Before Task 6 |
| Git and send fixes (pid-iupx, pid-lwqw, pid-jkol, …) | none in Rust's `broker/` | None |

- **Why the work is split across releases.** Nothing in 2.7.0 waits for it, and each part ships when it is safe by itself. Tasks 1 to 3 change no decision. Tasks 4 and 5 move every permission decision, so a release with them needs a second, adversarial review. The JavaScript process also needs the stop tests and the owner's check on his phone.
- **Each pull request leaves main releasable.** No stored format changes in any task.
- **A release that ships tasks 4 or 5 needs Task 12 first** (adversarial review and update check, design section 8). So that nothing holds 2.7.0: tasks 1 to 3 merge when ready. Tasks 4 and 5 merge only while Task 12 can still finish before the cut; otherwise they wait on their branch until 2.7.0 is cut.
- **Expected:** tasks 1 to 3 fit 2.7.0. Tasks 4 and 5 may. Tasks 6 to 12 belong in 2.8.0: they need a process in release builds, a second review and the owner's test on his phone (pid-alfp).

## 3. New surface

None of it reaches extensions: no `pidroid:*` export, manifest key, host function, permission kind or stored format.

| Surface | Kind | Task |
|---|---|---|
| The interface crate: `Event`, `Reply`, `Service`, `Asked` | core mechanism | 1, 3, 4, 5 |
| The commit with revision and facts, and asking again | core mechanism | 1, 2 |
| `unavailable`, a deny reason of `broker_check` beside `default`, `grant`, `answer`, `changed` | private bridge value | 4 |
| Trusted process frames version 2: events, services, cancel | process protocol | 7 |
| The trusted process in release builds | core mechanism | 10 |
| Stop count and start time in Diagnostics and the bug report, in every build | screen | 11 |

## 4. Who owns what is stored (design 4.7)

The owner is who writes; both may read. "Trusted" columns are written only by statements in a reply.

| `policy.db` | Owner |
|---|---|
| `grants` | Trusted, except `consumed`: kernel, when a call ends |
| `approvals` | Trusted, except `input_digest` (kernel, set in the commit that files the card and cleared when the call ends) and `answer = 'cancelled'` with its `answered_ms` (kernel, only where `answer` is NULL) |
| `asks` | Kernel (decision 3) |
| `audit`, `notices` | Kernel; both sides add through one operation, which keeps the once-a-day rule. `audit` stays append-only by its two triggers |
| `settings`: `budget.limits` | Trusted |
| `settings`: `agent.default`, `install_id`, `composer.pending.*`, `composer.held.*` | Kernel |
| `budget_usage` | Kernel (4.8) |
| `reviews`, `review_notes` | Kernel until Task 6, then trusted; a note's delivery stays the kernel's |
| `skill_proposals`, `skill_proposal_files` | Kernel; pid-1m5w and pid-a55s replace them, and Task 6 rules on what is left |
| `extensions`, `ext_runs`, `reports`, `composer_drafts` | Kernel |
| The schema, its migrations and what a restore drops | Kernel |

| Elsewhere | Owner |
|---|---|
| `mcp.json` (servers, read-only choice, pins), custom providers, reviewed skills' files | Kernel; a change raises the facts counter where a decision uses it |
| `keys/secrets.sealed`, `process-record.json`, `surfaces.db` | Kernel |
| `db/words.db` and the host functions `words_seal`, `words_check` (pid-94ud) | Kernel. They add no event |

## 5. The events (appendix B, drawn again)

| Event | Replaces | Reads | Verdict and writes | No answer |
|---|---|---|---|---|
| `Decide {asked, call?, quiet, hop?}` | `check`, `allows` (quiet); `authorize`; `covered_by` (`hop.used`: the grant already used, even if expired) (`broker/mod.rs`) | grants, approvals | allow with its grant, ask, or deny with a reason. Not quiet: an audit row and an Inbox notice for a refusal | refused, "not available" |
| `Items {asked, call?, listed}` | `items_pass`, `items_now`, `covered_items`, `picked_items` | grants, approvals, `Choices` | the items to run on, a picker card to file, or refused | the same |
| `Ask {asked, call, pin?, may_file, answered?, note, says}` | `ask_pass`, `file_approval`, the lease that `wait_answer` opens (`answered`), `denied_now` | grants, approvals, `Choices` | allow, wait on a card (filed or found), refused, too many cards | the same |
| `Gate {call, asked[], owner_gone, says}` | `gate_with`, `gate_pickers`, and `check_json`'s rule for what `request_grant` may ask for | the same | run (opens the call's leases; stand-ins to remember), wait, deny, required, invalid with its text (`request_grant`, before any list is fetched). Several cards: all or none | the same |
| `Answer {id, answer, picked?}` | `answer_card` | approvals, `Parse` | the answer and its grants, or why not | the card stays; the screen says it did not work |
| `Cards {}` | `pending`, `approval_view`, `approval_whole_text` | approvals, `Parse` | the cards, with their text | the screen keeps its list and asks again |
| `Grants {}`, `SetGrant`, `Revoke {id, thread or extension}` | `GrantAdmin` (`broker/grants.rs`) | grants | the list, or the change | the screen is told it failed; deleting an extension stops |
| `GrantFromNotice {notice, scope}` | `grant_from_notice` | notices, grants, `Parse` | a grant and the notice dismissed, or why not | the screen is told it failed |
| `SpendingReached {metric, percent, cap, day}`, `SetLimits` | `warn`, `cap_reached`, `set_limits` (`gateway.rs`) | none | notice and audit row; the settings row | the notice is lost and logged; the limit is unchanged. Limits that cannot be read are the defaults, as today |

**The kernel's own, no event:** ending a call (`cancel_task`); the input a call is bound to (`bind_input`) and whether a reply still belongs to it; the address a redirect was pinned to (`stored_hop_pin`: a lookup of what the kernel wrote); aborts, their order and waiting; a wait abandoned with "others wait" and "closing" (`abandon`); lease tokens; an extension run's route; undelivered answers; the removal of an extension's cards, which stays the kernel's sequence of `Cards`, `Answer` and `Revoke` (`agent.rs`, `forget_permissions`).

**With Task 6:** a review ready, answered, applied or failed, and the reviews left half way at a start (`review/mod.rs`, `resume`).

**Fields that travel with an event**

- `now_ms`, `local_day`, `utc_offset_secs`.
- `Asked`, made only by the kernel's parser: `verb`, `path`, `target`, `text` (the stored form, opaque), `args_text`, `removes`, `folder`, `method`, `host`, `site` (origin path, registrable domain, domain path), `contents_of`, `stands_for` (another `Asked`), `items` (operation, named ids with their paths, ask the user), `card` (an extension's own words), `source` (what a device source's declaration says), `uses_keys`, and two facts: `read_only_tool`, `usable_provider`.
- `Call`: `task`, `tool`, `conversation`, `thread`, `job` (its scope), `stand_ins`.

## Global Constraints

- "While handling an event the trusted side calls kernel services that read." "The kernel commits the row changes in one transaction, and only then starts the effects." (4.1)
- "The kernel checks both for every reply, a plain 'allow' with no writes included." "A reply whose call has ended ... is dropped." (4.2)
- "The trusted side never parses an address to decide." (4.6)
- "Every message is encoded and decoded at the seam in all test builds": `cfg!(any(debug_assertions, feature = "test-hooks"))`.
- A refusal because nothing answered never uses the words of a user's denial. Its text is exactly `PiDroid could not check this permission. Try again`.
- No user-visible change in tasks 1 to 6, and no stored format change in any task.
- Existing tests are the proof that behaviour is kept. A task may change their imports. Any changed assertion is listed in the PR with its reason.
- Comments describe the code as it is, without task numbers (`AGENTS.md`, "Code comments"). Each PR lists its part of section 3 under "New surface" for the architect's yes.

## Review Focus

- A hundred tool calls that each need a card arrive together: every one gets its card (Task 4).
- The user removes a lasting permission, or deletes the extension, while a decision that rests on it is on its way: it is not used (Task 4).
- A card waiting when the app updates from 2.6.0: it shows the same and its answer takes effect once (Task 5).
- A number above 2^53, an emoji before the host, or a name that reads right to left: the card shows what is sent, with the bold part in the right place (Tasks 3 and 8).
- A disk that is full when a reply commits: the request is refused, no half-written card appears, and the next request works (Task 4).

---

## Step 1: the split in Rust

### Task 1: Interface crate, seam and recording harness, on spending (pid-rgmu; medium, about 1,200 lines, mostly new)

Spending is first because it is small, complete and separate: an event, a write to a trusted key, a notice and an audit row.

**Files:**
- Create: `core/trusted-iface/{Cargo.toml,src/lib.rs,src/message.rs}`, `core/trusted/{Cargo.toml,src/lib.rs,src/spending.rs}`, `trusted/{mod.rs,record.rs}`, `core/trusted/tests/{replay.rs,exchanges/spending.json}`, `core/pidroid-core/tests/exchanges.rs`
- Modify: `core/Cargo.toml`, `core/pidroid-core/Cargo.toml`, `lib.rs`, `policy/mod.rs`, `gateway.rs`, `tests/{integration.rs,crate_rules.rs,gateway.rs}`, `scripts/pr-checks.sh` (`affected_tests`: a file under `core/trusted*` picks `exchanges`, `approvals`, `broker`, `gateway`, `ui_inbox`)

**Interfaces produced:**

```rust
// pidroid-trusted-iface
pub struct Event { pub now_ms: u64, pub local_day: String, pub utc_offset_secs: i32, pub what: What }  // What: the enum of section 5
pub struct Statement { pub sql: String, pub params: Vec<serde_json::Value> }
pub enum Service { Query(Statement) }                       // Parse: Task 3; Choices: Task 4
pub enum Served { Rows(Vec<Vec<serde_json::Value>>), Failed(String) }
pub struct Reply { pub verdict: Verdict, pub writes: Vec<Statement>, pub audit: Vec<Audit>, pub notices: Vec<NoticeChange> }  // NoticeChange::AddOnceADay holds an Option<Audit>, written only if the notice was added
pub struct Audit { pub ext: Option<String>, pub kind: String, pub detail: serde_json::Value }
pub trait Kernel { fn serve(&self, call: Service) -> Served; }
pub trait Trusted: Send + Sync { fn handle(&self, event: Event, kernel: &dyn Kernel) -> Result<Reply, Unavailable>; }
pub struct Exchange { pub name: String, pub event: Event, pub services: Vec<(Service, Served)>, pub reply: Reply }
// pidroid-core, trusted/mod.rs
impl Seam { pub(crate) fn ask(&self, build: &dyn Fn() -> Result<Event, PolicyError>) -> Result<Committed, Unavailable>; }
pub(crate) struct Committed { pub verdict: Verdict, pub row_ids: Vec<i64> }  // row_ids: of each write, for a new grant's id
```

- [ ] Write failing tests in `trusted/mod.rs`, with a scripted `Trusted`:
  - `a_reply_commits_its_writes_and_notices_then_its_audit`
  - `the_same_notice_twice_in_a_day_leaves_one_audit_row`
  - `a_failed_write_commits_nothing` (second statement invalid: no row, no notice, no audit row, `Unavailable`)
  - `a_read_may_only_read`: refused are an insert, `COMMIT`, `SAVEPOINT a`, `ATTACH`, `PRAGMA user_version`, `VACUUM`; a recursive `SELECT` and one over `json_each` run
  - `a_write_may_only_change_rows`: refused, with nothing committed, are `COMMIT`, `CREATE TABLE`, `DROP TABLE settings`, `ALTER TABLE`, `PRAGMA user_version = 1`, `ATTACH`, `VACUUM`; an upsert and an insert with `RETURNING` run
  - `the_kernel_is_not_limited_after_a_trusted_statement` (one that fails included)
  - `messages_survive_encoding` (each variant, with `9007199254740993` inside a text field)
- [ ] Add `trusted_crates_never_depend_on_core` to `crate_rules.rs`, sharing the walk of `runtime_crate_never_depends_on_core`.
- [ ] Implement the crates and the seam. The commit runs in one `PolicyStore::with_tx`; the audit rows follow it (decision 3).
- [ ] The authorizer (decision 2): a connection has only one, and setting it makes SQLite prepare every cached statement again. So install it once in `PolicyStore::open_conn`, after `open_schema`, with a mode (kernel, read, write) that a guard sets around both preparing and running a trusted statement, and resets on every way out. Trusted statements use `prepare`, never `prepare_cached`: a statement the kernel prepared earlier would skip the check. `open_conn` serves both `open` and `in_data_dir`, which the agent uses; the tests of this and of Task 2's hook open the store with `in_data_dir`.
- [ ] Write the harness: with `PIDROID_EXCHANGES=<dir>` in a `test-hooks` build the seam writes each exchange there. `tests/exchanges.rs` runs named scenarios with a `ManualClock` and compares them with the committed file; `PIDROID_EXCHANGES_UPDATE=1` rewrites it. `replay.rs` answers services from the exchange and compares whole replies.
- [ ] Record: 80% of requests, 80% of bytes, the limit, the same mark twice in a day, limits set, limits removed.
- [ ] Move `warn`, `cap_reached` and `set_limits` to `spending.rs`. Counting and comparing stay in `ModelBudget`, which reads the new limit after the commit.
- [ ] Run `cargo nextest run -p pidroid-trusted -p pidroid-core --features pidroid-core/test-hooks gateway exchanges crate_rules adversarial_spend`; expect a pass with no assertion changed. Commit.

### Task 2: One kernel record for each live call (pid-6lfw; medium, about 900 lines, mostly moved within `broker/`)

**Files:** Create `broker/calls.rs`, `broker/waits.rs`. Modify `broker/{mod,approvals,input,made,job}.rs`, `policy/mod.rs`, `trusted/mod.rs`. Tests: those modules, `tests/{approved_input,approvals}.rs`.

**Interfaces produced:** `Calls` (one lock) with `begin(task) -> CallId`, `is_live(CallId) -> bool`, `facts(token) -> Option<Call>`, `let_run(task, stand_ins)`, `end(task)`. `waits.rs` holds waiters, aborts and `closing` as they are. `PolicyStore::revision() -> u64`; `Broker::facts() -> u64`. No public signature of `Broker` changes.

- [ ] Write failing tests:
  - `a_reply_for_an_ended_call_is_dropped`
  - `a_write_to_grants_or_approvals_moves_the_revision`; `audit_and_usage_rows_do_not`
  - `every_kind_of_write_moves_the_revision`, on both tables: insert, update, `INSERT OR REPLACE`, a delete with `WHERE`; and `a_delete_of_every_grant_moves_the_revision` (`DELETE FROM grants`, no `WHERE`), the same for `approvals`
  - `each_fact_moves_the_facts_counter`: `set_mcp_read_only`, `forget_mcp`, `set_model_providers`, `set_key_notes`, `forgetting_extension`. Each changes its value first and raises the counter after: the other way round, an event could read the new count with the old value. (`set_ext_tools` is no fact of an event: the owner of a tool is looked up before it, and `forgets` covers a removal, Task 4)
  - `a_reply_is_asked_again_when_the_revision_moved` and `…_when_a_fact_moved`, a plain allow included; `it_is_refused_after_sixteen_tries`
  - `an_event_that_lost_three_tries_runs_alone`; `a_kernel_write_does_not_wait_for_an_event_running_alone`
  - `a_gate_overtaken_by_another_input_files_nothing`: gate A binds input 1, gate B binds the same call to input 2, then A's reply comes, once with a card to file and once with leave to run. A gets `Changed`, no card holds either digest because of A, and B's input is not marked as let run
  - `ending_a_call_needs_no_trusted_side` (a `Trusted` that always fails: leases used up, cards cancelled, input cleared, run removed)
- [ ] Implement. Add `Connection::update_hook` on `policy.db` (rusqlite's `hooks` feature is on). In the authorizer of Task 1, a delete on `grants` or `approvals` answers `Authorization::Ignore` in every mode. It must be installed after the migrations have run: with that answer SQLite skips a `DROP TABLE` of the same table without an error. `Seam::ask` reads both counters before `build` runs and compares them inside the commit's transaction.
- [ ] List in the PR every connection that can write `policy.db` while a broker lives. Read on 4f54459a, only `PolicyStore`'s own can: the others open it read-only, and a restore works on a staged copy under the data directory's lock, which it does not get while an agent runs. The next agent starts with a new store and new counters, so a restore needs no revision test.
- [ ] `bind_input` becomes a kernel step before the event, in its own transaction. Today it shares one with the filing, so nothing can come between; afterwards a second gate of the same call can. A rebind that cancels no card does not move the revision, so the counters do not catch it. The kernel therefore keeps the bound digest with the event (the trusted side does not see it) and checks in the commit that the call is still bound to it; if not, nothing is written and the gate answers `Changed`. A filed card takes that digest, not the one bound at the time, and the input is marked as let run inside the commit. If the event fails, a card the bind cancelled stays cancelled, which is right: its input is gone.
- [ ] Run `cargo nextest run -p pidroid-core --features test-hooks broker approvals approved_input ui_runs policy`; expect a pass. Commit.

### Task 3: Plain requests, and approval card text in the trusted crate (pid-qzmw; medium, about 1,800 lines, half of them moved)

**Files:** Create `core/trusted-iface/src/{path.rs,asked.rs}`, `core/trusted/src/card.rs`, `broker/asked.rs`, `core/trusted/tests/exchanges/cards.json`. Modify `broker/{path,card,ext_card,request}.rs`, `device/kinds.rs`, `ui/inbox.rs`.

**Interfaces produced:** `iface::path::{Verb, Match, Root, ResourcePath, covers}` with every method that only reads the normalized text; parsers stay in `broker/path.rs`, which re-exports the types. `broker::asked::asked(&Request, &Facts) -> Asked`. `Service::Parse(Vec<String>) -> Served::Parsed(Vec<Result<Asked, String>>)`. `pidroid_trusted::card::{what, description, fields, lasting_note}(&Asked, …)`.

- [ ] Write failing tests:
  - `asked_carries_what_the_parser_found`: `http://0x7f.1/`, `https://xn--e1afmkfd.example/`, `https://a.b.co.uk:8443/x?y`, an IPv6 address, a folder, a device link, an MCP call whose arguments hold `9007199254740993` and `1e400`
  - `card_text_is_the_same_from_plain_data`: every existing card case through both forms
- [ ] Move `card_what`, `card_description`, `card_fields` and the lasting notes, with `cut_for_card` and `card_text_whole`. `grant_sentence`, `grant_status` and `template_line` stay in `broker/card.rs` (section "Carried findings").
- [ ] `ui/inbox.rs` keeps the bridge types and builds them from the moved functions.
- [ ] Record card exchanges for each case above, an emoji and right-to-left text before the host, and a text at each cut length.
- [ ] Run `cargo nextest run -p pidroid-trusted -p pidroid-core --features pidroid-core/test-hooks ui_inbox picker paths key_notes exchanges inbox card`; expect a pass. Commit.

### Task 4: Requests decided across the seam (pid-6uf2; large, about 3,000 lines, two thirds moved)

**Files:** Create `core/trusted/src/{decide.rs,file.rs,items.rs,grants.rs}`, `core/trusted/tests/exchanges/requests.json`. Modify `broker/{mod,approvals,grants,job,capability}.rs`, `egress/mod.rs`, `agent.rs` (where the broker is made), `ui/app.rs` (`open_link`), `agent/skill_fetch.rs`, `vfs/{mod,writers}.rs`, `runtime-js/src/approvals.ts` (`DENY_TEXT`), its test.

**Interfaces produced:** the events `Decide`, `Items`, `Ask`, `Gate` of section 5; `Service::Choices(source)`; `Reply.asks: Vec<AskChange>` (`Filed {approval}`, `Answered {approval}`) and `Reply.stand_ins`; `DenyReason::Unavailable` (`"unavailable"`). `Broker`'s public functions keep their signatures, except `check`, which returns `Result<Mode, Unavailable>`.

- [ ] Write failing tests:
  - `a_hundred_gates_at_once_each_get_a_card` (`MAX_PENDING`; one more gets `Required`, none "not available"), and the same while sixteen other calls, each with a used permission and an answered card, end. Ending a call writes `grants.consumed` and `approvals.input_digest`, so each end moves the revision. If the second fails, stop and take it to the architect. The update hook reports a table and a row, not a column, so counting only the columns a decision reads would need another hook. The likely way out is not to count the writes of a call's end, if it is shown that no other call's decision reads those rows
  - `a_permission_removed_during_a_decision_is_not_used` (the scripted service removes it between the read and the reply)
  - `a_read_only_tool_withdrawn_during_a_decision_asks`
  - `an_extension_deleted_before_or_during_its_gate_files_no_card`: `forgetting_extension` runs after the tool's owner was looked up and before the event, and again between a read and the reply. Both are denied, however many tries follow
  - `request_grant_cannot_ask_for_what_is_never_lasting`: an extension's own path, a share, a schedule, each with today's text and no list fetched
  - `a_choices_list_is_never_fetched_alone`
  - `no_answer_is_not_a_block`: with a trusted side that fails, a skill fetch says it could not check, not "You have blocked …", and `open_link` returns an error, not "denied"
  - `a_choices_list_is_read_once_for_all_tries_of_an_event`
  - `a_full_disk_refuses_and_leaves_no_card`
  - `an_abort_wins_over_an_answer_at_the_same_moment` and `an_abort_before_its_request_ends_the_wait`, through the seam
  - `no_answer_is_unavailable_never_denied_by_the_user`, in Rust and in `approvals.ts`
- [ ] Move `evaluate*`, `covered_*`, `decide_item`, `plan_request`, `default_mode`, the planning of a picker, filing, and `JobScope::allows`. Reads become `Query` with today's SQL. The event decides and opens a lease in one pass, where today opening and deciding are two transactions.
- [ ] Asking again must not undo the denial for a deleted extension. `check_json` keeps reading `forgets` once, before it looks up the tool's owner, and every try compares that first value with `forgets` as it is then: `owner_gone`, on which the trusted side denies the extension's own requests. Taking a new value for each try would accept the old owner.
- [ ] `check` answers `Unavailable` apart from `Deny`. `skill_fetch.rs` and `open_link` (its `check` and its `gate`) report the text of the Global Constraints as an error. `vfs/writers.rs` treats it as not allowed. `authorize_taking` (`vfs/mod.rs`) treats it as a deny, which leads to the full check of the folder's contents.
- [ ] `lasting_offered` and `always_offered` move here, once, for `request_grant`, for answers and for what a card offers. Until Task 5, the answers, cards and `grant_from_notice` still in the kernel call them, `default_mode` and `decide` as public functions of `pidroid-trusted`, on an `Asked`. That is the only time the kernel calls a rule directly, and Task 5 makes them private.
- [ ] Call `covered_by` from the blocking pool in `egress/mod.rs`. Check every other caller in the same way and list them in the PR.
- [ ] Record: every row of section 5's first four events; allowed by each scope; denied by a grant, a default and an answer; a second try of a call answered while stopped; a redirect to a local address; a job inside and outside its scope; each hostile address of Task 3.
- [ ] Measure the change in one `authorize` and one `gate` on the desktop and give both in the PR (no limit; a figure to compare with the process).
- [ ] Run `cargo nextest run -p pidroid-trusted -p pidroid-core --features pidroid-core/test-hooks` and `npm test`; the whole suite, since every host call passes here. Expect a pass with no assertion changed. Commit.

### Task 5: Answers, cards and saved permissions across the seam (pid-h224; large, about 2,500 lines, two thirds moved)

**Files:** Create `core/trusted/src/{answer.rs,cards.rs}`, `core/trusted/tests/exchanges/answers.json`. Modify `broker/{approvals,grants,mod}.rs`, `ui/{app,inbox}.rs`, `agent.rs`, `tests/{backup,approvals}.rs`.

**Interfaces produced:** the events `Answer`, `Cards`, `Grants`, `SetGrant`, `Revoke`, `GrantFromNotice`. `ApprovalChannel` and `GrantAdmin` keep their signatures.

- [ ] Write failing tests:
  - `each_side_writes_only_what_it_owns`: the authorizer of Task 1 (a connection has only one), in test builds, also sorts each write by table and column against section 4 while a call is asked, answered, run and ended. In release builds nobody checks who owns a table or column: that would guard against trusted code.
  - `two_answers_at_once_one_wins` (the second gets `AlreadyAnswered`)
  - `an_answer_with_no_reply_leaves_the_card`; `a_revoke_with_no_reply_is_an_error`; `an_extension_stays_when_its_permissions_cannot_be_removed`
  - in `backup.rs`, on the 2.6.0 fixture with a waiting card and a lasting answer added by the test: `a_card_waiting_in_2_6_0_is_answered_once_after_the_update`
- [ ] Move `answer_card`, `picked_specs`, `lasting_grant`, `pending`, `validate_spec`, `GrantAdmin`'s SQL and `grant_from_notice`. A stored request is read with `Parse`. The functions Task 4 left public become private. The restore keeps calling `validate_spec`, as a plain function of `pidroid-trusted`.
- [ ] Record: every button on every kind of card, each refusal in `answer_card`, a pick of none, some and too many items, a revoke of each kind, a notice allowed twice.
- [ ] Run the whole suite as in Task 4 and `scripts/pr-checks.sh`. On an emulator: answer an approval in the app and one from the notification, pick calendars, remove a permission, restart with a card waiting. Commit.

### Task 6: Reviews across the seam (pid-ion6; medium to large; planned in detail when pid-1m5w and pid-cpwh have landed)

Moves `review/store.rs`'s state changes, the words of a review card and `review/mod.rs`'s order of steps. Diffs (`review/diff.rs`), snapshots, installing and `ext/review.rs`'s file work stay in the kernel. Adds `Reply.effects` and the event of an effect's outcome.

Must hold: `applying` is committed before the install starts; a second tap loses; an event asked again installs once; a start after a kill settles what was half done; a file named by the untrusted side is read under the ordinary check (finding 12, pid-grnp).

---

## Step 2: the trusted process and the first slices (task level)

### Task 7: The process serves events (pid-6bfk; large)

- Frames, version 2: event, service call, served, reply, cancel, each with the event's id, several at once. `Ready` carries the interface's version, and a mismatch refuses to start with both numbers in the log.
- `trusted_supervisor` becomes the connection: it implements `Trusted`, starts the process again and asks once more, then answers `Unavailable`. Its freeze detection restarts an event's time.
- An event has 5 seconds of the process's own time, not counting services. It protects a waiting call from a hung process. The basis: 50 times the slowest cold start measured (104 ms, `spikes/2026-12-28-trusted-process-cost.md`), as a phone is slower than the emulator. Task 11 measures again; until then the row in `docs/superpowers/specs/2026-12-29-limits-from-the-environment.md` says so.
- `runtime-js/trusted/` becomes TypeScript, bundled by `runtime-js/build.mjs` to one file that `core/runtime/build.rs` compiles. The replay of exchanges runs in QuickJS.
- A desktop test build may run the bundle in process, one engine for each `Broker`, started at its first event. **Measure it first:** 32 places make a broker and each test is its own process. If the start takes over 20 ms, tell the architect before Task 8.
- **Measure work with many file calls, before Task 9 is planned.** Every file call will ask the process once. Time a clone of a repository with a few thousand files, and a large `listFiles`, on the emulator, with and without the process. No decision is in JavaScript yet, so a test handler answers each call's event after the reads a real decision makes (one to four). Give both figures. If the added time is over 10% of the job, take it to the architect before planning Task 9; build no remedy on a guess. The candidate is that the kernel uses a quiet "allow" again for the same request and call while neither counter has moved.
- Closes pid-lul8 (a bundle that does not load fails loudly) and pid-i84h.

### Task 8: Card text and spending in JavaScript (pid-b0tj; medium)

Passes the `cards` and `spending` exchanges. Watch: string lengths and cuts count characters in Rust and UTF-16 units in JavaScript; argument text is never parsed and written again. Not used by the app yet.

### Task 9: Permission decisions and answers in JavaScript (pid-s3hr; large)

Its plan waits for Task 7's measurement of work with many file calls.

One slice, since a request, its answer and its end read each other's rows. Passes the committed exchanges and every exchange recorded while the whole Rust suite runs (`PIDROID_EXCHANGES` on a full run, not committed). A card's id stays the SHA-256 it is today, through the runtime's WebCrypto. Not used by the app yet.

### Task 10: Switch, and delete the Rust (pid-aubq; medium, mostly deletions; waits for pid-94ud)

- Every build starts the process, before the agent: making the agent already saves a permission (`agent.rs`, `jsbuild::repo::ensure_grant`). The features `trusted-process` and `trusted-filler` go, and `scripts/release-check.sh` follows.
- Spending events are sent from the blocking pool and not waited for, so a model's stream never waits for the process.
- The moved Rust is deleted. What stays in `core/trusted`: reading and checking a backup's permissions for a restore (`query_grants`, `validate_spec`), and reviews if Task 6 has landed. The JavaScript has its own `validate_spec`, so that rule exists twice until pid-hubs. It is the one exception to decision 7; a test gives both the same cases, and a comment there cites this section.
- The recorded exchanges become the JavaScript's own tests: from here a wanted change of a rule updates them.
- `docs/architecture.md` "Trust" and owner decision 38 say that the first bullet no longer holds (design appendix A). `docs/release/known-limits.md` is checked.
- Measured on the emulator and written in the design: time from launch to the first decision, one decision, memory (13.7 MB with the bytecode loaded before; limit 20).

### Task 11: Stop it at every point that matters (pid-alfp; medium)

As the ticket says. Debug hooks hold the process at a named point so that a test can kill or freeze it there: idle, during an event, after a commit and before what follows it, while an approval, a question or a review waits, while a call ends. Stop counts and start times show in every build. Then the owner's two-minute script on the draft.

### Task 12: Adversarial review and update check (pid-l1ni; medium)

Design section 8. Before each release that ships tasks 4 or 5, or the process. It starts when the last task that ships is in review.

## Carried findings of the paper review

| Finding | Where |
|---|---|
| 10: numeric private addresses; reserved local sockets | pid-grnp, built with the first slice that fetches. No slice in this plan does |
| 12: addresses and file paths named by the untrusted side | pid-grnp. The review slice is the first that may need files |
| 13: a restore runs where the core never starts | pid-hubs, the slice of permission sentences and Inbox words. Until then `grant_sentence` stays in Rust for Settings and the restore alike, so there is one copy |

## Risks and what is not verified

- **Nothing was compiled or run for this plan.** Sizes are estimates from line counts of today's code without its tests.
- **Asking again under load.** Three tries before running alone, and sixteen in all, rest on reasoning, not on a measurement. Task 4 tests a hundred calls at once; a try takes longer in the process, so Task 11 repeats it there. If the process hangs while an event runs alone, other replies wait for its time limit and one restart (Task 7).
- **Test time after Task 10.** Thousands of tests may start an engine. Task 7 measures before anything depends on it.
- **SQL text is part of an exchange,** so the JavaScript has to use the same queries until Task 10. Accepted: it also proves that it reads the same rows.
- **Cost of a decision.** Each file or network call asks once, with one to four reads. At 0.3 ms a message on the emulator that is one to two milliseconds. A phone is not measured. Ten thousand file calls would add 10 to 20 seconds; Task 7 measures it before Task 9 is planned.
- **`broker_check` reports a new reason.** A user's own older copy of `approvals.ts` does not know it, refuses the call and says "unknown gate verdict", until the update's rebase brings the text. No change here can reach an older copy.
