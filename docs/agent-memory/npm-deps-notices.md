---
name: Adding an npm dependency to runtime-js
description: The APK build generates the third-party notices; test.sh keeps the npm audit ignore list
last-checked: 2026-12-24
---

- `ui/assets/notices/third_party.txt` is not committed: every APK build writes it (Gradle's `generateNotices` runs
  `scripts/gen-notices.mjs --notices`), and `scripts/release-check.sh` checks it is in the release APK. Only the
  known-limits copy is committed; after editing `docs/release/known-limits.md`, run the script and commit the copy.
- Also run `npm run build` in `runtime-js` before the Rust tests: `core/pidroid-core/build.rs` embeds `dist/base`, and
  `providers::extension` reads the built-in providers from it.
- A bare `npm audit --omit=dev` lists advisories that `scripts/test.sh` already ignores: its npm-audit section keeps
  the ignore list (`NPM_AUDIT_IGNORE`, each entry with its reason and ticket). Read that list before reporting an
  audit finding as new.
