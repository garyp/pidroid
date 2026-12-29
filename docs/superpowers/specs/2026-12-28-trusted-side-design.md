# The trusted side: a split designed for the move to JavaScript (pid-32cv, pid-sov5)

Software architect, 2026-12-28. Design only; no code before the work is scheduled. Version 3 of this file.
Based on main, `docs/architecture.md`, the epic pid-sov5 and the built-ins survey. I read code and ran nothing.

Status: rewritten after the owner's answers of 2026-12-28 (section 1). Versions 1 and 2 designed the trusted
JavaScript as something the kernel must be defended against. The owner has ruled that out. This version keeps a
restriction on it only for one of three reasons, and section 5 lists each one kept and each one dropped. It needs the
independent reviewer's check against the owner's words before it is final. That check has passed ("Fourth look" in
`review-2.6.0/trusted-side.md`), and its text changes are in.

## 1. The owner's decisions (2026-12-28)

1. **The end goal.** "The end goal is definitely to move more of the code into JavaScript and reduce the size of the
   Rust runtime... We're not going to stop at just having 2 separate halves in Rust."
2. **How far the trusted JavaScript is trusted.** "I feel like you are locking down the trusted JavaScript process too
   much. In my mind, it's trusted pretty much the same as the current Rust code. The Rust code is trusted a little bit
   more, to be fair, but the trusted JavaScript process should be close. And any changes to it or changes I have to
   approve, they can't be made automatically by the agent... if there's a bug in the trusted JavaScript code that
   handles approvals, how is that any different from a bug in the trusted Rust code today that handles approvals?"
3. **Network.** "The network access should still go through the Rust core, and the secrets should still stay out of
   the JavaScript... I think it makes sense for the trusted JavaScript to have network capability and for the default
   policy to be that it's allowed all network access."
4. **Changes made on the phone.** "A key on the phone is fine."
5. **An update that meets a local change.** "Can we handle it using the same process we're currently using for app
   updates to the agent JavaScript process, where it rebases the commits on top of the new version, and if there's
   problems, it blocks them and puts an inbox notice... I don't think anything changes, does it?"

**The answer to his question in 2:** a logic bug in approval code is no different in JavaScript than in Rust. I had
designed against two things that are different: the engine is written in C, and the code can change on the phone.
The second is covered by his approval of every change. The first justifies a process of its own and keeping secrets
out, and nothing more that I can show a concrete case for (section 5).

## 2. Three parts

| Part | Language at the milestone | Language at the end | Trust |
|---|---|---|---|
| **Kernel** | Rust | Rust | Trusted |
| **Trusted side** | Rust | Signed JavaScript, a process of its own | Trusted nearly as much: it is shipped by the release or approved by the owner |
| **Untrusted** | JavaScript | JavaScript | Untrusted, as today: Pi Durable, extensions, model output, scripts |

The security boundary that matters runs between the untrusted side and the other two. The line between the kernel
and the trusted side is drawn by what must be Rust, not by distrust.

## 3. What each part holds

**Kernel: what has to be Rust.**
- Secrets: storing them, the screen where one is entered, and putting one into a request for the addresses it is
  bound to. No JavaScript holds a secret's value. The same for sign-in: the exchange of codes for tokens and their
  refresh are built in Rust and never reach JavaScript (`egress/auth_http.rs`).
- Carrying network requests (the egress proxy and TLS), for both JavaScript processes, with the filter for private
  and local addresses that every request passes today, and counting model traffic where the bytes pass.
- The file system, the stores, backup files, building (converter, bundler, package store).
- Starting and confining every JavaScript process; reading every frame from the untrusted side as hostile.
- Delivering the user's taps as real input: the untrusted side cannot make one.
- Checking that the trusted JavaScript is the shipped one or one the owner approved, and falling back.
- Android access, local models, media.

**Trusted side: everything that decides.** At first what is called policy today:
- Permissions: matching requests to grants, the whole of every approval card including web addresses, what an
  answer grants, revoking, leases.
- Review: what a review card says, and when a review is applied.
- MCP server policy, schedule checks, the user job's scope, spending limits, Inbox notices, grants in words for
  Settings and restore.

Later, anything else in the Rust core that decides and is not on the kernel list can follow it: this is the owner's
"move more of the code into JavaScript". The built-ins survey's Rust table is the list to go through.

