# Reviewed change, revised: approve content, not a place

Software architect, 2026-12-29, second version. A revision of
`docs/superpowers/specs/2026-12-28-reviewed-change-design.md` after the owner's question. It replaces sections 4.3,
4.4 and 4.5, the plain row of section 5, the skills paragraph of section 7, and sections 8, 9 and 10 where they
speak of the reviewed folder. Sections 4.1 and 4.2 (one review, one card) are unchanged, and so is step 1
(pid-qabj). The own-code kind (pid-c5au) is not changed by this and does not wait for it. The plain kind is
**pid-1m5w**, which has to be rewritten to match.

A fresh reviewer checked the first version (`review-2.7.0/skills-review-and-extension-documents.md`): yes to
dropping the folder, with five changes, and on a second look three corrections. All are taken; section 10 lists them. The reviewer's
answer is yes to this text. Read from the designs and the code
named; nothing run by me.

## 1. The owner's question

Owner, 2026-12-29: "Is there a actual security benefit to keeping skills as separate reviewed data? If skills is a
regular extension, then it's going to be providing the content that the agent ends up reading. So even if the skill
content is approved by the user, the extension itself can modify it at runtime before sending it to the agent. So
I'm not sure the skill content can be trusted any more than the extension is. ... I suppose if the agent is
generating skills on its own, that the skills extension will auto-discover, then there does need to be an approval
step somewhere in there ... I'm just not sure it makes sense for having the machinery of the skills extension
needing to fetch skills from a separate approved skills store. Though maybe there's no way to avoid one without the
other?"

**The reasoning is right, and the one can be had without the other.** The reviewed folder gave a guarantee from the
core: nothing is in that folder unless the user said yes on the app's card. But what reaches the assistant is what
the extension hands over, and the extension can hand over anything. So the extension has to be trusted for that
last step whatever the core does.

What review is for is the other threat: the assistant, perhaps misled by something it read, saving lasting
instructions that the user never saw. That needs a card in the app's voice that shows the exact content, and a way
to tell later whether content is still what was approved. Neither needs a special place the core guards.

## 2. The design: a review approves content by its digest

- **Skills stay in an ordinary folder** (`/files/skills`, where they are today). The assistant, a script, git, a file
  import and the user's own file manager can all write there, under ordinary file permissions.
- **A review approves a snapshot.** The extension asks the core to review one or more folders. Rust snapshots them,
  shows the one review card (4.2) with the content or a diff against what was last approved, and records the
  user's answer with the snapshot's digest and a digest of each file. This is today's skill approval (`skills.rs`
  keeps a hash per approved skill) made available to any extension.
- **The extension hands over only bytes that match.** It reads a file, hashes the bytes it has just read, and
  compares them with that file's approved digest. Equal: use them. Different, or a file the approval does not list:
  the skill is waiting, shown as such on the extension's page, and offered for review.
- **`/files/skills` is not a store the core guards.** On Add the core may write the reviewed snapshot to a path the
  review named (below), as it does today, and that is all.

### The assistant gets a skill only through the extension's tool

Today's prompt lists each skill's path and tells the model to use the ordinary `read` tool (`skillsSection`,
`runtime-js/src/core/skills/index.ts`). Only the name, the description and a skill picked in the composer come from
checked bytes; the body, and every reference and script, are read unchecked. That gap exists today. The reviewed
folder would have closed it, since its path could not be written. Without the folder it is closed this way:

- The skills extension gives the model a tool, for example `read_skill({ name, file? })`. It reads the bytes,
  hashes those bytes, compares them with that file's approved digest, and returns them or says the skill needs
  review. It covers references and scripts. A file the approval does not list is refused.
- The prompt section and the composer's block name the skill and the tool, never a path.
- The assistant can still open `/files/skills/...` with `read`. That is reading a file, not using a skill, and the
  extension's guide for the model says so.

This is the test for pid-a55s: a skill changed after approval is never handed over by the tool.

### What an extension calls (`pidroid:review`)

```ts
propose(context, {
  items: [{ item: "internal-comms", from: "/workspace/skill-drafts/internal-comms", to?: "/files/skills/internal-comms" }],
  noun: "skill",                 // what the card calls an item; one short plain word, shown as the extension's
  says?: string,                 // the proposer's words, shown as such
}): Promise<{ id: string }>      // returns once the review is waiting

status(context, items?: string[]): Promise<Array<{
  item: string,
  approved?: { digest: string, files: Record<string, string> },   // the whole digest, and one per file
  waiting?: string,              // id of a waiting review, to open it
}>>

digest(context, path: string): Promise<string>   // of the folder as it is now, computed by Rust

forget(context, items: string[]): Promise<void>  // drops the approval and its kept snapshot
```

- **`to`.** When an item names where it goes, Rust writes exactly the reviewed snapshot there on Add, under the
  ordinary path rules, and records the digest. The card shows the path, so the user's answer covers the write and
  no second card follows. This is what `write_and_record` in `skills.rs` does today. It serves the two usual ways to
  add a skill: a fetch from git or a file, whose user job may write only its staging folder, and the assistant's
  draft in `/workspace/skill-drafts`. Without `to`, the files are reviewed where they are.
