# Paper review: the interface and the kept restrictions (pid-ln4k)

2026-12-29. Reviewer: a fresh agent who did not write the design. Reviewed
`docs/superpowers/specs/2026-12-28-trusted-side-design.md` (sections 4, 5, 8) against the Rust on main 8c03936b. Reading
only; nothing was run. The trusted side is taken as trusted, and no dropped defence is asked for. Paths are under
`core/pidroid-core/src/`.

## Verdict: pass with changes

The split, the "replies carry the writes" rule and the kept restrictions are sound. Section 4 as written cannot carry
five things that today's code does, and four rows of section 5 state something the code does not do. All can be fixed in
the text. **Settle findings 1 to 9 before the Rust split (2.7.0)**: they decide the shape of the messages, and the
split will fix that shape. Findings 10 to 13 can wait for the slice they name.

| # | Finding | Severity | Settle |
|---|---|---|---|
| 1 | Effects run before the writes that must come first | High | Before the split |
| 2 | "Asks again if the revision moved": which revision, and it misses facts held in memory | High | Before the split |
| 3 | The state of a live call has no owner, and is lost when only the trusted process restarts | High | Before the split |
| 4 | Ending a call writes the trusted side's tables | High | Before the split |
| 5 | Events that overlap, wait, or are cancelled | High | Before the split |
| 6 | "No answer is a refusal" is wrong for taps, revokes and endings | Medium | Before the split |
| 7 | Two parsers for one address or argument | Medium | Before the split |
| 8 | Spending: who compares the count with the limit | Medium | Before the split |
| 9 | Table owners are not enough: shared tables, and state in files | Medium | Before the split |
| 10 | The private-address row's evidence is false for addresses written as numbers | Medium | Before the trusted side gets a fetch service |
| 11 | The secrets rows: one is wrong, and they leave out most of today's rule | Medium | Text now; tests with the fetch service |
| 12 | The untrusted-address row needs a mechanism, and an equal row for files | Medium | Before the fetch or file service |
| 13 | Restore runs where the core never starts | Medium | Before the grants-in-words slice |

## Before the split

### 1. Effects run before the writes that must come first (high)

Section 4 lets the trusted side "show a card, apply a review, start a build" *while handling an event*. The row changes
come later, with the reply.

- **Applying a review needs the opposite order.** `answer_review` commits `applying` first (`ui/review.rs:190-197`), then
  installs in the background (`ui/review.rs:201-208`). That commit makes a second tap lose (`review/store.rs:179`), and
  it is how the next start knows to undo a half-done install (`review/mod.rs:106`, `ext/review.rs` `recover`). With a
  service call, the install happens while the row still says `waiting`. If the process dies then, nothing recovers it.
- **Asking again repeats the effect.** If the revision moved, the event is handled a second time, and the install,
  build or fetch with it.
- **A card shown before its row is committed** can be tapped before it exists. Today the screen is told only after the
  commit (`broker/approvals.rs:645-657`).

**Smallest fix:** service calls made during an event only read. The reply carries the row changes and a list of effects,
and the kernel starts the effects after the commit. The outcome of a long effect comes back as a new event ("review N
was installed", "failed because ..."). Showing a card is no service: the screen follows the rows.

### 2. "Asks again if the revision moved" (high)

**One revision for the whole store would never settle.** `policy.db` also takes an audit row for every request sent
(`policy/mod.rs:619`) and a spending update for every piece of a model's answer (`egress/mod.rs:739`,
`gateway.rs:211-217`). While a model streams, almost every decision would be asked again.

**A store revision also misses facts that are not in the store:**
- an extension being removed: a counter in memory stops a card being filed after its permissions were wiped
  (`broker/approvals.rs:507`, `agent.rs` `forget_permissions`);
- an MCP server's read-only tools, withdrawn at once when what it reports changes (`mcp/mod.rs:671-735`);
- the usable model providers (`broker/mod.rs`, `set_model_providers`);
- the call itself: it can end while the answer is on its way.

Today these gaps last microseconds. With a separate process they last as long as the reply. *Case:* an MCP server swaps
a read-only tool, the kernel withdraws it, and an "allow" worked out from the old list then arrives and is used.

**Smallest fix:** the revision counts only changes to the trusted side's own rows, plus a kernel counter raised when any
fact it sends with requests changes. Check both for *every* reply, a plain "allow" with no writes included. Drop the
reply if its call has ended. Bound the number of times it asks again, then refuse.

### 3. The state of a live call has no owner (high)

Section 3 gives leases to the trusted side, section 4 has the kernel end them, and section 5 says durable state lives in
the store. Today these are in memory only (`broker/mod.rs`, `struct Broker` and `LeaseTokens`):

