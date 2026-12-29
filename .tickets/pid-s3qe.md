---
id: pid-s3qe
status: closed
deps: []
links: []
created: 2026-12-28T08:39:41Z
type: task
priority: 3
parent: pid-brni
tags: [core, runtime-js, release-2-5]
---
# 2.5.0: a file the user added in a moved core folder makes the source-folder replay conflict

pid-10x0 moved the core modules from runtime-js/src/builtins/ to runtime-js/src/core/. The first start after the APK update replays the user's source commits (core/pidroid-core/src/jsbuild/reconcile.rs, git::cherry_pick). Edits to moved files follow the rename, but a commit that adds a new file inside a moved folder is reported as a conflict (path runtime-js/src/builtins/<name>): the new version boots without the user's source changes and the Inbox names the commit. Nothing is lost; this is the existing conflict handling. Seen with a temporary gix cherry-pick probe. 
Two related cases, expected from the change but not reproduced, should fall into the existing conflict or build-failure handling:

- A user commit that adds a built-in must also add imports to runtime-js/src/derived.ts and runtime-js/src/harness-adapter.ts, where many import lines changed, so it would likely conflict.
- A user file that imports a moved module by its old path would replay cleanly and then fail to build.

Decide at release time whether the release notes need a line covering these cases.

## Acceptance Criteria

The 2.5.0 release notes say it, or it is decided they need not.


## Notes

**2026-12-29T05:40:21Z**

Decided: the 2.5.0 notes say that an approved change that added files or built on moved code may not carry over (under For you, "Before you update").
