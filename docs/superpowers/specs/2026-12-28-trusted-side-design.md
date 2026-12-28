# The trusted side: a split designed for the move to JavaScript (pid-32cv, pid-sov5)

Software architect, 2026-12-28. Design only; no code before the work is scheduled.
Replaces `docs/superpowers/specs/2026-12-27-trusted-side-proposal.md`. Based on main 4c743c68, `docs/architecture.md`,
the epic pid-sov5 and the built-ins survey. I read code and ran nothing. Line counts are `wc -l` on main.

Status: revised after the independent review (`review-2.6.0/trusted-side.md`, "change first, then have the revision
checked"). I took every point. Changed parts are marked **[T1]** to **[T6]** after the review's sections; section 13
lists them.

## 1. The owner's decision (2026-12-28)

> "The end goal is definitely to move more of the code into JavaScript and reduce the size of the Rust runtime. I think
> having an intermediate milestone where it's still all Rust, but just divided into 2 separate halves like you
> proposed is a good idea. But the end goal is definitely moving that second half into JavaScript. We're not going to
> stop at just having 2 separate halves in Rust."

So the first proposal's question ("stop at the split, or go on?") is answered. The split is a milestone on a settled
road, and it must be drawn as if the second half were already another process in another language.

## 2. Three parts

| Part | Language at the milestone | Language at the end | Trust |
|---|---|---|---|
| **Kernel** | Rust | Rust | The hard boundary |
| **Policy** | Rust | Signed JavaScript, a process of its own | Trusted because it is signed |
| **Untrusted** | JavaScript | JavaScript | Untrusted, as today: Pi Durable, extensions, model output, scripts |

The untrusted side never talks to the policy part. It asks the kernel, as today; the kernel asks the policy part and
then enforces the answer. Pi Durable's seams do not change.

## 3. Where the boundary runs

The test for each piece of today's Rust: **is it a mechanism or a decision?** A mechanism does a thing and must be
correct for the app to be safe (kernel). A decision says whether, or what the user is told (policy).

**Kernel: stays in Rust for good.**
- Secrets and their injection at egress. No JavaScript, trusted or not, ever holds a secret.
- The egress proxy, TLS, and the addresses the user has allowed (3.1).
- The virtual file system: mounts, path resolution, reading and writing.
- Starting and confining every JavaScript process, and checking every frame from any of them as hostile.
- The channel that carries the user's taps, and what the kernel draws itself (section 5).
- **Live state [T2]:** leases, waiting calls, abort switches, what a call created, which requests its gate let run.
  These are in memory in `Broker` today and stay in the kernel. Policy keeps nothing between two questions, so it
  can be restarted at any time.
- `policy.db` as a store, backup and restore, switching versions with the watchdog.
- Building: the converter and bundler, the package store and downloads, snapshots and digests.
- Spending limits (`gateway.rs`) **[T1]**.
- Signature checks of the policy bundle, refusing a downgrade, falling back to the shipped bundle.
- Android access (device, calendar, notifications, sign-in), local models, media.

**Policy: Rust at the milestone, JavaScript at the end.**
- The broker's decisions: matching requests to grants, what an approval card says, what an answer grants
  (`broker/` 9,200 lines, less its path grammar, wire code and live state).
- Review: what a review card lists and warns about. In the reviewed-change design a kind has three steps;
  **prepare** and **apply** are kernel, **describe** is policy.
- Grants in words for Settings and the restore screen; which grants a restore keeps or combines.
- MCP server policy, schedule argument checks, the user job's scope, Inbox notices.

### 3.1 The floor [T1]

**What a hostile or broken policy part can do.** Everything the kernel lets policy decide. It can write a false card
("read the weather") and record a wide grant from the user's honest tap, or never ask at all. So it can let the
untrusted side read and write the user's files, use the calendar and other device sources, share, call MCP tools,
schedule runs, spend on models up to the kernel's limit, call any address the user has allowed with that address's
secret attached, and get an extension or a source change installed by describing it falsely. From the first slice
that ships, signed JavaScript is trusted with the user's consent. Signing is the protection.

**What it cannot do, whatever it answers: the floor.**
1. Read a secret.
2. Reach an address the user has not allowed on a line the kernel drew.
3. Forge a tap, or apply a review the user did not answer.
4. Spend past the kernel's limit.
5. Replace itself, or leave its process.

**How 2 works.** There is no list of confirmed hosts today: every `/net` address is "ask", and the approval is the
confirmation. So:
- On every card that would make an address reachable, **the kernel draws the address line and the buttons itself**,
  from the request. Policy supplies the words around them. One card, one tap.
- The kernel records the address with the length of the answer (once, one hour, this conversation, always) and
  enforces it at egress, whatever policy later says.
- This holds for every way an address becomes reachable: a web request, each new host of a redirect, a model provider
  an extension declares (its install card), an MCP server, a device on the local network, and which secret goes to
  which address.
- **Revoking:** when the user revokes an address in Settings, the kernel removes it from its record on the tap
  itself, without waiting for policy.
- **A one-time fill.** The record is new in step 1. At the update the kernel fills it from what the user already
  allowed: `/net` and `@net` grants, model providers and MCP servers. Otherwise every "always" answer would stop
  working. After a restore the kernel fills it the same way from the backup's data.

The floor is a test from the first day of the split: a deliberately hostile policy part is installed and the suite
shows the five lines hold.

## 4. The interface, designed for the move

### 4.1 Rules

1. **Messages only.** Every call is a request and a reply of plain data with a stated size limit.
2. **The kernel asks; policy answers.** Policy never starts a conversation and never addresses the untrusted side.
3. **Policy holds nothing and remembers nothing [T2].** No file handle, socket, secret or database connection, and no
   state between questions. Every fact it needs is in the request: the clock, which extension owns the tool, the
   model providers in use, MCP tools marked read-only, device source declarations, whether an address is pinned to a
   local device, the items a picker card offers. That is also what makes a recorded exchange replayable.
4. **Fail closed.** No answer, a late answer, or one that does not fit its schema is a refusal. Per question: for
   `decide`, `answer` and `check`, refused; for `ended`, the kernel ends the leases and waiting calls itself and
   keeps a removed extension's grants unusable; for `migrate` and `restore`, the old rows stay untouched; for
   `describe` and `notify`, nothing is shown and a review cannot be answered.
5. **The kernel checks every answer against the floor.**
6. **Versioned.** Each message type has a version, so a bundle and a kernel from different releases refuse each
   other clearly.

### 4.2 Questions the kernel asks [T2]

| Question | Asked when | Reply |
|---|---|---|
| `decide` | A call arrives with one or several requests, bound to the call's input. Two modes: ask if needed, or only say whether it would be allowed | Per request: allow, refuse with a reason, or ask with this card. All cards of one call are filed or none |
| `answer` | The user tapped a card, revoked a grant in Settings, or granted from an Inbox notice | Row changes |
| `describe` | A review reaches "waiting"; Settings or the restore screen lists grants | The card's sections; each grant in words |
| `ended` | A call ended or was stopped; an extension was removed | Row changes: cards cancelled or denied, grants revoked |
| `restore` | A backup is restored in parts | Which grants are kept and how they combine |
| `check` | A schedule, MCP server or user job is created or changed | Accept, or refuse with a reason |
| `notify` | An event the user may need to see | Inbox notices and notification text |
| `migrate` | First start after an update or restore | Row changes that bring policy's tables to this version |

Each is today's code path given a name. The list is closed; a new question is new surface. The restore screen runs
today in a process that never starts the core, so the policy part must be startable there too.

### 4.3 The store [T3]

- **One `policy.db`, owned by the kernel**, with each table marked kernel or policy. Every table gets an owner in
  step 1's plan, including settings, the audit log, spending use, reports, extension versions and runs, and composer
  drafts. No second file and no migration of the user's data for the split.
- **Policy only reads.** Its one service besides snapshot reading (a review's file by digest, size-limited) is
  reading its own tables.
- **A reply carries the writes:** "this verdict, and these row changes, based on store revision N". The kernel
  commits verdict and rows in one transaction if the revision is still N, and asks again otherwise. So an answer and
  its grant stay atomic, and a grant revoked while policy was thinking cannot be used. The kernel refuses row changes
  that name a kernel table, and asks again only a small fixed number of times before refusing.

### 4.4 Cost of the hop [T4]

The kernel may reuse an allow only for the **same** request from the same asker, until the earliest of: its expiry,
a change of store revision, a change of the facts of rule 3, or the end of the call. An allow from a Once answer is
never reused. Many files at once go in one `decide`. Reuse across a folder is added only if the measurement shows a
need, because the kernel would then match prefixes and denies itself, which is policy again.

### 4.5 How the milestone proves the interface [T5]

- **Separate crates.** `pidroid-policy` depends only on a small interface crate of plain data types, which also
  holds the path grammar both sides need. The compiler then refuses a shortcut.
- **Recorded exchanges.** Whole exchanges as data: request, facts, clock, every store read, the reply. Hostile and
  malformed requests included. The JavaScript policy part must later give the same replies; this is the acceptance
  test of every slice that moves.
- **Every message is encoded and decoded at the seam in all test builds.** That proves "messages only" at almost no
  cost. A few tests use a real second process for a crash, a hang and a late answer.

## 5. What the kernel draws itself

- The address line and buttons of every card that makes an address reachable (3.1).
- Entering a secret, and which address it goes to.
- Confirming a change to the policy part itself (step 4): version, diff, fingerprint.

## 6. The steps

Releases agreed with the product manager (2026-12-28), who moved the split from 2.6.0 to 2.7.0: 2.6.0 already
carries packages and the reviewed change, which rewrite parts of the same core. If either slips, step 1 does not move
up unless the coordinator sees the core is quiet.

| Step | What | Release | Security boundary |
|---|---|---|---|
| 0 | Less policy to move: one "waiting on you" mechanism (pid-fixt), one review (pid-qabj), named permissions replaced by paths | 2.5.0 and 2.6.0, already planned | Unchanged |
| 0b | **Measure the process we already have [T5].** The app already runs a second confined QuickJS process, the script child of code mode, so no special build is needed (owner, 2026-12-28). On an emulator, measure that process: start time, the time for one question and answer across the process boundary, and its memory beside the runtime. Limits named beforehand: start under 300 ms, one question and answer under 5 ms at the median, under 20 MB resident when idle. Use a release build; load a bundle of about the size policy will be (generated code is enough), since the script child starts nearly empty; measure the start both cold and right after a kill; report the slowest 5% as well as the median. A check on a phone follows only if a time is over a quarter of its limit or memory over half, since an emulator runs on server cores and does not show how Android reclaims memory under pressure. The case beside a local model waits until local models are in use. Also: the interface written down, and 2.6.0's new core code (package store, shared review) placed on the side of the line it will live on | 2.6.0 | Unchanged |
| 1 | **The split in Rust:** kernel and policy crates, the interface of section 4, an owner for every table, kernel-drawn address lines, the recorded exchanges, the hostile-policy floor test, the hop measured | 2.7.0 | Unchanged |
| 2 | **Security design review, then the trusted process:** the kernel starts a confined JavaScript process from a bundle shipped in the APK and signed with the release key; signature check, fail closed. First slice: `describe` and `notify`. Checked on a phone before this ships: whether Android kills the policy process in the background, for example during a scheduled run with the screen off, and what a request then costs | 2.8.0 | Changes here (OD-13) |
| 3 | **Move the rest:** `decide`, `answer` and `ended` together, since each reads the rows the others write; then `check`, `restore`, `migrate`. A slice ships when the JavaScript passes the recorded exchanges, and its Rust is deleted in the same change. Adversarial review rerun before the release | 2.9.0 | As step 2 |
| 4 | **Change the policy part from the phone:** the assistant proposes, the user sees the diff on a kernel screen and confirms; device key; downgrade refusal and fallback; offline (OD-34). A review of this path | 2.10.0 | As step 2 |

- Step 1 carries most of the design risk and none of the security risk.
- **Step 2 is not "text only" [T6].** A false card gets a real tap. It comes first because it writes no rows, so it
  is the smallest slice, not because it is harmless. The reviews before it are for that reason.
- Step 4 is last because it is the only step where code the release did not ship becomes trusted. Two rules for it:
  - **A change made on the phone may not alter the format of policy's rows.** Then the shipped bundle can always
    read them, and falling back never ends in "every request refused".
  - **An app update against a policy part changed on the phone:** see question 3. The app's own editable source has
    a flow for this (`jsbuild/follow`); step 4's design says whether policy reuses it.

What the Rust runtime loses by the end of step 3, roughly: most of `broker/`, the describing half of `ext/`,
`skills.rs` and `jsbuild/proposal.rs`, the policy in `mcp/`, and the content half of `ui/` (`ui/app.rs`, 3,600
lines, mixes both today). The policy crate's size after step 1 is the real number.

## 7. The security review

- **On paper, before step 2 builds:** the threat model, the floor and the interface, by a reviewer who did not write
  them.
- **Adversarial, before the releases of steps 2 and 3:** the old Phase 4 classes, plus
  - a hostile policy bundle against each line of the floor;
  - false card text: a card that says one thing and grants another;
  - hostile request fields from the untrusted side aimed at policy's parsing and card text;
  - forged, replayed or downgraded bundles;
  - a memory bug in the JavaScript engine inside the trusted process;
  - the policy process killed for memory or hung: every request must be refused, and the app must recover.
- **Before step 4:** the signing and update path on its own.

## 8. Settled here, and left open

- **Chord in the trusted process:** no. Eight questions; less trusted code is worth more than a general object
  system.
- **The trusted process uses no Pi Durable.** Plain TypeScript, bundled.
- **An extension cannot add a question or a review kind** (OD-35: policy is core).
- **Anytype's pairing link** stays in the kernel because it carries a credential. Whether Anytype becomes an ordinary
  MCP server is decided in step 3's design (agreed with the product manager).
- **A phone without a fingerprint:** the device key is unlocked by the phone's screen lock (fingerprint, PIN or
  pattern). With no screen lock at all, changing the policy part on the phone is not offered.

## 9. Checked against the commitments

- **OD-13** changes at step 2; appendix A has the wording. Until then it stands.
- **OD-34:** signing, review and fallback need no network.
- **OD-35:** the policy part is core, in small modules behind one interface; no extension knows it.
- **OD-36:** a user who confirms a change to the policy part is trusted; the kernel screen says plainly that this
  code decides what the assistant may do.
- **OD-19:** the interface is the seam the commitment asks for.
- **Release data survives:** no table moves for the split; the kernel's address record is filled once from existing
  grants (3.1). Later changes to policy's tables go through `migrate`.
- **OD-8:** one store, no throwaway policy process, no folder-wide reuse.

## 10. New surface

Internal to the core, none of it public to extensions: the policy interface (eight questions, two read services),
the policy bundle's format and signature, table ownership in `policy.db`, the kernel's record of allowed addresses,
kernel-drawn address lines. From step 4, one user-facing addition: proposing and confirming a change to the policy
part.

## 11. For the owner

1. **Changes made on the phone (step 4):** is a key kept in the phone, unlocked by fingerprint or screen lock, enough
   to make a changed policy part trusted? Or must every policy part carry the release key, so a change still needs a
   build from your machine? I recommend the phone's key: without it, security rules cannot be changed from the phone.
2. **Addresses:** should the part of the app that can never be changed from the phone always show you the web
   address before the assistant first reaches it? I recommend yes. It stops a bad change to the security rules from
   sending your data to an address you never allowed.
3. **Updates:** when an app update changes the security rules and you have changed them too, which wins? I recommend
   the update's version, with your change offered again for review, so a security fix is never missed. (If you pick
   your own version instead, an update that changes the row format meets the fallback rule of section 6, and step 4
   must handle that.)

