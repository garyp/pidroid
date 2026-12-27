---
id: pid-2qwm
status: open
deps: [pid-2jly]
links: []
created: 2026-12-27T02:38:15Z
type: task
priority: 1
tags: [core, security, release-2-4]
---
# Remove the git push check from Rust

Owner (2026-12-27): "For the git push check, remove it from Rust. I'm ok with it being enforced only for code going through the extension." This follows the owner's direction that extensions handle their own permissions and the core holds no extension-specific code (owner decision 35).

Remove core/pidroid-core/src/egress/push.rs and its call sites (egress/mod.rs authorize_push, egress/secrets.rs git_ancestry and the x-pidroid-git-ancestry header), added in 2.3.0 (PR 265). The git built-in keeps asking before a force push or a remote delete, as in 2.2.0. The push request, card and Settings wording in the broker stay until pid-nwc3 replaces them. Permissions saved by 2.3.0 must still apply.

Restore the matching known limit in docs/release/known-limits.md in short plain words: code other than the git tool (an extension or a script making its own requests) can overwrite or delete a branch with only a permission to push. Say so in the release notes. The architect's analysis of 2026-12-27 lists the code involved.

## Acceptance Criteria

core/pidroid-core/src/egress has no git push parsing; the git tool still asks before a force push or remote delete, shown on an emulator; a permission saved by 2.3.0 still applies; the known limit is back.

