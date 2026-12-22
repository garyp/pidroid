---
id: pid-jvl7
status: closed
deps: []
links: []
created: 2026-12-21T14:22:23Z
type: chore
priority: 1
parent: pid-ao7l
tags: [release-ci, docs]
---
# Update the release checklist for CI builds and the 2.0.0 decisions

docs/release/checklist.md assumes an owner-machine build. Rewrite it for the GitHub Actions release workflow, keeping it short. Apply the owner's 2026-12-21 decisions:
- The build is the release workflow, triggered by pushing a v* tag (section 2 becomes 'push the tag, check the run').
- The release key lives in GitHub Actions secrets (environment 'release'), still never in the repo or a Claude cloud session; update docs/agent-memory/signing-keys.md and ui/android/README.md ('Release signing') to match.
- No Sign in with ChatGPT and no PIDROID_MCP_CIMD_URL for 2.0.0; no security policy or vulnerability channel yet (mark 'Vulnerability response' as for a later, wider release).
- Pixel items 38, 39, 39a and 40 move to after the release (not release-blocking for a single-user app).
- Section 4 'Tag day': the AGENTS.md policy change is done (AGENTS.md 'Data compatibility'); keep the fixture capture (its own ticket); 'Clear storage' refusals stay allowed for a truly needed breaking change.
- Release notes come from the workflow.

