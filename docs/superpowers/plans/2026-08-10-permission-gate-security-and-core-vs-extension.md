# Permission Gate — Security Findings & the Core-vs-Extension Question

**Status:** OPEN / parked for later. PR #107 shipped the refactor plus immediate hardening (freeze + fail-closed). The deeper questions in §6–§8 — above all **"should this be an extension at all, or built into PiDroid core?"** — are unresolved and are the reason this doc exists.

**Provenance:** grew out of PR #107 (`claude/extension-encapsulation-cleanups`), which converted `permission-gate` from a runtime-wired helper into a real default extension, and a security review of that change. See also:
- `docs/superpowers/decisions/2026-08-10-default-extensions-no-special-host-treatment.md` — the encapsulation principle that motivated making the gate an extension (and which is in direct tension with the security question here — see §8).
- `docs/architecture/security.md` § "Tool-Call Approval Gate (`permission-gate`)" — the shipped, documented state.

---

## 0. TL;DR / where to resume

- The permission gate approves the **dangerous tools** `write`/`edit`/`javascript` before they run. As of PR #107 it is a **default extension** using pi's `tool_call` hook.
- **Key security fact:** for ordinary writes under `/` (normal project files) there is **no Rust approval** — `classify_dangerous` only gates `extensions/`/`settings`/`exports`, and `javascript` has no code-level Rust gate. So **this JS extension is the *sole* user-consent boundary for the common case.**
- The review found and PR #107 fixed: (1) a **TOCTOU** (a later `tool_call` handler could swap approved args) → fixed by freezing approved input; (2) a **fail-open** if the gate fails to load → fixed by `assertPermissionGateLoaded`.
- **The big open question (raised by Gary):** a security control that is "just a default extension" can fail to load, be bypassed by a compromised worker, is name-based, runs in JS, and depends on load ordering. Should it instead be built into **PiDroid core** (privileged/non-disableable, possibly Rust-backed)? This conflicts with the "default extensions get no special host treatment" principle. **Resolve this before doing more incremental JS hardening.**

---

## 1. Current state (what PR #107 shipped)

