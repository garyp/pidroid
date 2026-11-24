# Stage 7: Critic Review — Round 4

**Target:** design doc at commit `4665a31`.

| Reviewer | Status | Blocker | Major | Nit |
|---|---|---|---|---|
| `egm-design` (DC-4-n) | completed | 0 | 6 | 6 |
| `egm-structural` (ST-4-n) | completed | 0 | 2 | 8 |
| `egm-style` (SY-4-n) | completed | 0 | 6 | 17 |

**Clean round?** No: 14 Majors are unsettled.

## Design (DC-4)

### 🟡 Majors

1. **Crash-loop protection has a hole.**
   - A task that deterministically exhausts memory gets killed as low-memory or by the memory limiter. Those exits aren't counted, and `restartLimit` is high, so the heartbeat resumes the task forever.
   - The doc also wrongly says Durable has a `task_faulted` breaker. Durable expects the host to build one.
   - What the breaker does when it trips is undefined.
2. **User "Stop" is overridden.** The heartbeat alarm survives a Task Manager stop, so the work the user just stopped resumes within about 60 s.
3. **Codemode option A can't be "`InlineCodemodeSandbox` unchanged" and run on a separate thread.** Inline runs on the calling thread. Upstream's off-thread pattern is `RemoteCodemodeSandbox`.
4. **No recovery plan when the shared runtime hits its heap cap or watchdog.** The failure can land in Durable's own code, and attribution is unclear.
5. **Surface image fetches under `ask` grants have no caller.** It's unclear whether they prompt, which would be a spam vector, or fail silently.
6. **Disabled extensions can leave conversations stuck.** Their tasks stay blocked forever. It's also unclear what state an extension is in while its re-test is pending.

### 🟢 Nits

- The image limit is 4.5 MB of base64, not 4.5 MB of file data.
- Durable *can* park outside tool calls. Not parking there is PiDroid's choice, and the doc should say so.
- The power-loss mitigation is muddled.
- The install approval isn't bound to a snapshot of the reviewed bytes.
- The budget can be overshot by requests already in flight.
- A long background local generation can delay foreground work.

## Structure (ST-4)

### 🟡 Majors

1. **§13 provenance is wrong or missing in places:**
   - the codemode choice is tagged OD-7;
   - process layout is tagged OD-13/OD-16;
   - "Where the agent runs" is untagged;
   - SQLite is missing from §13.
2. **§14 says "settled" but contains genuinely open questions:** whether the provider's terms allow it, and Durable's restart counts.

### 🟢 Nits

- §13's "Left to the implementer" overlaps §14.
- Terms are defined in the header instead of the glossary; some acronyms are undefined.
- The diagram's JNI arrow is misaligned.
- Subsection numbering is inconsistent.
- Sub-heading layouts are mixed.
- Gate formats are mixed.
- §9 rows aren't grouped.
- Some §13 proposals lack alternatives or a rationale link.

## Style (SY-4)

### 🟡 Majors

1. "Same code on iOS and Linux" contradicts "UI shell replaced".
2. §14's "settled" contradicts its "open" heading (same as ST-4-2).
3. "Accepted while the owner is the only user" contradicts OD-9, which says the owner is the *main* user.
4. "Replay-safe tools by default" is ambiguous.
5. "CI rules provide supply-chain safety" overclaims.
6. The header's provenance statement overclaims.

### 🟢 Nits (17)

Calibrations and wording:

- the derivation of the 90 s target;
- the "also" sentence;
- the approval channel is restated 5 times;
- "deliberate";
- the "partial assurance" relocation;
- "most mature";
- "widest", "lower momentum";
- "equivalent";
- the Stronghold evidence;
- "LiteRT-ready";
- the eval configuration;
- `a2ui_agent` missing from the genui replacement;
- the `USE_EXACT_ALARM` source;
- the W^X definition;
- the origin of the 6-point tolerance;
- "we"/"our" voice;
- the OD-16 wording.
