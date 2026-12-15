---
name: Parallel subagents in one checkout
description: Give parallel subagents disjoint files; no git stash; don't commit their work mid-edit
last-checked: 2026-12-15
---

- Parallel subagents in one checkout need disjoint file lists, and each should report which files it changed.
- When a stop hook asks for a commit while subagents are still editing, don't commit their files; say so.
- Review a subagent's diff before committing it, e.g. check that a comment-only task changed only comments and kept
  lines within 120 columns.
- Tell every subagent that shares the checkout never to run `git stash`, `git checkout -- .` or `git reset --hard`:
  they sweep up the other agents' uncommitted edits. To compare with HEAD, use `git worktree add` or `git show HEAD:<path>`.
