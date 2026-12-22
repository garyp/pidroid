---
id: pid-f44e
status: open
deps: []
links: []
created: 2026-12-22T10:25:13Z
type: feature
priority: 2
tags: [core, android, security, owner-observations]
---
# Optionally include API keys in a backup

Owner observation (2026-12-22, from using the app). Backups omit keys, so a reinstall means re-entering them. Wanted: an export option to include them, since some backups should stay without keys. Today keys/ is never exported (core/pidroid-core/src/export.rs). Keys are sealed under a Keystore-wrapped device key (core/pidroid-core/src/secrets/mod.rs), so including them means unsealing and re-encrypting under the backup passphrase.