## 12. Not verified

- Nothing was run. The hop's cost, a second QuickJS process's start time and memory, and the policy crate's real size
  are unknown until steps 0b and 1. The three limits in step 0b are my judgment, not measured needs: the policy
  process starts once with the app, a permission check happens on every file and network request, and the process
  is idle most of the time.
- Whether Android kills a long-lived policy process in the background. The script child lives for one script, so the
  existing process cannot show this. If it is killed, every request waits for a cold start or is refused. It is
  checked on a phone before step 2 ships, not before step 1.
- How `ui/` separates into transport and content was not read in full. The reviewer did not read `mcp/`, `skills.rs`
  or `jsbuild/` beyond names and call sites, and nor did I for this revision.

## 13. Changed after the independent review

| Mark | What changed | Where |
|---|---|---|
| T1 | The floor: no host list exists today, so the kernel draws the address line and buttons of every card that makes an address reachable and records it for the length of the answer. The "can" list now names false cards and every kind of access. Reviews applied only on the user's answer, and spending limits, are in the floor. | 3, 3.1, 5 |
| T2 | Eight questions instead of six: several requests per call, "would this be allowed", `ended`, Settings and Inbox answers, grants in words, `restore`. Facts come in the request. Live state stays in the kernel; policy remembers nothing. | 3, 4.1, 4.2 |
| T3 | One `policy.db` with tables marked by owner, not two files. Policy only reads; replies carry row changes with a store revision. | 4.3 |
| T4 | An allow is reused only for the same request, never from a Once answer. | 4.4 |
| T5 | Proofs: crates and recorded exchanges kept; the suite in a Rust policy process replaced by encoding every message in tests. A measurement of a second QuickJS process moved before step 1; after the owner's question (2026-12-28) it measures the existing code mode process on an emulator, not a special phone build. | 4.5, 6 |
| Second look | The address record's one-time fill at update and restore; revoking removes an address on the tap; what failing closed means per question; kernel tables refused in row changes and a limit on asking again; question 2 reworded. | 3.1, 4.1, 4.3, 11 |
| T6 | Step 2 is not "text only". `decide`, `answer` and `ended` move together. Rules for fallback and for an update meeting an on-phone change. Owner questions reworded and one added. | 6, 7, 11 |

