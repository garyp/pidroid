---
name: Long commands and check agents
description: run long checks in the background and poll for PR_CHECKS_EXIT= under 5 minutes; check and merge agents run in the background on Sonnet with a small context
last-checked: 2026-12-31
---

- Start a long command in the background with its output in a log, then wait for its end marker in an until loop that
  returns within 5 minutes; repeat until the marker is there:

  ```bash
  scripts/pr-checks.sh >/tmp/pr-checks.log 2>&1 &
  # each wait, a separate call:
  until grep -q '^PR_CHECKS_EXIT=' /tmp/pr-checks.log; do sleep 15; [ $SECONDS -gt 270 ] && break; done
  grep -E '^=====|^PR_CHECKS_EXIT=' /tmp/pr-checks.log
  ```

  `pr-checks.sh` ends every run of checks with `PR_CHECKS_EXIT=<status>`, and each `=====` line shows which job is
  running. For another command, write a marker yourself: `cmd >log 2>&1; echo "EXIT=$?" >>log`.
- Never wait with one fixed long sleep: a failure in the first minute is seen only when the sleep ends. A wait of
  more than 5 minutes also expires a subagent's prompt cache, which is then written again in full.
- Run an agent that runs long checks or merges in the background: a foreground subagent blocks its thread, and
  messages and GitHub notifications wait until it returns. Give it `model: sonnet` and a fresh, small context (the
  PR, the branch, the commands).
