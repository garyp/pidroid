---
id: pid-fe05
status: closed
deps: []
links: []
created: 2026-12-28T15:40:26Z
type: bug
priority: 1
tags: [runtime-js, review, release-2-6]
---
# git tool output is cut at Pi Durable's 50 KB default, below its own 256 KiB cap

runtime-js/src/builtins/git/index.ts sets no outputLimits, so Durable's default cuts before the tool's own cap. Found by reading during pid-hep8; not reproduced.


## Notes

**2026-12-29T01:57:57Z**

Reproduced during pid-hep8: the model gets the first 50 KB of a git result, then Durable's own truncation warning. A one-line outputLimits of 256 KiB + 4 KiB (MAX_OUTPUT_BYTES plus room for notes) on the tool fixes it, but raises what one call can put in the model's context about 5x (error texts too). Decide that, or lower the tool's own cap instead. The tool's notes (the truncation note with its narrowing hint, and the log and clone notes) come before the text, followed by a space, so the model reads them and the start of the result after Durable's cut: the cut goes back to the last newline, and the JSON is one line. The note's 'only the first 262144 are shown' still overstates what the model gets. A code-mode script gets no result and truncated: true, without the hint.

**2026-12-31T09:00:00Z**

Worse than "the first 50 KB": a result from a tool whose output is framed as untrusted reaches the model with nothing of it. The frame (runtime-js/src/approvals.ts UNTRUSTED_FRAME) ends in a blank line and git's JSON is one line, so the cut goes back to the frame's newline and drops the whole result ("Output truncated to its beginning: 1 lines, 61782 bytes dropped"). Seen in journey share_own_change on 2026-12-31 with readBlob of a 60 KB file. The frame and Pi Durable 1.12.0 are the same as in 2.5.0, so this is not new in 2.6.0; more git results are long now that large repositories work. Other framed tools with a long single line would do the same.

**2026-12-31T06:39:18Z**

2026-12-31, product manager: P1 in 2.6.0. Not new, but 2.6.0 is the release that makes large repositories and long files work, so long git results become ordinary, and a result that reaches the model with nothing in it leaves the assistant stuck (a 2.6.0 journey already hit it). The bar: a long git result reaches the model as its beginning, with a note that it was cut and how to narrow the call; a code-mode script gets the same. Preferred way, for the implementer and architect to confirm: the tool cuts its own output to fit under Pi Durable's limit, so its own note with the narrowing hint is what the model reads, and one call does not put five times as much in the model's context. Other framed tools with one long line are a 2.7.0 follow-up unless the same change covers them.

**2026-12-31T08:33:16Z**

2026-12-31: fixed in the git extension. A model call reads at most 48 KiB, note first; list pages shrink for the model so `after` skips nothing; scripts keep `result` up to 256 KiB and get a `note` when it is absent. Other framed tools: pid-r6vq (2.7.0).
