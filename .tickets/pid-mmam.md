---
id: pid-mmam
status: closed
deps: []
links: []
created: 2026-12-28T16:22:34Z
type: bug
priority: 3
tags: [runtime-js, limits]
---
# grep and find text do not say when the file listing was cut

runtime-js/src/builtins/fs-search/index.ts: grep and find list at most 50,000 entries (MAX_LIST_ENTRIES). When that cuts the listing, structuredOutput.truncated is true but the text the model reads says nothing, so 'No matches found' or a partial list looks complete. Found in code review of pid-hep8; not reproduced.

## Acceptance Criteria

The text of grep and find says when the listing was cut, including when nothing was found.


## Notes

**2026-12-29T15:13:13Z**

grep and find say in their text when the listing was cut.
