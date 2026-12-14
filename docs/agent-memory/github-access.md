---
name: GitHub access from cloud sessions
description: Only gh api REST works; tag pushes are blocked
last-checked: 2026-12-14
---

- Only `gh api` REST works. GraphQL and porcelain (`gh pr`, `gh issue`) are refused. Draft and ready state, review
  threads and auto-merge are under `gh api repos/garyp/pidroid/pulls/<n>/ccr/`.
- The proxy blocks tag pushes. Ask the owner to push a tag.
