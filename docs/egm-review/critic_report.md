# Stage 7: Critic Review — Round 1

- **Target:** `docs/superpowers/specs/2026-11-24-pidroid-v2-architecture-design.md`. Full file (the FeatureRange), the draft at commit `ac10dc9`.
- **GoldfishContext:** `docs/egm-review/context/*`.

| Reviewer | Persona | Standard | Status |
|---|---|---|---|
| `egm-design` | `agents/design_critic.md` | `feature-spec-standard` | completed |
| `egm-structural` | `agents/structural.md` | `feature-spec-standard` | completed |
| `egm-style` | `agents/style.md` | none (persona vectors only) | completed |

Finding ids are `<reviewer>-1-<n>`. The full text of every finding was given to the resolver; the summaries below keep the scope and the essence of each.

## egm-design (DC): 1 Blocker, 13 Major, 7 Nit

- 🔴 **DC-1-1** (L155–157, 166–168, 245, 249, 419–425, 466). Per-extension context isolation conflicts with Durable's in-process extension model.
  - The registry calls extension functions directly and passes live `api`/`tx` objects, which can't be copied across contexts.
  - The cross-context bridge is unspecified.
  - Extensions that hold `api`/`tx` can commit to shared harness state as the core principal, which bypasses Rust.
  - Spike 0.1 doesn't test this.
- 🟡 **DC-1-2** (L309–315, 354, 69, 425, 626). The egress-token design doesn't work as written.
  - `beforeProviderRequest` replaces the request body only.
  - A hook is an extension principal, yet the token is meant to be unusable from extension principals.
  - Compaction and nested model calls are not enumerated.
- 🟡 **DC-1-3** (L304–316, 353). How conversations get their sensitivity labels is unspecified.
  - The broker sees principals, not conversations.
  - Background tasks, forks, subagents and codemode have no attribution.
- 🟡 **DC-1-4** (L176–188, 70, 51). No recovery heartbeat alarm while work is active.
  - When in-process timers are used versus alarms is unclear.
- 🟡 **DC-1-5** (L281–284, 396–404, 472). Agent A2UI can trigger renderer functions (`openUrl`, `shareLink`) that bypass the broker.
- 🟡 **DC-1-6** (L92–128, 606–617). Alternatives Rule only partly met.
  - No alternatives are given for Durable, the process topology, the JS host placement, A2UI, the secrets approach, or the egress token.
  - "The user chose" has no linked record.
- 🟡 **DC-1-7** (L43–44, 159, 246, 288–290, 467, 512–515). Tier-2 agent-written code runs in a C interpreter in the same process as the broker and decrypted secrets.
  - The blast radius is not stated or accepted.
- 🟡 **DC-1-8** (L290–294, 259). Secret placeholders are not bound to origins.
  - Any `net:` grant or codemode `fetch` could send a placeholder to an attacker origin and have the real secret substituted.
- 🟡 **DC-1-9** (L486–492, 265). The repo loop doesn't scope the GitHub token or protect the signing key from agent-pushed workflows.
- 🟡 **DC-1-10** (L270–279, 251). The `NeedsApproval` park conflicts with Durable re-running `execute()`.
  - Side effects before the park would repeat.
  - Behaviour in non-tool contexts is undefined.
  - Signals can be forged.
- 🟡 **DC-1-11** (L40, 83, 87, 533–536). Spikes 0.2–0.4 have no go/no-go thresholds.
  - No fallback is given if on-device models are insufficient.
  - The pass@1 claim comes from a gemini-3.8-flash benchmark, not Gemma.
- 🟡 **DC-1-12** (L76, 320–326, 592, 51). No plan for:
  - migrations or downgrades across Durable or app upgrades;
  - backup and export;
  - `storage_failed` handling.
- 🟡 **DC-1-13** (L245, 466). Confused deputy: under whose principal a nested `executeTool` runs is undefined.
- 🟡 **DC-1-14** (L340–341, 356–361, 345). Preemption's memory cost and model-switch cost are undefined. The clone latency is stated as fact.
- 🟢 **DC-1-15** (L401, 189, 236). Home snapshots live in harness.db, so rendering Home needs the JS host and Harness to boot first.
- 🟢 **DC-1-16** (L301, 469). The SSRF check doesn't mention DNS rebinding or checking resolved addresses.
- 🟢 **DC-1-17** (L264–265, 331, 480–484). Can an extension get `install:extension` or `repo:`? Who mints pins?
- 🟢 **DC-1-18** (L246, 324, 260). No per-extension quotas for heap, storage or wake frequency.
- 🟢 **DC-1-19** (L518–527). No adversarial security tests.
- 🟢 **DC-1-20** (L434). The hot-reload text omits that the old context must stay alive until running calls drain.
- 🟢 **DC-1-21** (L38–39, 51). UX and durability goals have no measurable criteria.

