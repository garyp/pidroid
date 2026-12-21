---
name: Signing keys
description: Throwaway keys are for emulators only; the release key is on the owner's machine and in GitHub Actions
last-checked: 2026-12-21
---

- Throwaway signing keys are for emulators only. Never install a throwaway-signed `app.pidroid` on a phone: its
  signature would not match the real release.
- The release key is on the owner's machine (with a backup) and in the GitHub Actions environment `release` (secrets `PIDROID_KEYSTORE_BASE64`,
  `PIDROID_KEYSTORE_PASSWORD`, `PIDROID_KEY_PASSWORD`; variable `PIDROID_KEY_ALIAS`), read by
  `.github/workflows/release.yml`.
  It never enters the repo or a cloud session.
