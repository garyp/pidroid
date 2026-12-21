---
name: Adding an npm dependency to runtime-js
description: Regenerate the third-party notices; it needs fetched crates and node_modules; test.sh keeps the npm audit ignore list
last-checked: 2026-12-21
---

- A new `runtime-js` production dependency changes `ui/assets/notices/third_party.txt`; `scripts/test.sh` runs
  `node scripts/gen-notices.mjs --check`. Run `node scripts/gen-notices.mjs` and commit the result.
- `gen-notices.mjs` runs `cargo metadata --offline` and `npm ls`: run `cargo fetch --locked` in `core` and `npm ci` in
  `runtime-js` first in a fresh session. It reads Android libraries' license files from Gradle's cache, so its output
  can depend on whether the Gradle build has run; their AARs hold none today.
- Also run `npm run build` in `runtime-js` before the Rust tests: `core/pidroid-core/build.rs` embeds `dist/base`, and
  `providers::extension` reads the built-in providers from it.
- A bare `npm audit --omit=dev` lists advisories that `scripts/test.sh` already ignores: its npm-audit section keeps
  the ignore list (`NPM_AUDIT_IGNORE`, each entry with its reason and ticket). Read that list before reporting an
  audit finding as new.
