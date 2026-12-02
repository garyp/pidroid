# PiDroid v2 Single-Path Approvals: Rulings

Plan: `2026-12-02-pidroid-v2-single-path-approvals.md`. Commits 00a2cc4..005486c. Per-task reviews, a final
whole-plan review and one fix wave are all approved.

## Owner decisions (binding)

- A redirect hop to a private or loopback address asks on a card, not refused. The check uses the address egress
  actually connects to, so DNS rebinding can't get around it.
- The notification's site action is "Allow site for 1 hour" (scope `site-1h`). `site-once` is refused.
- Later (2c planning): built-in extensions must use only the public extension API, and every extension's network
  requests go through the same approval and card flow as `web_fetch`. That work is scheduled in the 2c plan.

## Controller rulings (each with its cost if wrong)

1. The owner's card answer replaces the plan's "refuse a private literal Location" design. Cost: none, it was the
   owner's call.
2. A local-network hop card offers only page **Once** and Deny: no durations, no site option. It is the narrowest
   grant for a target a remote server picked. Cost: a small UI change to add durations.
3. The pinned address and the local status are stored on the approval row (policy.db v6, edited in place before
   release; no migration). A Deny is checked before any grant; a local hop with no pin fails closed.
4. A same-origin redirect inside a private origin is not a local hop. It follows the normal grant rules but stays
   pinned to the earlier hop's address. Only a hop from another origin into a private address gets the local
   card. The card still shows the local-network sentence on any pinned hop. Cost: if the owner wants it stricter,
   revert one condition.
5. Rust's `follow` redirect mode (other fetches) is unchanged. The owner's answer covered `web_fetch` hops; the 2c
   extension-parity work revisits it.
6. The card's site button reads "Allow this site", with the 1-hour duration in its coverage note, instead of
   "Allow this site (1 hour)". Cost: a label tweak.
7. A tool call that fails `CapabilityRequired` for an undeclared capability or a nested call may still use
   `request_grant` and retry; the retry ban covers only `web_fetch` and declared capabilities. The real fix, nested
   calls and extension tools asking on the card, is in 2c.

## Parked minors

- A local-network card shows the URL's host, not the pinned IP (RR2).
- The broker returns egress's error type, which inverts the layering (RR1).
- A `policy.db` created by the first Task 10 commit fails on the missing column rather than with the clean
  "delete the data directory" error (developer data only).
- Emulator script, all false-fail direction only:
  - `pick` and `press` edge cases;
  - the cap on log-follower restarts;
  - the error-dialog guard is not run before sleep, upload or launch.
- The local-network card's Deny path and the pinned same-origin card are not run on the emulator; unit and widget
  tests cover them.

## UX batch fix wave (parked minors, 2026-12-02)

These come from the UX batch's final fix wave; its main rulings are in `2026-12-02-pidroid-v2-ux-batch-rulings.md`.

- The card's duration selector shows Once while "Allow this site" answers 1 hour; the coverage line states the real
  duration.
- `BootConfig.modelId` doesn't document the empty "default unreadable" sentinel.
- No shell-level test checks that the shell passes `shown` to Settings.
- When the stored default can't be read, Settings shows thinking as "off".
- Overlapping `_load` calls in Settings' default rows can land out of order.
