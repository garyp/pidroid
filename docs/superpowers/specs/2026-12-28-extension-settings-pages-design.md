# Settings pages by extensions (pid-h045)

2026-12-28. Design only, for 2.6.0. Based on main 3f21d68, `docs/architecture.md`, the product requirements of
2026-12-28 (numbered P1 to P7 below, section 9) and the reviewed-change design
(`2026-12-28-reviewed-change-design.md`). I read code and ran nothing.

Status: the software architect approved the approach and the surface (2026-12-28), with changes that are made here.

## 1. Intent

An extension can give the user a page under Settings, drawn by the app from the extension's A2UI data, so a feature
like skills needs no screen of its own in the core (the owner, 2026-12-28: "allow settings screens defined by
extensions"). It is a step towards moving skills into an ordinary extension (pid-a55s), which is the test case
throughout.

**Not in scope:** provider settings pages, custom-drawn widgets, pages outside Settings, settings search, and the
skills move itself.

## 2. Commitments that apply

Rust is the only security boundary and all extension JavaScript is untrusted, built-in or installed (OD-13); the two
get the same API (OD-35, OD-36); a new feature should mostly build on what the core has; use upstream first; don't
over-engineer (OD-8); works offline (OD-34); show what the situation needs (OD-37).

## 3. What exists

- **UI slots** (`pidroid:ui`, Phase 8): an extension puts an A2UI surface in a named place with `setSlot` or
  declares it in `slots`; Rust stores it, so it shows while the runtime is suspended; the app draws it with
  `SurfaceView`; a tap goes to the extension Rust has on record as the owner.
- **Extension runs**: a tap on a slot surface runs `onAction` as a Durable task **owned by a conversation**. A
  settings page has no conversation, so this part cannot be used as it is. That is the main thing to add.
- **User jobs** (`broker/job.rs`): work the user started on a trusted screen, run under a lease with no
  conversation that allows only what the user typed. Used by Add from git for skills.
- **Upstream**: Pi (1.12.0, current) has no settings-page API. Its extensions build one from a command and a
  terminal `SettingsList` (`examples/extensions/tools.ts`, `docs/tui.md`). Pi Durable (1.12.0, current) has typed
  documents an extension defines and commits to ("Your Own State" in its README), and no UI. A2UI gives the
  components and data binding, already in use.

## 4. Approaches

1. **A `settings` UI slot, with taps run directly, outside any conversation (chosen).** Reuses the surface format,
   `setSlot` and `updateSlot`, the store, its limits and cleanup, the owner lookup and `SurfaceView`. New: one slot
   name, a place to draw it, and a way to run a handler with no conversation.
2. **A declared list of typed settings** in `package.json`, drawn natively by the app (as VS Code does). The
   smallest and safest, with no handlers. It cannot show the Skills page (lists, actions, a git install, progress),
   so it fails the test case.
3. **Approach 1, with handlers as today's Durable runs in a hidden conversation per extension.** Taps would survive a
   restart and could use dialogs. It needs a conversation nothing shows, with its own Stop, export and cleanup
   rules, to make a foreground page durable. A user looking at the page can just tap again.

## 5. Design

### 5.1 What an extension writes

```ts
import { setSlot, updateSlot } from "pidroid:ui";

definePiDroidExtension({
  name: "skills",
  slots: [{ slot: "settings", key: "main", surface }],   // the page exists because this surface does
  settings: {
    onOpen: async (page) => { /* read state, then updateSlot */ },
    onAction: async (action, page) => { /* a tap on the page */ },
  },
});
```

- **A page exists** exactly when the extension holds a surface in the `settings` slot. No manifest key and no
  registration: Rust's slot store is the list, so the list of pages works offline and while the runtime is suspended.
- `settings` is a stacking slot: several keys are several sections of one page, ordered by `order`. It has no
  conversation scope (`conversationId` is refused). One entry holds up to 128 KiB (other slots: 32 KiB), for long
  lists; a list is best built from A2UI template children over data, so that a change is a data update and keeps
  scroll position and typed text.
- `page` (a `SettingsContext`) is a new type, not a `RunContext` with holes in it:

  | Field | Meaning |
  |---|---|
  | `page.context` | The Chord `Context` to pass to `setSlot`, `updateSlot`, `envFs` and `commit`; it names the call to Rust |
  | `page.signal` | Aborted when the page's call is cancelled; pass it to `fetch` |
  | `page.env` | A file environment, working folder `/workspace`, so the page can read its reviewed folder and files |
  | `page.snapshot`, `page.commit` | Pi Durable's document read and commit, as a tool's `api` has them |

  There are no dialogs, `sendUserMessage` or `notify`: the page is the UI. A confirmation before something
  destructive is an inline A2UI `Modal`; progress and errors are data on the page.
- **Settings the extension keeps** are Pi Durable documents of session scope (`scope: "session"`). No new store.
  Such a document belongs to no conversation: its address is its `kind` alone, so an extension puts its name first
  (`skills.settings`). `harness.commit` and `harness.snapshot` work outside any task (Pi Durable 1.12.0 README,
  "Your Own State" and "Busy Conversations"; `DocumentReader.snapshot(SessionDocToken)` in `dist/types.d.ts`). Core
  does not know which documents are whose, so they are **kept** when the extension is turned off or deleted, as
  documents its tools write are, and an extension that later uses the same `kind` reads them. Nothing secret belongs
  in one.
  The delete dialog of an extension with a settings page says so: the settings it saved are kept, and a later
  extension can read them.

### 5.2 Running a handler

- The app opens a page: it draws the stored surfaces at once, then (starting the runtime if needed) runs `onOpen`.
  A tap on the page runs `onAction`. Rust takes the owner from its own store, as for any slot tap.
- Rust calls the runtime directly (`runSettings`), with a lease it mints for that call under the name
  `settings:<extension>`, with no conversation. No Durable task, no chat row, nothing to resume: after a restart the
  user taps again.
- **Permissions:** the lease grants nothing itself, as a command run's grants nothing. The user's saved grants and
  denies apply. A request that needs approval raises the normal approval card, shown on the page and in the Inbox.
  Without a conversation the card offers once or always. The card and its Inbox entry go through the one
  "waiting on you" mechanism of pid-fixt, not a path of their own.
- **Lifetime:** one tap handler runs at a time per page (the page is busy meanwhile). There are two kinds.
  `onOpen` and an ordinary tap live only while the page is open: leaving it cancels them and withdraws their card.
  A handler started by `askAddress` or `askFile` (5.5) lives as long as its user job, since a clone can take
  minutes: leaving the page does not cancel it, the runtime stays awake for it, and reopening the page shows the
  state it has written. While one runs, the app draws its progress line with **Cancel**; it does not make the page
  busy, so the user can read the page, tap other things and leave. One runs at a time per page. If it fails after the
  user has left, the app adds one Inbox notice naming the extension and the address; a success shows as its waiting
  review. A page has no notify of its own. Turning the extension off or replacing it cancels both kinds. Nothing resumes after the
  process dies; a card left over is dropped at the next start.
- **Failure:** a handler that throws, or an extension that did not load, shows a banner on that page naming the
  extension, with Retry. The stored surfaces stay. The rest of Settings is unaffected.

### 5.3 The page the app draws

```
← Skills
  Extension · shipped with PiDroid · 1.2.0          (app's own header)
  [ Manage extension ]
  ┌ agent-content frame ─────────────────────────┐
  │  the extension's sections, in order          │
  └──────────────────────────────────────────────┘
```

- The title is the extension's name as the app knows it. The line under it says **shipped with PiDroid** or
  **installed**. An extension cannot change either. **Manage extension** opens its row in Settings → Extensions.
- The content is inside the frame for agent content, without the height cap.
- Rust refuses an obscured `TextField` in the `settings` slot, so a page cannot look like secret entry. An
  extension's declared secrets are drawn by the app itself on this page, above its content, with the existing secret
  card. A page can still ask for a key in an ordinary field; the header and frame say whose page it is, and nothing
  stronger is possible without reading what the user types.
- **Where pages are listed**: Settings → Extensions lists every extension that has a
  page, built-ins included, at the top; an installed extension's card also has a **Settings** button. A built-in
  appears there only if it has a page.

### 5.4 Trusted actions

A page may need something only the app can do. These are functions of a new catalog, `pidroid-settings`, run by the
app on a user's tap, as `openModelPicker` is. Rust allows that catalog only in the `settings` slot, and the slot
also allows the basic catalog; `openModelPicker` needs a conversation, so it is not in it. Each acts only for the
extension that owns the page, as Rust records it.

| Function | What the app does | Needs |
|---|---|---|
| `openUrl` | As elsewhere | nothing |
| `openReview({id})` | Opens the app's review screen for one of this extension's waiting reviews | the reviewed change (pid-btix) |
| `removeItem({store, item})` | The reviewed folder's removal of one whole item, after a confirmation whose words come from Rust's record of the item, never from the page | the reviewed folder (pid-1m5w) |
| `askAddress({event, fields?})` | Shows the app's own address form, then runs `onAction` under a user job | 5.5 |
| `askFile({event})` | Opens the system file picker, then runs `onAction` under a user job with the file staged | 5.5 |

`openReview` and `removeItem` are the reviewed change's operations, specified and built there; this catalog only
calls them.

Permission grants, turning off and removing an extension, and reviews are never drawn by a page (P4).

### 5.5 Starting a fetch from a page

The owner said that a skill fetch the user starts should not ask for permission. An extension cannot be trusted to
say what the user typed, so **the app collects it**, on its own form. The form is not about git: it has an address
field, and the extension may declare up to a few extra plain text fields with its own labels, shown as the
extension's words, under a line in the app's voice that says they are the extension's (Skills asks for "Branch or tag" and "Folder"). Rust then starts a user job that covers the typed
address, what is under it, and one staging folder, and runs the extension's `onAction` with
`{ name: event, context: { url, fields, destination } }` under that lease. The extra fields are passed through and
grant nothing. The extension fetches into `destination` with `page.signal`, then proposes a review from it. A file
picked with `askFile` arrives the same way, staged by the app into the job's folder. The extension cannot widen the
job, and outside it the job allows nothing, so the handler reads and writes only that folder.

A saved sign-in for the typed origin (a GitHub token for a private repository, which Add from git sends today)
allows more here than there: today's job covers only a repository's two fetch pages, while this one covers
everything under the address, a push included. So when a sign-in is saved for the typed host, and only then, the form shows a choice, off until ticked (wording by
the product manager):

> **Use my saved (host) sign-in**
> Needed for a private address. While this runs, (Extension) can read and change anything at this address as you.

The user decides with that in front of them (OD-36). Without the tick no saved secret is attached to any of the job's
requests: a public address works, and a failure with a sign-in saved but not ticked reads: "Couldn't read
(address). If it is private, tick 'Use my saved (host) sign-in' and try again."

This opens user jobs to extensions, through the app's forms only. pid-a55s needs it, and no ticket holds it yet.

### 5.6 Provider settings, later

Not designed here. pid-la9h (turn an extension's tools on or off) would be an app-drawn section on this page, from
Rust's list of the extension's tools, not something the extension draws. pid-hjg7 (a money budget per provider)
belongs to the core's Budgets screen. Neither is blocked or helped by this design.

## 6. Skills as the test case

| The Skills page must (PM) | How |
|---|---|
| List skills with name, description, package | `onOpen` reads the reviewed folder and its documents, then `updateSlot` |
| Turn one on or off | A toggle; `onAction` commits the extension's document |
| Remove one | `removeItem` |
| Install from git, with progress and failure | `askAddress` with fields for branch and folder; the handler writes progress and errors into the data |
| Import a file (today's Import) | `askFile` |
| Open a waiting review | `openReview` |
| One card per package | The reviewed-change primitive's condition on pid-a55s; not this design |
| Keep installed skills at the update | pid-a55s's migration; not this design |

## 7. New surface

- UI slot name `settings` (`setSlot`, `updateSlot`, `slots`), with its 128 KiB entry limit.
- Extension object key `settings: { onOpen?, onAction? }`, and the `SettingsContext` type.
- Catalog `pidroid-settings` with `openUrl`, `askAddress`, `askFile`, and calls to the reviewed folder's `openReview`
  and `removeItem` (that surface is listed and built under pid-btix and pid-1m5w).
- Host call into the runtime `runSettings`; lease name `settings:<extension>`; UI API calls for the list of pages,
  opening, cancelling and the four functions.
- User jobs reachable by extensions, through the app's two forms only.
- **Stored data:** none new. Rows in `ui_slots` with the slot `settings` (no schema change) and ordinary Pi Durable
  documents. No new permission, verb, grant kind or manifest key.
- `pidroid:review`'s `propose(api, context, …)` (reviewed-change design 4.4, not built) must also accept a settings
  page's call (noted on pid-1m5w).

## 8. Build order

1. The slot, the page, the list, `onOpen` and `onAction` with approval cards, the header, a small example extension,
   and docs (`runtime-js/agent-docs/docs/extension-ui.md`). Needs nothing else.
2. `openReview` and `removeItem`, after the reviewed folder (pid-btix steps 1 and 2).
3. `askAddress` and `askFile`, before pid-a55s.

## 9. Product requirements and acceptance

P1 one place, a row only for extensions with settings. P2 the app draws the page, with a fixed header naming the
extension and saying shipped or installed. P3 state, lists and simple controls calling the extension's handlers,
which never get more than the extension's permissions; approvals use the normal card. P4 secrets, grants, turning
off or removing an extension, and reviews stay on trusted screens. P5 show only what is needed; failures show
without a tap. P6 works offline where the thing itself does not need the network. P7 a page that fails to load says
so and breaks nothing else.

Acceptance on an emulator: an installed test extension's page and the Skills page, each with its header; an action
that needs approval shows the normal card; a failing page; nothing from P4 reachable from a page. The Skills page
part can only be run when pid-a55s exists; until then the test extension stands in.

## 10. For the owner

He is shown the summary and the new surface (section 7). pid-h045 asks that he accept the design, so build tickets
are cut after he has seen it. No separate answer is needed before then: the build is 2.6.0 work.

**Where pages are listed:** one list under Settings → Extensions, as P1 says, not a row each at the top level of
Settings. The project coordinator chose it (2026-12-28), not the owner; it is easy to change before the build.

## 11. Not verified

Nothing was run. Check before planning build step 1, the idle suspension first. Not checked: whether `SurfaceView` keeps typed text across a data update in every component;
whether the runtime's idle suspension needs telling that a page call is live; whether an approval card with no
conversation renders well outside the Inbox.

## Amendment, 2026-12-29: an extension declares the documents it keeps

Software architect, second version. This replaces the last bullet of section 5.1 ("Settings the extension keeps
...") of `docs/superpowers/specs/2026-12-28-extension-settings-pages-design.md`, adds to section 7, and wins where
they differ. A fresh reviewer checked the first version
(project files `architecture/review-2.7.0/skills-review-and-extension-documents.md`): yes, with four changes, all taken and listed at the end.
Read from the design and Pi Durable 1.12.0; the reviewer ran the retire test, I ran nothing.

### The owner's question

Owner, 2026-12-29: "What do you think of having the extension register the document schema that it uses for its
settings? That would allow the runtime to associate the document with the extension and clean it up later. And
perhaps there are other benefits from knowing the schema that the extension is using for its settings?"

**Yes.** It removes the weakest rule in the design: that the core does not know whose documents are whose, so an
extension's saved settings are kept for ever and a later extension can read them.

### What upstream has

Pi Durable's `defineDoc` gives a document a `kind`, a `version`, an `initial()` and an optional
`migrate(value, fromVersion)`. So a change of shape between versions already has upstream's answer. It has no
schema, and an extension object has no place to list its documents. `tx.retireDoc(token)` removes a session
document, finding it by kind and scope and never checking the version (`#findRetirement` in
`dist/session/transaction.js`, `checkRecordScope` in `dist/documents.js`; the reviewer retired a version 3 document
with a bare version 1 definition on SQLite). So the declaration is ours; storage, versions and migration stay
upstream's.

### The design

In `package.json`, read by Rust before any code runs:

```json
"pidroid": {
  "documents": {
    "skills.settings": {
      "title": "Skills settings",
      "schema": { "type": "object", "properties": { "off": { "type": "array", "title": "Turned off", "items": { "type": "string" } } } }
    }
  }
}
```

- **A key is the document's `kind`.** It must begin with the extension's name and a dot; Rust refuses the install
  otherwise. That is what ties a document to its owner. The code defines the document with `defineDoc` as today,
  using that kind.
- **A declared kind is one plain session document.** A keyed family of documents (`defineDocFamily`) cannot be
  declared: retiring by kind leaves its members in place, silently. The guide says that keyed documents are not
  cleaned up.
- **`pidroid` and `pi` are reserved as extension names.** An extension called `pidroid` could otherwise declare
  `pidroid.conversations`, the app's own conversation list, and deleting it with its settings would delete that
  list. An extension of such a name already installed is refused the declaration. The cleanup also refuses any
  kind outside the extension's own prefix, whatever the record says.
- **`schema` is optional, and is JSON Schema** (the standard, by owner decision 39). Each property can carry
  `title`, `description` and `default`. In 2.7.0 the core stores it and does nothing else with it: it does not
  check what the extension writes against it, so declaring one does not limit what the user's chosen extension may
  store (product manager's condition; owner decisions 36 and 40).
- **An extension that keeps nothing declares nothing.**
- **In the manifest and not in the extension object,** because the core must know the documents when the extension
  is turned off, fails to load, or is being deleted, and when the runtime is suspended.

### What the user gets

1. **Deleting an extension can delete what it saved.** The dialog offers "Also delete its saved settings", off by
   default. Turning an extension off never deletes. An update keeps them.
2. **The app can name saved settings by extension** where it lists what a backup's Conversations part holds, and
   the update card says when an update adds or removes a declared document. It says nothing about a changed
   schema in 2.7.0: that means little to most users (owner decision 37) and nothing uses it yet (owner decision 8).
3. **Later, a ticket only:** a simple settings page drawn by the app from the schema (approach 2 of section 4,
   beside approach 1), so a small extension draws nothing. The schema shape above already carries what that needs.
4. **Later:** a power-user view of the raw saved settings, and the assistant changing a setting through an
   approved path, checked against the schema.

### Cleanup, in order

- The documents are retired by the core runtime from the kinds Rust has on record, so it works when the extension
  no longer loads.
- **Only after the extension is unloaded and its runs have ended.** A late write would otherwise make the document
  again.
- **The kinds of every version that was installed** are cleaned, not only the last one's.
- If the runtime is suspended, Rust keeps the request. **At a start, waiting cleanups are done before any extension
  loads,** so an extension installed again meanwhile does not lose its new settings to an old request.
- **Waiting cleanups are dropped on a restore.**

### Rules

- A change of shape between versions is upstream's: the extension raises the document's `version` and gives
  `migrate`. The manifest's schema describes the newest shape.
- **After a rollback,** an older version of the extension that opens a document stored by a newer one is refused by
  Pi Durable ("has newer version 3 than 2"). Retry cannot help. The page's failure banner then offers "Delete its
  saved settings" beside Retry. Retiring ignores the version, so that works.
- **Backup and restore.** These documents live in the conversations' database, so they come back with the
  Conversations part of a restore, not with Settings, and cannot be restored alone.
- Ownership by name prefix is honest-extension only, as every per-extension rule is (OD-13): all JavaScript shares
  one runtime. What it buys is cleanup and naming, not secrecy. Nothing secret belongs in a document.
- Session documents an extension does not declare still work and are still kept, as today. The guide tells
  extensions to declare them.
- If the user keeps the settings and later installs another extension of the same name, it reads them. The delete
  dialog says so.
- Conversation documents an extension writes need none of this: they go with their conversation.

### New surface (added to section 7)

- Manifest key `pidroid.documents`: a map from document kind to `{ title?, schema? }`.
- The extension names `pidroid` and `pi` are reserved.
- Stored in Rust: the declared kinds of every installed version of an extension (with the manifests it already
  stores), and a list of cleanups waiting for the runtime.
- A call from Rust into the runtime to retire documents by kind.
- No new module, permission, verb or grant kind.

### Also changed by the reviewed-change revision of the same day

The Skills page no longer reads a reviewed folder: skills are ordinary files, and the page asks `pidroid:review`
for each item's state (`docs/superpowers/specs/2026-12-29-review-without-a-folder.md`). In section 6, "Remove one" becomes an ordinary file
delete followed by `forget`, and `removeItem` leaves the catalog in section 7. `openReview` stays.

### Changed after the fresh reviewer's check

| Reviewer's point | Taken as |
|---|---|
| 1. Reserve `pidroid` and `pi` | Reserved names; cleanup refuses a kind outside the extension's prefix |
| 2. Keyed documents silently stay | A declared kind is one plain session document |
| 3. Order of cleanup | After unload and the end of runs; before extensions load at a start; every installed version's kinds; dropped on restore |
| 4. Restore wording | The documents follow the Conversations part and cannot be restored alone |
| 5. Rollback | The failing page offers "Delete its saved settings" beside Retry |
| 6. Schema on the update card | Only documents added or removed are mentioned in 2.7.0 |
