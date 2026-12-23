# Keys in backups

Ticket pid-f44e. Approved by the owner 2026-12-23.

## Intent

A backup leaves out every credential, so a reinstall means entering them all again. The user can choose to include
them.

## Design

- The export passphrase dialog has a checkbox, "Include API keys and sign-ins", off by default, with a line saying
  that anyone who opens the backup gets them.
- Included: provider and MCP server keys, saved secrets, and sign-in refresh tokens. An access token with a refresh
  token is left out (it is fetched again); one without a refresh token is kept.
- The restore screen lists the names of the keys in the backup, never a value, and says that keys already on the
  device are kept.
- Restore adds the backup's keys under names the device does not have. A name the device has keeps its key.
- Backups made by 2.x releases (format 3) still restore. This build writes format 4, which older builds refuse.

## In the archive

`keys/secrets.json`, inside the passphrase encryption: a JSON array of `{binding, credential}`. Only an export with
the box ticked has it. The device's sealed file and data key are never exported: a restore seals the entries with the
target device's key.

A sign-in without its access token is written with `expiresMs: 0` and a placeholder access token: an empty one means
"sign in again" (`secrets::OAuthCredential::expired_shape`).

## Restore order

The merged sealed file is written to the restore's staging directory before anything live moves, so a key that does
not validate or seal fails the restore with nothing changed. It replaces `keys/secrets.sealed` after the data swap
commits. A crash between the two leaves the data restored and the device's own keys: restoring again adds them.

The `:restore` process gets the device cipher the way the app does (`FileKeyCipher` over the Keystore bridge).

## Approaches

1. Keys as a member of the age archive (**picked**): one file, one passphrase.
2. Android's own backup of the sealed file: the Keystore key cannot leave the device, so it would not open.

## Constraints

An archive is untrusted: each entry passes the same validation as a saved secret, and the size is capped.

## Non-goals

Choosing individual keys; replacing keys the device has; keys in the pre-update copy.
