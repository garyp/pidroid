# One reviewed-change primitive (pid-btix)

Software architect, 2026-12-28. Design only, for 2.6.0. Based on main bbaf3bd6, `docs/architecture.md`, and the
product requirements in the newest note on pid-btix (requirement numbers below are that note's). I read code and ran
nothing.

Status: revised after the independent review (`review-2.6.0/reviewed-change.md`, "change this first, then build").
Changed parts are marked **[R1]** to **[R6]** after the review's sections; section 13 lists them. The product manager
checked the first draft and agreed the changes (2026-12-28T13:03Z); its wording and conditions are in 4.1, 4.4 and
4.5.

## 1. The problem

The core has three flows in which the assistant proposes files and the user reviews them on a card the app draws:

| | Extensions | Skills | PiDroid's own code |
|---|---|---|---|
| Tool | `propose_extension` | `propose_skill` | `propose_source_change` |
| Host function | `ext_propose` | `skill_propose` | `source_propose` |
| What is proposed | A draft folder | A draft folder; also a file import and Add from git, started in Settings | A commit in the source folder |
| Waiting proposals | `ext_proposals` table | `skill_proposals` and `skill_proposal_files` tables | `source_proposals` table, one slot |
| Card data | `UiExtensionProposal` | `UiSkillReview` | `UiSourceProposal` |
| Answer | `answer_extension_proposal` | `answer_skill_proposal`, `approve_skill` | `answer_source_proposal` |
| What "installed" means | A copy in Rust's store, pinned by digest | The files stay where the assistant can write them; a record holds the approved hash | A new version in Rust's store, with a watchdog |
| Code | `ext/proposal.rs` 1,250 lines | `skills.rs` 3,040 lines | `jsbuild/proposal.rs` 1,580 lines |

Each was built for its own feature. None can be used by an extension, which is why skills are core: a skill is
instructions the model follows, so adding one needs the user's review, and only the core can ask for that. Packages
(pid-8far) add a fourth thing to review.

## 2. Commitments that apply

From `docs/architecture.md`: Rust is the only security boundary (OD-13); the user's informed choice is trusted
(OD-36); resources are paths with the verbs read, write and call; an extension uses only official APIs and the core
knows no extension (OD-35); a new feature should mostly be an extension on what the core already has; don't
over-engineer (OD-8); self-modification works offline (OD-34); a release update keeps the user's data; show what the
situation needs (OD-37).

## 3. Nearest existing mechanisms

- **For the review:** the extension proposal. Rust takes its own snapshot of what was proposed, builds the card from
  it, stores the waiting proposal, and only the user's answer through the trusted UI installs exactly that snapshot.
  The primitive is that flow made general, with what is specific to extensions moved behind a small interface.
- **For the reviewed folder [R1]:** `/extensions/<name>/<version>`, which the runtime can already read and never
  write, with reading allowed by default (`fs_default` in `broker/capability.rs`). The reviewed folder copies it,
  including the default.
- The skills flow is not the base because it trusts by a hash record over files the assistant can still write. The
  own-code flow is not the base because it is tied to git commits and one slot.

## 4. The primitive

### 4.1 A review

A review is a proposal to change one thing, built from a snapshot Rust has taken itself. All three flows share: one
table, one card, one answer call, one set of states.

**States [R2].** All are stored, so a restart resumes or returns to waiting.

| State | Meaning |
|---|---|
| Preparing | Rust is snapshotting and the kind is checking. A refusal here goes back to the assistant as its tool error and makes no card, as extension tests do today, so the assistant can fix it at once. The conversation shows that step as failed with the reason, as any failed tool step, so the user is not left wondering. Requirement 1d still holds: such a change cannot be installed |
| Waiting | The card is shown. May carry a reason when a previous apply failed |
| Applying | The user answered Install. The kind is doing its work, which may take long: an approved own-code change waits until the assistant is idle; an extension with packages downloads, builds and tests |
| Ended | Installed, dismissed, replaced or withdrawn |

Applying that fails returns the review to Waiting with the reason in plain words and the offer to try again. Nothing
is half installed, and the running version stays untouched meanwhile. "Try again" is offered only where it can help,
such as a failed download. Failing tests cannot be fixed by trying again: the card says so, and the failures also go
to the assistant, as today; its fixed version then replaces the waiting review.

**A kind** is a small Rust interface with three steps: **prepare** (may refuse to the assistant), **describe** (what
the card's sections hold), **apply** (may take long and may fail). There are three kinds (section 5), and an
extension cannot add one.

**Lifecycle.**
- A waiting review for the same thing is replaced by a newer one, and the new card says so (requirement 4).
- A review whose base changed is withdrawn with a notice, never shown with a stale diff. Rust checks this before
  showing a card, at Install, and after an app update or a restore.
- Reviews do not expire by time. The number of waiting reviews is capped per owner, so one extension cannot fill the
  Inbox.
- Dismiss ends the review and tells the proposing conversation it was declined (requirement 3). **This is new work:**
  today all three flows only drop the proposal, so the assistant keeps believing its proposal is pending. It is
  skipped when a settings page started the review.

### 4.2 The card

One card for every kind, drawn by the app from Rust's data, in the order of requirement 1:

| Section | From |
|---|---|
| a. Headline: who asks and what for | Rust: the owner ("PiDroid asks" or "The skills extension asks"), what the item is called, its name, and a version when the kind has one |
| b. What it says about itself | The proposer's words and the content's own description, marked as their words |
| c. What it will be able to do, and what is added or removed | The extension kind only, where "None" is said plainly. Left out elsewhere: "None" under a heading about abilities would mislead for a skill |
| d. Checks the app ran | The kind |
| e. Packages | pid-8far, when the snapshot has a `package.json` with dependencies |
| f. Content: files for something new, a diff against what is installed for a change, folded when long | Rust, from the snapshot and what is installed |
| g. Install (or Add, Apply) and Dismiss | Fixed |

Where the content came from is shown under the headline: the assistant's writing, a file, or a git address, folder and
commit. For the core's own skills-from-git it is the app's statement, as today. For an extension it is shown as the
extension's words until user jobs are open to extensions and Rust can tie the fetched folder to the snapshot.

It shows in the Inbox, as a waiting row in the conversation that proposed it, on the Settings screen for a review
started there, and as a notification that names the kind and the item and nothing from the content (requirement 2).
The Inbox entry and the notification should be a third kind of the one "waiting on you" item of pid-fixt, not a
fourth pipeline.

### 4.3 A reviewed folder, for the plain kind only [R1]

A folder the runtime can read and never write, whose content changes only when the user installs a review.

- Path: `/reviewed/<extension>/<store>/<item>/…`. Reading is `read /fs/reviewed/…`, allowed by default as
  `/extensions` is.
- No grant allows writing there, with one stated exception: removing exactly one whole item, nothing below it and
  nothing else. That is `write` on the item's path through the ordinary approval card. The card names the item in
  words, never the path, and says the item is deleted and whether it can be brought back. When the user removes an
  item themselves in Settings there is no card.
- Rust keeps a digest per item and checks it at start and after a restore, as extensions are checked against their
  pin. Not on each use. An item whose digest does not match cannot be read until the user reviews it again or
  deletes it, and the user is told.
- `/reviewed` is in exports and backups. Waiting reviews are dropped on restore, as waiting proposals are today.
- The existing stores stay where they are. `/extensions` holds every version with the active one in `policy.db`, and
  an own-code version is edits plus an index outside the VFS; neither fits this layout, and nothing needs them to.

No new verb and no new kind of grant.

### 4.4 What an extension declares and calls

In `package.json`, read by Rust before any of its code runs:

```json
"pidroid": { "stores": { "skills": { "noun": "skill" } } }
```

`noun` is what the card calls an item. It is the extension's word and is shown as such, also on the extension's own
install card, which says that it keeps reviewed items.

**No `effect` list [R3].** The first draft let an extension pick what its items do from a fixed list, so the app could
word a warning. That does not hold: an extension could declare `data` and use the files as instructions, and the app
cannot tell. Instead every plain item's card carries one fixed line in the app's voice: "(Extension name) decides how
this is used. The assistant may follow it as instructions, or it may run as code." It is always true and needs no
manifest value. The name is the extension's name as the app knows it, never text the extension supplies. (Wording by
the product manager.)

One module, `pidroid:review`, and one public host function behind it:

```ts
propose(api, context, {
  store: "skills",
  item: "internal-comms",
  from: "/workspace/skill-drafts/internal-comms",  // the folder to snapshot
  says?: string,                                   // the proposer's own words, shown as such
}): Promise<{ id: string }>
```

- Rust takes the owner from the tool call the runtime names. That keeps an honest extension inside its own stores
  (requirement 5). It is advisory against other JavaScript in the same runtime, as every per-extension rule is
  (OD-13); what holds regardless is that nothing enters a reviewed folder without the user's answer on the app's
  card.
- It returns once the review is waiting. The tool call does not wait for the answer.
- One item per review. Importing a Pi package, which adds several skills and prompts on one card today
  (`UiPackageReview`), stays in the core as it is until skills move.
- **Product condition for pid-a55s (product manager, 2026-12-28):** importing one package stays one card for the
  user, however many skills and prompts it holds; one card per skill is refused. So before skills move, the
  primitive must allow several items in one review, shown as one card that lists each item and can be opened item
  by item.

**How the owner learns of a change [R4].** It reads its folder when it needs it: in its prompt section, its tools
and its settings page. That is right after a restart with no extra code. It does not rely on a file watch: an
extension has no documented way to start one at load, a watch reports nothing from before it started, and replacing
a folder can show as gone and back. A watch may be added as an optimisation. Settings page handlers (pid-h045)
therefore need a file environment; that goes into their design.

### 4.5 When the owner goes [R6]

- Turned off: its items and waiting reviews are kept.
- Updated to a version that no longer declares the store: the items are kept and unreachable; Settings shows them
  under the extension with the choice to delete.
- Deleted: the dialog offers two plain choices with neither preselected: delete the extension and its items (naming
  how many and of what kind), or delete the extension and keep them. Kept items stay listed in Settings, where they
  can be deleted. Its waiting reviews are withdrawn.
- A different extension installed later under the same name gets the kept items only after the user says yes on its
  install card, which lists them. Reading `/reviewed` is allowed by default, so this needs a rule of its own: kept
  items of a deleted extension cannot be read by the runtime until the user says yes on that install card. After a
  no they stay listed in Settings, still unreadable.

## 5. Kinds

| Kind | Used by | Prepare | Describe | Apply |
|---|---|---|---|---|
| Extension | `propose_extension` | Snapshot under the extension rules; run the tests in the sandbox when there are no packages to fetch | Capabilities, providers and secrets from the manifest, with what an update adds or removes; test result; packages | Fetch and build packages and run the tests when prepare could not; then the loader loads the version |
| Own code | `propose_source_change` | Read the commit; build and start-up check | The check results; packages | Wait for idle; switch version with the watchdog, fallback and set-aside handling, as today (requirement 6) |
| Plain | Every extension's stores | Snapshot under the store's rules | The fixed line of section 4.4 | Replace the item's folder with the snapshot in one step, keeping the previous content as its earlier version |

- The extension and own-code kinds are today's code moved behind the interface. They stay core because they use
  private functions.
- Each kind brings its own snapshot rules (`Rules` in `ext/snapshot.rs` is already a value): an extension is at most
  2 MiB of text files, a skill 4 MiB of any type.
- The extension kind with packages is the test of the interface. On paper: prepare snapshots and, if every package is
  on the phone, builds and tests, so the card shows a passed result as today. If packages must be fetched, prepare
  resolves the lock (pid-8far's look-up), the card shows the packages and says tests run after download, and apply
  fetches, builds and tests. A failed download returns to Waiting with the package, the reason and "try again". Failing
  tests return to Waiting without it and go to the assistant (section 4.1).

## 6. What this does to each flow

- **Extensions.** `propose_extension` uses the review with the extension kind. Old-style extensions are still
  rewritten through this card (pid-w3eh). Packages for extensions need only this and can start once it exists.
- **PiDroid's own code.** `propose_source_change` uses the review with the own-code kind. This is the riskiest move
  and gains the least, so it comes last and can slip until PiDroid's own packages need it.
- **Skills.** With the plain kind and a store declared by a skills extension, proposing, reviewing and installing a
  skill need nothing from the core. Moving skills is pid-a55s; it also needs settings pages by extensions (pid-h045)
  and the composer's skill picker as a command.
- **Packages.** A section of whichever review carries the `package.json`.

## 7. Stored data and upgrade [R5]

- New: one `reviews` table and the snapshots it points to; the `/reviewed` tree with a digest per item.
- **Waiting proposals from the last release.** `ext_proposals` and `skill_proposals` store no base digest, so "keep
  when the base still matches" cannot be applied to them. Their files are migrated and the card is built again
  against what is installed now. One is withdrawn, with a notice, only when its files no longer match their own
  digest. An extension's tests run again, since the update changes the API stamp. None is lost silently
  (requirement 7). This runs at an app update only: a restore drops waiting reviews (section 4.3).
- **Installed extensions and own-code versions:** unchanged.
- **Installed skills** move later (pid-a55s), and this design allows for it: they live in `/files/skills`, where the
  user and the assistant can edit them, each with an on or off switch. Approved ones whose hash still matches move to
  `/reviewed`. Changed or never reviewed ones stay where they are as drafts, and the user is told. On or off becomes
  the extension's own setting. The migration also runs after a restore from an older release.

## 8. New surface

- VFS: the `/reviewed/<extension>/<store>/<item>` tree, readable by default, writable only by an installed review,
  with removal of one whole item as the stated exception.
- Manifest key: `pidroid.stores` with `noun`.
- Module: `pidroid:review` with `propose`.
- Host function: `review_propose`, public. `ext_propose` stays when the extension kind moves to the review;
  `skill_propose` and `source_propose` end as separate entry points when their flow moves to `review_propose`.
- Stored format: the `reviews` table with its states; a digest per reviewed item.
- UI API: one review card type and one answer call, replacing three of each as each flow moves.
- New behaviour: the assistant is told when a review is dismissed.
- No new verb, grant kind or permission subject.

## 9. Lighter alternatives

- **An ordinary `write` approval on a skills folder.** `/files` already asks for writes. It falls short because a
  lasting "allow" would cover every later change too, and the card is not tied to a snapshot of what will be
  installed.
- **Share only the inside:** one table, card and answer for the three core flows, with no reviewed folder and no API
  for extensions. It removes the duplication and leaves skills in the core, so it does not meet the ticket. It is
  step 1 of the build.

## 10. Build order

1. The review with its states, the card and answer, and the extension kind. Migration of waiting extension
   proposals. **Packages for extensions can start here.**
2. The reviewed folder, `pidroid.stores`, `pidroid:review` and the plain kind, with a small example extension.
3. The own-code kind, needed only before PiDroid's own packages.
4. Skills (pid-a55s).

## 11. Not verified

Nothing was run. From the reviewer, also by reading only: how file watches behave around a replaced folder. Not
checked by either of us: settings pages by extensions (pid-h045) and pid-fixt beyond their tickets; the size of the
work.

## 12. For the owner

Nothing to decide. To tell him: skills can become an ordinary extension on this, it comes in steps, and existing
skills move with an upgrade.

## 13. Changed after the independent review

| Mark | What changed | Where |
|---|---|---|
| R1 | No `/reviewed/pidroid/…`. Extensions and own-code versions stay where they are; the reviewed folder is for the plain kind only and copies `/extensions`, including read allowed by default. | 3, 4.3, 7 |
| R2 | Stored states: preparing, waiting, applying, and back to waiting with a reason. A kind has prepare, describe and apply. A failed check in prepare goes to the assistant and makes no card. | 4.1, 5 |
| R3 | The `effect` list is gone. One fixed line in the app's voice on every plain item. This replaces two points of the product check: the "strongest wording when undeclared" rule is no longer needed, and section c is left out for every plain item. | 4.2, 4.4 |
| R4 | The owner reads its folder when it needs it; no reliance on a watch. Settings handlers need a file environment. | 4.4 |
| R5 | Waiting proposals are migrated by rebuilding their cards; a digest per item checked at start and after a restore; `/reviewed` in exports; how installed skills will move. | 4.3, 7 |
| R6 | What happens to items and reviews when the owner is off, updated, deleted, or its name is reused. | 4.5 |

Also taken: telling the assistant about Dismiss is stated as new work (4.1); removal is a stated exception (4.3);
ownership is advisory (4.4); a git address is the extension's words for now (4.2); limits per kind and a cap per
owner (4.1, 5); the reviewer's three corrections on the second look: failing tests go to the assistant and get no
"try again" (4.1, 5), a restore does not migrate waiting proposals (7), and a digest mismatch blocks reading (4.3);
one item per review, with Pi package import left in the core for now (4.4); the lighter "ordinary
write approval" alternative (9); the build order (10).

## Amendment, 2026-12-29: limits follow owner decision 40

Owner decision 40: limits come from the environment, and features scale to it. This section replaces "an extension
is at most 2 MiB of text files, a skill 4 MiB of any type" and wins where the two differ. Today's numbers, from the
limits audit (pid-933s, main 1cc7c18): an extension snapshot is 128 files, 512 KiB a file, 2 MiB in all, depth 6, six
text file types (`ext/snapshot.rs`); a skill snapshot is 256 files, 1 MiB a file, 4 MiB, depth 8, any type, with a
1 MiB record and 256 KiB of review text (`skills.rs`, `ext/proposal.rs`). Snapshots are staged in memory.

1. **A snapshot is stored as files, not held in a record.** The review row holds the snapshot's identity, not its
   bytes, and each kind keeps the bytes where it already does:
   - an extension's snapshot is the files it already stages (`ext/store.rs`);
   - own code's snapshot is in `js/git`: its identity is the commit, the base commit, the active generation and the
     overlay digest, read back and checked by digest as today. It gets no second store, which would lose the commits
     the install history needs;
   - a skill's and the plain kind's (pid-1m5w) is a folder of files for each review in the core's own store, copied
     file by file. A folder for each review needs no reference counting.
   The limit is free storage, keeping the core's one storage reserve.
2. **The card lists and pages.** The file list is read in pages, and each file's diff is read in pieces, as the
   diff-view work (the thread fixing cut-off lines) provides. So the limits on review text go.
3. **Removed:** the total size, the per-file size as a snapshot rule, the file count and the depth, for extensions,
   skills and the plain kind. **Own code keeps today's caps** (the overlay's, the import's and the tree walk's) until
   those paths stream: its overlays, trees and diffs are held in memory and read again at every start. The limits
   audit lists them with that reason, and a ticket removes them with the streaming.
4. **Kept, with the reason:**
   - Which file types an extension may hold (text types the user can read on a card). This is a rule about what can
     be reviewed, not a size.
   - A file that is run as code must still pass the converter, whose limit is its memory (see the packages design's
     amendment). That is the converter's limit, reported as such, not a snapshot rule.
   - The cap on waiting reviews per owner: it protects the user's attention from one untrusted extension. Storage
     used by waiting snapshots is bounded by that cap and the reserve, and freed when a review ends.
5. **A very large change** is said on the card (so many files, so much added), and the user decides (OD-36).
6. Build: step 1 (pid-qabj) keeps today's rules if it is already built; this amendment is done in the step that adds
   the plain kind (pid-1m5w) at the latest, since kept items with images are where the old sizes bite first. A
   release that changes how snapshots are stored migrates waiting reviews from the last release, or withdraws them
   with a notice, as section 3 already does for a changed base.
7. **Own code on the shared review (pid-c5au)**, settled after a fresh review of this amendment
   (`docs/superpowers/references/2026-12-29-reviewed-change-limits-amendment-review.md`, findings 1 to 5):
   - **Restore.** Own-code review rows follow the Extensions part of a partial restore, as `source_proposals` does
     today, so an approval can never install against a restored generation that reuses a number, and a waiting change
     is not dropped silently.
   - **Resume.** What happens to a review found half way at start is the kind's to decide, through one function of
     the kind's own module; the shared lifecycle knows no kind. Own code keeps today's behaviour: one killed while
     it was evaluated is evaluated again, and one killed after Install is rebuilt and installed. A new own-code
     proposal is still refused while one is being applied.
   - **Rows from 2.5.0.** A waiting own-code proposal is withdrawn with the existing "base changed" notice, and
     without one if its generation is already installed. An `approved` row never becomes a fresh card unannounced.
     Tests cover all three states.
   - **Storage a failed proposal leaves behind** (loose objects in `js/git` that nothing prunes, which backups then
     carry) is ticketed: a scratch store promoted on Install, or safe pruning.
8. **What the user approves is what they saw.** With a paged diff, an answer carries the card's digest (both sides
   of the diff), and Rust refuses it when the review's card was rebuilt since. Pages are refused the same way.

## Amendment, 2026-12-29: review without a folder

`docs/superpowers/specs/2026-12-29-review-without-a-folder.md` replaces sections 4.3, 4.4 and 4.5, the plain row of
section 5, the skills paragraph of section 7, and sections 8, 9 and 10 where they speak of the reviewed folder, and
wins where the two differ. There is no `/reviewed` tree and no `pidroid.stores` key: a review approves content by its
digest, and the extension hands the assistant only what still matches. Sections 4.1 and 4.2 and step 1 are unchanged.
