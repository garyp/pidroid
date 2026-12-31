# Limits come from the environment: the decision, and a check of the agreed 2.6.0 designs

Software architect, 2026-12-29. For the Product manager to copy into the repository; I commit nothing. I read the
designs named below; nothing was run. Today's limits in the code are the audit thread's work, not this note's.

## 1. Owner decision 40 (text for `docs/superpowers/decisions/2026-11-24-pidroid-v2-owner-decisions.md`)

| 40 | **Limits come from the environment, and features scale to it** (2026-12-29). "It seems there are a lot of arbitrary limits currently implemented in the app. It is, of course, important to build an app that is resilient and doesn't crash or have bugs. But limits should mainly stem from environmental constraints, such as available storage space or RAM or things like that. Whenever possible, features should be built to scale to the limits of the environmental constraints. As an example, that means that when doing a git clone, it should be using streaming I/O so that it can scale to the limits of the storage available rather than holding everything in memory and be limited by RAM and CPU." How the architect applies it (not the owner's words): a limit names the resource it protects and the measurement behind its number. Work on data of unknown size streams or pages; it does not hold the whole in memory. A limit that guards against untrusted code or hostile data is still allowed, set where possible on the lower-level resource (a process's memory, free storage with a reserve, time) and not on a count or a size of the thing itself. Limits of an outside service, and limits the user sets, are not ours to remove. |

## 2. Text for `docs/architecture.md`, under "Shape"

- Limits come from the environment (storage, memory, time), and features scale to it: work on data of unknown size
  streams or pages and does not hold the whole in memory. Every limit names the resource it protects and the
  measurement behind its number. A guard against untrusted code or hostile data is set on the lower-level resource
  where it can be. (OD-40)

And in CLAUDE.md, a short section "Limits come from the environment (owner, 2026-12-29)" with the same sentences
and "Owner decision 40 records it; check designs against it."

## 3. How to judge a limit (for designs and reviews)