- `src/extensions-default/permission-gate.ts` — `permissionGateFactory({ gateConfirm })` registers `pi.on("tool_call")`; gates `GATED_TOOLS = {write, edit, javascript}`; returns `{ block: true, reason }` to veto. `sessionAllowed` is a **factory-closure Set** (per-AgentSession; resets on /clear·switch·fork). On approval it `Object.freeze`s `event.input` (TOCTOU fix). Exports `PERMISSION_GATE_NAME` and `assertPermissionGateLoaded(errors)`.
- `src/agent/worker.ts` — registers the gate **first** in the extension list with `capabilities: []`; builds `gateConfirm` (the `requestUI("gate_tool_call")` → ApprovalSheet round-trip); calls `assertPermissionGateLoaded(extErrors)` after `loadExtensionsAsync` (fail-closed).
- Deleted: `src/agent/gate-tool-def.ts` + `tests/gate-tool-def.test.ts` (the old approach that wrapped each tool's `execute`).
- Tests: `tests/permission-gate.test.ts` (driven via the captured `tool_call` handler; includes freeze + fail-closed cases), `tests/default-extensions-capabilities.test.ts` (`permission-gate: []` dogfood row). On-device `tests/android/extension-write-gate.spec.ts` + `extension-reload.spec.ts` unchanged and passing.

---

## 2. How the gate works (verified against the pinned runtime)

- **The hook.** `pi.on("tool_call", handler)` fires before *every* tool executes (built-in, `customTools`, or another extension's). Handler returns `{ block?: boolean; reason?: string } | void`.
- **Block truly prevents execution.** `pi-agent-core/dist/agent-loop.js` `prepareToolCall`: builds `validatedArgs`, calls `beforeToolCall(args: validatedArgs)`; if `block`, returns an `immediate` error result (`isError: true`) and never reaches the `prepared`/`execute` path. Equivalent to the old throw, cleaner.
- **Ordering = registration order; input is shared & mutable.** `pi-coding-agent/dist/core/extensions/runner.js` `emitToolCall` iterates extensions in registration order, passing **one shared mutable `event`**, and returns early only on the first `{block:true}`. `event.input === validatedArgs === prepared.args` (same object reused at `execute` time). Docs (`node_modules/@earendil-works/pi-coding-agent/docs/extensions.md`): *"event.input is mutable … Later tool_call handlers see mutations … No re-validation is performed after your mutation."*
- **Load order.** `src/agent/opfs-resource-loader.ts` `loadExtensionsAsync` registers **all built-ins first** (gate is index 0), **then user-installed OPFS bundles** (`/home/user/.pi/resources/extensions/*.js`). So user-extension `tool_call` handlers always run *after* the gate. `pi.on` requires **no capability** (the default `events:current-session` grant), so a capability-free-looking bundle can still register a `tool_call` handler.
- **The UX round-trip.** `gateConfirm` (worker) → `server.requestUI("gate_tool_call", …)` → Pi RPC → `src/ui/ExtensionUIHost.tsx` `case "gate_tool_call"` → **`ApprovalSheet`** (Allow once / Allow for session / Deny). The decision is enforced in the **worker** (the handler), not the UI.

---

## 3. The layered-approval reality (the crux of the security weight)

There are **two independent approval systems**, easily conflated:

1. **Rust path-based fs approval** (`src-tauri/src/fs_bridge.rs` `classify_dangerous` → `enforce_approval`, backed by the Rust `ApprovalStore`). Gates writes to **dangerous paths only**: `extensions/`, `settings`, `exports` (see `classify_dangerous`; test `fs_bridge.rs` asserts `classify_dangerous("work/src/foo.ts") == None`). The root `/` mount is `READ_WRITE_NO_APPROVAL` (`registry.rs`/`mount/capabilities.rs`, `requires_write_approval = false`). Worker-side `layer-policy.ts` only sets `requiresApproval` for `driver_kind === "js"` mounts. **⇒ No approval fires for a normal `/` write, from any tool.**
2. **JS tool-call gate** (`permission-gate`, this doc). Gates the **tools** `write`/`edit`/`javascript` regardless of target path.

**Consequence:** for an ordinary project-file write/edit under `/`, system (1) does nothing, so **system (2) — this JS extension — is the only thing that asks the user.** For `javascript`, the approved artifact is the *code string*; there is no Rust "approve this code" gate at all (its `fs`/`net` host calls are layer-2 gated, but pure compute / reads under `/` are not code-level re-approved).

**Threat-model note that caps severity.** A **malicious user-installed extension** already runs arbitrary JS in the worker realm; `SHADOWED_GLOBALS` is documented as "a GUARDRAIL, not a sandbox wall … a determined bundle can still reach the real `globalThis` via `Function('return this')()`" (`opfs-resource-loader.ts`). Such a bundle can call the proxied `invoke("fs_write_bytes", …)` directly and write any non-`extensions/`/`exports/` path with **zero** approval — it does not need any gate bug. So gate weaknesses are **consent-integrity / defense-in-depth** issues, not new privilege for that actor.

---

## 4. Security review findings (and what shipped)

**Finding 1 — TOCTOU / consent-integrity regression. Severity: Major (not Critical). FIXED (partial).**
- The old `gate-tool-def.ts` wrapped `execute`, so it saw the **final** args (post any `tool_call` mutation) — approved == executed. The new gate is the **first** `tool_call` handler and reads `event.input` before later handlers; pi re-uses that mutable object at `execute` with no re-validation. A later-registered handler (a user OPFS extension) could rewrite `path`/`file_path`/`command`/`code` after approval → the tool runs with args the user never saw.
- Registering **last** does **not** help: user extensions always register after all built-ins, so the gate can't be last overall.
- **Shipped fix:** on every allow path (fresh approve *and* the session-allowed short-circuit) the gate `Object.freeze`s `event.input`; a later mutation throws in strict mode, propagates out of `emitToolCall`, and blocks the tool (fail-safe). Verified the freeze does **not** break real execution (on-device write-gate + e2e javascript-tool pass).
- **Residual limits of the freeze** (see §5).

**Finding 2 — fail-open if the gate fails to load. FIXED.**
- A built-in load throw is swallowed into `loadExtensionsAsync`'s `errors`; with no other `tool_call` handler, gated tools would run ungated.
- **Shipped fix:** `assertPermissionGateLoaded(extErrors)` throws (refuses to build the session) if there's a `builtin://permission-gate` error. `PERMISSION_GATE_NAME` is shared between the registration and the check so they can't drift. The "gate removed from the list entirely" case (a code change, not a load error) is covered by the on-device `extension-write-gate` spec (its approval sheet would vanish).

**Confirmed good (no change needed):** fail-closed on approval error (`gateConfirm` catch → `"deny"` → block; a hung `requestUI` never resolves → tool never runs); `block` truly prevents execution; the **per-session scope** change is a net *improvement* (the old worker-lifetime `Set` leaked an "allow for session" grant across session switches).

**Hardening gaps noted, not fully closed:** gating is **name-based** (a differently-named file-mutating tool registered by a user extension with `register-tool` would not be gated — not a regression, but worth designing around); the gate is a **worker-side JS control** (a compromised worker bypasses it, same caveat as `LayerDispatcher`).

---

## 5. Residual limitations of the shipped JS fixes

- **Freeze is shallow** — fine for these tools (flat inputs: `path`/`file_path`/`command`/`code` are top-level strings), but would not protect nested fields if a future gated tool had them.
- **Freeze relies on strict-mode throw + `emitToolCall` propagation.** Verified against the pinned runtime, but it's coupled to upstream behavior (a future pi that swallows handler throws, or deep-clones `event.input`, would change the picture). Pi is pinned, so we'd catch this on upgrade — but it's an implicit dependency.
- **Freeze does nothing against the direct-`invoke` bypass** (a malicious bundle writing via `invoke("fs_write_bytes")` — but that actor is already omnipotent; out of scope for the gate).
- **None of the JS fixes address the `/`-writes-have-no-Rust-approval reality** (§3). The gate is still the sole consent boundary there, still in JS, still bypassable by a compromised worker.

---

## 6. Open questions (resolve on pickup)

- **Q1 — Extension vs. core (THE BIG ONE, see §8).** Should the permission gate be a default extension at all, or be built into PiDroid core with stronger guarantees (non-disableable, can't fail-open, not JS-bypassable, effect-based not name-based)?
- **Q2 — Rust-side approval backstop for `/` writes?** Extend `classify_dangerous` so ordinary project-file writes get a real Rust approval, making the JS gate a UX layer rather than the sole boundary. Covers `write`/`edit`, **not** `javascript` compute. Aligns with the "security enforcement lives in Rust" principle. Cost: UX (how often to prompt), and defining "dangerous" for `/`.
- **Q3 — Execute-time enforcement?** Restore the exact pre-refactor property ("approved == executed") with a thin `execute`-time re-check immune to `tool_call` ordering. Structurally stronger than the freeze, but re-introduces a wrapper and makes the "extension" UX-only — in tension with Q1/§8.
- **Q4 — ApprovalSheet vs `ctx.ui.select` (has a security dimension).** The dedicated `ApprovalSheet` is itself a security control: a recognizable, hard-to-spoof approval surface, and it renders the code **verbatim** (no markdown interpretation → no formatting/injection misrepresentation of the code being approved). Routing approvals through the generic `ctx.ui.select` primitive blurs the trust boundary (any extension uses it) and, if it ever renders markdown, risks the user approving code they didn't actually see. Enforcement is unaffected either way (worker-side). **Security argues for keeping the dedicated sheet.** (This also intersects the encapsulation follow-up: the injected `gateConfirm` is the "stop-gap" that keeps the dedicated sheet.)
- **Q5 — Name-based vs. effect-based gating?** Today the gate matches `event.toolName ∈ {write, edit, javascript}`. A capability-based or effect-based model (gate anything that can write/execute) would be more robust against new/renamed tools.

---

## 7. Candidate designs (with tradeoffs)

- **Option A — Keep as extension, JS hardening only (current state).** Cheapest; dogfoods the extension API; honors the no-special-treatment principle. But retains every §5 limitation and the §3 reality: a security control that can fail to load (mitigated), is JS-bypassable, name-based, and load-order-dependent.
- **Option B — Extension for UX + core/Rust enforcement (defense in depth).** Keep the extension as the *prompt* surface, but make the real *enforcement* a Rust/core check the JS can't bypass (e.g. Q2 for `/` writes; a code-exec gate for `javascript`). Strongest for `write`/`edit`; `javascript` compute still needs a story. Aligns with "enforcement in Rust."
- **Option C — Move the gate into PiDroid core (privileged / non-disableable).** The gate lives in worker-core (or Rust), not `src/extensions-default/`. Guarantees it's always present (no fail-open), can't be reordered/shadowed by user extensions (no TOCTOU-by-registration), and can be effect-based. Cost: it stops being "just an extension" — an explicit, deliberate exception to the no-special-treatment principle (see §8), and loses the dogfooding.
- **Option D — Hybrid.** Core-owned enforcement + capability-gated extension points for *additional* user policy. Most flexible, most work.

---

## 8. The principle tension (why Q1 is hard)

Two principles we hold pull in opposite directions **for this specific component**:

1. **"Default extensions get no special host treatment beyond being bundled"** (`docs/superpowers/decisions/2026-08-10-default-extensions-no-special-host-treatment.md`). Argues the gate *should* be an ordinary extension using only public APIs — which is exactly what PR #107 did.
2. **"Security enforcement lives in Rust, not JS"** (AGENTS.md architecture orientation; `docs/architecture/security.md`). Argues a security-critical consent boundary should **not** be an ordinary, JS, load-order-dependent, potentially-fail-open, name-based extension.

The permission gate is the one component where these collide. Resolving Q1 = deciding **which principle wins here**, and it's a deliberate architectural call, not a mechanical cleanup. A reasonable framing to evaluate on pickup: *is user-consent-for-dangerous-tools a "platform feature an extension provides," or a "core security guarantee the platform owes the user regardless of what extensions do?"* If the latter, Option B/C (core-owned enforcement) is indicated, and the gate's extension form becomes at most a UX/policy layer on top of a core guarantee.

---

## 9. Key code & doc references

- Gate: `src/extensions-default/permission-gate.ts` (`permissionGateFactory`, `GATED_TOOLS`, `allow`/freeze, `assertPermissionGateLoaded`, `PERMISSION_GATE_NAME`).
- Wiring: `src/agent/worker.ts` (extension list, `gateConfirm`, `assertPermissionGateLoaded` call, `toolDefs`).
- UI: `src/ui/ExtensionUIHost.tsx` (`gate_tool_call` case), `src/ui/ApprovalSheet.tsx` (verbatim/scrollable target), `src/ui/SelectSheet.tsx` (the generic primitive, for the Q4 comparison).
- Rust fs approval: `src-tauri/src/fs_bridge.rs` (`classify_dangerous`, `enforce_approval`), `src-tauri/src/mount/capabilities.rs` / `registry.rs` (`READ_WRITE_NO_APPROVAL`), `src/agent/layer-policy.ts` (`requiresApproval` only for `driver_kind === "js"`).
- Extension loading / threat model: `src/agent/opfs-resource-loader.ts` (built-ins-then-user order, `errors` swallowing, `SHADOWED_GLOBALS` note).
- Pinned runtime specifics: `node_modules/@earendil-works/pi-coding-agent/dist/core/extensions/runner.js` (`emitToolCall`), `.../agent-session.js` (`beforeToolCall`), `@earendil-works/pi-agent-core/dist/agent-loop.js` (`prepareToolCall`/`block` path), `docs/extensions.md` (`tool_call` mutability).
- Docs: `docs/architecture/security.md` § "Tool-Call Approval Gate"; the encapsulation decision doc (above).

---

## 10. Verification state / what a future change must re-check

- Unit: `tests/permission-gate.test.ts` (handler behavior, freeze on both allow paths, `assertPermissionGateLoaded`), `tests/default-extensions-capabilities.test.ts`.
- On-device (mandatory for worker-side changes — see AGENTS.md): `tests/android/extension-write-gate.spec.ts` (proves the gate fires + the approved write executes; **freeze must not break execution** — re-verify for any gate change), `tests/android/extension-reload.spec.ts`.
- e2e: `tests/e2e/extension-write-gate.spec.ts`, `tests/e2e/javascript-tool.spec.ts` (javascript is the tool most likely to interact with its own params under a freeze). Note: `javascript-tool` SC1 is a known **parallel-run flake** — verify in isolation before treating a failure as real.
- Any move toward Option B/C must add: a test that a bypass attempt (direct `invoke` / a mutating user-extension `tool_call` handler) cannot write an unapproved `/` path, and, for a Rust backstop, `fs_bridge.rs` `classify_dangerous` tests for `/`.
