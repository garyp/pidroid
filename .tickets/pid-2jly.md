---
id: pid-2jly
status: closed
deps: [pid-40lr]
links: []
created: 2026-12-26T07:41:23Z
type: epic
priority: 1
tags: [conversation-and-approvals]
---
# Readable conversations and finished approvals (2.3.0)

The release after 2.2.0. It makes the conversation easier to read and find, and finishes the approval work 2.2.0 started. The owner approved this scope on 2026-12-26 ('The scope otherwise looks good', after dropping pid-qa66 and adding pid-js91). Plan: https://claude.ai/artifact/CtC5u2c4npjMiSnYXyz6ka.

Chosen by the owner's rules for 2.2.0: every open P1 that is a product bug, then owner observations, and only work that is mostly straightforward and needs little design discussion. Check each design against the owner's trust principle (owner decision 36).

Release gate: pid-b9p5 (the one P1 bug) and pid-mbyo (promised by the owner for this release, 2026-12-25). The other children go in if they are done by then. Children carry the tag conversation-and-approvals. Work starts once 2.2.0 is released (each child depends on pid-40lr), except pid-mbyo, which is already in review and merges after the release.

For every child: shown working on a run.cloud emulator, data written by 2.2.0 still opens (AGENTS.md, 'Data compatibility'), and a release-note line.

Testing before a merge stays lean (owner, 2026-12-26): only the usual PR checks for the changed files, run locally, plus the emulator run that shows the change working. Full test runs and update checks from the released 2.2.0 build belong to the release, not to each PR, unless a PR changes something that specifically needs them. 'Data written by 2.2.0 still opens' is met before a merge by the migration's own test where a stored format changes; the update on an emulator is a release check. The product manager judges whether it works and whether the implementer's own choices fit the product direction; the implementer lists those choices in the PR.

## Groups

- Approvals: pid-b9p5, pid-mbyo, pid-tdtg, pid-2jgo, pid-mdii, pid-js91, pid-7tsu, pid-0pui (web_search may open pages, as an option), pid-gbuu (GitHub tool, with pid-2jgo, after pid-jbtb and pid-adkm), pid-adkm (a built-in name clash leaves only that extension off).
- Conversation: pid-7zpp, pid-0okq, pid-0ec5, pid-j75v, pid-pu1y.
- Own code: pid-b99w, pid-d25a, pid-xeuj, pid-rbvd, pid-jbtb, pid-qd06 (license notices on the About page), pid-8ljx (rename delete_file and move_file).

pid-b99w starts as an investigation of at most two days. If the cause is in the git library or the JavaScript engine and has no contained fix, it leaves the release with a written finding.

The 2.2.0 retrospective runs after 2.2.0 ships. Its tickets are ranked against this list and may push the P3 children out.


## Notes

**2026-12-27T11:25:57Z**

2.3.0 released on 2026-12-27. pid-liy3, a follow-up outside the release, was picked up and closed afterwards.
