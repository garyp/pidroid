---
id: pid-1m5w
status: open
deps: [pid-qabj]
links: [pid-dnwu, pid-a55s]
created: 2026-12-28T13:05:09Z
type: feature
priority: 2
tags: [core, runtime-js, security, owner-observations, release-2-7]
---
# Reviewed change, step 2: pidroid:review and the plain kind (approve content by its digest)

Build step 2 of the reviewed change as revised by docs/superpowers/specs/2026-12-29-review-without-a-folder.md (it replaces sections 4.3 to 4.5 and the folder parts of docs/superpowers/specs/2026-12-28-reviewed-change-design.md). There is no reviewed folder and no pidroid.stores key. Build: the module pidroid:review with propose, status, digest and forget, and their public host functions; the plain kind (prepare a snapshot, describe with the one fixed line in the app's voice, '(Extension name) decides how this is used. The assistant may follow it as instructions, or it may run as code.', apply by recording the digest); several items on one card, listed and opened item by item; the optional destination `to`, written by Rust on Add, with the card showing the difference when that would replace files the user changed since the last approval; the kept snapshot of the latest approval of each item so a later card can show a diff; per-file digests in status; and a small example extension with agent docs. The plan says how the reviews rows allow what pid-a55s's migration needs (section 4 of the revision).

Product requirements (product manager, 2026-12-29): a user's own add (git, file import) ends in the same card with a headline that is the user's action ('Add 4 skills from (address)?', source address, folder and commit under it, no 'asks to' wording), shown on the screen the user is on and sent to the Inbox with a notification only if they left it; an item changed since it was approved is shown as waiting with the reason in plain words.

## Acceptance Criteria

On an emulator: the example extension proposes one item and several items (one card); the card shows the fixed line and the extension's name as asker; after Add, status reports the approved digest; a file changed afterwards no longer matches and a new review shows a diff; forget drops the approval; Add over files the user edited shows that difference. Architect review of the new surface; product review of the cards.


## Notes

**2026-12-28T19:47:39Z**

pid-h045's design (docs/superpowers/specs/2026-12-28-extension-settings-pages-design.md): pidroid:review's propose must also accept a settings page's call (SettingsContext, no tool call), and the settings catalog calls this step's openReview and removeItem, so list and build both here; removeItem's confirmation words come from Rust's record of the item.

**2026-12-29T13:49:26Z**

2026-12-29, owner decision 40 (limits come from the environment). docs/superpowers/specs/2026-12-29-limits-from-the-environment.md section 4 finds that this design does not meet it in places, and the architect changes the design text before the steps that build them, once the limits audit brings today's numbers: the snapshot sizes of 2 MiB (extension) and 4 MiB (skill) go; store the snapshot as files and page the diff, building on pid-vzsn (review diffs of any length). The cap on waiting reviews per owner stays as a guard on the user's attention, with its number and reason stated. Applies to pid-qabj's card too.

**2026-12-29T13:55:12Z**

2026-12-29: docs/superpowers/specs/2026-12-28-reviewed-change-design.md has an amendment for owner decision 40 (its last section): a snapshot is stored as files and the card pages; the 2 MiB and 4 MiB sizes, file counts and depth go, by the plain kind (pid-c5au) at the latest. It needs a fresh reviewer before it is built. Product: 'this change is very large' is said on the card and the user decides.

**2026-12-29T17:16:23Z**

2026-12-29: rewritten to the scope of docs/superpowers/specs/2026-12-29-review-without-a-folder.md after the owner's question on skill review (quoted in that spec, section 1). Earlier notes that speak of the reviewed folder, removeItem or one item per review are superseded; openReview stays.

**2026-12-29T18:27:14Z**

2026-12-29, product: skill proposals post no phone notification in 2.6.0 (pid-fixt notifies for waiting reviews of the shared kind only). When skills come onto the shared review they notify like any waiting review: a sound without a pop-up, naming only the kind and the thing, and a tap opens the Inbox.

**2026-12-29T21:37:47Z**

2026-12-29, finding 8 of docs/superpowers/references/2026-12-29-reviewed-change-limits-amendment-review.md: if snapshots share content-addressed blobs they need reference counting; per-review folders avoid it. Sweep by review row on start. The plan chooses and says why. Also from the revised design (item 8): an answer to a review carries the card's digest and Rust refuses it when the card was rebuilt since; pages are refused the same way.

**2026-12-29T23:17:56Z**

2026-12-29, software architect: the snapshot-storage part of pid-7zx0 is done with the skills move (pid-1m5w and pid-a55s), not pid-c5au, so skills are migrated once. Extension and skill snapshot size caps stay until those paths stop reading snapshots whole; own code needs no new storage.

**2026-12-30T08:09:17Z**

Architect, on PR 452: UiDiffOf.path now means either a file to restrict a diff to or a file whose text is read in place of a diff, so the type's name no longer says what it is. When skills move onto the shared review, rename it for what is paged, or split the text case out.

**2026-12-30T08:38:03Z**

pid-dnwu guards diff comparisons: a file the app died comparing is left out until the user asks. Once snapshot caps go (2.7.0), that guard is what makes a quarter of device memory a safe comparison budget.

**2026-12-30T21:41:28Z**

When snapshots stream, package-lock.json (free of the 512 KiB per-file cap, under the 2 MiB total; the core parses it whole) loses the total too: parse it where a memory limit applies (architect, 2026-12-30, npm resolver review).
