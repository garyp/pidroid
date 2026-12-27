---
id: pid-ntoq
status: in_progress
deps: [pid-2jly]
links: []
created: 2026-12-27T02:27:06Z
type: feature
priority: 2
tags: [core, runtime-js, ui, security, release-2-4]
---
# Let an extension declare its own secret

The GitHub token is a built-in secret: a preset bound to github.com and api.github.com with its own Settings row (core/pidroid-core/src/secrets/presets.rs, ui/app.rs, ui/api, ui/lib/settings/secrets_page.dart). Extensions cannot declare a secret of their own, except a model provider's key. Add a general way for an extension to declare a secret and the hosts it may be sent to, shown in Settings, and move the GitHub token onto it. Source: the architect's analysis of the git push check in the core (2026-12-27), made after the owner said: "We should be able to handle all permissions from within the extension. If not, figure out the core functionality that is missing to allow extensions to handle this themselves rather than polluting the PiDroid core with extension-specific code." Owner decision 35 applies.

## Acceptance Criteria

The git and github built-ins get their token through the public declaration, the core has no GitHub token preset, and a token saved by 2.3.0 still works after the update.


## Notes

**2026-12-27T02:38:50Z**

Architect (2026-12-27): independent of pid-jcr9 and pid-nwc3, so it can run beside them. The sealed github-token and its two origins are kept.
