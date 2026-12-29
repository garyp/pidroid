---
id: pid-fe05
status: open
deps: []
links: []
created: 2026-12-28T15:40:26Z
type: bug
priority: 2
tags: [runtime-js, review]
---
# git tool output is cut at Pi Durable's 50 KB default, below its own 256 KiB cap

runtime-js/src/builtins/git/index.ts sets no outputLimits, so Durable's default cuts before the tool's own cap. Found by reading during pid-hep8; not reproduced.


## Notes

**2026-12-29T01:57:57Z**

Reproduced during pid-hep8: the model gets the first 50 KB of a git result, then Durable's own truncation warning. A one-line outputLimits of 256 KiB + 4 KiB (MAX_OUTPUT_BYTES plus room for notes) on the tool fixes it, but raises what one call can put in the model's context about 5x (error texts too). Decide that, or lower the tool's own cap instead. The tool's notes (the truncation note with its narrowing hint, and the log and clone notes) come before the text, followed by a space, so the model reads them and the start of the result after Durable's cut: the cut goes back to the last newline, and the JSON is one line. The note's 'only the first 262144 are shown' still overstates what the model gets. A code-mode script gets no result and truncated: true, without the hint.
