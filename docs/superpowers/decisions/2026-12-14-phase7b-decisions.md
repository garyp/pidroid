# Phase 7b decisions

Design: `../specs/2026-12-14-pidroid-v2-git-and-tickets-design.md`. Plan: `../plans/2026-12-14-pidroid-v2-phase7b-git.md`.

| Question | Decision | Why |
|---|---|---|
| Does GitHub's git endpoint take `Authorization: Bearer`? | Don't depend on it: send Basic auth (`x-access-token:<token>`) to `https://github.com`. | GitHub documents only Basic for git over HTTPS (token as the password; [GitHub blog](https://github.blog/news-insights/the-library/easier-builds-and-deployments-using-git-over-https-and-oauth/)). Bearer is documented for other hosts, not GitHub. It can't be tested here without a real token. |
| How does egress send Basic without a stored format change? | A slot whose prefix is exactly `"Basic "` encodes `base64("x-access-token:" + secret)`; `github_binding` gets a second origin and slot. | The sealed bindings keep their shape. A token saved before the change keeps its old binding until the owner saves it again in Settings. |
| Commit author | `PiDroid agent <agent@pidroid.invalid>` unless the call gives one. | No personal details in commits by default; the owner can pass their own. |
| Default clone | Shallow (`depth: 1`), single branch. | Fastest clone in QuickJS; tickets need only the tip. |
| Default branch guard | Read the remote's `HEAD` symref, fall back to `main`. | Works for repos whose default is not `main`. |
| Emulator testing | Existing journeys plus a boot check that `git` is listed; no new journey. | Owner: keep on-device tests lean. The emulator can't reach the loopback fixture; the runtime test covers the flow. |