**It has, through kernel services:** its tables in the store, files, the clock, and the network, allowed everywhere
by default. "Everywhere" means every address the kernel's ordinary rules allow, with the local-network exceptions
the app has today. Requests go through the kernel, which attaches a secret by name where one is bound to the address.

## 4. The interface

The two parts are separate programs at the end, so the interface is messages. That is the one fact the Rust
milestone must respect.

- **Events in:** the kernel passes the trusted side what happens: a request from the untrusted side (one or several
  of one call, or "would this be allowed?"), a tap, a call or extension that ended, a review that is ready, a
  schedule or MCP server being created, a restore, a start after an update.
- **Service calls out:** while handling an event the trusted side calls kernel services: read its tables, read a
  file, fetch from the network, show a card, apply a review, start a build.
- **Replies carry the writes:** a verdict comes with its row changes and the store revision it was based on. The
  kernel commits both in one transaction, or asks again if the revision moved. This keeps an answer and its grant
  atomic, and stops a grant revoked a moment ago from being used.
- **One `policy.db`**, with each table given an owner in step 1's plan.
- **Versioned messages**, so a kernel and a trusted bundle from different releases refuse each other clearly.
- **No answer is a refusal.** For an ended call the kernel ends its leases and waiting calls itself.

The event list is today's code paths given names. It is not closed by principle: a new event or service is added
when a feature needs it, as a function is added in Rust today.

**How the milestone keeps the interface honest:**
- **Separate crates.** The trusted-side crate depends only on a small interface crate (plain data types and the path
  grammar), never on the kernel.
- **Every message is encoded and decoded at the seam in all test builds.**
- **Recorded exchanges** (the event, the service calls and their results, the reply), hostile requests included.
  The JavaScript must give the same replies. This is the acceptance test of each slice that moves.

## 5. Restrictions: kept and dropped

A restriction on the trusted side is kept only if (a) today's Rust code has an equal one, (b) it protects against
the untrusted side, or (c) it makes the code simpler or more reliable.

**Kept**

| Restriction | Reason |
|---|---|
| A secret's value never enters JavaScript; the kernel attaches it | Owner's words. (a): today "JS only ever sees `pidroid-secret:<name>`" (`secrets/mod.rs`) |
| A secret goes only to the addresses it is bound to, and the binding is set where the secret is entered, in the kernel | (a): today the binding is sealed with the credential and egress substitutes only "for the bound origins". Without it "secrets stay out of JavaScript" would mean little, since the trusted side could ask for any secret to be sent anywhere. See section 10 |
| A process of its own, confined like the others | (b): untrusted JavaScript in the same process could change it. The engine is C |
| The untrusted side reaches it only through the kernel | (a) and (c): that is how requests arrive today, and Pi Durable's seams stay as they are |
| Only shipped or owner-approved code runs as trusted; the kernel checks at every load | Owner's words: "they can't be made automatically by the agent" |
| An address supplied by the untrusted side is fetched only with the permission the untrusted side would need | (b): otherwise an extension or the model gets a request out with no card by having trusted code fetch it. This limits the untrusted side, not the trusted one, which may fetch anywhere for its own purposes |
| The filter for private and local addresses applies to the trusted side's requests | (a): every connect address goes through it today, Rust's own requests included |
| Sign-in codes, tokens and refresh stay in the kernel | (a): `egress/auth_http.rs` |
| Model traffic is counted in the kernel's egress; the limit and its notice belong to the trusted side | (c): counting covers every redirect and chunk without a message for each |
| A change made on the phone may not touch packages or the build setup | The approval screen cannot show what they bring in |
| A change made on the phone may not alter the row format | (c): the shipped version can always take over |
| A changed trusted side is built in a converter process that has handled nothing else, and its bundle and bytecode are checked at each load | (b): the usual converter handles untrusted pages |
| The screen that approves a change to the trusted side is the kernel's | The same reason: the code being replaced should not draw the approval of its replacement |
| Taps come from the kernel | (b) |
| Durable state lives in the store, not in the process's memory | (c): Android may kill the process at any time, and it must restart cleanly |
| Replies carry the writes, with a revision | (c): atomic, no race with a revoke |
| No answer is a refusal | (a): an error refuses today |

**Dropped from version 2**