- **`to` never overwrites unseen.** The diff on the card is against the last approval, but Add replaces what is in
  the destination now. When the destination differs from the last approval (the user's own edits, for one), the
  card says so and shows the difference from what is there, as today's card does. Rust checks again at Add, and if
  the destination changed meanwhile the review goes back to waiting with the new difference.
- **Who may call.** Rust takes the owner from the call. An extension sees only its own items. The calls work from a
  tool, from a settings page, and while a prompt section is built, so they take the call's `context` and not a
  tool's `api`. `propose` and `digest` read files, so they need the caller's `read` on the path.
- **`digest`** is computed by Rust, in pieces, so the extension and the card cannot disagree about how a folder is
  hashed and a folder of any size can be checked (owner decision 40). It is the existing `Snapshot::digest`, byte
  for byte: files sorted by their whole path, then path, 0, length, bytes. Its cache by file size and times is
  today's.
- **`forget`** exists because without it a removed skill put back with the same bytes would be in use again without
  a question.
- No manifest key. `pidroid.stores` is not needed.
- The card keeps its fixed line: "(Extension name) decides how this is used. The assistant may follow it as
  instructions, or it may run as code." The extension's own install card says that it decides which skills the
  assistant reads (product manager).

### Each way content arrives

| Source | What happens |
|---|---|
| The assistant drafts a skill and proposes it | One review card: new text, or a diff against the last approval. On Add, Rust writes it to `to` |
| The assistant, a script or another extension changes a file in `/files/skills` | The digest no longer matches. The tool refuses it and the page shows it as waiting. A review shows the diff; Add approves the content where it is |
| The user adds one from git or a file, on the extension's page | The fetch runs as a user job (pid-h045) into its staging folder. What arrived goes on one review card. On Add, Rust writes it to `to`. Nothing is fetched before the user asks |
| The user edits a skill file themselves | It shows as waiting with a diff, and one tap on Add approves their own edit. This is today's behaviour |
| One package with many skills and prompts | One review with several items, shown as one card |
| Removing a skill | The extension deletes its files under ordinary file permission and calls `forget` |

### Product conditions (product manager, 2026-12-29)

- **A user's own add reads as their action.** The headline is "Add 4 skills from (address)?", with the address,
  folder and commit under it, and no "asks to" wording. Rust knows the case because `from` lies inside a user job's
  folder, and requires that for this headline. Rust knows the address the job fetched. It does not know the commit:
  that is the extension's word and is marked as such.
- **It opens where the user is.** Such a card opens on the screen the user is on when the fetch ends. It goes to the
  Inbox with a notification only if they have left that screen.
- **The fixed line stays** on that card too.
- **A skill that is not in use says why.** The Skills page shows "Changed since you added it. Review to use it.", so
  it never looks broken. `status` and `digest` give the page what it needs.

### What the core holds

- The review record of 4.1 and the card of 4.2, with the plain kind: **prepare** (snapshot), **describe** (the
  fixed line), **apply** (write to `to` when given; record the digests).
- **The snapshot of the latest approval of each item,** as files in the core's own store, for the card's diff only.
  It is freed when the approval is replaced or forgotten. The runtime cannot read it. Without it there would be
  nothing to compare a changed skill with.
- The latest approval of an item is read from the `reviews` table. No table is added.

## 3. What goes

| Was in the design | Now |
|---|---|
| The `/reviewed/<extension>/<store>/<item>` tree, readable by default, never writable | Gone |
| The exception that lets one whole item be removed, with its own card wording | Gone. Deleting is an ordinary file write, then `forget` |
| A digest per item checked by Rust at start and after a restore, with unreadable items on mismatch | Gone. The extension compares at use; a mismatch shows as waiting |
| Manifest key `pidroid.stores` with `noun` | Gone. `noun` is an argument |
| 4.5, when the owner goes: kept items, the two-choice delete dialog, unreadable kept items, the rule for a later extension of the same name | Gone. The files are the user's ordinary files and stay. Approval records and kept snapshots go with the extension |
| `/reviewed` in exports and backups | Gone. `/files` is already there. Section 4 says which part of a restore the approvals follow |
| Moving installed skills into `/reviewed` at the update | Gone. No file moves |
| `removeItem` in the settings catalog (pid-h045) | Gone. `openReview` stays |

## 4. The update from the last release (replaces the skills paragraph of section 7)

Approvals must survive the update without asking again, and the record holds more than hashes
(`config/skills.json`):

- **The digest.** A skill's hash is already `Snapshot::digest`. The version that reads in pieces keeps it byte for
  byte, pinned by a test on digests recorded from the last release. A folder walk gives another order than whole
  paths (`a/b` before `a.md`) and would ask again for every such skill.
- **Per-file digests** do not exist in the old record. The old whole digest is kept as the approval, and the files
  are filled in the first time the folder is seen to match it. No match is required at the moment of the update.
  The kept snapshot for diffs is made at the same moment. A skill that had already changed shows in full, once.
- **On and off** moves into the skills extension's settings document before the first prompt is built, so a skill
  the user turned off does not come back on.
- **Source** (git address, folder and commit) moves with the approval.
- **Skills inside other extensions.** Their approvals are in the same record, one hash per version
  (`ext/<extension>/<skill>`), and one that the install card did not show in full still needs review
  (`record_extension_install`). They become approvals with several versions kept, so a rollback does not ask
  again, and the private `skills_extension_dirs` is replaced by something public. Settled in pid-a55s; the
  `reviews` rows must allow it, so pid-1m5w's plan says how.
- **Restore.** Approval rows and kept snapshots follow the **Skills** part of a restore, with the files, as files
  and approvals do today (`export/compose.rs`). On and off does not: it is in the skills extension's settings
  document, and such documents follow the **Conversations** part (settings documents amendment). The effect, stated
  on the restore screen: after restoring Skills alone, an approved skill that was off in the backup can be on. A
  backup from an older release holding `config/skills.json` is migrated the same way as at an update. Waiting
  reviews are dropped on restore.
- This migration of `skills.json` is the only place the core knows of skills once pid-a55s is done. It is named
  here as the exception to "no special knowledge of an extension". It stays for as long as backups that hold
  `config/skills.json` are accepted: users can skip releases, and backups from 2.0.0 on can still be restored.

## 5. The three options compared

- **a. The reviewed folder as designed.** Its guarantee does not reach the assistant unless the extension is
  trusted anyway, and it costs the left column of section 3. Not recommended.
- **b. An ordinary folder where a write by the assistant always needs a review, with no lasting allow.** A rule that
  one path can never be allowed for good is an exception in the permission model. And a write approval sees one
  call, not the result: a script that writes elsewhere and moves the file in, or a git pull, puts content there
  that no card showed. Not recommended.
- **c. The reviewed folder cut down to what the assistant threat needs.** That leaves no folder. It is the design
  above. **Recommended.**

## 6. What is given up, plainly

The core no longer guarantees that approved text is unchanged when the assistant reads it. The skills extension
checks, each time, in its tool. That is the owner's own point: the extension had to be trusted for this anyway. An
extension that forgets to compare lets unreviewed text through; the same extension could have ignored the reviewed
folder too.

A changed skill stops working until it is reviewed. That is today's behaviour, and the page says why.

## 7. Does anything else planned need the reviewed folder?

No. Prompts in a Pi package are the same case as skills. An extension and PiDroid's own code have their own kinds
and stores, unchanged. The package store is the core's own. Settings pages keep their file environment for ordinary
files. I found no ticket that depends on `/reviewed`.

## 8. New surface (replaces section 8)

- Module `pidroid:review` with `propose`, `status`, `digest` and `forget`.
- Host functions behind them: `review_propose`, `review_status`, `review_digest`, `review_forget`, public.
- Stored: the `reviews` table of step 1 gains the plain kind's rows with per-file digests; the kept snapshot of the
  latest approval of each item in the core's own store. No new tree in the VFS, no manifest key.
- No new verb, grant kind or permission subject.

## 9. Build order (replaces section 10)

1. Unchanged (pid-qabj): the review, the card, the extension kind.
2. **pid-1m5w, rewritten:** the plain kind with the four calls, several items on one card, `to`, and a small
   example extension.
3. Unchanged (pid-c5au): the own-code kind. It does not depend on this revision.
4. Skills (pid-a55s): the skills extension over `/files/skills`, with `read_skill`, and the migration of section 4.

## 10. Changed after the fresh reviewer's check

| Reviewer's point | Taken as |
|---|---|
| 1. The model reads skills with the ordinary `read` tool, unchecked | The extension's own tool hashes the bytes it returns; no path in the prompt; `status` returns a digest per file (section 2) |
| 2. A diff needs the approved content, which ended reviews dropped | The core keeps the snapshot of the latest approval of each item, for the card only |
| 3. Nobody puts an added skill in place, and writing `/files` asks again | Optional `to`: on Add, Rust writes the reviewed snapshot there, as today |
| 4. The migration must carry more than the hash | Section 4: the digest pinned byte for byte, per-file digests filled at first match, on and off, source, skills inside extensions, restore |
| 5. The ticket is pid-1m5w, not pid-c5au | Corrected throughout; pid-c5au does not wait |
| 6. Forgetting an approval has no call | `forget` |
| 7. Permission, and calls from a prompt section | The calls take `context`; `propose` and `digest` need `read` on the path |
| 8. The user's own add | `from` must lie in the user job's folder for that headline; the commit is marked as the extension's word; `noun` is one short plain word |
| 9. A changed skill stops working until reviewed | Stated in section 6 |
| Second look, 1. Restore: on and off is a settings document | Approvals follow Skills, on and off follows Conversations, and the effect is stated |
| Second look, 2. The migration cannot be removed after one release | It stays while backups holding `config/skills.json` are accepted |
| Second look, 3. `to` can overwrite the user's edits unseen | The card shows the difference from what is there, and Add checks again |
