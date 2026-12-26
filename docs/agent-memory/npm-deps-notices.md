---
name: Adding an npm dependency to runtime-js
description: The APK build generates the third-party notices; test.sh keeps the npm audit ignore list
last-checked: 2026-12-24
---

- `ui/assets/notices/third_party.txt` and `ui/assets/about/known-limits.md` are not committed: every APK build writes
  them (Gradle's `generateNotices` runs `scripts/gen-notices.mjs`), and `scripts/release-check.sh` checks both are in
  the release APK. Edit only `docs/release/known-limits.md`.
- A dependency with no license file at its root fails the APK build until `scripts/notices/packages.json` names its
  text (take it from the package's repository). An Android library outside the groups in `ANDROID_APACHE`
  (`scripts/gen-notices.mjs`) needs an entry there too.
- Also run `npm run build` in `runtime-js` before the Rust tests: `core/pidroid-core/build.rs` embeds `dist/base`, and
  `providers::extension` reads the built-in providers from it.
- A bare `npm audit --omit=dev` lists advisories that `scripts/test.sh` already ignores: its npm-audit section keeps
  the ignore list (`NPM_AUDIT_IGNORE`, each entry with its reason and ticket). Read that list before reporting an
  audit finding as new.
