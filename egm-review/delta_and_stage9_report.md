# Delta review of the post-Stage-8 spec changes, and Stage 9 (Implementation Readiness) on the Phase 0 plan

**Date:** 2026-11-24

**Reviewers** (fresh Goldfish subagents, all completed):

| Scope | Reviewers |
|---|---|
| Spec sections changed after Stage 8 | `egm-design`, `egm-zoom-out` |
| Phase 0 plan (Stage 9) | `egm-implementation-readiness`, `egm-codebase-details`, `egm-style` |

## Spec (delta)

**Blocker (both reviewers agree): conversations can't render without the JS runtime.**

- Reading the transcript needs Durable's JS API, unless Rust parses Durable's internal schema.
- Recompiling the model's Express needs the JS `@a2ui/agent` compiler.
- Express update scopes make a surface a fold over every block in the conversation, not a function of a single message.
- The a2ui extension special-cases how the host parses Express.

**Majors:**

- The design never says what happens to inline surface state after the user interacts with it.
- Template versioning is two half-mechanisms, and nothing links a tool call to the extension version that ran it.
- Upstream tools (read, write, edit, codemode) have nowhere to declare a template.
- Attachments need an image processor (Photon runs on WebAssembly), contradicting "no image processor in v1".
- "Model policy" is undefined.
- Pinning to Home is routed through the runtime for no reason.
- **Gateway:**
  - the queue does nothing for cloud models;
  - usage parsing per provider contradicts OD-25;
  - budgets can be bypassed through raw `fetch`.
- **OAuth:**
  - it enters v1 through mcp-http's MCP OAuth;
  - wording in §7.3 still describes provider OAuth in the present tense.
- The `"pi"` key collides with real Pi packages, which contain pi-coding-agent extensions.
- MCP tool calls have no meaningful per-tool approval.

**Nits:**

- `package.json` fields that the loader doesn't use.
- Voice input in the composer is unscoped.
- §2 and §7.10 duplicate each other on repository changes.
- Owner decisions are listed under "proposals".
- Speculative items appear in the follow-up list.
- The appendix order is wrong.
- `details` has no size cap or throttle.
- "Tool templates" clashes with A2UI's `_template`.
- Appendix C is missing some catalog rows.

## Plan (Stage 9). Verdict: not ready

**Blockers:**

1. **Env conformance.** `ExecutionEnv` has about 25 methods (streaming readers, `watch`, rename, temp files). Five host functions can't pass the conformance suite, and `exec` should return a failure, not throw.
2. **Storage conformance** needs a fresh `SqliteStorage.open(db)` for each case, and `close()` behavior. A single fixed facade can't provide either.
3. **Mock server.** `wiremock` can't do mid-stream pauses or control chunk boundaries, so Review Focus items 3 and 5 aren't actually tested. A custom chunked test server is needed.
4. **Anthropic setup.** pi-ai's `anthropicProvider()` takes no `apiKey` or `baseUrl`. The key comes from a `CredentialStore` or the auth context's environment, and the base URL from `model.baseUrl`.
5. **Commits.** `git commit -am` drops new files.
6. **Node shims.** The rule is inverted: functions called while the module loads must be harmless no-ops.

**Majors:**

- **Crates:**
  - rquickjs needs the `parallel` and `futures` features, and its async constructors are async;
  - rusqlite needs the `hooks` feature for the authorizer, and WAL must be set before the authorizer is installed;
  - `llrt_modules` 0.8.1-beta requires rquickjs ^0.11, so it is incompatible with 0.14.
- **Dependencies:**
  - versions and features are missing;
  - `@earendil-works/chord` is missing;
  - `@vitest/expect` exports no `expect`, but the conformance suites accept a plain six-method assertions object instead.
- **Protocols:**
  - encodings across the JSON boundary are unspecified (bytes, bigint, blobs);
  - the facade is missing `runCounted`;
  - the `fetch` and `sql` host protocols are undefined.
- **Runtime:**
  - nothing says who drives the JS event loop between calls;
  - the watchdog's semantics and the limit values are undefined;
  - there is no bundle-loading path and no build order;
  - there is no `tsc --noEmit` step.
- **Kill/resume** expects exactly one assistant entry, but Durable keeps aborted entries and applies a retry backoff.
- **Android:**
  - the crate needs `crate-type cdylib`;
  - the emulator needs an x86_64 build;
  - toolchain versions are missing.
- **Spec coverage:**
  - the `Intl` gate is narrower than in the spec (no A2UI SDK);
  - bytecode precompilation is missing;
  - "a cloud turn" is only ever run against mocks;
  - device runs of the conformance suites are missing.
- **Files and policy:**
  - the file lists are incomplete;
  - the egress rules deferred to Phase 1 aren't listed;
  - header matching must be case-insensitive;
  - credential stripping on redirects is missing;
  - the CPU budget's scope is unspecified;
  - the bundle regex is too narrow.

**Nits:**

- The OD list is incomplete.
- `pi-codemode` is pinned but unused.
- Struct placeholders, error-message contracts and the p95 figure over 10 samples.
- `Ctx<'js>`.
- The VFS has a time-of-check/time-of-use window.

The full reviewer reports were delivered in-session. This file is the consolidated record.

---

## Resolution (2026-11-25)

- **Spec delta findings:** applied. Owner decisions OD-32 (narrowed spike) and OD-33 (`render_ui` tool) were recorded.
- **Stage 9 findings:** the plan was rewritten against the verified Pi and crate APIs.
- **Stage 9 re-audit** (one allowed per stage), with fresh `implementation-readiness` and `codebase-details` reviewers:
  - No design problems were found.
  - Codebase details found 3 Blockers: rustls defaults pulling in aws-lc, missing hyper features and `hyper-util`, and a restart probe that would always read 0.
  - Both reviewers found Majors on precise build details: entry ordering, test-hook features, unpinned crates, Android TLS verifier setup, a2ui tree-shaking, missing context arguments, actor concurrency, watchdog reset points, call argument shape, runtime swap, Android conformance source, assertion semantics, and the lockfile step.
  - All were applied in one pass.
  - The cap for re-audits is reached, and any remaining nits are accepted.

Review concluded. The plan is ready for execution.