| Kind | Example | Verdict |
|---|---|---|
| The environment itself | "Not enough storage", "the phone is out of memory" | The right kind. Fail with a plain message, lose nothing. |
| A fixed size or count standing in for memory, because the code holds the whole thing | "a file up to 32 MB", "10,000 files" | The kind the owner means. Stream or page, and the limit goes or becomes storage. |
| A piece size inside a streaming design | "at most 4 MiB of output per call" | Fine. It is how streaming bounds memory; the total is not limited. |
| A guard against untrusted code or hostile data | A download that never ends, a compressed file that unpacks to fill the phone, an extension that floods the Inbox | Allowed. Prefer a budget on the resource (the process's memory, a storage reserve, time). Name what it protects. |
| An outside service's limit, or the user's own setting | GitHub's push size, a spending limit | Not ours. Say whose it is. |

## 4. The agreed 2.6.0 designs against it

| Design | Limit | Verdict | What to do |
|---|---|---|---|
| Packages (pid-8far), 5.2 | The converter takes 64 MiB of input for one bundle; "the one limit the user cannot lift" | **Does not meet it as written.** A fixed size stands in for the converter process's memory, with no measurement given. A bundler does hold its input in memory, so some limit is real. | Set the limit on the converter process's memory, sized from the phone, and measure what input that allows. Fail as "this set of packages needs more memory than this phone has". Change the design's wording before step 1 is built. |
| Packages, 5.2 | "The core downloads bytes under a size cap"; "capped unpack"; "size caps while reading" | **Does not meet it as written.** The numbers are not given, and a download or unpack to storage needs none. | Stream to storage. The limit is free storage with a reserve. The lock's hash already stops a download that is not the expected file. For the unpack, stop when the reserve is reached. The card already tells the user when a set is large and lets them decide, which is right (OD-36). |
| Reviewed change (pid-btix), 4 | A snapshot is "at most 2 MiB of text files" for an extension and "4 MiB of any type" for a skill | **Does not meet it.** These are today's numbers carried over (`ext/snapshot.rs`). They exist because a snapshot and its diff are held and shown whole. An extension with packages, or a skill with images, will hit them. | Store the snapshot as files and page the diff. The thread fixing cut-off lines in review diffs is already making diffs readable in pieces; pid-qabj's card should build on that. Needs a short design note in pid-qabj or pid-1m5w; the audit thread should bring it to me with today's numbers. |
| Reviewed change, 3 | The number of waiting reviews is capped per owner | Meets it as a guard: it stops one untrusted extension flooding the Inbox. | Keep. The design should give the number and say what it protects (the user's attention), since no resource is at stake. |
| `pidroid:bytes` (2.5.0 and my 2.6.0 proposal) | `push` makes at most 1 MiB of output per call, 4 MiB at most | Meets it. It is a piece size; the caller loops and the total is unlimited. | Keep. |
| `pidroid:bytes` | 64 open inflaters per extension, 256 in all | A guard on a count. The resource is native memory outside the JavaScript heap, which an extension could otherwise hold without limit. | Acceptable. In the 2.6.0 ticket, state the memory each one holds and consider a byte budget in place of the count. |
| `pidroid:bytes`, my proposal | One-call `inflate` takes a required `max` from the caller | Meets it: the caller's own bound against a hostile stream, not an app limit. The JavaScript heap is the real ceiling. | Keep. I add to the ticket that no fixed ceiling is put on `max`. |
| `pidroid:files` `envFs` (2.5.0) | A file is read and written whole, up to 32 MiB | **Does not meet it**, and it is the owner's own example in small: the whole file crosses in one host call. | Not a 2.6.0 design; it belongs to the audit. The fix is reading and writing in pieces through the file environment, which upstream Pi Durable's readers already allow. |
| Settings pages (pid-h045) | One entry of the `settings` slot holds up to 128 KiB (other slots 32 KiB) | A guard on untrusted extensions' stored surfaces. A number without a measurement. | Keep for 2.6.0; the design should say what it protects (the policy database and the size of one message to the app) and why 128. |
| Question and answer in the chat (pid-jrvy) | None of its own | Meets it. | Nothing. |
| Trusted side | Model spending limits; the 20 MiB memory target for the trusted process | The first is the user's setting. The second is a measurement target, not a limit on a feature. | Nothing. |
| Trusted side (pid-6bfk, planned) | An event has 5 s of the trusted process's own time | Time: a hung process would otherwise hold a waiting call. The number is a guess: 50 times the slowest cold start on the emulator (104 ms). | To be measured in pid-alfp, then confirmed or changed. |
| Own-code changes and pull requests (pid-9r3c, pid-ye08) | Diff caps "per file and stated"; and my own review asked to "cap the number of requests a plan may list" | The diff caps are to go once diffs page. My request added a count with no resource behind it. | I withdraw the count: the plan is already bounded by the size of one message from the runtime, and the form lists every address. I have told that thread. |
| Resolving packages (pid-vdfw) | 8 requests to the registry at once (`FETCHES`) | It bounds sockets and documents being written, not how many packages there are. Unmeasured. | Keep. Measure with a large set if a look-up is slow. |
| Resolving packages (pid-vdfw) | The converter's answer is at most 8 MiB (`RESOLVE_MAX_OUTPUT`) | It protects the app's memory, which holds the answer whole. Unmeasured: a lock entry is under 1 KiB. | Keep. It goes when snapshots stream. |
| Resolving packages (pid-vdfw) | The converter may give no answer for at most 120 s (`QUIET`). It answers once, at the end of a round, so this is the time of one round | Time: a converter that hangs would otherwise hold the one-build turn and the proposing call until the user stops it. Unmeasured: how long a round of a large set takes on a phone is not known. | Keep. Measure with a large set; raise it if a round comes near. |
| Resolving packages (pid-vdfw) | A package published in the last 7 days is said to be new (`RECENT_DAYS`) | Not a limit: a product number on the install card. | Nothing. |
| `git` results (pid-fe05) | The model reads at most 48 KiB of a result or error, with list pages of 38 KiB; a script gets up to 256 KiB | Meets it as a guard on the model's context: Pi Durable cuts a tool's output at 50 KB, and the untrusted frame takes under 200 bytes of that. The rest is reached by narrower calls and `after`. | Keep. Once the frame or its cut handles one long line (the 2.7.0 ticket), take the model trimming out of the git extension. |

## 5. What I do next

- Reviews from now on ask of every limit: which resource, which measurement, and why it cannot stream or page.
- The three "does not meet it" rows in designs I wrote or passed (packages twice, review snapshots) need their
  design text changed before the steps that build them. I will change the packages and reviewed-change files when
  the audit thread brings today's numbers, so the two are settled together and not twice.
