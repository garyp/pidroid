---
id: pid-iz8c
status: closed
deps: []
links: []
created: 2026-12-30T03:14:45Z
type: bug
priority: 2
tags: [core, security]
---
# cargo deny fails: html2text 0.17.4 has RUSTSEC-2026-0736

cargo deny check advisories fails on main: html2text 0.17.4 (pinned '=0.17.4' for pidroid-convert, core/Cargo.toml) has RUSTSEC-2026-0736, link footnotes write href bytes unfiltered. Fixed in 0.17.5. Check whether PiDroid's use enables footnotes, and update the pin (read the release notes, CLAUDE.md Dependencies).

## Acceptance Criteria

cargo deny check advisories passes.


## Notes

**2026-12-31T00:52:27Z**

Updated html2text to 0.17.5 (also fixes panics on hostile markup and keeps whitespace-only anchors). PiDroid never enabled footnotes: core/convert/src/html.rs sets link_footnotes(false). cargo deny passes.

Review note: 0.17.5 also prints a link whose only content is an empty element with an id as a bare [url] (0.17.4 printed nothing). Not in the upstream release notes; cosmetic.
