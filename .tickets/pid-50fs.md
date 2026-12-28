---
id: pid-50fs
status: in_progress
deps: []
links: []
created: 2026-12-28T10:34:21Z
type: feature
priority: 1
parent: pid-brni
tags: [core, runtime-js, security, ux, owner-observations, release-2-5]
---
# Replace named permissions with extension-owned paths and real verbs, and migrate 2.4.0's grants

Owner, 2026-12-28, on pid-n7fh: the declared permissions API "doesn't seem to be using the Plan 9 inspired 'everything is a file' approach to declaring permission subjects and verbs that the project committed to earlier" (docs/superpowers/specs/2026-12-10-pidroid-v2-phase6-permissions-and-device-sources-design.md, 'Decided with the owner', items 3 to 5). The architect agrees: 2.4.0's named permission (pid-nwc3, namedRequest in pidroid:permissions) invents a key, always uses the verb call, and stores a second matching rule (named:<extension>:<key>). Source: the owner's questions on the 2.4.0 changelog (2026-12-28) and the software architect's answers, project files architecture/2.4.0-owner-questions-answers.md, section 5.

Change: an extension owns the paths under /ext/<extension>/ and uses the real verbs, for example read /ext/past-conversations/conversations/<id>, read /ext/past-conversations/search, call /ext/git/force-push/<host>/<repo>. A grant is a verb and a path prefix as everywhere else; the named: rule goes. The extension still supplies how the card words the request (title and labelled rows). Also move redactTitle's past-conversations special case out of the public module (runtime-js/src/approvals.ts, computed-permissions.ts) into that extension. Do it in 2.5.0 so the extension API breaks once, with the extensions-as-objects change (pid-w3eh).

Product requirements (product manager, 2026-12-28):
1. The card never shows a path. It shows what is asked in words, with the conversation's title, as in 2.4.0.
2. Reading a past conversation offers two scopes, like the web page card's 'Allow page' and 'Allow site': 'Allow this one' (the default, first) and 'Allow all past conversations', with one line saying the second covers every past conversation, not just this one. The duration row (Once, This conversation, 1 hour, Always) stays; make sure its 'This conversation' cannot be read as the conversation being asked for, rewording it on this card if needed. Deny has the same two scopes where a lasting Deny is offered.
3. Search stays its own permission and has one scope, since a search reads across all of them. A search grant does not allow opening a conversation, and the reverse.
4. Force push keeps the scope 2.4.0 gave it (the host and repository), now as a path.
5. Migration from 2.4.0: every stored grant and lasting Deny keeps exactly what the user agreed to. An 'always allow' for reading past conversations becomes a grant on all past conversations (the prefix), because 2.4.0's card said it covered them all. Never widen a grant; one that cannot be mapped exactly is dropped, so the user is asked again. A timed grant keeps its end time.
6. Settings, Permissions lists the migrated and new grants in words ('Read all past conversations', 'Read the conversation <title>'), and each can be removed.
7. An installed extension written for 2.4.0's namedRequest is treated like other old-style extensions: turned off with the notice (pid-w3eh), and the agent docs show the new form so the assistant can rewrite it offline.
8. The 2.5.0 release notes name this with the extension break (pid-dmog).

## Acceptance Criteria

On an emulator: the read card with both scopes; allowing one conversation does not cover another; an update from 2.4.0 keeps an 'always allow' for all past conversations and a force-push grant working with no new card, and Settings shows them in words. No named: rule remains. Product review of the cards and the own choices.


## Notes

**2026-12-28T13:12:43Z**

The 2.4.0 data-dir fixture (datadir-2.4.0) holds 2.4.0's named permissions (past conversations, git, Tinfoil, the greeter: saved, denied, unused Once, waiting) and a test GitHub token; backup.rs asserts them in release_2_4_0_fixture_holds_named_permissions and release_2_4_0_fixture_opens_with_named_permissions, which the migration changes to the new shape. It was captured with extra seeding (project files fixtures-2.4.0/capture-2.4.0.patch). Its 1h grant expires an hour after capture.
