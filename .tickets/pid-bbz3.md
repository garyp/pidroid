---
id: pid-bbz3
status: open
deps: []
links: [pid-ye08]
created: 2026-12-31T16:55:52Z
type: feature
priority: 3
tags: [ui, ux, owner-observations]
---
# Show whether a pull request made from the app is open, merged or closed

pid-ye08 requirement 4 asked for the pull request's state on the change's row when online. The product manager left it out of 2.7.0: the link opens the pull request in the browser. Reading the state runs extension code with the saved sign-in without a tap, which needs a design. docs/superpowers/specs/2026-12-29-own-code-changes-and-pull-requests-design.md section 5.8.

## Acceptance Criteria

The version screen shows the pull request's state when online.

