---
id: pid-qd06
status: closed
deps: [pid-40lr]
links: []
created: 2026-12-26T09:08:17Z
type: bug
priority: 2
parent: pid-2jly
tags: [tooling, android, docs, conversation-and-approvals]
---
# Complete the license notices on the About page

Found on 2026-12-26 by the thread 'Choose a license for PiDroid' while checking dependencies. The About page's notices are generated at APK build time (scripts/gen-notices.mjs; docs/agent-memory/npm-deps-notices.md). Gaps:

1. gen-notices.mjs finds no license file for 104 shipped packages (rolldown, oxc, the Pi packages, rquickjs and others), so only the license name shows, not its text. QuickJS's own MIT notice (rquickjs-sys/quickjs/LICENSE) is missing.
2. The Anytype api-bridge-client AAR has no LICENSE.md, so its ASAL 1.0 text is missing (noted in docs/release/checklist.md).
3. AndroidX and kotlinx libraries are not listed.
4. Code ported from pi-coding-agent (MIT) is not credited.

Licenses such as MIT, BSD and Apache-2.0 require the notice text to ship with the app, so this should be fixed in the release after 2.2.0. Where a package ships no license file, take the text from its repository at the pinned version, or use the standard text for its declared license with the package's copyright line; say in the PR which packages needed that. Make the generator fail the build when a shipped package ends up with no license text, so the gap cannot come back.

## Acceptance Criteria

Every shipped npm, Rust, Android and vendored component has its license text and copyright notice on the About page, including QuickJS, the Anytype AAR, AndroidX, kotlinx and the code ported from pi-coding-agent; the notices build fails when one is missing. Shown on a run.cloud emulator.


## Notes

**2026-12-26T09:19:18Z**

Also left from the Phase 4b plan's license step (now that PiDroid is Apache-2.0, pid-lkix): a PiDroid entry in the About page's notices, and deciding whether cargo deny should check licenses (core/deny.toml, Phase 4 Decision 24).

**2026-12-26T15:34:27Z**

Done: scripts/gen-notices.mjs credits every package and fails the build on a gap; cargo deny now checks licenses. Checked on a run.cloud emulator (debug x86_64).
