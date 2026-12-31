---
id: pid-kvss
status: closed
deps: []
links: []
created: 2026-12-31T07:54:01Z
type: chore
priority: 2
tags: [runtime-js, security]
---
# Clear the new ws and js-yaml advisories in runtime-js

Dependabot alerts opened 2026-12-31 on runtime-js/package-lock.json: ws (GHSA-8862-65x6-997w, GHSA-25qv-j4h4-x525, fixed in 8.23.4) and js-yaml (GHSA-2xrw-5p2q-h55j, dev only, fixed in 4.3.3). Check reachability (does ws ship in the bundle?), update the lock file, and run the npm-audit section of scripts/test.sh. Needs a look before the 2.6.0 release.


**2026-12-31T08:25:00Z**

Neither package's code is in the app. ws failed the release audit; both updated in the lock file (#496), and the audits pass on main.
