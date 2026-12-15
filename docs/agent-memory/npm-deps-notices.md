---
name: Adding an npm dependency to runtime-js
description: Regenerate the third-party notices; gen-notices without the Anytype client; test.sh keeps the npm audit ignore list
last-checked: 2026-12-15
---

- A new `runtime-js` production dependency changes `ui/assets/notices/third_party.txt`; `scripts/test.sh` runs
  `node scripts/gen-notices.mjs --check`. Run `node scripts/gen-notices.mjs` and commit the result.
- In a cloud session `~/.cache/pidroid-anytype/api-bridge-client-LICENSE.md` is missing (the Anytype fork is not
  here). The script needs it. Write that file from the committed `third_party.txt` (the text of the
  `io.anytype.apibridge:api-bridge-client` package) outside the repo, then the check passes and only the npm
  packages change. Nothing from Anytype is committed.
- Also run `npm run build` in `runtime-js` before the Rust tests: `core/pidroid-core/build.rs` embeds `dist/base`, and
  `providers::extension` reads the built-in providers from it.
- A bare `npm audit --omit=dev` lists advisories that `scripts/test.sh` already ignores: its npm-audit section keeps
  the ignore list (`NPM_AUDIT_IGNORE`, each entry with its reason and ticket). Read that list before reporting an
  audit finding as new.