## Appendix A: text to record

**`docs/architecture.md`, "Trust", replacing the first bullet:**

> - The Rust core is the only hard security boundary. All JavaScript, Pi Durable and every extension included, is
>   untrusted. (OD-13)
> - This will change, by the owner's decision of 2026-12-28 (OD-38): the Rust core is to shrink to a kernel, and the
>   policy code (permission decisions, approval and review cards) is to move into signed JavaScript in a process of
>   its own. The Rust split into kernel and policy is a milestone, not the end. From the release that ships the first
>   trusted JavaScript, the rule reads: the kernel is the hard boundary for secrets, the addresses the app may reach,
>   the user's taps, spending limits and process confinement; the signed policy part is trusted because the release
>   key or the user signed it; all other JavaScript stays untrusted. Until then the first bullet holds. Design the
>   core's interfaces for the move. (`docs/superpowers/specs/2026-12-28-trusted-side-design.md`)

**Owner decisions, new row 38:**

> | 38 | **The trusted side moves to JavaScript** (2026-12-28). The end goal is to move more of the code into JavaScript and reduce the size of the Rust runtime. Dividing the Rust core into two halves, a kernel and a policy part, is an intermediate milestone; the second half then moves into signed JavaScript. This amends decision 13 from the release that ships the first trusted JavaScript: the kernel stays the hard boundary, and only the signed policy part becomes trusted JavaScript. | "We're not going to stop at just having 2 separate halves in Rust." |

**Note on pid-sov5 and pid-32cv:**

> Owner (2026-12-28): the end goal is settled. The two-part Rust split (kernel and policy) is a milestone; the policy
> part then moves into signed JavaScript ("We're not going to stop at just having 2 separate halves in Rust").
> Recorded as owner decision 38, which amends decision 13 from the release that ships the first trusted JavaScript.
> The design is docs/superpowers/specs/2026-12-28-trusted-side-design.md: the interface is drawn for the move, in
> steps aimed at 2.6.0 (a measurement of the existing code mode process) to 2.10.0, the split itself at 2.7.0. For the owner: the three questions in
> its section 11.
