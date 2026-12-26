---
name: GitHub access from cloud sessions
description: Only gh api REST works; tag pushes, branch deletes and release publishing are blocked
last-checked: 2026-12-26
---

- Only `gh api` REST works. GraphQL and porcelain (`gh pr`, `gh issue`) are refused. Draft and ready state, review
  threads and auto-merge are under `gh api repos/garyp/pidroid/pulls/<n>/ccr/`.
- The proxy blocks tag pushes. Ask the owner to push a tag.
- The proxy also blocks deleting a remote branch (`git push origin --delete` gets HTTP 403). To rename a branch, push
  the new name and ask the owner to delete the old one.
- Releases cannot be published from a cloud session: `PATCH .../releases/<id>` is refused ("releases is not permitted
  for this session type", 2026-12-26). Treat every release write as the owner's (deleting a draft was not tried).
  Reading releases works, and the "Release" workflow's own token creates and replaces drafts.
