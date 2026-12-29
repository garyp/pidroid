---
id: pid-a55s
status: open
deps: [pid-h045, pid-1m5w, pid-oe8z]
links: []
created: 2026-12-28T10:34:21Z
type: task
priority: 3
tags: [core, runtime-js, owner-observations, release-2-7]
---
# Move skills into an ordinary extension

Once the reviewed-change primitive and extension settings pages exist, and user jobs are open to extensions, skills (finding, the prompt section, the skill tool, install from git, the Settings list, the composer pick) become a normal extension using only the official APIs (owner decision 35; owner, 2026-12-28). The same may serve prompt templates. Source: the owner's questions on the 2.4.0 changelog (2026-12-28) and the software architect's answers, project files architecture/2.4.0-owner-questions-answers.md, section 6.

## Acceptance Criteria

Skills run as an extension with no skill-specific code in the core, and an update keeps installed skills.


## Notes

**2026-12-28T13:05:10Z**

Product condition, 2026-12-28 (agreed with the architect, docs/superpowers/specs/2026-12-28-reviewed-change-design.md section 4.4): importing one Pi package must stay one card for the user, however many skills and prompts it holds; one card per skill is refused. The package import stays in the core until this ticket, and before skills move the review must allow several items on one card that lists each and opens item by item. Decide it before the pidroid:review API ships in a release. Step 2 of the reviewed change is pid-1m5w.
