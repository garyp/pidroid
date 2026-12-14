# Stage 8: Intermediate Zoom Out

- **Target:** the design doc at commit `540cbad` (981 lines).
- **Reviewer:** `egm-zoom-out` (persona `agents/zoom_out.md`, standard `zoom-out-standard`). **Status:** completed.
- **Inputs:** the Stage 5 report (`zoom_out_report.md`), the owner decisions and `docs/egm-review/context/*`.

**Context sufficiency:** passes. **Blockers:** none.

## Stage 5 follow-up

Every Stage 5 simplicity finding is fixed or owner-overridden.

| Finding | Status |
|---|---|
| ZO-1, 6, 7, 8, 10, 11, 13, 14, 16 | Fixed |
| ZO-3 | Fixed by deferral; a leftover conversation tag remains (F3 below) |
| ZO-2 | Mostly fixed; partly reopened by `request_grant` (F4) |
| ZO-4 | Fixed; partly regressed by step-down retry (F8) |
| ZO-5 | Overridden by OD-12, and now in Phase 3 |
| ZO-9 | Fixed; the waker has since grown (F5) |
| ZO-12 | Mostly fixed (F13) |
| ZO-15 | Superseded by OD-19 |

Inventive-Catalyst items: IC-1, 4, 7, 8 and 9 were rejected. IC-2, 3, 5 and 6 were adopted, and are reviewed below.

## Findings since Stage 5

### 🟡 Major

- **F1. Codemode option A adds a second sandbox stack.**
  - Extension tests already need a native sandbox. Option A adds a hand-written `WebAssembly` API, a `remote` host and a relay on top.
  - The overview diagram assumes A.
  - Spike 0.1 (Phase 0) gates on codemode, which is Phase 2 work.
  - **Direction:** one stack, the native one (option B) by default. Move the codemode gate to Phase 2.
- **F2. The Phase 1 process-split measurement builds Phase 4 infrastructure early.**
  - **Direction:** keep the message-only boundary. Measure and batch at the start of Phase 4.
- **F3. Conversation tagging is a spike 0.1 gate with no v1 consumer.**
  - **Direction:** drop it from Phase 0/v1. Add it when on-device routing or privacy labels need it.
- **F4. `request_grant` and Inbox grant requests weaken "one approval path".**
  - **Direction:** make `request_grant` an ordinary tool on the existing `beforeTool` park. Hooks and background tasks fail with an Inbox notice, and the user grants from Settings.

### 🟢 Nit

- **F5.** Waker details (the wakelock cap and renewal) belong in §14. Wakelocks belong in diagnostics, not the security audit.
- **F6.** Re-test extensions only when the bundled Durable or `pidroid:*` version changes, not on every app version.
- **F7.** The bake-off tie rule ships both engines either way. State that plainly, or ship only the better one.
- **F8.** Step-down retry is designed before spike 3.2 has produced its data. Make it conditional on 3.2.
- **F9.** The advisory background budget is a second, unenforced meter. Keep one budget in v1.
- **F10.** Remove alternatives from the layer table that aren't viable: "another harness for the app's glue" and swc.
- **F11.** Defer generic secret binding and `pidroid:secrets` until the first extension needs them. Keep the capability name.
- **F12.** Defer surface "as of" freshness and install-card surface previews.
- **F13.** A few platform API names could move to Appendix A (optional).

**Highest-value simplifications:** F1, F2, F3, F4.

---

## Resolution (2026-11-24)

The project owner accepted the simplifications. All of them were applied except where noted:

- **F1:** codemode defaults to option B (native sandbox runtime); option A is the fallback. Codemode stays in scope, because agent-driven code execution is an original requirement. Its gate moves from spike 0.1 to the Phase 2 entry criteria.
- **F2:** the process-split measurement moves to the start of Phase 4. The message-only interface stays from v1.
- **F3:** the conversation tag is removed from v1. The gateway is noted as the attach point for routing and labels later.
- **F4:** `request_grant` is an ordinary tool on the single park path. Hooks and background tasks fail with an Inbox notice, and the user grants the capability from Settings.
- **F5:** the wakelock cap moves to §14. Wakelocks are logged in Diagnostics, not the security audit.
- **F6:** extensions are re-tested only when the bundled Durable or `pidroid:*` version changes.
- **F7 (owner decision OD-22):** if both engines pass, both ship, selectable per model, for on-device comparison.
- **F8:** step-down retry happens only if spike 3.2 calls for it.
- **F9:** one Rust-enforced daily budget. A separate background budget goes to Later.
- **F10:** alternatives that aren't viable are removed from the layer table.
- **F11:** generic secret binding and `pidroid:secrets` go to Later. The capability name is reserved.
- **F12:** surface freshness and install-card previews go to Later.
- **F13:** declined (optional).

Review concluded after Stage 8 (feature-spec preset). Stage 9 (implementation readiness) runs against the implementation plan.