| Dropped | Why it was there |
|---|---|
| No network for the trusted side | Defence against a bad trusted bundle. Now: network through the kernel, allowed everywhere by default |
| The kernel's own record of allowed addresses, its one-time fill at update and restore, and removing an address on the tap | The same. The trusted side owns approvals fully |
| Address lines and buttons on cards drawn by the kernel | The same. The trusted side draws the whole card |
| "The floor" as five promises, and the test that installs a hostile trusted bundle | The same. What remains is the secrets rows above, tested as ordinary kernel tests |
| Spending limits and "apply a review only after the user's answer" enforced in the kernel | The same. Both are decisions and move; only the counting stays (kept list) |
| No file access; every fact passed in the request; the trusted side remembers nothing | Partly replay, partly distrust. Services cover it, and recorded exchanges record the service calls |
| A closed list of questions | Distrust. It grows as Rust code moves |
| The kernel checks every answer against the floor | Distrust. It checks that a message fits its schema, as a type does in Rust |
| Moving text first because it is "safer" | Distrust. Slices move in the order that is easiest |

**What this accepts,** in plain words: once it is JavaScript, a bug in the trusted side, or a flaw in the engine
reached through data the untrusted side controls, can approve anything and send what it sees to any address. The
same is true of a bug in today's Rust approval code, except for the engine flaw, which would have to survive a
confined process. A secret's *value* stays out of reach either way, but its *use* does not: a trusted side that has
been taken over could push to the user's GitHub or spend on their model account, since both go to bound addresses.
The spending limit would not stop it, because the limit is its own. It still could not change the trusted code,
which needs the kernel's screen.

## 6. The steps

Compressed on the owner's word of 2026-12-29 ("I don't think we need to spread it over so many releases ... I
would suggest that we compress that project into fewer releases"): preparation during 2.6.0, the split first in
2.7.0, the move in slices from 2.7.0 and complete by 2.8.0 at the latest, changes from the phone in the release after
the move is complete. The steps keep their order and merge one after another on main.
`docs/superpowers/specs/2026-12-29-trusted-side-fewer-releases.md` gives the reasons.

The move is not promised whole for 2.7.0 because of the other work planned there (owner's release plan of
2026-12-29): skills and built-ins as extensions change the review code, and settings pages and the pull request
button change user jobs and the checks behind a form tap. Those are parts that move, and a slice is not translated
while a feature is being built in it.

| Step | What | Release |
|---|---|---|
| 0 | Less to move: one "waiting on you" mechanism (pid-fixt), one review (pid-qabj), named permissions replaced by paths | 2.5.0, 2.6.0 |
| 0b | Measure the code mode script process on an emulator (pid-kmjn): start time, one event and reply across the process boundary, memory beside the runtime, with a bundle of realistic size. The interface written down; 2.6.0's new core code placed on the side it will live on. **Preparation, in new files:** the kernel starts a confined, signed JavaScript process that does nothing yet; the trusted bundle is embedded in the APK, whose signature covers it; the harness that records exchanges; the paper review of section 8. **The phone check (pid-alfp):** the owner runs a development build with the idle process for a day or two, and it counts how often Android stopped the process and its memory. If the check fails, the plan changes before any policy has moved | 2.6.0 |
| 1 | **The split in Rust:** two crates, the interface of section 4, an owner for every table, the recorded exchanges . The first change after 2.6.0 is cut, since it moves the files that pid-qabj and pid-fixt change | 2.7.0 |
| 2 | **The trusted process:** the kernel starts a confined JavaScript process from a bundle embedded in the APK and covered by its signature; the core loads it only from there, never from a copy in app data. First slices move. Checked on a phone: whether Android kills the process in the background (pid-alfp). From here the architecture page's rule changes (appendix A) . In 2.7.0 the slices that no other 2.7.0 work touches move: permission decisions and their cards | 2.7.0 |
| 3 | **The rest of policy moves.** Events that read each other's rows move together (a request, its answer, its end). A slice ships when the JavaScript passes the recorded exchanges, and its Rust is deleted in the same change . Review and user jobs move after the features that change them have landed | 2.7.0 if there is time, otherwise 2.8.0 |
| 4 | **Change the trusted side from the phone** (section 7). Its design and build can run during 2.7.0; the merge waits for the release that completes the move to be out | The release after the move is complete: 2.8.0, or 2.9.0 |
| 5 | **More of the core follows,** piece by piece from the survey's Rust table, as ordinary work | After |

- **Why changes from the phone are a release of their own.** Once every approval is decided in a separate process, a stopped process means requests
  are refused. That should settle in real use before the same code becomes replaceable on the phone, so a fault has
  one possible cause. Step 4 also has its own security review.
