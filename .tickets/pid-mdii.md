---
id: pid-mdii
status: closed
deps: [pid-40lr]
links: []
created: 2026-12-25T09:33:07Z
type: chore
priority: 3
parent: pid-2jly
tags: [ux, security, runtime-js, conversation-and-approvals]
---
# Make the force-push card say what it will do and what a lasting Deny covers

From the product check of the implementer's own choices in PR #184 (pid-yh90), 2026-12-25. Two points on the card shown before a force push or a remote branch or tag delete (runtime-js/src/builtins/git/index.ts and the approval card):
- For a remote delete the card's own line still reads POST <repo url>/force-push. Only the 'agent says' line says it is a delete, and that line is the agent's claim. The line PiDroid itself writes should say delete when it is a delete.
- Deny can be lasting, and a lasting Deny then refuses every changing request to the whole site, as on other cards. On this card that means later ordinary pushes to the same host are refused too. Check what the card tells the user about that scope, and make it clear if it is not.

## Acceptance Criteria

The card for a remote delete says in PiDroid's own words that a branch or tag will be deleted, and the lasting Deny choice says what it will refuse from then on. Shown on a run.cloud emulator.


## Notes

**2026-12-26T18:13:24Z**

The card now reads "git wants to delete a branch in a repository at github.com, which may not be reversible", with rows for the repository and "branch to delete". A lasting Deny blocks every call at the host: pushes, and fetches and clones too, since git sends those as POST. The line under the durations says so.

2.3.0 release note: "The card for a force push or a remote delete says which branch or tag will be overwritten or deleted, and what a lasting Deny blocks."

**2026-12-26T20:12:00Z**

Shown on a run.cloud emulator (x86_64 debug APK, mock GitHub). The force push card says "overwrite a branch", the delete card "delete a branch", each with a row naming the branch, and a longer duration shows what Allow and Deny cover. Denied for the conversation, the delete was not sent and the branch stayed; an ordinary push after it was blocked too, as the card says. Before that, creating the branch and a fast-forward asked for nothing beyond the site's permission. The journey `share_own_change` passes.
