# Restore only selected parts of a backup (pid-zjx0)

## Intent

A restore replaces all of PiDroid's data. The owner wants to choose which parts it replaces, so that getting one thing
back does not throw away newer work. (The reason is inferred; the owner's words are "choose which parts".)

## Goals

- On the restore screen the user ticks the parts to restore. All are ticked by default.
- A ticked part replaces the device's. An unticked part is left as it is.
- A restore stays all or nothing: a failure or a crash leaves the device as it was.

## Non-goals

- Picking single items (one conversation, one file, one extension). Whole categories are enough (owner).
- Merging a backup's items with the device's inside a part. Keys are the one exception, as today: names the device
  lacks are added.
- Choosing what goes into an export. The archive format does not change.
- Choosing parts in `pidroid-cli`; it restores everything.

## The parts

| Part | What it holds |
|---|---|
| Conversations | `db/` (conversations, scheduled work, pinned and slot surfaces), attachments (`vfs/inbox`), and the history in `policy.db` (audit log, notices, reports, answered approvals) |
| Files | `vfs/files` except `vfs/files/skills` (this includes the PiDroid source folder, `repos/pidroid`) |
| Extensions | installed extensions (`vfs/extensions` and their records in `policy.db`) and the user's changes to PiDroid itself (`js/overlay` with `js/git`) |
| Skills | `vfs/files/skills` and the user skills' entries in `config/skills.json` |
| Settings | the instructions, custom providers and MCP servers, the default model and the spending limits (the `settings` table of `policy.db`) |
| Permissions | the "always" grants in `policy.db` |
| Keys | the backup's keys and sign-ins, when it has any |

Each part's line says what the backup holds for it (a count, names, or "none"). A ticked part that is empty in the
backup empties that part on the device; the line makes that visible.

No part forces another to be ticked: each keeps its own records and files together. A permission or a pinned surface
that names something absent does nothing.

## Rules where parts meet

- Conversation ids are only meaningful within one `harness.db`. When Conversations is ticked, the device's
  "this conversation" and time-limited grants, pending approvals and running extension calls are dropped, so that none
  applies to a restored conversation. When it is unticked, they stay.
- Permissions ticked: the device's "always" grants are replaced by the backup's (filtered as today).
  Unticked: the device's stay.
- Conversations unticked: the device's Durable version stamp and pre-update backup (`backups/`) stay, and no
  restored-export marker is written.
- Extensions ticked: pending proposals and their staged files are dropped, as today. Unticked: they stay (their
  rows and `ext-staging`).
- Running extension calls (`ext_runs`, and their pending approvals) are dropped when Conversations or Extensions is
  ticked: the conversation or the code they belong to may be gone.
- `config/skills.json` is merged by entry: `user/…` entries come from the Skills side, `ext/…` entries (approvals of
  skills that extensions ship) from the Extensions side.
- Settings ticked: the default model and spending limits come from the backup, like any other setting. The backup's
  values are checked like any other input, and the restore screen shows the limits, since a backup from elsewhere
  could raise them. A restore today resets both instead.
- The install id and the day's usage counts (`budget_usage`) describe this device: they always stay.
- Files unticked: `vfs/workspace` stays too. (Ticked: emptied, as today.)

## The restore screen

```
[x] Conversations      harness, surfaces
[x] Files              12
[x] Extensions         weather 1.2.0 (on), your changes to PiDroid
[x] Skills             none in this backup
[x] Settings           instructions, 1 provider, 2 MCP servers, daily limit 500 requests
[x] Permissions        3
[x] Keys               mcp-notes, provider-openai
Ticked parts replace what is on this device. Unticked parts stay as they are.
                                                  [ Replace ticked parts ]
```

The permission sentences and extension versions shown today stay, under their parts. With nothing ticked, the button is
off. A format 3 backup has no Keys line.

## Approaches

- **A, chosen (owner): compose, then swap.** Unpack and validate the backup into staging as today, then copy the
  device's current data over every unticked part there, and swap the whole result in with the existing all-or-nothing
  swap. One crash-safety path. Costs time and disk space for the copy.
- **B: swap only the ticked parts.** Faster and smaller, but parts do not match directories (`policy.db` holds several,
  skills sit inside Files), so it needs several edits of live data and new crash recovery.

## How

- `policy.db` in staging starts from the side that owns Conversations (backup if ticked, device if not), which keeps
  the append-only audit log whole. The rows of `grants`, `extensions`, `ext_proposals` and `settings`
  are then taken from the side their part says.
- Everything from the backup is validated as today, ticked or not.
- Too little space for the copy fails before the swap with a message saying so; nothing changes.
- The device's data must be readable to be kept. If an unticked part cannot be read, the restore fails, says which,
  and changes nothing.
- The confirmed archive digest and the chosen parts travel together to the restore.
- The audit record of the restore names the parts restored.

## Left to the builder

The Rust types for the parts, how Kotlin and Flutter pass them, and the exact wording.