## egm-structural (ST): 1 Blocker, 4 Major, 11 Nit

- 🔴 **ST-1-1** (L94, 104–110, 606–610). The Alternatives Rule isn't met for Pi Durable or A2UI. Owner decisions are attributed without a link.
- 🟡 **ST-1-2** (§4, L177, 206–222, 226, 398, 619–634). Alternatives are scattered and some rejections are implicit (Compose). Several calls state no alternative at all.
- 🟡 **ST-1-3** (§12 vs L83, 81/210, 216, 316, §7). The risk register is split across sections and misses several risks:
  - Express latency;
  - V8 build cost;
  - `llrt_modules`;
  - the label scope limit;
  - `specialUse` under Play policy;
  - no scalability limits listed.
- 🟡 **ST-1-4** (L79, 83, 87, 187, 210, 222, 236, 409 vs 531–536). Spike ids "0.x" are never defined. The replay criterion isn't in the spike list. The LiteRT spike is unnumbered.
- 🟡 **ST-1-5** (L58). Broken reference "§9.4".
- 🟢 **ST-1-6.** The problem statement has no heading of its own.
- 🟢 **ST-1-7** (L240). "(§7)" should point to §6.4.
- 🟢 **ST-1-8** (L143–145). The ASCII diagram is misaligned.
- 🟢 **ST-1-9** (L132). The code fence has no language tag.
- 🟢 **ST-1-10** (L491–492). Paragraph absorbed into a list item.
- 🟢 **ST-1-11.** Blank lines before lists are inconsistent.
- 🟢 **ST-1-12** (L384). Stray ";".
- 🟢 **ST-1-13** (L208–210). Overloaded table cells.
- 🟢 **ST-1-14** (L592). The old-install decision sits in §13 and is duplicated in §14.
- 🟢 **ST-1-15.** "My call" markers are inconsistent with the §14 index.
- 🟢 **ST-1-16** (L471). "vault" is undefined.

## egm-style (SY): 0 Blocker, 9 Major, 17 Nit

- 🟡 **SY-1-1** (L51). "No user-visible loss" contradicts WAL with `synchronous=NORMAL`, which can lose the newest commit on power loss.
- 🟡 **SY-1-2** (L465). The §7 row claims labels block unapproved origins, which §6.4 contradicts.
- 🟡 **SY-1-3** (L473). The compromised-UI row omits composer submissions and `functionCall`s.
- 🟡 **SY-1-4** (L271–279, 590). Two approval descriptions conflict, and "frozen args" survives in §13.
- 🟡 **SY-1-5** (L83). Express numbers are uncalibrated:
  - the −63% applies to thinking=0 only (−23% with thinking on);
  - the benchmark used gemini-3.8-flash;
  - the 3× latency claim is unsourced.
- 🟡 **SY-1-6.** "The user" means both the app user and the project owner.
- 🟡 **SY-1-7.** First-person "my call" voice with no named author.
- 🟡 **SY-1-8** (L11, 38, 62, 617). "Solid", "good" and "easy" are unmeasurable; "core" is undefined.
- 🟡 **SY-1-9** (L98–99, 104, 108, 210–214, 226). Subjective comparisons in the tables.
- 🟢 **SY-1-10 to SY-1-26:**
  - "130–152" overstates the V8 range checked;
  - "<10 ms" is stated as fact;
  - "Tested in Phase 2" reads as done;
  - "published widely" is a vague trigger;
  - "major improvement" is subjective;
  - "pre-1.0 packages" vs the 1.0 protocol;
  - "fine for sideloaded";
  - "roughly ~9 min";
  - "standard-ish";
  - "fifth stack";
  - "Tauri's main advantage" is unnamed;
  - "builder" is undefined;
  - contractions;
  - trailing ";" and the Qwen size choice;
  - missing blank line at L491;
  - the Kotlin 2.4 note needs its LiteRT version;
  - "power users" is undefined.
