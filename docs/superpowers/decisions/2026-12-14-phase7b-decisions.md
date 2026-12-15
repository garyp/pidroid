# Phase 7b decisions

Design: `../specs/2026-12-14-pidroid-v2-git-and-tickets-design.md`. Plan: `../plans/2026-12-14-pidroid-v2-phase7b-git.md`.

| Question | Decision | Why |
|---|---|---|
| Does GitHub's git endpoint take `Authorization: Bearer`? | Don't depend on it: send Basic auth (`x-access-token:<token>`) to `https://github.com`. | GitHub documents only Basic for git over HTTPS (token as the password; [GitHub blog](https://github.blog/news-insights/the-library/easier-builds-and-deployments-using-git-over-https-and-oauth/)). Bearer is documented for other hosts, not GitHub. It can't be tested here without a real token. |
| How does egress send Basic without a stored format change? | A slot whose prefix is exactly `"Basic "` encodes `base64("x-access-token:" + secret)`; `github_binding` gets a second origin and slot. | The sealed bindings keep their shape. A token saved before the change keeps its old binding until the owner saves it again in Settings. |
| Commit author | `PiDroid agent <agent@pidroid.invalid>` unless the call gives one. | No personal details in commits by default; the owner can pass their own. |
| Default clone | Shallow (`depth: 1`), single branch. | Fastest clone in QuickJS; tickets need only the tip. |
| Where clones live, and which ops | Any folder (`dir`), any isomorphic-git command; no fixed repos folder, no op list. | Owner, 2026-12-14: a generic tool, governed by the user's folder approval; keep it simple. |
| Pushing to the default branch | Allowed. | Owner: branch protection is the remote's policy. |
| Force push and remote delete | Allowed behind their own approval request, for any truthy `force`/`delete`; `args.url` required for them. | Owner asked for an approval on destructive pushes. A broad standing grant on the origin still covers it: the always-ask request is ticketed (`pid-yh90`), the owner chose to ship this first. |
| `pullRequest` target | Checked before pushing; the base is the remote's `HEAD` symref, falling back to `main`. A PR failure after the push says the push landed. | A failed PR must not hide a pushed branch. |
| isomorphic-git version | 1.45.12. | Latest when built; its only change (file systems with no mode) doesn't touch our adapter, which always reports modes. |
| Native codec limits | 16 MiB output per call, 64 MiB per stream, 64 open codecs per runtime; constants, not derived from the heap limit. | The child is untrusted; native memory sits outside QuickJS's accounting. The constants sit well under the 256 MiB default heap. |
| Emulator testing | Existing journeys plus a boot check that `git` is listed; no new journey. | Owner: keep on-device tests lean. The emulator can't reach the loopback fixture; the runtime test covers the flow. |