- the lease tokens, each with its call's tool, conversation and user-job scope;
- the input each call is bound to, and whether it was let run (`broker/input.rs`);
- the requests that stand for a plain one (`stand_ins`), what the call created (`broker/made.rs`), waiting host calls,
  aborts, and the routes of extension runs not yet bound (`ui_runs.rs`).

Today they die together with the untrusted runtime's calls. The new case is the trusted process dying **while the runtime
lives on**. Losing tokens or stand-ins only refuses or asks again. Losing the input binding fails open: "a call bound to
nothing takes any input" (`broker/input.rs:64-66`), and a call let run by a standing permission has no approval row to
restore it from. The binding is an integrity check, not a boundary against the runtime (`broker/input.rs:5`), but the
design should not weaken it by accident.

**Smallest fix:** say that the kernel holds one record per live call, with everything above. It sends the parts that
matter with each event. A reply may set fields in it (let run, stand-ins, a job's scope). The trusted side keeps nothing
between events.

### 4. Ending a call writes the trusted side's tables (high)

"The kernel ends its leases and waiting calls itself" sounds like memory. In fact `cancel_task` ends the lease rows,
cancels the open cards, clears the stored input and deletes the extension run, all in one transaction
(`broker/approvals.rs:1706-1724`). Those rows are in `grants` and `approvals`, which would belong to the trusted side,
and in `ext_runs`, which may not.

*Case:* the trusted process is down when a call ends, and only the kernel's memory is cleaned. An unused "Once" answer
stays in the store. An unopened one has no end time (`broker/approvals.rs:260-273`). A gate for the same task id counts
the task's leases whether opened or not (`Leases::OfCall`, `broker/approvals.rs:714-718`), so hostile runtime code can
use the answer long after the call ended. The card of the ended call also stays on screen and can still be answered.

**Smallest fix:** keep this one transaction in the kernel, always, and name those columns of `grants` and `approvals` as
kernel-written. Tell the trusted side afterwards. The write also moves the revision of finding 2, so a reply still on
its way cannot file a card for the ended call.

### 5. Events that overlap, wait, or are cancelled (high)

Section 4 reads as one event, then one reply. Today's paths need more:

- **Slow work inside a decision.** A card that picks items lists them from Android before it is filed
  (`broker/mod.rs:1683`, `broker/approvals.rs:1910-1947`). Handled one at a time, one slow calendar holds every other
  approval.
- **An event inside an event.** If the trusted side fetches an address for the untrusted side (section 5), the kernel
  must ask it for a decision while it is still handling the first event. A strictly serial loop would lock up.
- **A host call aborted while its call lives on.** The card is cancelled, unless another host call waits on it or the
  runtime is closing (`broker/mod.rs:1178-1201`). An abort can also arrive before its request (`:1154-1167`), and it wins
  over an answer that comes at the same time (`:1002-1027`). "A call that ended" does not cover this.
- **A second pass after the wait.** The request is decided once more, must not file another card, and starts the ten
  minutes of the "Once" answer (`broker/mod.rs:974-981`, `:1088-1106`).

**Smallest fix:** events have ids and may overlap. Each has a time limit that does not run during a kernel service, and
the kernel can cancel one. The kernel keeps the waiting and the abort order. Add these to the written event list, since
the split has to encode them:

| Event or field | Today |
|---|---|
| Request, with its kind: gate, ask, after an answer, check only, silent check | `gate_with`, `ask_pass(may_file)`, `check`, `allows` |
| Redirect hop: the grants this fetch already used (even if expired since) and its fixed address | `covered_by`, `broker/mod.rs:1345`; `stored_hop_pin`, `:1298` |
| Wait abandoned, with "others wait" and "closing" | `abandon`, `:1178` |
| Items covered now, after a pick | `covered_items`, `:1605` |
| Answers not yet delivered, and mark delivered | `broker/approvals.rs:1236`, `:1254` |
| Draw the waiting cards; list, set and revoke grants; revoke a conversation's; grant from a notice | `:1133`; `broker/grants.rs:593-660`; `broker/mod.rs:1856` |
| User job starts and ends | `broker/job.rs:88`, `:78` |
| Reviews left half way, at start | `review/mod.rs:94` |

The design already covers several requests of one call, filed all or none (`broker/approvals.rs:505-602`).

### 6. "No answer is a refusal" is wrong for some events (medium)

It is right for a request. For the others:

- **A tap that gets no reply** must not become a Deny. The card stays, and the screen says it did not work.
- **A revoke that gets no reply** must not look done. Today a failure is returned to the screen
  (`broker/grants.rs:622`).
- **Removing an extension** stops if its permissions could not be removed (`agent.rs` `forget_permissions`), so that
  nothing of it reaches a later extension of the same name. Keep that.
- **Unreadable spending limits** fall back to the defaults today; they do not refuse (`gateway.rs:145-148`). So the
  row's reason, "an error refuses today", is true of permissions but not of everything.
- **For a request,** a killed process is not the user's no. The kernel should start it again and ask once more within
  the time limit. This is safe because writes come only with the reply. Then it refuses as "not available", never with
  the words for a user's denial.

**Smallest fix:** give the meaning of "no answer" for each kind of event.

### 7. Two parsers for one address or argument (medium; could give untrusted input something new)

Today one Rust value is parsed, checked, shown and connected to. Permission paths come from the `url` crate
(`broker/path.rs:236-290`), "site and subdomains" from the Public Suffix List (`broker/site.rs`), and unsafe characters
from Unicode tables (`broker/capability.rs:97`). A "Once" answer is pinned to the exact text of the arguments
(`broker/approvals.rs:1099`), and requests are compared by stored text (`broker/request.rs:669-680`).

*Case:* JavaScript parses the address again and reads another host than the kernel connects to. The card names one site
and the request goes to another. Or it parses and rewrites an MCP call's arguments: a large number is rounded, and the
card shows a value that is not sent.

**Smallest fix:** the kernel parses and normalizes. A request arrives with its path, the host to show, its registrable
domain, its address if local, and the exact argument text. The trusted side never parses an address, and it treats the
argument text and stored request text as opaque strings. It may parse a copy to show it. The same goes for time zones
(the skipped-hour check, `broker/approvals.rs:1898`), if the engine has no zone data. Add hostile addresses and big
numbers to the recorded exchanges.

### 8. Spending: who compares the count with the limit (medium)

Section 5 keeps the counting in the kernel "without a message for each", and moves the limit. Today the comparison and
the count are one transaction before each request is sent (`gateway.rs:158-172`). If the trusted side makes the
comparison, either every request costs a message, or parallel requests pass a limit already reached.

**Smallest fix:** the trusted side sets the number. The kernel compares and counts in one transaction, refuses, and
sends an event at 80% and at the limit, for the notice. This is for the same reason (c) as the counting and restores no
defence: the number stays the trusted side's to change.

### 9. Table owners are not enough (medium)

- **Shared tables.** Both sides write `audit` and `notices`, and `settings` mixes the spending limits
  (`gateway.rs:38`) with other settings such as the default model. Give `settings` owners by key. Let both sides add
  audit rows and notices through one kernel operation that keeps the once-a-day rule (`policy/mod.rs:323`).
- **The audit log is append-only** by two triggers (`policy/schema.rs:72-75`). This is today's rule and is missing from
  the kept list. Add it, reason (a).
- **State outside `policy.db`.** MCP servers, their read-only opt-in and its pins are in `mcp.json`, written after the
  decision under a separate lock (`mcp/mod.rs:932-968`). Reviewed skills and custom providers are files too
  (`export.rs:517-534`). "Replies carry the writes" and the revision cannot cover these. Name an owner for each. The
  lightest rule: the kernel owns the file, the reply asks for the change as an effect (finding 1), and the change counts
  as a changed fact (finding 2).
- **Reading MCP answers stays in the kernel.** It follows open streams piece by piece and must block a server at once
  (`mcp/mod.rs:15-42`). Only the resulting facts go across.

## Can wait for the slice they name

### 10. The filter for private addresses (medium; before the fetch service)

The row says "every connect address goes through it today". The filter works on *names*. An address written as a number
passes `check_literal` whenever it is the request's own origin (`egress/mod.rs:1932-1945`), and the module text says so:
it "is connected to once its own `net:` rule allows it". The permission is the only guard. Since the trusted side is
allowed every address by default, `http://192.168.1.1/` would go through, against the row.

**Smallest fix:** the trusted side's requests use the strict rule that sign-in uses, which also checks addresses
written as numbers (`egress/auth_http.rs:266-277`), with the exceptions named one by one. Correct the row's evidence.

Add one more row, reason (a): **no request may reach the local sockets PiDroid reserves**, for a sign-in in progress and
for Anytype, whatever the permission (`egress/mod.rs:1788-1830`). It should cover the trusted side's requests too.

### 11. The secrets rows (medium; text now)

- **"The binding is set where the secret is entered" is not true of all of them.** An MCP sign-in's binding comes from
  the server's saved address (`mcp/config.rs:319-343`). Anytype's is made by the kernel from the address the bridge
  answers, and is held in memory, not sealed (`anytype/link.rs:952-955`). A restored key brings its own from the backup
  (`secrets/mod.rs:468`). *Fix:* "the kernel makes the binding when the user enters, signs in, links or restores; the
  trusted side can neither supply nor change it". MCP server policy moves, so say that the server's address is read by
  the kernel, not sent by the trusted side.
- **"Only to the addresses it is bound to" is less than today's rule.** The placeholder is also allowed only in its own
  header, once, and never in the address or body (`egress/secrets.rs:9-19`, `:492-520`). A provider's key goes only on
  that provider's routes, with no other credential beside it (`egress/mod.rs`, module text). An MCP token goes only to
  the exact endpoint while the server is on, and is dropped on a redirect elsewhere (`egress/mod.rs:123-126`). *Fix:* the
  row says "under all of egress's placeholder rules, on every hop", and the fetch service uses that same code.

### 12. Addresses and files named by the untrusted side (medium; before those services)

The address row is right, but the kernel cannot tell where an address came from. *Fix:* the fetch service takes "for
this call", and the kernel then runs the ordinary permission check. Make it the default way to fetch, so that code has
to say when a request is its own. MCP sign-in already fetches addresses that a server names, with no card, public ones
only (`egress/auth_http.rs:12-16`). It stays in the kernel, so name it as the exception.

**The same row is missing for files.** The trusted side may read files, and the untrusted side names paths (a draft
folder, a skill). Today such reads go through the permission check, or are left to a caller that "has authorized the read
itself" (`vfs/mod.rs`, `read_bounded`), and links are refused. *Case:* an extension proposes a folder it may not read,
and the review card or an error message shows its contents. *Fix:* add "or a file path" to the row, with the same "for
this call" argument, reading only inside the VFS and never through a link.

### 13. Restore runs where the core never starts (medium; before the grants-in-words slice)

The restore screen words the backup's permissions with Rust (`jni/mod.rs:698`) in a process of its own that never starts
the core (`RestoreActivity.kt:33-37`). It reads a staged copy of the backup, not the live store. The restore also drops
grants, waiting cards and reviews in one transaction (`export.rs:1327-1372`). *Fix:* the trusted process can be started
from there, the read service names which store it reads, and the restore event works on the staged one. Or keep the
wording and the filter in Rust until this slice, and say so.

## Kept restrictions that I found right

- Secret values never enter JavaScript; sign-in and token refresh stay in Rust (`egress/auth_http.rs:1-10`).
- The untrusted side reaches the trusted side only through the kernel; taps come from the kernel. No host function
  reaches a review's answer (`ui/review.rs`, `answer_review`). Settings and the Inbox change permissions only from the
  UI side.
- A process of its own, confined; code checked at each load; built in a fresh converter; no change of row format from
  the phone. These are new rules with no counterpart in today's code to compare with, and I found no conflict.
- Replies carry the writes, with a revision: right in principle. An answer and its grant are one transaction today
  (`broker/approvals.rs:893-1105`), and findings 1, 2 and 4 make the rule hold.

Two of today's rules are not in the list and should be, reason (a): the audit log is append-only (finding 9), and the
reserved local sockets (finding 10). A third needs only a mention: the untrusted side's storage refuses the name
`policy.db` (`storage/mod.rs:71`).

## What untrusted input could gain if nothing changed

- An unused "Once" answer used after its call ended (4).
- An "allow" from facts just withdrawn, or a card filed for a removed extension (2).
- A card that names another host or value than the one used (7).
- A local address or a file reached through a trusted service (10, 12).

None needs the trusted side to be hostile.

## Notes for the recording harness

Record the revision, the facts, the clock and any random ids as inputs, or the JavaScript cannot give the same reply.
Compare the effects list too. Include overlapping events, an abort against an answer, a call that ends before the reply,
and a reply that is asked again.

## Not checked

- Nothing was run: no timing, memory, or Android behaviour. The spike's figures were taken as given.
- Section 7 (changes from the phone), and the signing question in the idle process design.
- Read only in part: `jsbuild/`, `skills.rs`, `agent.rs`, `ui/app.rs`, `ui_runs.rs`, `mcp/oauth/`, `signin/`, `device/`.
  Source and skill proposals look like the extension review of finding 1, but I did not trace them.
- The Kotlin and Flutter sides, beyond the manifest and the header of `RestoreActivity.kt`.
- Whether the JavaScript engine has time zone data (finding 7 says "if").
- Work in progress that will change this code before the split: pid-fixt, and packages.