- **Main stays shippable.** Policy moves in slices behind one interface, and each slice deletes its Rust when the
  JavaScript passes the recorded exchanges. So 2.7.0 ships with whatever has moved, some policy in Rust and some in
  JavaScript, and needs no decision in advance about where the line falls.
- **The split goes first in 2.7.0,** as the first change after 2.6.0 is cut. The features of 2.7.0 are then written
  on the side they will live on. A feature and the slice it changes are never worked on at the same time: the
  feature lands in Rust, then its slice moves.

## 7. Step 4: changes made on the phone

It is the app's own source flow (source editing design, sections 3 and 4; `jsbuild/reconcile.rs`), with one
addition: the fingerprint.

- **Proposing and approving.** The assistant proposes a change as it proposes a source change today. The kernel
  shows the diff on its own screen and the owner confirms with the phone's key (fingerprint or screen lock; with no
  screen lock it is not offered). The assistant cannot install one.
- **What the key signs.** The change, not the built bundle: the whole ordered list of approved changes with a
  counter, the digest of the shipped source they sit on, and a SHA-256 over each file's path, old bytes and new
  bytes as shown on the screen (git's ids are SHA-1 and the assistant writes the commits). The kernel records the
  last counter it accepted; turning a change off raises it too.
- **Building.** The kernel builds the bundle itself, in a converter process that has handled nothing else, and
  records the digests of the bundle and its bytecode in its own store, which no backup restores. It checks them at
  every load. A change may touch only the trusted side's source, not the build setup or packages.
- **An update.** Exactly today's process. Before anything starts, the kernel replays the signed originals onto the
  new shipped source. A clean replay that builds and passes the start-up check runs with **no new approval**, as a
  clean rebase of the app's source does (that design's D5). A conflict, a merge commit or a failed check sets the
  change aside: the shipped version runs alone and the Inbox says which commit and files. Bringing it back is an
  ordinary proposal with a fingerprint.
  - The check is today's: it builds and starts. "Starts" includes answering a few fixed requests with well-formed
    replies, whatever the verdict, which refuses no real change and catches a bundle that loads but cannot answer.
    It is **not** the recorded exchanges, which hold the shipped answers and would refuse every real change.
  - **What this check misses:** a clean merge can silently change what a rule means, with no fault then or later.
    The Inbox item that today's process files for carried-over changes says so for the security rules.
  - Today's boot watchdog applies, and the kernel's own screen can turn a change off. Otherwise a change that fails
    on every request would leave an app that refuses everything.
  - The check runs before the store is migrated, and only the version that will run migrates it. A change that reads
    rows in a way the update broke is either caught by the check, shows as a fault later, or gives a wrong answer
    silently (see above).
  - A change made on the phone may not alter the format of the rows, so the shipped version can always take over.
- **When a change is set aside,** the owner's rules are off and the shipped ones apply. If the change was stricter,
  that loosens security. The notice says so and is also a phone notification, since a scheduled run may start before
  the Inbox is opened. It says in one line why the change was set aside and opens straight to the review that
  puts it back (product manager).
- **A restore on another phone.** The key stays behind, so local changes are not in force. The Inbox says they are
  waiting, and they are offered together in one review where they can be.

## 8. Reviews before release

- **During 2.6.0, before any slice moves:** the interface and the kept restrictions of section 5, on paper, by a
  reviewer who did not write them; and the phone check of step 0b.
