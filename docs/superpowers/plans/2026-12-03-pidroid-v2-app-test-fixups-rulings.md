# PiDroid v2 App-Test Fix-Ups (2026-12-03): Rulings

Plan: `2026-12-03-pidroid-v2-app-test-fixups.md`. Commits 198a8f4..2b65f1e. Per-task reviews, a final whole-batch
review, one fix wave and an owner follow-up task are all approved.

## Owner decisions (binding)

1. Tool details hide PiDroid internals and show readable facts.
2. The agent updates any surface in place.
3. The permission card design pass is done now.
4. Exact-site grants stay; a site-and-subdomains option is added, using the Public Suffix List.
5. Nothing in the transcript was missed.
6. Web page cards preselect 1 hour (D1).
7. The codemode admission error wording is updated (Phase 2c M4).
8. The A2UI upgrade also lists new upstream functionality, not only breaking changes.
9. `onSurfaceDeleted` (the "Removed" line) and `surface("id", update=true)` are adopted now.
10. Screenshots are allowed everywhere: no screen sets `FLAG_SECURE`.
11. Backlog additions (`docs/superpowers/decisions/post-v1-backlog.md`): renderer function calls, `sendDataModel`
    forms, async catalog functions, extension macros, extension-owned surfaces (extensions trust each other), extension
    UI slots, agent questions, Phase 3 lessons, tool views that see the expanded state, and the delete-conversation
    detail.

## Controller rulings (each with its cost if wrong)

1. **Preflight (P1–P21):** adopted as written; they fix plan defects. Cost: a re-scope caught at review.
2. **D2:** `update_surface_data` is removed; the model updates surfaces through `render_ui`'s canvas model, and
   extensions keep `pidroid:surface` `update()`. Cost: re-add a tool.
3. **D3:** re-creating a pinned surface id makes the Home copy follow the new surface; a delete alone keeps the pin.
   Cost: a small rule change.
4. **D4:** no `policy.db` version bump; the new grant target kind is additive. Cost: a one-line bump.
5. **Dependency:** `psl =2.1.270`. Cost: swap the crate.
6. **Task 2:** the name and argument lines sit directly under the header on component views too. Cost: none.
7. **Task 4 P7:** `pidroid:surface` exports `apply`, but only the built-in a2ui may use it (advisory: the extension
   name comes from JS; `surface:write` and the per-pin checks are the boundary). Cost: open it to extensions later.
8. **Task 4 P9 / Task 7:** `RENDER_HISTORY_BYTES` started at 256 KiB and was lowered to 128 KiB after the emulator
   measured 943 ms for 2 dense renders (129,516 bytes) and 1,881 ms for 4 (259,032 bytes). Cost: about 2 dense
   renders of history; older surfaces are re-created rather than updated.
9. **Task 5 I1:** subdomain grants never apply to pinned (local) hops; fail closed. Cost: one extra card on such a hop.
10. **Task 6 I1:** Rust refuses gated tool names outside `^[A-Za-z0-9_.-]{1,64}$` (the provider rule plus dots for
    `pi.codemode.models.*`) and gives Dart the tool name's span to show as code. Cost: an odd tool name is refused.
11. **Task 6b:** the "Removed" line uses upstream `onSurfaceDeleted` (client-integration guide). Cost: none.
12. **Task 7:** no screenshots were taken while `FLAG_SECURE` was set; superseded by owner decision 10.
13. **Final I1:** Deny sends Once unless the user picked a duration on that card, on every card kind including
    `request_grant` cards. D1's 1-hour preselect applies to Allow only. Cost: an hour-long block needs a duration tap.
14. **Final I2:** every `createSurface` reaches the pins through `surface_apply`, so a re-created pinned surface
    moves the pin in every later call (the per-call P21 exemption is gone). Cost: one extra host call per create;
    with `surface:write` set to ask, every create asks.
15. **Final I3:** `readRenderHistory` stops paging at `RENDER_HISTORY_BYTES`. Cost: none expected.
16. **Final fix wave scope:** it also took the "Removed" line, `Removed: <ids>.` text, stale versions, the advisory
    wording, a doc line width and the caps wording; other minors stay parked. Cost: those minors persist.

## Open for the owner

- **"Pin to Home" after pinning:** the chat row keeps saying "Pin to Home" after the surface is pinned
  (`ui/lib/conversation/inline_surface.dart` L206). Should it show a pinned state?
- **Pixel checklist item 37** and the README item 34 re-measure of the render-history rebuild on the device.
- **J9 flakiness** on the API 36 emulator image (passed in every run of this batch).

## Parked

- **Task 4:** whole-round sequential cost (slow tools no longer overlap `render_ui`); a codemode-nested `render_ui`
  is not serialized (pre-existing); the rebuild skips a whole render when one of its messages is rejected.
- **Task 5:** `AllowSite` on a pinned-hop card follows normal grant rules (pre-existing).
- **Task 3:** an expanded Thinking row collapses at turn end; a thinking-only entry leaves an empty assistant row.
- **Task 6:** a gate Deny with an empty capability on a bad name; Minors in its review.
- **Task 7:** J10/J10c doc overlap, an unwrapped doc line, J8c doesn't assert the subdomain hint.
- **Final:** an update after a delete in one track shows a broken frame (unreachable: `render_ui` rejects it); the D3
  pin reset has no Rust test (the JS test covers it); fs card paths are plain text, not styled.
- **Follow-up:** the teardown test's header line width; the Phase 1c plan's `FLAG_SECURE` wording.
- **Flakes:** `tick_reapplies_while_active`, `attachments::many_large_images_keep_working`.
