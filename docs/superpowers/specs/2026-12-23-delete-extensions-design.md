# Delete extensions and old versions

Ticket pid-uwg2. Approved by the owner 2026-12-23.

## Intent

Installed extensions and their old versions accumulate, and Settings → Extensions cannot remove either.

## Design

- A delete icon on each extension. It removes every version.
- A delete icon on each version, only when the extension has more than one: with one version the only icon is the
  extension's, so it is clear the whole extension goes.
- Every delete is confirmed first.
- Deleting the active version turns the extension off. No other version is switched on.
- Deleting the whole extension also forgets the reviews of its skills, so a reinstall asks again.
- Files the extension wrote and a pending proposal of the same name stay.
- Delete is a trusted-UI action only, and audited.

## Approaches

1. A delete icon on every version, the active one included (it turns the extension off). **Picked:** one confirmed tap.
2. No icon on the active version: turn it off first. Safer, but an extra step that the confirmation makes needless.

## Constraints

No stored format changes: rows and directories are removed, and `ExtensionStore`'s start-up sweep removes a directory
a crash left behind.

## Non-goals

Deleting an extension's own files or grants; deleting several at once; automatic pruning.
