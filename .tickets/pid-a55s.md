---
id: pid-a55s
status: open
deps: [pid-h045, pid-1m5w, pid-oe8z]
links: [pid-1m5w, pid-dnwu]
created: 2026-12-28T10:34:21Z
type: task
priority: 3
tags: [core, runtime-js, owner-observations, release-2-8]
---
# Move skills into an ordinary extension

Once the reviewed-change primitive and extension settings pages exist, and user jobs are open to extensions, skills (finding, the prompt section, the skill tool, install from git, the Settings list, the composer pick) become a normal extension using only the official APIs (owner decision 35; owner, 2026-12-28). The same may serve prompt templates. Source: the owner's questions on the 2.4.0 changelog (2026-12-28) and the software architect's answers, project files architecture/2.4.0-owner-questions-answers.md, section 6.

## Acceptance Criteria

Skills run as an extension with no skill-specific code in the core, and an update keeps installed skills.


## Notes

**2026-12-28T13:05:10Z**

Product condition, 2026-12-28 (agreed with the architect, docs/superpowers/specs/2026-12-28-reviewed-change-design.md section 4.4): importing one Pi package must stay one card for the user, however many skills and prompts it holds; one card per skill is refused. The package import stays in the core until this ticket, and before skills move the review must allow several items on one card that lists each and opens item by item. Decide it before the pidroid:review API ships in a release. Step 2 of the reviewed change is pid-1m5w.

**2026-12-29T17:16:23Z**

Owner observation, 2026-12-29: "Is there a actual security benefit to keeping skills as separate reviewed data? If skills is a regular extension, then it's going to be providing the content that the agent ends up reading. So even if the skill content is approved by the user, the extension itself can modify it at runtime before sending it to the agent. So I'm not sure the skill content can be trusted any more than the extension is. If my reasoning is correct, then perhaps it can just be up to the extension to discover skills, provide them to the agent without the user having to approve skills first. Although I suppose if the agent is generating skills on its own, that the skills extension will auto-discover, then there does need to be an approval step somewhere in there that makes sure skill content added to the auto-discovered set is reviewed by the user. So I think some kind of review there makes sense. I'm just not sure it makes sense for having the machinery of the skills extension needing to fetch skills from a separate approved skills store. Though maybe there's no way to avoid one without the other?" The architect's answer (not the owner's words): docs/superpowers/specs/2026-12-29-review-without-a-folder.md. Skills stay ordinary files in /files/skills and a review approves a snapshot by digest. This ticket gains: the read_skill tool, the only way the assistant gets a skill, which checks the bytes it returns against the approval (no path in the prompt); the migration of that spec's section 4; a test that a skill changed after approval is never handed over. Product rule (product manager): no text written by the model becomes or changes a skill until the user has seen it; one card per package; the Skills page says why a changed skill is not in use ("Changed since you added it. Review to use it."); the skills extension's install card says it decides which skills the assistant reads; the restore screen says that after restoring Skills alone an approved skill that was off can be on.

**2026-12-29T23:17:56Z**

2026-12-29, software architect: the snapshot-storage part of pid-7zx0 is done with the skills move (pid-1m5w and pid-a55s), not pid-c5au, so skills are migrated once. Extension and skill snapshot size caps stay until those paths stop reading snapshots whole; own code needs no new storage.

**2026-12-30T21:41:28Z**

Same as pid-1m5w's note: the 2 MiB total also bounds package-lock.json, which the core parses whole; when it goes, parse the lock where a memory limit applies.