- **Adversarial, before each release that moves policy** (2.7.0, and 2.8.0 if the move finishes there), covering the
  split and every slice moved so far (product manager's condition),
  aimed at the untrusted side, which is still the adversary. It starts when the last slice is in review, not at the
  cut:
  - hostile request fields aimed at the trusted side's parsing and at what cards say;
  - a card that could be made to say one thing and grant another by the requester's input;
  - no path from either JavaScript process to a secret's value, and no secret sent to an address it is not bound to;
  - the trusted process killed or hung: requests are refused and the app recovers;
  - the old Phase 4 classes.
- **The update check** covers the split and the move (product manager's condition): data written by the last
  release, with waiting cards, lasting answers and reviews in it, is updated in one migration and behaves the same.
  It runs for 2.7.0 on the mix that ships, and again for the release that finishes the move.
- **Before the release with changes from the phone is cut:** forged, replayed, reordered or downgraded changes; the build and load checks of section 7.

## 9. Checked against the commitments

- **OD-13** is amended by the owner's decision (appendix A): from step 2 the trusted JavaScript is trusted.
- **OD-34:** approving, building and falling back need no network.
- **OD-35:** the trusted side is core, in small modules; no extension knows it and none can add to it.
- **OD-36:** the owner's approval of a change is trusted.
- **OD-19, OD-8:** one interface, one store, no defences without a concrete case.
- **Release data survives:** no data moves for the split.

## 10. For the owner: nothing to decide, two things to know

- Which addresses a secret may be sent to stays bound in the kernel, set where the secret is entered. This is
  today's rule (`egress/secrets.rs` substitutes only when "the request origin is one of the binding's origins"), so
  it follows from "secrets should still stay out of the JavaScript".
- The one real difference from Rust is the engine, which is written in C: a flaw in it, reached through a hostile
  request field, could approve anything. It would have to survive a confined process, and it could neither replace
  the trusted code nor read a secret.

## 11. Not verified

- Nothing was run. Hop cost, process start and memory wait for step 0b; background kills for pid-alfp.
- How much of `ui/`, `mcp/`, `skills.rs` and `jsbuild/` separates cleanly was judged from names and call sites.
- Step 5's list has not been drawn up.

## 12. History of this file

- Version 1 (2026-12-27): recommended stopping at the Rust split and deciding again.
- Version 2 (2026-12-28): designed for the move, with a kernel floor against a bad trusted bundle; independently
  reviewed three times (`review-2.6.0/trusted-side.md`). Its interface points that were about reliability are kept
  (one store, replies carry writes, encoding at the seam, recorded exchanges, events for ended calls and restore);
  the third look's points on signing, building, notices and migration order are in section 7.
- 2026-12-29: the releases compressed from four to two on the owner's word (section 6); reviews and the update check
  regrouped to match (section 8). No change to what is built.
- 2026-12-29, later: with the owner's release plan (packages in 2.6.0; skills and built-ins as extensions, settings
  pages and the pull request button in 2.7.0), the split stays first in 2.7.0 and the move is complete by 2.8.0 at
  the latest; changes from the phone follow in the next release (section 6).
- Version 3: the floor and the other defences against the trusted side removed on the owner's word (section 5).
  Not taken from the third look, because the owner asked for today's process unchanged: signing a list of changed
  answers and allowing only those after an update, and asking for the fingerprint again when an update changed a
  file the local change also touches. Today's flow does neither.

## Appendix A: text to record

**`docs/architecture.md`, "Trust", replacing the first bullet and the text added by PR 356:**

> - The Rust core is the only hard security boundary. All JavaScript, Pi Durable and every extension included, is
>   untrusted. (OD-13)
> - This will change, by the owner's decisions of 2026-12-28 (OD-38): the Rust core is to shrink to a kernel, and the
>   code that decides (permissions, approvals, review, and later more) is to move into signed JavaScript in a process
>   of its own. The Rust split is a milestone, not the end. The trusted JavaScript is trusted nearly as much as the
>   Rust code: do not design against it as if it were hostile. It has network access through the kernel. The kernel
>   keeps secrets out of all JavaScript, runs only trusted code that the release shipped or the owner approved, and
>   confines each process. All other JavaScript stays untrusted. The first bullet holds until the release that ships
>   the first trusted JavaScript. (`docs/superpowers/specs/2026-12-28-trusted-side-design.md`)

**Owner decision 38, additions to the row** (his words are in section 1, items 2 to 5): the trusted JavaScript is
trusted pretty much the same as the current Rust code; it has network capability through the Rust core, allowed by
default, with secrets kept out of it; a key on the phone may approve a change; an update follows the app's own
rebase process.

**Note on pid-sov5 and pid-32cv:**

> Owner (2026-12-28): the trusted JavaScript is trusted nearly as much as today's Rust and is not to be locked down
> as if hostile; it gets network access through the kernel, allowed by default; secrets stay in the kernel. The
> design (docs/superpowers/specs/2026-12-28-trusted-side-design.md, version 3) drops the kernel's address record,
> kernel-drawn address lines and the hostile-bundle test, and lists what is kept and why in its section 5. Releases
> (as of 2026-12-29, compressed on the owner's word): preparation and the phone check in 2.6.0, the split and all
> of permissions and review in trusted JavaScript from 2.7.0 and complete by 2.8.0, on-phone changes in the release
> after that.
> Nothing is open for the owner. The independent reviewer passed version 3 against his words (fourth look).
