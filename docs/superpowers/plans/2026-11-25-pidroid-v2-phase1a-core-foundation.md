# PiDroid v2 Phase 1a (Core Foundation) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Harden the Phase 0 JS host and build the headless, Linux-testable Rust/JS core that the rest of Phase 1 stands on. That means:

- the `AgentRuntime` trait and better watchdogs;
- the full `ExecutionEnv` over the VFS;
- the capability broker with approvals and audit;
- secret bindings and SSRF-filtered egress;
- the model gateway budget;
- export and restore;
- the SQL and placeholder adversarial tests.

**Architecture:**

- `core/pidroid-core` keeps Phase 0's actor runtime, shims, egress and SQLite facade. It adds these Rust-only modules:
  - `datadir` (layout and lock);
  - `policy` (`policy.db`, audit, notices);
  - `broker` (capabilities, grants, approvals);
  - `vfs`;
  - `secrets`;
  - `gateway`;
  - `diag`;
  - `export`.

  `Agent` stays the façade that owns them.
- The runtime reaches them only through JSON host functions. The approval channel and every grant or secret change are Rust APIs that no host function exposes.
- `runtime-js` gains `VfsExecutionEnv`, the approvals gate, `request_grant` and the `fs-tools` extension.
- `pidroid-cli` becomes the stand-in for the trusted UI (plan 1c).

**Tech Stack:**

- Rust (Phase 0's toolchain or newer; `std::fs::File::try_lock` needs 1.89+). rquickjs 0.14.0 (QuickJS-ng), rusqlite, reqwest/rustls (ring).
- New crates are listed under Global Constraints.
- Node only to build `runtime-js/dist` (esbuild). Pi Durable 1.6.0.

**Spec:** [`docs/superpowers/specs/2026-11-24-pidroid-v2-architecture-design.md`](../specs/2026-11-24-pidroid-v2-architecture-design.md). Read §5, §6.3–6.4, §7.1–7.5, §7.11, §9, §10, §11 Phase 1, §13 and §14.

**Owner decisions:** [`docs/superpowers/decisions/2026-11-24-pidroid-v2-owner-decisions.md`](../decisions/2026-11-24-pidroid-v2-owner-decisions.md): OD-13, OD-14, OD-17, OD-18, OD-19, OD-21, OD-25, OD-30, OD-32. Owner answers given on this plan's review are recorded under [Rulings](#rulings-and-spec-interpretations).

**Phase 0 inputs:**

- [plan](2026-11-24-pidroid-v2-phase0-js-host-spike.md);
- [spike report](../spikes/2026-11-24-spike-0.1-js-host.md), including its "Deviations and rulings" and "Accepted residual risks / carried to Phase 1" sections.

Crates live at `core/<crate>`, not at `core/crates/<crate>` as the Phase 0 plan's file table says.

## Global Constraints

Every task's requirements include this section. "(proposal)" marks a value this plan chose where the spec, the ODs and the Phase 0 report are silent.

### Carried from Phase 0 (still binding)

- **Exact pins, no `^` or `~`.** JS:
  - `@earendil-works/pi-durable` 1.6.0
  - `@earendil-works/pi-ai` 1.6.0
  - `@earendil-works/chord` 1.6.0
  - `@a2ui/agent` 0.2.1
  - dev: `esbuild` 0.28.2, `typescript` 6.0.3

  Rust: every crate in Phase 0's table at its Phase 0 version, except `serde`, which this plan pins (below). Commit `package-lock.json` and `Cargo.lock`.
- **No JS test framework.** Durable's conformance cases take a plain assertions object. `runtime-js/src/conformance.ts` already has one.
- **Boundary encoding** (Revision 1, ruling O5; replaces Phase 0's `$b64`). Each host call, and each `AgentRuntime::call`, takes and returns one message: a JSON string plus an ordered list of raw byte buffers (`Message { json, bufs }`). In the JSON, bytes appear as `{"$buf": <index>}`, `bigint` as `{"$bigint"}`, and `undefined` is dropped. No base64 crosses the boundary.
- **Host errors.** A failed host call rejects with `Error("<Code>: <detail>")`, and tests match on `<Code>`. Phase 0's codes are `OriginNotAllowed`, `PlaceholderMisuse`, `Network`, `SqlDenied`, `SqlError`, `BadHandle` and `Aborted`. This plan adds:
  - `CapabilityRequired`
  - `CapabilityDenied`
  - `LimitExceeded`
  - `SsrfBlocked`
  - `BudgetExceeded`
- **The placeholder rule.** It is unchanged (Phase 0 plan, "Secrets"). Rust substitutes `<prefix><value>` only when all of these hold:
  - the header name matches the binding's header (case-insensitive);
  - the header value equals `<prefix>pidroid-secret:<name>`;
  - the request origin is in the binding's origins.

  `pidroid-secret:` anywhere else refuses the whole request before any byte is sent.
- **SQLite lockdown** (Phase 0):
  - WAL and `synchronous=NORMAL`;
  - `SQLITE_LIMIT_ATTACHED` set to 0;
  - an authorizer that denies `Attach`, `Detach` and `load_extension`, and every pragma except `user_version`, `table_info`, `index_list`, `index_info` and `foreign_key_list`;
  - SQL text capped at 1 MiB and values at 16 MiB.

  Spike 0.1 needed no pragma additions. Raise the allowlist only from pragmas a conformance run actually issues. Task 18 adds build-time and connection hardening (see SQL hardening).
- **Ruling 8 stays.** Origin rewrites need `test-hooks`, and their target must be loopback.
- **Feature unification.** `pidroid-cli`'s dev-dependency enables `pidroid-core/test-hooks`. So the build without test hooks must be `cargo test -p pidroid-core`, never `cargo test --workspace`.
- **The `retryBaseDelayMs` boot option** and `AgentConfig::retry_base_delay_ms` stay.

### New dependencies (proposal; versions current on crates.io and npm on 2026-11-25)

Add them exactly, the same way as Phase 0's pins.

| Dependency | Version | Settings and use |
|---|---|---|
| `libc` | 0.2.191 (already in `Cargo.lock`) | `clock_gettime(CLOCK_THREAD_CPUTIME_ID)` (Task 3), `tzset` + `localtime_r` (Task 8) |
| `async-trait` | Phase 0 workspace pin | now a direct dep of `pidroid-core` (Task 2) |
| `serde` | 1.0.229 | features `["derive"]`; replaces Phase 0's unpinned `"1"`; direct dep of `pidroid-core` (Task 2) |
| `rusqlite` | Phase 0 pin | add feature `"backup"` (Task 17) |
| `aes-gcm` | 0.11.1 | `default-features = false`, features `["aes", "alloc"]`; nonces from the pinned `getrandom` (Task 12a) |
| `age` | 0.12.1 | default features; passphrase (scrypt) recipient only (Task 17; spec §14 "encryption library", "e.g. `age`") |
| `tar` | 0.4.46 | archive inside the age stream (Task 17) |
| `ignore` | 0.4.35 | `listFiles` gitignore semantics (Task 10) |
| `typify` | 0.10.1 | default features (`import_types!` macro); Rust half of spec §14 "JSON-Schema code generators" (Task 7) |
| `proptest` | 1.12.0 | dev only; the property tests of spec §10 |
| `notify` | 9.0.0 (latest stable, 2026-11-21; MSRV 1.91) | `default-features = false`; inotify watching of the app-private mounts (Revision 1, R6) |
| `@earendil-works/pi-schema` | 1.6.0 | direct runtime-js dep for `defineSignal` schemas (already transitive) |
| `json-schema-to-typescript` | 16.0.0 | runtime-js dev dep; TS half of the code generators (Task 7) |

If a pinned crate fails to build for `aarch64-linux-android` (the `scripts/test.sh` NDK step), record it in the task's commit message and pick the nearest version that builds. Do not drop the feature.

### Runtime limits (spec §7.2, §14 "CPU budget and heap cap values")

| Limit | Value | Source |
|---|---|---|
| Agent heap cap | 256 MiB | Phase 0 |
| CPU slice | 2 s of **thread CPU time** (`CLOCK_THREAD_CPUTIME_ID`) per slice; slices start where Phase 0 starts them | Phase 0 value; clock change from the Phase 0 report |
| Trusted bundle-load slice | 20 s of thread CPU time, only for `load_module` with `Trust::Bundled` (the embedded `agent.mjs`) | (proposal): about 10× the 1.8 s unoptimised parse |
| `settings.restartLimit` | 10 (set and tested in Task 16 only) | spec §7.1 "e.g. 10"; spike: a runtime discard counts like a process death |

- A trip of either limit is `CpuBudgetExceeded`, and the runtime is discarded and rebooted as in Phase 0. After a trip no JS runs and no host function is called, and a trip inside an awaited continuation still ends its command (Task 3 fixes, kept).
- **There is no cumulative CPU budget** (Revision 1, ruling O2). The per-slice watchdog is the only CPU limit, and the CPU of SQLite, VFS and egress work on the blocking pool is not charged to the runtime. Async runaway (many short slices) is not bounded by Rust; it stays an accepted residual.

### Caps (proposal)

| Table | Cap |
|---|---|
| VFS handles (binary readers and watches, shared) | 256 |
| Entries across all watches | 20,000 |
| Pending approvals | 100 |

Opening one more fails with `LimitExceeded`. VFS calls report it as `FileError` code `invalid` with the message `LimitExceeded: …`. Timers, fetch requests and SQLite handles have no Rust caps (Task 4 dropped, ruling O2).

- Directory readers have no Rust table: they are built in JS on `vfs_list` (ruling S2).

**Per-call byte caps** (Revision 1, ruling O5). Each byte buffer crosses once and is copied once, into memory QuickJS allocates and counts against the heap cap. 32 MiB keeps one buffer plus its decoded UTF-16 text (at most 64 MiB) well under the 256 MiB heap.

| What | Cap | Over the cap |
|---|---|---|
| Bytes attached to one message, either direction (`MAX_CALL_BYTES`) | 32 MiB in total | the host call rejects `LimitExceeded: …` without running the host function |
| One `writeFile`/`appendFile` (one `vfs_write`, one authorization) | 32 MiB | `FileError` `invalid`, `LimitExceeded: …` |
| One `vfs_reader_read` | 32 MiB | clamped (a short read; the JS reader reads on, ruling V4) |
| Whole-file `readBinaryFile`/`readTextFile` | 32 MiB | `FileError` `invalid` (use a binary reader) |
| One fetch request body | 32 MiB | `fetch` rejects `LimitExceeded: …` |
| One SQLite string or blob value | 16 MiB (Phase 0, unchanged) | `SqlError: …` |
- At the pending-approval cap, `gate` returns `Required` and adds a notice instead of creating an approval.
- `agent_says` is cut to 500 characters.

### Data directory layout (proposal)

```text
<data>/LOCK                     exclusive lock held by Agent and by every offline CLI command
<data>/db/harness.db            Durable (spec name; Phase 0 called it agent.db)
<data>/db/telemetry.db          pi-telemetry spans (Task 16)
<data>/db/ext/                  created empty; ext/<namespace>.db is written by pidroid:db (plan 1d) and exported by Task 17
<data>/policy/policy.db         Rust only; no facade can name it
<data>/vfs/{files,inbox,workspace,extensions}/
<data>/keys/secret.key          Linux FileKeyCipher only (Task 12a); Android Keystore is plan 1b
<data>/keys/secrets.sealed     every secret, one sealed file (Revision 1, R3); never exported
```

### Capabilities (spec §7.3, table copied verbatim)

| Capability | Default |
|---|---|
| `fs:/workspace:{read,write}` | allow |
| `fs:/files:read` / `fs:/files:write` | allow / ask |
| `fs:/inbox:read` | allow |
| `net:<origin>` | ask on first use per origin, then the user chooses the scope |
| `secret:<name>:inject` | allow, toward that secret's own origins only |
| `db:<namespace>` | allow, own namespace (advisory) |
| `surface:write` | allow |
| `device:share`, `device:intents.open` | ask |
| `device:notify.post` | allow |
| `model:<provider>` | allow for the configured provider |
| `mcp:<server>/<tool>` | ask, unless the server annotates the tool read-only |

These are proposals:

- **Anything not in the table is denied.** That includes `fs:/inbox:write`, all of `fs:/extensions:*` and `model:` for a provider that is not configured.
- **Core-only names are never grantable.** They use the reserved prefix `core:` (`core:extensions`, `core:pins`, `core:grants`, `core:secrets`). The capability parser returns `CoreOnly` for them.
- **Grant scopes** are `once`, `1 h` (spec §3 "e.g. 1 h") and `always`. Since R7 (ruling O9), `once` is a **lease on one tool call**. It covers every matching host call that tool call makes, and ends when the call ends or 10 minutes after the gate lets it run, whichever comes first. Only an approval mints one.
- **Grant targets** (Revision 1, ruling O3). An **allow** grant targets the whole capability (`Any`), a folder (`FsPrefix`, which covers the whole subtree) or one use (`Exact`: the unit an approval card mints, such as one file write). A **deny** or **ask** grant is always capability-wide (`Any`). There are no deny or ask grants below an allowed folder.
- **Precedence** (one line): a live capability-wide deny wins; otherwise any live allow grant covering the request allows (a lasting one is used before a `once` one); otherwise a capability-wide ask asks; otherwise the default decides. A default of Deny is final.
- **A "deny" answer:**
  - with scope `once`, it mints no grant; the gate answers Deny for that task and request from then on, and never asks again for them;
  - with scope `1 h` or `always`, it mints a capability-wide deny grant: for `net:<origin>` that is "never contact this origin"; for `fs:` it is the whole mount and operation.
- **Refusals reach the Inbox.** Every `CapabilityRequired` or `CapabilityDenied` refusal from `Broker::authorize` (host calls, background work, hooks) adds a `CapabilityRequired` notice, one per capability per local day (spec §7.3 step 7).

### Egress SSRF filter (spec §7.3, "Network egress")

The filter checks the **resolved IP at connect time** on every hop. It has two parts, because reqwest never calls a resolver for an IP-literal URL:

- **IP literals** are checked in `send`, on the connect URL of every hop (rewrite targets included), before the request is built. reqwest parses a literal host into a socket address before any resolution (`hyper-util` 0.1.21 `connect/http.rs`), so a resolver never sees it.
- **Hostnames** go through `SsrfResolver` (a `reqwest::dns::Resolve`). Its `resolve` gets only a `Name`, not the origin, so it cannot apply per-origin grants. It drops every blocked address, **except loopback addresses for the name `localhost`**. Origin grants are checked before connecting, so `http://localhost:<port>` is reachable only when that origin is granted.
- **Test-only DNS overrides** live inside `SsrfResolver`. Never use `ClientBuilder::resolve`, which bypasses a custom resolver.

These addresses are blocked (the spec names private, loopback and link-local; the rest is a proposal):

- IPv4:
  - `0.0.0.0/8`, `10/8`, `100.64/10`, `127/8`, `169.254/16`, `172.16/12`;
  - `192.0.0/24`, `192.0.2/24`, `192.168/16`, `198.18/15`, `198.51.100/24`, `203.0.113/24`;
  - `224/4`, `240/4`.
- IPv6:
  - `::/128`, `::1`, `100::/64`, `2001::/23` (includes Teredo `2001::/32`), `2001:db8::/32`;
  - `64:ff9b:1::/48`, `fc00::/7`, `fe80::/10`, `fec0::/10`, `ff00::/8`;
  - for `::ffff:0:0/96` (mapped), `::/96` (IPv4-compatible), `64:ff9b::/96` (NAT64) and `2002::/16` (6to4), the embedded IPv4 address is checked against the IPv4 list.

**Explicit grant** (proposal): a private address is reachable only through an **IP-literal** origin equal to it when that origin is authorized, or through a granted `localhost` origin (loopback only). Any other hostname never reaches a private address. That stops DNS rebinding.

Test-only origin rewrites (loopback literals, Ruling 8) count as authorized for their target.

**Error mapping.** reqwest wraps resolver failures in a generic connect error. The resolver returns a typed `SsrfBlockedError`, and egress finds it by walking `std::error::Error::source()`, then reports `SsrfBlocked: <host> -> <ip>` and audits `SsrfBlocked`. Literal blocks in `send` report the same code.

**Timeouts** (ruling R-d):

- A response-header timeout of 60 s (proposal) gives `Network: response headers timed out`.
- An abort before the headers arrive cancels the request.

### Secrets and providers (spec §7.3, OD-25, OD-30)

- **Storage** (Revision 1, ruling O7): every secret lives in one file, `<data>/keys/secrets.sealed`, not in `policy.db`:
  - the file is JSON `{"format":1,"secrets":{"<name>":"<entry>"}}`; each entry is the standard base64 of `SecretCipher::seal(JSON {binding, value}, aad = name)`, so the secret name stays in the AAD and the binding (origins, header) is authenticated with the value;
  - each change rewrites the whole file atomically: write `secrets.sealed.tmp` (mode 0600), fsync it, rename it over `secrets.sealed`, then fsync `keys/`;
  - on Linux and in tests the cipher is `FileKeyCipher`: AES-256-GCM with a 12-byte random nonce prefix, and a key file at mode 0600 (proposal);
  - on Android, the Keystore cipher is plan 1b.
- **Presets** (OD-25). These are pi-ai `KnownApi` names, checked in `pi-ai/dist/types.d.ts`:

  | Preset | Header | Prefix |
  |---|---|---|
  | `anthropic-messages` | `x-api-key` | `""` |
  | `openai-completions` | `authorization` | `"Bearer "` |
  | `google-generative-ai` | `x-goog-api-key` | `""` |

- **The v1 provider** is `anthropic`:
  - origin `https://api.anthropic.com`;
  - model `claude-haiku-5-5` (from Phase 0);
  - env name `ANTHROPIC_API_KEY`;
  - placeholder `pidroid-secret:anthropic`.

### Model gateway (spec §7.5, §14 "default request and byte cap values")

- **Daily caps** (proposal):
  - 1,000 requests and 1 GiB per **local calendar day**: the day starts at the device's local midnight (owner answer 2);
  - the day is the date of `now_ms + 1000 × Clock::local_offset_secs(now_ms)`, so a timezone or DST change takes effect at the next check;
  - bytes are request plus response bytes;
  - they apply to every origin of any binding marked as a model provider, whatever JS path sends the request.
- **At 80%:** one notice per metric per local day.
- **At the cap:** requests are refused with `BudgetExceeded`, with one notice and one `Budget{level:"cap"}` audit row per local day. Durable retries a refused request, so repeated refusals that day add neither. The cap is checked when a request starts, so a response already streaming finishes.
- **The user** can raise or lift each cap; `None` means unlimited.
- **Response bytes** count as JS reads them. A body JS abandons unread is not counted (accepted).
- **No per-provider usage parsing in Rust** (§7.5). Spend comes from Durable's `harness.usage()`.

### SQL hardening (spec §7.4, §14; applied in Task 18)

- **Build time:** `core/.cargo/config.toml` sets `[env] LIBSQLITE3_FLAGS = "-USQLITE_ENABLE_LOAD_EXTENSION -DSQLITE_OMIT_LOAD_EXTENSION"`. The bundled build enables load-extension by default (`libsqlite3-sys` 0.40.0 `build.rs:179`) and reads this variable (`build.rs:340`). The bundled SQLite then has no `load_extension` (spec: "also disabled at build time").
- **Every facade connection,** before the authorizer:
  - `SQLITE_DBCONFIG_DEFENSIVE` on;
  - `PRAGMA trusted_schema=OFF`.
- **Progress handler** (proposal): every 1,000 VM steps it checks the statement's wall time. Over 5 s, the statement fails with `SqlError: interrupted`.
- **Size quotas** (proposal): `PRAGMA max_page_count` is set before the authorizer, from the file's page size:
  - `harness.db`: 2 GiB;
  - every other facade database: 256 MiB.
- The facade refuses the reserved name `policy.db` with `BadHandle` (Task 6).

### Observability and recovery (spec §7.4, §7.11, §13)

- **Durable `onReport`** goes to the `policy.db` table `reports`, a ring of the newest 10,000 rows (proposal).
- **Telemetry spans** go to `telemetry.db` through chord's `createSqliteTelemetry` over the facade, with `retentionMs` of 7 days (upstream default).
- **`storage_failed` recovery.** The Rust core reopens storage after backoffs of 1 s, 4 s and 16 s (proposal; spec: up to 3 attempts). After that the Agent is `Terminal`, and a notice offers export.
- **When the attempt count resets:** only after the first successful storage commit after a reboot. A boot that makes no commit does not reset it, so persistent failure always reaches `Terminal`. `Terminal` lasts for the life of the `Agent` value. A new `Agent::start` begins at `Running` with zero attempts, and the `StorageTerminal` notice stays until it is dismissed.

### Export format (spec §7.4)

- **Encryption:** an `age` passphrase (scrypt) recipient over a `tar` archive.
- **Contents:**
  - `manifest.json`: `{"format":1,"createdMs":…,"pidroidCore":"<crate version>"}`;
  - a snapshot of every `db/**.db`, made with the SQLite backup API;
  - a snapshot of `policy/policy.db` (it holds no secrets since Revision 1);
  - `vfs/files/**`;
  - `vfs/extensions/**`.
- **Left out:** `vfs/workspace`, `vfs/inbox` and `keys/`, which holds the key file and `secrets.sealed`, so no secret is exported. Restore empties the workspace and inbox and keeps the target's own `keys/` (proposal).
- **Building the archive:** `tar::Builder::follow_symlinks(false)`.
- **The restore threat model** is defined in Task 17. An archive is untrusted input, even one the user picks.

### VFS (spec §7.4)

- **Mounts:** `/files`, `/inbox`, `/workspace` and `/extensions`. `/shared` (SAF) arrives with plan 1b's platform adapter.
- **Canonicalization** is ported from `git show main:src-tauri/src/fs_bridge.rs` (`validated_path_impl`, lines 81–131).
- **Path rules** (proposal):
  - absolute and `/`-separated;
  - NUL is refused;
  - `..` is resolved lexically, and climbing above `/` is `invalid`;
  - a segment may be at most 255 bytes, and a path at most 4,096 bytes;
  - names are byte-exact, with no Unicode normalization;
  - any symlink met on disk is `permission_denied`. The VFS never creates one, by design.
- **Durable `ExecutionEnv` fields:**
  - `id` is `"pidroid-vfs"`;
  - the default `cwd` is `/workspace`;
  - temporary files go under `/workspace/.tmp/`;
  - `exec` returns `ExecutionError` code `shell_unavailable` (spec: "`exec` is unsupported in v1");
  - `listFiles` is implemented (ruling R-a);
  - `watch` (Revision 1, ruling O6) uses OS events (`notify`, inotify on Linux and Android) and reports `mode: "native"`. On each event batch it re-scans only the directories the events name and diffs against the snapshot. It polls every 200 ms with `mode: "polling"` only where native watching is unavailable or a watch limit is hit.

## Review Focus

These five inputs or conditions are implied by the spec but untested by any task. Each now has a test in the task that owns the code.

1. **An approval is answered while no runtime is running** (CLI offline, or the process killed right after the answer). After the next boot it is delivered exactly once, and the tool runs once. *Test in Task 13a: `answer_while_stopped_delivered_on_boot`.*
2. **Two tool calls in the same round ask for the same concrete capability** (Durable's `toolExecution: "parallel"`). Each `once` lease serves only the tool call it was approved for. The other call gets `CapabilityRequired` or its own card, never a silent share. *Tests in R7: `lease_serves_only_its_tool_call`, `parallel_calls_do_not_share_a_lease`.*
3. **Awkward paths:** `..`, `//`, trailing `/`, NUL, NFD versus NFC names, 256-byte segments, and a pre-existing symlink that points out of its mount. They are refused or handled byte-exact, and nothing escapes a mount. *Tests in Task 9: `awkward_paths` and `prop_resolve_stays_in_mount`.*
4. **A restore that cannot work:** a wrong passphrase, a truncated archive, or `format: 2`. It is refused, and every existing file stays byte-identical. *Test in Task 17: `bad_restores_change_nothing`.*
5. **A model stream still running when the daily byte cap is crossed.** The stream completes, the next request fails with `BudgetExceeded`, and exactly one cap notice exists. *Test in Task 15: `cap_crossed_mid_stream`.*

---

## File structure

**Repository root:** `scripts/test.sh` (Task 1). There is no `.github/` directory, so this plan adds no CI workflow.

**`core/`:**

| Path | Contents |
|---|---|
| `Cargo.toml` | workspace deps from Global Constraints |
| `.cargo/config.toml` | `LIBSQLITE3_FLAGS` (Task 18) |
| `schema/capabilities.schema.json` | the one capability schema (Task 7) |
| `schema/examples/{valid,invalid}/*.json` | capability requests (Task 7) |
| `pidroid-core/src/runtime/mod.rs` | `AgentRuntime`, `RuntimeFactory`, `Trust`, `HostTable`, `RuntimeLimits`, `Message` (R5) |
| `pidroid-core/src/runtime/cpu.rs` | `ThreadCpuClock` (Task 3; `CpuAccount` removed in R1) |
| `pidroid-core/src/datadir.rs` | `DataDir` (Task 2) |
| `pidroid-core/src/policy/{mod.rs,audit.rs,migrations.rs}` | `PolicyStore`, audit, notices (Task 6) |
| `pidroid-core/src/broker/{mod.rs,capability.rs,wire.rs,grants.rs,approvals.rs,clock.rs}` | Tasks 7, 8 |
| `pidroid-core/src/vfs/{mod.rs,path.rs,ops.rs,readers.rs,list.rs,watch.rs}` | Tasks 9, 10, 11 |
| `pidroid-core/src/egress/ssrf.rs` | Task 5 |
| `pidroid-core/src/secrets/{mod.rs,cipher.rs,presets.rs}` | Task 12a; `secrets/file.rs` (sealed file, R3) |
| `pidroid-core/src/gateway.rs` | `ModelBudget` (Task 15) |
| `pidroid-core/src/diag.rs` | report ring, `storage_failed` policy (Task 16) |
| `pidroid-core/src/export.rs` | Task 17 |
| `pidroid-core/tests/common/mod.rs` | `test_config` and mock helpers (Task 2; every later integration test uses them) |
| `pidroid-core/tests/*.rs` | named per task |
| `pidroid-core/tests/fixtures/anthropic_tool_write.sse` | Task 13a |
| `pidroid-cli/src/main.rs` | new subcommands (Tasks 14, 17) |

**`runtime-js/`:**

| Path | Contents |
|---|---|
| `src/vfs-env.ts` | `VfsExecutionEnv` (Tasks 10, 11) |
| `src/approvals.ts` | `ApprovalSignal`, `declareCapabilities`, `deliverApproval` (Task 13a) |
| `src/builtins/fs-tools/index.ts` | upstream `read`/`write`/`edit` as extension `fs-tools` (Task 10) |
| `src/builtins/approvals/index.ts` | the `beforeTool` gate, extension `approvals` (Task 13a) |
| `src/builtins/request-grant/index.ts` | the `request_grant` tool (Task 13b) |
| `src/generated/capabilities.d.ts` | generated from the schema (Task 7) |
| `src/harness-adapter.ts`, `src/conformance.ts`, `build.mjs`, `package.json` | modified |

---

### Task 1: One test entry point, the cross-codec test and the stale-bundle check

> Built. Revision 1: R5 removes `__b64` and replaces `b64_codecs_agree` with `buf_codecs_agree`.

**Files:**
- Create: `scripts/test.sh`
- Modify: `core/pidroid-core/src/shims/globals.js` (exposes the codec), `runtime-js/src/entry.ts` (exports `boundaryEncode`/`boundaryDecode`)
- Test: `core/pidroid-core/tests/shims.rs`, `core/pidroid-core/tests/storage_conformance.rs`

**Interfaces:**
- Consumes: Phase 0's `globals.js` `$b64` codec and `runtime-js/src/boundary.ts`.
- Produces:
  - `globalThis.__b64`: a frozen, non-enumerable `{encode(u8: Uint8Array): string, decode(s: string): Uint8Array}`, defined by `globals.js` and used by its own fetch code;
  - `agent.mjs` exports `boundaryEncode(v: unknown): string` and `boundaryDecode(s: string): unknown`;
  - `scripts/test.sh`, the single entry point every later task's verification step runs.

- [ ] **Step 1: Write the failing tests.**
  - `b64_codecs_agree`, in `shims.rs`, loads `dist/agent.mjs`. For byte arrays of length 0–4 holding every value 0–255, plus 65,536 random bytes, it checks:
    - `JSON.parse(boundaryEncode(x)).$b64 === __b64.encode(x)`;
    - `__b64.decode(enc)` equals the bytes of `boundaryDecode(JSON.stringify({$b64: enc}))`.
  - `conformance_bundle_fresh`, in `storage_conformance.rs`, asserts that the mtimes of both `runtime-js/dist/conformance.mjs` and `runtime-js/dist/agent.mjs` (which `build.rs` embeds) are at least the newest mtime under `runtime-js/src`. Otherwise it panics with "stale dist: run scripts/test.sh".
- [ ] **Step 2: Run them and confirm they fail.** Run `cd core && cargo test -p pidroid-core --test shims --test storage_conformance`. Expected: FAIL (`__b64` and `boundaryEncode` undefined).
- [ ] **Step 3: Write `scripts/test.sh`** (`set -euo pipefail`; runs from any working directory). In order:
  1. In `runtime-js`: `npm ci`, `npm run typecheck`, `npm test`, `npm run build`, `npm run build:conformance`.
  2. In `core`: `cargo test -p pidroid-core` (no test hooks).
  3. In `core`: `cargo test --workspace --features pidroid-core/test-hooks`.
  4. Only when `ANDROID_NDK_HOME` is set: from `core`, `cargo ndk -t arm64-v8a check -p pidroid-core --features test-hooks`, with the bindgen variables from `android/spike-app/README.md`. This keeps `jni.rs` compiling. When `ANDROID_NDK_HOME` is unset, the script prints `SKIPPED: Android check (ANDROID_NDK_HOME unset); jni.rs not compiled` to stderr and continues.

  Then expose `__b64` and add the two exports.
- [ ] **Step 4: Run it and confirm it passes.** Run `scripts/test.sh`. Expected: every step passes.
- [ ] **Step 5: Commit.** Run `git add scripts core runtime-js && git commit -m "test: single test entry point, cross-codec and stale-bundle checks"`.

### Task 2: `AgentRuntime` trait, `DataDir` lock, `Agent::close()` and test hooks

> Built. Revision 1: R1 drops the `cpu` parameter of `RuntimeFactory::spawn`; R5 changes `call` and `HostFn` to `Message`.

**Files:**
- Create: `core/pidroid-core/src/datadir.rs`, `core/pidroid-core/tests/common/mod.rs`
- Modify:
  - `core/pidroid-core/src/runtime/{mod.rs,actor.rs}`, `agent.rs`, `lib.rs`, `jni.rs`;
  - `pidroid-core/Cargo.toml` (`async-trait`, `serde`);
  - `runtime-js/src/harness-adapter.ts` (adds `close`).
- Test: `core/pidroid-core/tests/agent_lifecycle.rs` (`required-features = ["test-hooks"]`)

**Interfaces:**
- Consumes: Phase 0's `RuntimeHandle`, `RuntimeError`, `RuntimeLimits`, `HostFn`, `Agent`, `AgentConfig` and `close_parts`.
- Produces:

```rust
pub enum Trust { Bundled, Untrusted }
pub type HostTable = HashMap<String, HostFn>;
#[async_trait::async_trait]
pub trait AgentRuntime: Send + Sync {            // spec §6.3: message-only; strings in, strings out
    async fn load_module(&self, name: &str, source: String, trust: Trust) -> Result<(), RuntimeError>;
    async fn call(&self, module: &str, export: &str, args_json: String) -> Result<String, RuntimeError>;
    async fn shutdown(&self);
    fn limits(&self) -> RuntimeLimits;
}
pub trait RuntimeFactory: Send + Sync {
    fn spawn(&self, limits: RuntimeLimits, host: HostTable) -> Result<Arc<dyn AgentRuntime>, RuntimeError>;   // Task 3 adds a `cpu: CpuAccount` parameter
}
pub struct QuickJsFactory;                         // spawns RuntimeHandle; RuntimeHandle: AgentRuntime

pub struct DataDir { /* root, held LOCK file */ }
impl DataDir {
    pub fn open(root: PathBuf) -> Result<Self, DataDirError>;   // creates the layout; File::try_lock on <root>/LOCK
    pub fn root(&self) -> &Path; pub fn db_dir(&self) -> PathBuf; pub fn ext_db_dir(&self) -> PathBuf;
    pub fn policy_db(&self) -> PathBuf; pub fn vfs_root(&self) -> PathBuf; pub fn keys_dir(&self) -> PathBuf;
}
#[derive(Debug, thiserror::Error)] pub enum DataDirError { #[error("data directory is locked")] Locked, #[error("io: {0}")] Io(String) }

impl AgentConfig { pub fn new(data_dir: PathBuf, api_key: String) -> Self; } // defaults, QuickJsFactory; Task 12b changes the arguments
// AgentConfig gains `runtime_factory: Arc<dyn RuntimeFactory>`
// AgentError gains `DataDirLocked` (from DataDirError::Locked) and `Io(String)`
impl Agent {
    pub async fn close(self) -> Result<(), AgentError>;   // adapter close() (harness.close), then close_parts, then drops DataDir
    #[cfg(feature = "test-hooks")] pub async fn debug_eval(&self, body: &str) -> Result<String, AgentError>;
    #[cfg(feature = "test-hooks")] pub async fn debug_host_call(&self, name: &str, args_json: &str) -> Result<String, String>;
}
// tests/common/mod.rs
pub fn test_config(dir: &Path, mock_origin: &str) -> AgentConfig;   // every integration test builds its config here
```

- `debug_eval` loads `body` as the body of an `async function` in a fresh module (`Trust::Untrusted`) on the live runtime, awaits it and returns its boundary-encoded result. This is how tests run hostile or probing JS against a booted Agent.
- `debug_host_call` calls the named entry of the Agent's current `HostTable` directly with `args_json`, as JS would.
- `Agent` holds `Arc<dyn AgentRuntime>` and a clone of its `HostTable` in `Parts`. Nothing in `agent.rs` names `RuntimeHandle` any more.
- `HARNESS_DB` is `"harness.db"`, opened by the facade in `db_dir()`.
- **TS:** `export async function close(): Promise<void>` closes the harness and its storage.

- [ ] **Step 1: Write the failing tests:**
  - `runtime_handle_is_agent_runtime`: a compile-time assertion `fn _f(_: &dyn AgentRuntime) {}` called with `&RuntimeHandle`.
  - `agent_uses_factory`: a `CountingFactory` wraps `QuickJsFactory` and counts `spawn` calls. After `start` the count is 1; after `debug_poison_runtime` it is 2.
  - `second_start_same_dir_locked`: a second `Agent::start` on a running Agent's directory returns `AgentError::DataDirLocked`.
  - `close_then_reopen`: `start`, then `submit("hello","r1")` (mock), then `close().await`, then an immediate `start` on the same directory succeeds, and `transcript()` equals the one from before `close`.
  - `layout_created`: after `start`, `db/harness.db`, `db/ext/`, `policy/` and `vfs/{files,inbox,workspace,extensions}` exist.
  - `debug_hooks_work`: `debug_eval("return 1 + 1")` returns `"2"`. `debug_host_call("sql_open", r#"{"name":"../x.db"}"#)` is `Err` starting `BadHandle:`.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd core && cargo test -p pidroid-core --features test-hooks --test agent_lifecycle`. Expected: FAIL to compile.
- [ ] **Step 3: Implement it.** Move `Agent` and its Phase 0 tests onto the trait and onto `test_config`. Update `jni.rs` and `pidroid-cli` to use `AgentConfig::new`.
- [ ] **Step 4: Run `scripts/test.sh`.** Expected: PASS (Phase 0 tests included).
- [ ] **Step 5: Commit.** Run `git add core runtime-js && git commit -m "feat: AgentRuntime trait, data-dir lock, Agent::close and test hooks"`.

### Task 3: Thread-CPU watchdog, trusted load slice and cumulative CPU budget

> Built. Revision 1: R1 removes the cumulative budget (`CpuAccount`, R-c charging) and its tests; the watchdog, load slice and trip fixes stay.

**Files:**
- Create: `core/pidroid-core/src/runtime/cpu.rs`
- Modify:
  - `core/pidroid-core/src/runtime/{mod.rs,quickjs.rs,actor.rs}`;
  - `shims/natives.rs` (the test-hooks native `__test_cpu_ms`);
  - `storage/mod.rs` (charges blocking closures);
  - `agent.rs` (loads the bundle with `Trust::Bundled`; creates the `CpuAccount`);
  - `pidroid-core/Cargo.toml` (`libc`).
- Test: `core/pidroid-core/tests/runtime_limits.rs`

**Interfaces:**
- Consumes: `AgentRuntime`, `RuntimeFactory`, `Trust` (Task 2); Phase 0's `SliceClock` and `SqliteHost`.
- Produces:

```rust
pub struct RuntimeLimits {
    pub heap_bytes: usize,              // 256 MiB
    pub cpu_slice: Duration,            // 2 s thread CPU
    pub trusted_load_slice: Duration,   // 20 s thread CPU
    pub cpu_window: Duration,           // 60 s wall: the drain-rate denominator
    pub cpu_window_budget: Duration,    // 30 s CPU: the bucket's capacity; drains budget/window per wall second
}
pub struct ThreadCpuClock;                     // pub fn now() -> Duration via libc::clock_gettime(CLOCK_THREAD_CPUTIME_ID)
#[derive(Clone)] pub struct CpuAccount { /* Arc<Mutex<Bucket { level: Duration, last: Instant }>> */ }
impl CpuAccount {
    pub fn new(limits: &RuntimeLimits) -> Self;
    pub fn charge(&self, cpu: Duration) -> bool;            // drain, add, return true when the level exceeds cpu_window_budget
    pub fn charged<T>(&self, f: impl FnOnce() -> T) -> T;   // runs f; charges f's ThreadCpuClock delta, measured on the calling thread
}
// RuntimeFactory::spawn becomes spawn(&self, limits: RuntimeLimits, host: HostTable, cpu: CpuAccount)
// SqliteHost::new gains `cpu: CpuAccount`; every spawn_blocking closure runs inside `cpu.charged(..)`
```

- `SliceClock` stores thread-CPU timestamps instead of `Instant`s.
- The interrupt handler runs on the actor thread, so it reads the current thread's CPU clock. It charges the actor's CPU since its previous check to the same `CpuAccount` that blocking closures charge, and trips when `charge` returns true. A trip from a blocking closure's charge is seen at the next interrupt check, or at the next slice start.
- A `Trust::Bundled` load sets that slice's limit to `trusted_load_slice`. The limit goes back to `cpu_slice` at the next slice start.
- **With `test-hooks`,** the shims install `globalThis.__test_cpu_ms(): number`, the actor thread's `ThreadCpuClock` in ms. Tests burn exact CPU with `const t = __test_cpu_ms(); while (__test_cpu_ms() - t < N) {}`, so results do not depend on machine load.

- [ ] **Step 1: Write the failing tests.** Every CPU amount is burned with the `__test_cpu_ms` loop.
  - Unit, in `cpu.rs`: `thread_clock_ignores_sleep` (a 200 ms `std::thread::sleep` advances `ThreadCpuClock::now()` by less than 20 ms) and `thread_clock_counts_work` (a 200 ms busy loop advances it by 150–250 ms).
  - Unit: `bucket_drains_and_trips`: with window 2 s and budget 500 ms, `charge(400ms)` is false; after 1 s of wall time (drained 250 ms), `charge(300ms)` is false (level 450 ms); an immediate `charge(100ms)` is true.
  - `busy_loop_interrupted` (kept): still `CpuBudgetExceeded`, and the `__test_cpu_ms` value read right after is within 1 s of the limit.
  - `bundled_load_gets_trusted_slice`: with `cpu_slice` 100 ms and `trusted_load_slice` 5 s, a module whose top level burns 1 s of CPU loads with `Trust::Bundled` and fails with `CpuBudgetExceeded` under `Trust::Untrusted`.
  - `async_runaway_stopped`: with `cpu_window` 2 s and `cpu_window_budget` 500 ms (draining 250 ms per second), a `setTimeout(0)` chain burning 20 ms per callback poisons the runtime within about 1 s (the next call returns `Poisoned`). Each callback stays far below `cpu_slice`.
  - `bounded_bursts_survive`: under the same limits, 10 bursts of 20 ms each, 400 ms apart (timed with host `sleep`), do not poison.
  - `blocking_host_cpu_charged` (ruling R-c): under the same limits, a test host function that burns 200 ms of CPU inside `cpu.charged(..)` on `spawn_blocking`, called 5 times from JS, poisons the runtime. A host function that only sleeps 200 ms, called 5 times, does not.
- [ ] **Step 2: Run them and confirm they fail.** Expected: FAIL.
- [ ] **Step 3: Implement it.** The bucket drains with `level = level.saturating_sub(elapsed × budget / window)` before every charge.
- [ ] **Step 4: Run them and confirm they pass,** then run `scripts/test.sh`. Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add core && git commit -m "feat: thread-CPU watchdog, trusted bundle slice and cumulative CPU budget"`.

### Task 4: Caps on native tables

> **Dropped** (ruling O2). Not built and not planned for Phase 1.

**Files:**
- Modify: `core/pidroid-core/src/shims/{natives.rs,globals.js}` (timer cap; stateless UTF-8 decode), `egress/mod.rs` (requests and bodies), `storage/mod.rs` (handles)
- Test: `core/pidroid-core/tests/native_caps.rs` (`required-features = ["test-hooks"]`)

**Interfaces:**
- Consumes: Phase 0's natives, `Egress`, `SqliteHost`; `StorageError` and `EgressError` (Phase 0).
- Produces:
  - `pub const MAX_TIMERS: usize = 10_000;` in `shims`; `MAX_OPEN_REQUESTS: usize = 64;` in `egress` (in-flight requests plus open bodies); `MAX_SQL_HANDLES: usize = 64;` in `storage`;
  - `StorageError::LimitExceeded(String)` and `EgressError::LimitExceeded(String)`, both displayed `LimitExceeded: …`;
  - `__native.utf8Decode(b64: string, stream: boolean): [string, string]`: stateless; returns the text and the base64 of the trailing incomplete bytes. Phase 0's `utf8DecoderNew`, `utf8DecoderFree`, the `Decoders` table and its `FinalizationRegistry` entry go. `TextDecoder` keeps its carry-over in a private `Uint8Array` field and prepends it to the next input (ruling S3).
- Timer overflow throws a JS `RangeError` whose message starts `LimitExceeded:`. The request and handle caps reject the host call with `LimitExceeded:`.
- Freeing an entry (a timer fires or is cleared, a body is read to `done`, aborted or garbage-collected, a handle is closed) frees its slot.

- [ ] **Step 1: Write the failing tests:**
  - `timers_capped`: 10,000 `setTimeout(f, 60_000)` succeed, and the next one throws `LimitExceeded`. After clearing one, a new one succeeds.
  - `bodies_capped`: `ScriptedServer` answers 65 fetches, all left unread. The 65th `fetch_open` rejects `LimitExceeded:`. After reading one body to the end, the next succeeds.
  - `sql_handles_capped`: 64 `sql_open` calls succeed, and the 65th rejects `LimitExceeded:`.
- [ ] **Step 2: Run them and confirm they fail.** Expected: FAIL.
- [ ] **Step 3: Implement the caps.**
- [ ] **Step 4: Run them and confirm they pass.** Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add core && git commit -m "feat: cap native runtime tables"`.

### Task 5: Egress hardening: SSRF filter, timeouts, abort before headers, header-name redaction, placeholder in `Location`

> Built.

**Files:**
- Create: `core/pidroid-core/src/egress/ssrf.rs`
- Modify: `core/pidroid-core/src/egress/{mod.rs,secrets.rs}`, `shims/globals.js` (passes `requestId`; aborts before headers)
- Test: `core/pidroid-core/tests/egress.rs`; property tests in `egress/ssrf.rs` (`#[cfg(test)]`, `proptest`)

**Interfaces:**
- Consumes: Phase 0's `Egress`, `EgressConfig`, `check_and_substitute`, the redirect loop in `Inner::open`/`send`; the request table from Task 4.
- Produces:

```rust
pub fn is_blocked(ip: std::net::IpAddr) -> bool;          // the Global Constraints list, embedded IPv4 included
#[derive(Debug, thiserror::Error)] #[error("{host} -> {ip}")]
pub struct SsrfBlockedError { pub host: String, pub ip: std::net::IpAddr }
pub(crate) struct SsrfResolver { /* test-only dns overrides */ }  // impl reqwest::dns::Resolve; drops blocked addresses (loopback kept for `localhost`); none left -> SsrfBlockedError
// EgressError gains SsrfBlocked(String)  ("SsrfBlocked: <host> -> <ip>")
// EgressConfig gains:
pub dns_overrides: Vec<(String /*host*/, std::net::IpAddr)>,   // test-hooks only; ignored otherwise like origin_rewrites
pub header_timeout: Duration,                                    // default 60 s
```

**Host-function changes:**

| Function | Arguments | Result |
|---|---|---|
| `fetch_open` | adds `requestId` (a JS-made UUID) | unchanged |
| `fetch_abort` | `{id}` or `{requestId}` | `{}`; a `requestId` whose response headers have not arrived cancels the in-flight request |

- `send` checks the connect URL of every hop. An IP-literal host is allowed only if it is not blocked, or if it equals an authorized origin's literal (`allowed_origins` here; broker grants from Task 12b), or if it is a test-only rewrite target.
- `SsrfResolver` resolves with `tokio::net::lookup_host`, or with one of its own `dns_overrides`, and drops every blocked address except loopback for `localhost`.
- Egress maps a connect error to `SsrfBlocked` by walking the `source()` chain for `SsrfBlockedError`, before the generic `network(e)` mapping would turn it into `Network:`.
- Waiting for the response headers races `header_timeout` and the request's cancel signal.
- Response header **names** go through the same `redact` as values.
- A `Location` header is scanned for `pidroid-secret:` before the next hop is built.

- [ ] **Step 1: Write the failing tests:**
  - `ssrf_hostname_to_loopback_blocked`: allowed origin `http://rebind.test:<port>`, with `dns_overrides [("rebind.test", 127.0.0.1)]`. The fetch rejects `SsrfBlocked:`, and the server records 0 requests.
  - `ssrf_localhost_loopback_only`: the allowed origin `http://localhost:<port>` succeeds against the loopback server. With `dns_overrides [("localhost", 10.0.0.1)]` it rejects `SsrfBlocked:` (only loopback is exempt for `localhost`).
  - `ssrf_ip_literal_allowed`: the allowed origin `http://127.0.0.1:<port>` succeeds.
  - `ssrf_unallowed_literal_blocked`: an allowed literal-loopback origin answers `302` to `http://127.0.0.2:<port2>/`, which is in `allowed_origins` only as `http://rebind.test:<port2>`. The redirect to the literal is refused `OriginNotAllowed:`.
  - `ssrf_redirect_to_private_blocked`: an allowed literal-loopback origin answers `302` to `http://rebind.test:<port2>`, which is allowed and overridden to `127.0.0.1`. The fetch rejects `SsrfBlocked:`, and the second server records 0 requests.
  - `abort_before_headers_cancels`: the server waits 5 s before its status line. `AbortController.abort()` at 100 ms rejects with `name === "AbortError"` within 500 ms. The server sees the connection closed before 5 s.
  - `header_timeout`: with `header_timeout` 200 ms and the same slow server, the fetch rejects `Network:` with `timed out` within 1 s.
  - `placeholder_in_location_refused` (regression guard: `redirect_hop` already re-runs `check_and_substitute`, so this may pass at once): a bound origin answers `302 Location: http://127.0.0.1:<p2>/x?k=pidroid-secret:anthropic`. The fetch rejects `PlaceholderMisuse:`, and the second server records 0 requests.
  - `header_names_redacted`: the server sends the header `test-key: 1`, where `test-key` is the secret value. No name or value in the `headers` JS sees contains `test-key`.
  - Unit: `blocked_ranges` asserts `is_blocked` for one address in every listed range, including `::ffff:10.0.0.1`, `64:ff9b::7f00:1`, `2002:7f00:1::` and `fec0::1`. Also `::7f00:1` (IPv4-compatible), `2001:0:1::1` (Teredo), `64:ff9b:1::1` and `100::1`. It asserts `!is_blocked` for `1.1.1.1`, `2606:4700::1111`, `2002:0101:0101::` and `::0101:0101`.
  - Property: `prop_mapped_matches_v4` asserts, for any `v4` other than `0.0.0.0` and `0.0.0.1`, that `is_blocked(v4)` equals `is_blocked` of its mapped (`::ffff:v4`), IPv4-compatible (`::v4`), NAT64 (`64:ff9b::v4`) and 6to4 (`2002:v4::`) forms.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd core && cargo test -p pidroid-core --features test-hooks --test egress`, then `cargo test -p pidroid-core ssrf`. Expected: FAIL.
- [ ] **Step 3: Implement it.** Install the resolver with `ClientBuilder::dns_resolver`. Existing tests use `127.0.0.1` origins, so they stay green under the literal rule.
- [ ] **Step 4: Run them and confirm they pass.** Expected: PASS, with every Phase 0 egress test still green.
- [ ] **Step 5: Commit.** Run `git add core && git commit -m "feat: SSRF filter, header timeout, abort before headers; redact header names; refuse placeholder in Location"`.

### Task 6: `policy.db`, audit and notices

> Built.

**Files:**
- Create: `core/pidroid-core/src/policy/{mod.rs,audit.rs,migrations.rs}`
- Modify: `storage/{mod.rs,authorizer.rs}` (audits denials; reserves `policy.db`), `egress/mod.rs` (audits egress, placeholder refusals and SSRF blocks), `agent.rs` (wiring)
- Test: `core/pidroid-core/tests/policy.rs`, `core/pidroid-core/tests/storage_facade.rs`, `core/pidroid-core/tests/egress.rs`

**Interfaces:**
- Consumes: `DataDir::policy_db` (Task 2); `SqliteHost`, `Egress` (Tasks 3–5).
- Produces:

```rust
#[derive(Debug, thiserror::Error)] pub enum PolicyError { #[error("policy storage: {0}")] Sqlite(String), #[error("policy data corrupt: {0}")] Corrupt(String) }
pub struct PolicyStore { /* Mutex<rusqlite::Connection>, no authorizer: never reachable from JS */ }
impl PolicyStore {
    pub fn open(path: &Path) -> Result<Arc<Self>, PolicyError>;          // WAL; applies MIGRATIONS by user_version
    pub fn audit_tail(&self, limit: usize) -> Result<Vec<AuditRecord>, PolicyError>;
    pub fn add_notice(&self, kind: NoticeKind, detail: serde_json::Value) -> Result<i64, PolicyError>;
    pub fn add_notice_once_per_day(&self, kind: NoticeKind, key: &str, local_day: &str, detail: serde_json::Value) -> Result<Option<i64>, PolicyError>;
    pub fn notices(&self) -> Result<Vec<Notice>, PolicyError>;           // undismissed, newest first
    pub fn dismiss_notice(&self, id: i64) -> Result<(), PolicyError>;
    pub(crate) fn with_tx<T>(&self, f: impl FnOnce(&rusqlite::Transaction<'_>) -> Result<T, PolicyError>) -> Result<T, PolicyError>;
}
pub trait AuditSink: Send + Sync { fn record(&self, event: AuditEvent); } // never fails the caller; logs on error
impl AuditSink for PolicyStore {}
#[cfg(feature = "test-hooks")] pub struct RecordingSink { pub events: Mutex<Vec<AuditEvent>> }   // impl AuditSink
pub struct AuditEvent { pub ext: Option<String>, pub kind: AuditKind }
pub enum AuditKind {
    SqlDenied { db: String, detail: String },
    Egress { method: String, origin: String, status: Option<u16>, bytes_out: u64 },
    PlaceholderRefused { origin: String, place: String /* "body"|"url"|"header:<name>"|"location"|"method" */ },
    SsrfBlocked { host: String, ip: String },
    CapabilityRequired { capability: String }, CapabilityDenied { capability: String },
    GrantSet { capability: String, mode: String, scope: String }, GrantRevoked { capability: String },
    ApprovalRequested { id: String, capability: String }, ApprovalAnswered { id: String, decision: String, scope: String },
    Budget { metric: String, level: String /* "80%"|"cap" */ },
    SecretChanged { name: String, removed: bool },
    Export, Restore { grants_restored: u32 },
}
pub struct AuditRecord { pub id: i64, pub at_ms: u64, pub ext: Option<String>, pub kind: String, pub detail: serde_json::Value }
pub enum NoticeKind { CapabilityRequired, BudgetWarning, BudgetCap, StorageTerminal }
pub struct Notice { pub id: i64, pub at_ms: u64, pub kind: NoticeKind, pub detail: serde_json::Value }
```

- Migration 1 creates `audit(id INTEGER PRIMARY KEY, at_ms, ext, kind, detail_json)`, plus triggers that `RAISE(ABORT)` on `UPDATE` or `DELETE` of `audit`.
- It also creates `notices(id, at_ms, kind, dedupe_key, detail_json, dismissed)`, with a unique index on `dedupe_key` where it is not null, and `settings(key PRIMARY KEY, value_json)`.
- `SqliteHost::new(dir, cpu, audit: Arc<dyn AuditSink>)` and `EgressConfig.audit: Arc<dyn AuditSink>` are new required fields.

- [ ] **Step 1: Write the failing tests:**
  - `audit_is_append_only`: after one `record`, a raw `UPDATE audit…` or `DELETE FROM audit` through the store's own connection (a test accessor) fails, and `audit_tail(10)` has 1 row.
  - `migrations_idempotent`: opening the same `policy.db` twice leaves `user_version` at 1.
  - `notices_roundtrip`: add, list, dismiss, then list is empty. `add_notice_once_per_day` with the same key and day returns `Some` once, then `None`.
  - In `storage_facade.rs`: `denials_audited` (an `ATTACH` gives one `SqlDenied` event) and `policy_name_reserved` (`sql_open {name:"policy.db"}` gives `BadHandle:`).
  - In `egress.rs`: `egress_audited` (one `Egress` event with method, origin and status) and `refusal_audited` (`placeholder_in_body_refused` also gives one `PlaceholderRefused { place: "body" }`).
- [ ] **Step 2: Run them and confirm they fail.** Expected: FAIL.
- [ ] **Step 3: Implement it.**
- [ ] **Step 4: Run `scripts/test.sh`.** Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add core && git commit -m "feat: policy.db with append-only audit and notices"`.

### Task 7: Capability schema, generated types, parsing and defaults

> Built.

**Files:**
- Create:
  - `core/schema/capabilities.schema.json`, `core/schema/examples/{valid,invalid}/*.json`;
  - `core/pidroid-core/src/broker/{mod.rs,capability.rs,wire.rs}`;
  - `runtime-js/src/generated/capabilities.d.ts`.
- Modify:
  - `runtime-js/package.json` (adds dev dependency `json-schema-to-typescript` 16.0.0 and script `gen:types`);
  - `pidroid-core/Cargo.toml` (`typify`, dev `proptest`).
- Test: `core/pidroid-core/tests/capabilities.rs`, `runtime-js/test/generated.test.mjs`

**Interfaces:**
- Consumes: nothing from earlier tasks.
- Produces:
  - **The schema** (spec §6.3, "one JSON-Schema capability schema"). Definition `CapabilityRequest` is a `oneOf` discriminated by `kind`:
    - `fs {mount: "/files"|"/inbox"|"/workspace"|"/extensions", op: "read"|"write", path}`
    - `net {origin, method?, url?}`
    - `secret {name}`
    - `db {namespace}`
    - `surface {}`
    - `device {op: "share"|"intents.open"|"notify.post", args?}`
    - `model {provider}`
    - `mcp {server, tool}`

    Each variant's `description` is the card template, with `{field}` placeholders (e.g. `"Write files at {path}"`). Do not use `pattern` (typify would then need `regress`).
  - **Generated types:**
    - Rust: `wire.rs` is `typify::import_types!(schema = "../schema/capabilities.schema.json");`;
    - TS: `npm run gen:types` writes `src/generated/capabilities.d.ts`.
  - **Domain types** (hand-written, in `capability.rs`):

```rust
pub enum Mount { Files, Inbox, Workspace, Extensions }
pub enum FsOp { Read, Write }
pub enum DeviceOp { Share, IntentsOpen, NotifyPost }
pub enum Capability { Fs { mount: Mount, op: FsOp }, Net { origin: String }, Secret { name: String }, Db { namespace: String },
                      Surface, Device { op: DeviceOp }, Model { provider: String }, Mcp { server: String, tool: String } }
impl std::fmt::Display for Capability {}   // "fs:/files:write", "net:https://a.example", "secret:anthropic:inject", "db:notes",
                                           // "surface:write", "device:intents.open", "model:anthropic", "mcp:srv/tool"
pub enum ParsedCapability { Capability(Capability), CoreOnly(String) }
#[derive(Debug, thiserror::Error)] #[error("invalid capability: {0}")] pub struct CapabilityParseError(pub String);
pub fn parse_capability(s: &str) -> Result<ParsedCapability, CapabilityParseError>;
pub enum Params { None, Fs { path: String }, Net { method: String, url: String }, Device { args: serde_json::Value } }
pub struct CapabilityRequest { pub capability: Capability, pub params: Params }
impl TryFrom<wire::CapabilityRequest> for CapabilityRequest { type Error = CapabilityParseError; } // normalizes origins and fs paths; fs path must lie in mount
pub enum Mode { Allow, Ask, Deny }
pub struct Defaults { pub model_providers: Vec<String>, pub read_only_mcp_tools: Vec<(String, String)> }
pub fn default_mode(cap: &Capability, d: &Defaults) -> Mode;   // the spec table; everything else Deny
pub fn card_description(req: &CapabilityRequest) -> String;   // from the schema templates
```

- [ ] **Step 1: Write the failing tests:**
  - `default_modes_match_spec`: one assertion per row of the spec table, plus `fs:/inbox:write`, `fs:/extensions:read` and `model:openai` (not configured), which are all `Deny`.
  - `examples_roundtrip`: every `examples/valid/*.json` deserializes as `wire::CapabilityRequest` and converts. Every `examples/invalid/*.json` fails to deserialize or to convert. The invalid set includes:
    - an fs path outside its mount;
    - `net` with a non-http scheme;
    - an unknown `kind`;
    - a `secret` with an empty name.
  - `display_parse_roundtrip`: `parse_capability(c.to_string())` gives back `c` for one example of each variant. `core:grants` parses to `CoreOnly`.
  - `card_text`: `card_description(fs write /files/a.md)` is `"Write files at /files/a.md"`.
  - `prop_display_parse` (proptest): round-trips arbitrary valid origins and namespaces.
  - `generated.test.mjs`: running `gen:types` into a temporary path produces bytes identical to the committed `src/generated/capabilities.d.ts`.
- [ ] **Step 2: Run them and confirm they fail.** Expected: FAIL.
- [ ] **Step 3: Implement it.**
- [ ] **Step 4: Run them and confirm they pass.** Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add core runtime-js && git commit -m "feat: capability schema, generated types and default grant modes"`.

### Task 8: Grants, checks and approvals in the broker

> Built. Revision 1: R2 restricts deny and ask grants to `Any` and replaces specificity precedence; R4 adds a reason to `GateVerdict::Deny`.

**Files:**
- Create: `core/pidroid-core/src/broker/{grants.rs,approvals.rs,clock.rs}`
- Modify: `core/pidroid-core/src/broker/mod.rs`, `policy/migrations.rs` (migration 2)
- Test: `core/pidroid-core/tests/broker.rs` (`required-features = ["test-hooks"]`)

**Interfaces:**
- Consumes: `PolicyStore`, `PolicyError`, `AuditKind`, `NoticeKind`, `add_notice_once_per_day` (Task 6); `Capability`, `CapabilityRequest`, `Params`, `Mode`, `Defaults`, `default_mode`, `card_description` (Task 7).
- Produces:

```rust
pub trait Clock: Send + Sync {
    fn now_ms(&self) -> u64;
    fn local_offset_secs(&self, at_ms: u64) -> i32;    // owner answer 2
}
pub struct SystemClock;                                 // offset: libc::tzset() once, then localtime_r(at).tm_gmtoff per instant (DST-correct)
#[cfg(feature = "test-hooks")] pub struct ManualClock { /* AtomicU64 ms, AtomicI32 offset */ }  // set_ms, advance_ms, set_offset_secs
pub fn local_day(clock: &dyn Clock) -> String;          // "YYYY-MM-DD" of now_ms + 1000 × local_offset_secs(now_ms)

pub enum Target { Any, FsPrefix(String), Exact(Params) }
pub enum GrantScope { Once, OneHour, Always }
pub struct Grant { pub id: i64, pub capability: Capability, pub target: Target, pub mode: Mode, pub scope: GrantScope,
                   pub created_ms: u64, pub expires_ms: Option<u64>, pub consumed: bool, pub approval: Option<ApprovalId> }
pub struct GrantSpec { pub capability: Capability, pub target: Target, pub mode: Mode, pub scope: GrantScope }
pub struct ApprovalId(pub String);                                   // "apr_" + 16 hex
pub struct PendingApproval { pub id: ApprovalId, pub task_id: String, pub tool: String, pub request: CapabilityRequest,
                             pub description: String, pub agent_says: Option<String>, pub created_ms: u64 }
pub enum ApprovalAnswer { Allow(GrantScope), Deny(GrantScope) }
pub struct Answered { pub id: ApprovalId, pub task_id: String, pub allow: bool }
pub struct Authorized { pub grant_id: Option<i64> }               // None when a default mode allowed it
pub enum GateVerdict { Allow, Deny { capability: String }, Ask { approval_id: ApprovalId }, Required { capability: String } }
#[derive(Debug, thiserror::Error)] pub enum CapabilityError {
    #[error("CapabilityRequired: {0}")] Required(String),            // "<capability> <params>"
    #[error("CapabilityDenied: {0}")] Denied(String) }
#[derive(Debug, thiserror::Error)] pub enum BrokerError {
    #[error("unknown approval {0}")] UnknownApproval(String),
    #[error("approval {0} already answered")] AlreadyAnswered(String),
    #[error(transparent)] Policy(#[from] PolicyError) }

pub struct Broker;
impl Broker {
    pub fn new(policy: Arc<PolicyStore>, defaults: Defaults, clock: Arc<dyn Clock>) -> Arc<Self>;
    pub fn check(&self, req: &CapabilityRequest) -> Mode;                                       // consumes nothing
    pub fn authorize(&self, req: &CapabilityRequest, ext: Option<&str>) -> Result<Authorized, CapabilityError>; // host calls; consumes Once atomically; audits and notices refusals
    pub fn covered_by(&self, auth: &Authorized, req: &CapabilityRequest) -> bool;              // a later redirect hop of the same fetch_open, matched against the grant already used
    pub fn gate(&self, task_id: &str, tool: &str, reqs: &[CapabilityRequest], agent_says: Option<String>, nested: bool) -> Result<GateVerdict, PolicyError>;
    pub fn answer(&self, id: &ApprovalId, answer: ApprovalAnswer) -> Result<Answered, BrokerError>;
    pub fn pending(&self) -> Result<Vec<PendingApproval>, PolicyError>;
    pub fn undelivered(&self) -> Result<Vec<Answered>, PolicyError>;
    pub fn mark_delivered(&self, id: &ApprovalId) -> Result<(), PolicyError>;
    pub fn admin(self: &Arc<Self>) -> GrantAdmin;
    pub fn clock(&self) -> Arc<dyn Clock>;
}
pub struct GrantAdmin;  // trusted UI only: list() -> Result<Vec<Grant>, PolicyError>, set(GrantSpec) -> Result<i64, PolicyError>, revoke(i64) -> Result<(), PolicyError>; audits GrantSet/GrantRevoked
#[derive(Clone)] pub struct ApprovalChannel;            // Task 13a adds runtime delivery
impl ApprovalChannel { pub fn offline(broker: Arc<Broker>) -> Self; pub fn pending(&self) -> Result<Vec<PendingApproval>, PolicyError>;
                       pub async fn answer(&self, id: &ApprovalId, a: ApprovalAnswer) -> Result<(), BrokerError>; }
```

- Migration 2 creates `grants(...)`, plus `approvals(id PRIMARY KEY, task_id, tool, request_json, attempt, created_ms, answer, scope, answered_ms, delivered)`.
- **`gate`:**
  - With `nested = true`, it never creates an approval. It returns `Required` for the first request that is not `Allow`, and `authorize`'s notice rule adds the Inbox notice.
  - Otherwise it is idempotent. The approval id is `sha256(task_id ‖ canonical request JSON ‖ attempt)`. While the newest approval for a (task, request) pair is pending, `gate` returns it again.
  - If the newest approval was answered **deny** (any scope), `gate` returns `Deny` for that pair and never asks again.
  - If it was answered allow and its grant no longer covers the request (expired or consumed), `gate` creates one with `attempt + 1`, because Durable forbids sleeping twice on one key.
- **Pending cap:** with 100 approvals pending, `gate` returns `Required` and adds a notice. `agent_says` is cut to 500 characters.
- **`answer`** mints `Target::Exact(card params)`, or `Target::Any` when the params are `None`, for an allow, and for a deny with scope `1 h` or `always`.
- **`authorize`** refusals audit `CapabilityRequired`/`CapabilityDenied` and call `add_notice_once_per_day(CapabilityRequired, <capability>, local_day, …)`.
- **Precedence** and **`OneHour`** (`created_ms + 3_600_000`) follow Global Constraints.

- [ ] **Step 1: Write the failing tests:**
  - `defaults_apply_without_grants`: `check` gives `Mode::Allow` for `/workspace` write and `/files` read, and `Mode::Ask` for `/files` write and `net:https://a.example`.
  - `once_consumed_by_first_host_call`: approving a `/files/a.md` write as `Once` lets `authorize` succeed once; the second call is `Err(Required)`. `check` before the first `authorize` does not consume.
  - `once_grant_consumed_by_exactly_one_racer` *(Review Focus 2)*: 8 threads call `authorize` on the same once-granted request; exactly 1 gets `Ok`.
  - `one_hour_expires`: with `ManualClock`, a grant is valid at +59 min and `check` gives `Mode::Ask` at +61 min.
  - `once_covers_redirect_hops`: after `authorize` consumes a `Once` `net:` grant, `covered_by(&auth, same-origin request)` is true, and a fresh `authorize` of that request is `Err(Required)`.
  - `always_survives_reopen`: the grant holds after reopening `PolicyStore` and `Broker`.
  - `exact_grant_does_not_widen`: a grant for `/files/a.md` does not cover `/files/b.md`. `FsPrefix("/files/a")` covers `/files/a/x` but not `/files/ab`.
  - `capability_wide_deny_beats_exact_allow`: an `Always` allow `Exact(/files/a.md)` set first, then an `Always` deny on `fs:/files:write` `Any`, gives `Mode::Deny` for `/files/a.md`.
  - `gate_idempotent_and_attempts`: the same gate twice gives the same id. After an allow answer and the grant's consumption, the next gate gives a new id.
  - `deny_once_blocks_without_reask`: after `Deny(Once)`, no grant row exists; `gate` for the same task and request returns `Deny` and `pending()` is empty; `gate` for a new task returns `Ask`.
  - `nested_never_parks`: `gate(…, nested = true)` on `/files` write returns `Required`, creates no approval and adds one `CapabilityRequired` notice; a second call the same day adds none.
  - `authorize_refusal_notices`: two refused `authorize` calls for `net:https://a.example` on the same local day give exactly one notice.
  - `unknown_denied`: `fs:/extensions:write` gives `Err(Denied)`. (Core-only names are refused at the CLI parser; see Task 14.)
  - `pending_capped`: with 100 approvals pending, the next `gate` returns `Required` and creates none.
  - `audit_written`: `ApprovalRequested`, `ApprovalAnswered`, `CapabilityRequired` and `GrantSet` rows exist.
  - `local_day_uses_offset`: with `ManualClock` at 2026-11-25T23:30Z and an offset of +3,600 s, `local_day` is `"2026-11-26"`.
  - `prop_prefix_never_covers_sibling`: for any segment `s` and suffix `t ≠ ""` not starting with `/`, `FsPrefix("/files/"+s)` does not cover `"/files/"+s+t`.
- [ ] **Step 2: Run them and confirm they fail.** Expected: FAIL.
- [ ] **Step 3: Implement it.** `authorize` consumes a `Once` grant with `UPDATE grants SET consumed=1 WHERE id=? AND consumed=0` and requires `changes() == 1`.
- [ ] **Step 4: Run them and confirm they pass.** Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add core && git commit -m "feat: capability broker with grants, scopes and approvals"`.

### Task 9: VFS in Rust (mounts, canonicalization, file operations, fs grants)

> Built (`vfs_read` was later removed, ruling V6). Revision 1: R1 drops CPU charging, R2 removes `check_below`, R5 moves bytes to buffers.

**Files:**
- Create: `core/pidroid-core/src/vfs/{mod.rs,path.rs,ops.rs,readers.rs}`
- Modify: `agent.rs` (wires `Vfs` host functions)
- Test: `core/pidroid-core/tests/vfs.rs` (`required-features = ["test-hooks"]`), `vfs/path.rs` property tests

**Interfaces:**
- Consumes: `Broker::authorize`, `GrantAdmin`, `CapabilityError` (Task 8); `Mount`, `FsOp`, `Params` (Task 7); `CpuAccount::charged` (Task 3); `HostTable` (Task 2); `DataDir::vfs_root`.
- Produces:

```rust
pub struct Vfs;
impl Vfs {
    pub fn new(root: PathBuf, broker: Arc<Broker>, cpu: CpuAccount) -> Arc<Self>;   // creates the four mount dirs
    pub fn host_fns(self: Arc<Self>) -> HostTable;
}
pub(crate) fn normalize(vfs_path: &str) -> Result<(Mount, String /* normalized vfs path */), FsError>;  // path rules
pub(crate) fn validated_path(mount_root: &Path, rel: &str) -> Result<PathBuf, FsError>;   // ported validated_path_impl + symlink refusal
#[derive(Debug, Clone)] pub struct FsError { pub code: &'static str /* a Durable FileErrorCode */, pub message: String }
```

Every host function takes absolute VFS paths, because JS resolves `cwd` first. Each returns `{"ok":true,"value":…}` or `{"ok":false,"error":{"code","message"}}` (Durable's `Result` shape). Every blocking closure runs inside `cpu.charged(..)` (ruling R-c).

| Function | Args | Value | Capability checked (`authorize`) |
|---|---|---|---|
| `vfs_info` | `{path}` | `FileInfo` (`name,path,kind,size,mtimeMs`) | `fs:<m>:read` |
| `vfs_list` | `{path}` | `FileInfo[]` | read |
| `vfs_read` | `{path}` | `{$b64}` | read |
| `vfs_write` | `{path, data:{$b64}, append}` | `{}`; creates parent dirs | `fs:<m>:write` |
| `vfs_truncate` | `{path, size}` | `{}` | write |
| `vfs_flush` | `{path}` | `{}` | write |
| `vfs_rename` | `{from, to}` | `{}` | write on both |
| `vfs_mkdir` | `{path, recursive}` | `{}`; an existing directory with `recursive` needs only read | write |
| `vfs_remove` | `{path, recursive, force}` | `{}` | write |
| `vfs_canonical` | `{path}` | `string` | read |
| `vfs_exists` | `{path}` | `boolean` | read |
| `vfs_temp` | `{kind:"dir"\|"file", prefix, suffix}` | VFS path under `/workspace/.tmp/` | `fs:/workspace:write` |
| `vfs_open_reader` | `{path, noFollow}` | `{id}`; holds an open `File` | read |
| `vfs_reader_info` / `vfs_reader_read` / `vfs_reader_close` | `{id}` / `{id, offset, length}` / `{id}` | `FileInfo` / `{$b64}` / `{}` | none (by handle) |

- At `/`, `vfs_list` lists the four mounts as synthetic directories.
- There is no directory-reader table: `openDirReader` is built in JS on `vfs_info` and `vfs_list` (Task 10; ruling S2).
- Binary readers and watches (Task 11) share one handle table capped at 256 (`pub const MAX_VFS_HANDLES: usize = 256;`). The binary-reader table stays because conformance needs a reader that keeps its file across a rename.
- A missing capability gives code `permission_denied` with message `CapabilityRequired: <cap> <path>` or `CapabilityDenied: …`.
- Invalid offsets and lengths, and use after close, give `invalid`. Durable's conformance pins these codes.
- Errors from the host OS map to `not_found`, `is_directory`, `not_directory` or `unknown`.

- [ ] **Step 1: Write the failing tests** (through `Agent::debug_host_call`):
  - `files_write_asks_workspace_allows`: `vfs_write /workspace/a` succeeds. `vfs_write /files/a` gives `permission_denied` with a message starting `CapabilityRequired: fs:/files:write`. After `GrantAdmin::set(fs /files write Exact(/files/a) Always)` it succeeds.
  - `extensions_and_inbox_write_denied`: both give `permission_denied` with `CapabilityDenied`.
  - `awkward_paths` *(Review Focus 3)*:
    - `/files/../policy` and `/../x` give `invalid`;
    - `/files//a/` normalizes to `/files/a`;
    - a path containing `\0` gives `invalid`;
    - a 256-byte segment gives `invalid`;
    - NFC `é` and NFD `é` create two distinct files;
    - a symlink planted on disk at `vfs/files/out -> /etc` gives `permission_denied` for `vfs_read /files/out/passwd`.
  - `root_lists_mounts`: `vfs_list /` gives the four mount names, as directories.
  - `vfs_handles_capped`: 256 `vfs_open_reader` calls succeed, and the 257th gives `LimitExceeded`; closing one frees a slot.
  - `reader_survives_rename`: open a reader on `/workspace/a`, rename it to `b`, write a new `a`, and the reader still reads the old bytes.
  - `prop_resolve_stays_in_mount` (proptest over segments drawn from `{"a","..",".","", "é","x/y"}`): every `Ok` result of `validated_path` starts with its mount root.
- [ ] **Step 2: Run them and confirm they fail.** Expected: FAIL.
- [ ] **Step 3: Implement it.** Blocking I/O runs on `spawn_blocking` inside `cpu.charged`. The shared handle table uses the Task 4 cap pattern.
- [ ] **Step 4: Run them and confirm they pass.** Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add core && git commit -m "feat: VFS with mounts, canonical paths and fs grants"`.

### Task 10: `ExecutionEnv` over the VFS, `listFiles`, and Durable's env conformance in QuickJS

> Built. Revision 1: R2 removes the `listFiles` below-check; R5 removes `CALL_BYTES` chunking.

**Files:**
- Create: `runtime-js/src/vfs-env.ts`, `runtime-js/src/builtins/fs-tools/index.ts`, `core/pidroid-core/src/vfs/list.rs`
- Modify:
  - `runtime-js/src/conformance.ts` (adds `runEnvConformance`);
  - `harness-adapter.ts` (`env` option, root `cwd: "/workspace"`, installs `fs-tools`);
  - `runtime-js/package.json` (adds `@earendil-works/pi-schema` 1.6.0 exactly; later tasks import it);
  - `pidroid-core/Cargo.toml` (`ignore`).
- Test: `core/pidroid-core/tests/env_conformance.rs`

**Interfaces:**
- Consumes: the `vfs_*` host functions and `FsError` codes (Task 9); `test_config` (Task 2).
- Produces (Rust): host function `vfs_list_files {path, hidden, gitignore, exclude, maxEntries, maxBytes, timeoutMs}`:
  - its value is `{entries: [{path, kind}], truncated}`, its capability is `fs:<m>:read`, and it is charged to the `CpuAccount`;
  - it walks with `ignore::WalkBuilder`: `git_global(false)`, `git_exclude(true)`, `require_git(true)` (so `.gitignore` applies only inside a work tree), parents' ignore files honoured up to the mount root, siblings sorted by name bytes, depth first, and `.git` never listed;
  - its defaults and its `invalid` checks are those of Durable's `ListFilesOptions` (50,000 entries, 4 MiB, 10,000 ms; a negative or fractional bound is `invalid`).
- Produces (TS):

```ts
export class VfsExecutionEnv implements ExecutionEnv {   // ExecutionEnv from "@earendil-works/pi-durable/env"
  readonly id: "pidroid-vfs";
  cwd: string;
  constructor(cwd: string);
  // every FileSystem method of pi-durable 1.6.0 dist/env/index.d.ts, listFiles included;
  // watch() returns err(new FileError("not_supported", …)) until Task 11
  exec(command: string | readonly string[], options: ShellExecOptions | undefined, context: Context): Promise<Result<ShellExecResult, ExecutionError>>; // err(new ExecutionError("shell_unavailable", "exec is not supported in PiDroid v1"))
  cleanup(context: Context): Promise<void>;                // removes temp paths this env created
}
export function vfsEnv(target: { cwd?: string | null }): VfsExecutionEnv;   // HarnessOptions.env; cwd default "/workspace"
export const FsTools: Extension;   // defineExtension({ name: "fs-tools", tools: [createReadTool(), createWriteTool(), createEditTool()] })
export const EXEC_CASES: readonly string[];
export const SYMLINK_CASES: readonly string[];
export async function runEnvConformance(options: { watch: boolean }): Promise<{
  generated: string[];            // names of every case createEnvConformance produced, watch cases included
  passed: string[]; failed: { name: string; error: string }[]; expectedFailures: string[]; skipped: string[];
}>;
```

- **Before every host call,** an aborted `context.abortSignal` gives `aborted`.
- **`openDirReader`** is built in JS (ruling S2): it calls `vfs_info` (which does the read check and returns `not_found` or `not_directory`) and returns an object whose first `next()` calls `vfs_list` once, then pages the result in JS. `close()` sets a flag, so a later `next()` gives `invalid`. Listing at the first `next`, not at open, is what passes "directory reader skips entries removed during enumeration".
- **Text, line and scan readers** are built in JS over `vfs_reader_read` in 64 KiB chunks. `scanLines` uses `LineScanner` from `@earendil-works/pi-durable/env`.
- **`runEnvConformance`** uses `createEnvConformance({ assertions, withEnv, symlinks: false, listFiles: true })`:
  - `withEnv` makes a fresh `/workspace/.conformance/<uuid>` as `cwd`, runs `use`, then removes the directory;
  - each case races its `timeoutMs`, or 30 s;
  - a case named in `EXEC_CASES` that fails goes to `expectedFailures`; one that passes goes to `failed` as "unexpected pass";
  - with `watch: false`, cases whose names start `"watch "` go to `skipped`, and Task 11 turns them on.
- **`EXEC_CASES`** (owner answer 1), verbatim from pi-durable 1.6.0:
  - `"argv exec passes arguments to the program without shell parsing"`
  - `"exec reports the stream of every chunk in both forms"`
  - `"argv exec honors cwd and exit codes"`
  - `"argv exec reports missing programs and empty argv as spawn errors"`
  - `"windowed exec keeps the exact tail and counts what it skips"`
  - `"argv exec distinguishes timeout from abort"`
- **`SYMLINK_CASES`** (ruling R-a): with `symlinks: false` the suite does not generate these three cases. Each needs `ln -s` through `exec`, and the VFS has no symlinks by design.
  - `"listFiles lists symbolic links without following them"`
  - `"binary reader follows symlinks unless noFollow refuses the final one"`
  - `"watch reports changes to the file a watched symbolic link points to"`

- [ ] **Step 1: Write the failing test.** `env_conformance.rs` boots an Agent from `test_config` and loads `dist/conformance.mjs` through `debug_eval`. It calls `runEnvConformance({watch:false})` and asserts exact set equality:
  - `failed` is empty (printing each failure);
  - the set of `expectedFailures` equals the set of `EXEC_CASES`;
  - the set of `passed` equals `generated − EXEC_CASES − (names starting "watch ")`;
  - the set of `skipped` equals the names starting `"watch "`;
  - no name in `SYMLINK_CASES` appears in `generated`, and `generated` holds all four names starting `"listFiles "`.

  `exec_unavailable` asserts that `(await new VfsExecutionEnv("/workspace").exec(["true"], undefined, BACKGROUND_CONTEXT)).error.code === "shell_unavailable"`.
- [ ] **Step 2: Run it and confirm it fails.** Run `cd runtime-js && npm run build:conformance && cd ../core && cargo test -p pidroid-core --features test-hooks --test env_conformance`. Expected: FAIL.
- [ ] **Step 3: Implement it.**
- [ ] **Step 4: Run it and confirm it passes,** then run `scripts/test.sh`. Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add core runtime-js && git commit -m "feat: ExecutionEnv over the VFS with listFiles, passing Durable env conformance"`.

### Task 11: VFS watch (polling) and the watch conformance cases

> Built. Revision 1: R2 removes the below-checks; R6 makes native watching the default.

**Files:**
- Create: `core/pidroid-core/src/vfs/watch.rs`
- Modify: `vfs/mod.rs`, `runtime-js/src/vfs-env.ts`
- Test: `core/pidroid-core/tests/env_conformance.rs`, `core/pidroid-core/tests/vfs.rs`

**Interfaces:**
- Consumes: `Vfs`, `FsError`, `normalize`, the shared handle table and `MAX_VFS_HANDLES` (Task 9); `runEnvConformance` (Task 10).
- Produces:

| Function | Args | Result |
|---|---|---|
| `vfs_watch` | `{targets: [{path, recursive?, exclude?: {hidden?, names?}}]}` | `{ok:true, value:{id, mode:"polling"}}`; read capability on each target's mount |
| `vfs_watch_next` | `{id}` | a pending host promise resolving with `{changes: FileChange[]}` once at least one change exists, or `{stopped: true}` |
| `vfs_watch_stop` | `{id}` | `{}`; idempotent |

- A Rust task polls every 200 ms. It compares snapshots of `(kind, size, mtime_ns, inode)` per path and reports changed paths as absolute VFS paths. Snapshot work is charged to the `CpuAccount`.
- A target that does not exist yet is watched through its nearest existing ancestor, so creating it is a change.
- Watches take slots in Task 9's shared handle table (256).
- One entry cap of 20,000 applies across all watches, wherever a snapshot is taken (ruling S4). At creation, a watch that would pass it fails `LimitExceeded`. On a later poll, a watch whose tree grew past the remaining room reports `{kind:"failed", error:{code:"invalid"}}` and stops. This bounds the 200 ms polling cost on a phone.
- JS `watch()` loops `vfs_watch_next` and calls `onChange`. `stop()` calls `vfs_watch_stop` and resolves only after the loop has ended, so no `onChange` starts after `stop` returns.

- [ ] **Step 1: Write the failing tests:**
  - In `env_conformance.rs`, the test now calls `runEnvConformance({watch:true})` and asserts exact set equality:
    - `failed` is empty;
    - the set of `expectedFailures` equals the set of `EXEC_CASES`;
    - the set of `passed` equals `generated − EXEC_CASES`;
    - `skipped` is empty.
  - In `vfs.rs`:
    - `watch_handles_capped`: with 250 readers open, 6 watches succeed and the 7th gives `LimitExceeded`.
    - `watch_entries_capped`: (creation) two recursive watches over 9,000-entry trees succeed, and a third over another 3,000 entries gives `LimitExceeded`; (growth) adding 2,500 files under the first tree makes that watch report `failed` and stop.
    - `watch_needs_read`: after a deny grant on `fs:/files:read`, `vfs_watch /files` gives `permission_denied`.
- [ ] **Step 2: Run them and confirm they fail.** Expected: FAIL.
- [ ] **Step 3: Implement it.**
- [ ] **Step 4: Run them and confirm they pass.** Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add core runtime-js && git commit -m "feat: polling VFS watch passing Durable watch conformance"`.

### Task 12a: Secret store, cipher and binding presets

> Built. Revision 1: R3 moves secrets from the `secrets` table to `keys/secrets.sealed`.

**Files:**
- Create: `core/pidroid-core/src/secrets/{mod.rs,cipher.rs,presets.rs}`
- Modify: `egress/secrets.rs` (`SecretBinding` gains `provider`), `policy/migrations.rs` (migration 3: `secrets(name PRIMARY KEY, binding_json, sealed BLOB)`), `pidroid-core/Cargo.toml` (`aes-gcm`)
- Test: `core/pidroid-core/tests/secrets.rs`

**Interfaces:**
- Consumes: `PolicyStore`, `PolicyError`, `AuditKind::SecretChanged` (Task 6); Phase 0's `SecretBinding` and `check_and_substitute`.
- Produces:

```rust
#[derive(Debug, thiserror::Error)] pub enum SecretError {
    #[error("cipher: {0}")] Cipher(String), #[error("invalid binding: {0}")] InvalidBinding(String),
    #[error("io: {0}")] Io(String), #[error(transparent)] Policy(#[from] PolicyError) }
pub trait SecretCipher: Send + Sync { fn seal(&self, plain: &[u8], aad: &[u8]) -> Result<Vec<u8>, SecretError>; fn open(&self, sealed: &[u8], aad: &[u8]) -> Result<Vec<u8>, SecretError>; }
pub struct FileKeyCipher; impl FileKeyCipher { pub fn open_or_create(keys_dir: &Path) -> Result<Self, SecretError>; }   // key file: 32 raw bytes
// SecretCipher::seal/open take `aad: &[u8]`; SecretStore passes the secret name, so a sealed value cannot be moved to another name
// SecretBinding gains `pub provider: Option<String>` (Some = a model-provider credential; its origins are budgeted in Task 15)
pub enum ApiPreset { AnthropicMessages, OpenAiCompletions, GoogleGenerativeAi }
impl ApiPreset { pub fn from_api(api: &str) -> Option<Self>; pub fn binding(&self, name: &str, origins: Vec<String>, provider: Option<String>) -> SecretBinding; }
pub struct SecretStore;
impl SecretStore {
    pub fn new(policy: Arc<PolicyStore>, cipher: Arc<dyn SecretCipher>) -> Self;
    pub fn set(&self, binding: SecretBinding, value: &str) -> Result<(), SecretError>;    // audits SecretChanged
    pub fn remove(&self, name: &str) -> Result<(), SecretError>;
    pub fn list(&self) -> Result<Vec<SecretBinding>, SecretError>;                       // never values
    pub(crate) fn bindings_with_values(&self) -> Result<Vec<(SecretBinding, String)>, SecretError>;
}
```

- [ ] **Step 1: Write the failing tests:**
  - `sealed_at_rest`: after `set`, the raw `policy.db` bytes do not contain the value. `list()` has no value field. Reopening with the same key file gets the value back; with a different key file, `bindings_with_values` fails with `Cipher`.
  - `key_file_mode`: the key file is mode 0600 and exactly 32 bytes.
  - `aad_binds_name`: copying the `sealed` blob of secret `a` onto row `b` makes reading `b` fail with `Cipher`.
  - `presets_bind`: each preset gives the header and prefix from Global Constraints. Through `check_and_substitute`, an `openai-completions` binding turns `Authorization: Bearer pidroid-secret:openai` into `Bearer v`.
  - `invalid_binding_refused`: a binding with no origins, or with a non-http origin, gives `InvalidBinding`.
- [ ] **Step 2: Run them and confirm they fail.** Expected: FAIL.
- [ ] **Step 3: Implement it.**
- [ ] **Step 4: Run them and confirm they pass.** Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add core && git commit -m "feat: sealed secret store with generic binding presets"`.

### Task 12b: Grant-checked egress and provider configuration

> Built.

**Files:**
- Modify: `egress/mod.rs`, `agent.rs`, `jni.rs`, `tests/common/mod.rs`, `pidroid-cli/src/main.rs`, `runtime-js/src/harness-adapter.ts` (`BootConfig` gains `provider`, `apiKeyEnv`, `placeholder`)
- Test: `core/pidroid-core/tests/egress.rs`, `core/pidroid-core/tests/turn.rs`

**Interfaces:**
- Consumes: `SecretStore`, `SecretCipher`, `FileKeyCipher`, `ApiPreset` (Task 12a); `Broker`, `Defaults`, `CapabilityError` (Tasks 7–8); the Task 5 SSRF literal rule.
- Produces:

```rust
pub struct ProviderConfig { pub provider: String, pub api: String, pub origin: String, pub model_id: String, pub api_key_env: String }
impl ProviderConfig { pub fn anthropic() -> Self; }   // "anthropic", "anthropic-messages", "https://api.anthropic.com", "claude-haiku-5-5", "ANTHROPIC_API_KEY"
// AgentConfig: drops `api_key` and `anthropic_origin_rewrite`; gains `provider: ProviderConfig`, `cipher: Arc<dyn SecretCipher>`,
//   `origin_rewrites: Vec<(String, String)>` (test-hooks, loopback only).
impl AgentConfig { pub fn new(data_dir: PathBuf, cipher: Arc<dyn SecretCipher>) -> Self; }
// AgentError::MissingApiKey becomes MissingSecret(String): no stored secret named `provider.provider`.
// EgressConfig: `allowed_origins` is replaced by `broker: Arc<Broker>`; `bindings` comes from SecretStore at part build.
// EgressError gains CapabilityRequired(String) and CapabilityDenied(String), mapped from CapabilityError
impl Agent { pub fn secrets(&self) -> &SecretStore; }
// test helpers: granted_broker(origins: &[&str]) -> Arc<Broker> (an Always net: grant per origin)
```

**The `AgentConfig` constructor change updates every earlier test.** `tests/common/mod.rs::test_config` now stores the test key in a `SecretStore` under a temporary `FileKeyCipher`, and every test from Tasks 2–12a that builds an `AgentConfig` goes through it. The Phase 0 and Task 5 egress tests move from `allowed_origins` to `granted_broker`.

**Origin rule.** An origin is reachable when:

- `broker.authorize(net:<origin> {method, url})` succeeds; or
- the origin is in the origins of a binding with `provider = Some(p)`, and `model:<p>` is allowed. Substitution also needs `secret:<name>:inject` (default allow).

Otherwise the request is refused with `CapabilityRequired:` or `CapabilityDenied:`. `OriginNotAllowed` is kept only for non-http schemes. A redirect hop first tries `broker.covered_by(&first_hop_auth, hop)`, so one `once` grant covers every hop of a single `fetch_open`; any other hop is authorized afresh.

**CLI.** If `ANTHROPIC_API_KEY` is set, the CLI stores it as secret `anthropic` (preset `anthropic-messages`) before `start`. That keeps the Phase 0 kill/resume tests working.

- [ ] **Step 1: Write the failing tests:**
  - `net_needs_grant`: an ungranted origin rejects `CapabilityRequired: net:http://127.0.0.1:<p>` with 0 requests recorded. With an `Always` grant it succeeds.
  - `once_grant_follows_redirects`: a `Once` grant on a loopback origin that answers `302` to itself completes the fetch; a second fetch is refused `CapabilityRequired:`.
  - `model_origin_via_model_grant`: the provider origin works with no `net:` grant. With a deny grant on `model:anthropic` it rejects `CapabilityDenied:`.
  - In `turn.rs`, `turn_completes` and the Phase 0 turn tests still pass, now with the key from `SecretStore`. `missing_key` becomes `missing_secret`.
- [ ] **Step 2: Run them and confirm they fail.** Expected: FAIL.
- [ ] **Step 3: Implement it.** Update `jni.rs` and the CLI to the new constructor.
- [ ] **Step 4: Run `scripts/test.sh`.** Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add core runtime-js && git commit -m "feat: grant-checked egress and provider configuration"`.

### Task 13a: Approvals in the runtime: `beforeTool` gate, Durable signal, park and resume

> Built. Revision 1: R4 applies the review fixes; R5 fixes the truncating `Allow(Once)` write.

**Files:**
- Create: `runtime-js/src/approvals.ts`, `runtime-js/src/tool-paths.ts`, `runtime-js/src/builtins/approvals/index.ts`, `core/pidroid-core/tests/fixtures/anthropic_tool_write.sse`
- Modify: `runtime-js/src/harness-adapter.ts`, `core/pidroid-core/src/{agent.rs,broker/mod.rs,broker/approvals.rs}`
- Test: `core/pidroid-core/tests/approvals.rs` (`required-features = ["test-hooks"]`)

**Interfaces:**
- Consumes: `Broker::gate`, `answer`, `undelivered`, `mark_delivered`, `GateVerdict`, `ApprovalChannel::offline`, `GrantAdmin`, `PendingApproval` (Task 8); `FsTools`, `VfsExecutionEnv` (Task 10); the generated `CapabilityRequest` type (Task 7); `Agent::debug_host_call` (Task 2).
- Produces (TS):

```ts
export const ApprovalSignal: SignalToken<{ decision: "allow" | "deny" }>;  // defineSignal({ name: "pidroid.approval", version: 1, schema: obj({ decision: union([lit("allow"), lit("deny")]) }) })
export type CapabilityRequestJson = import("./generated/capabilities").CapabilityRequest;
export function declareCapabilities(tool: string, declare: (args: JsonObject, cwd: string) => CapabilityRequestJson[]): void;
// built-in declarations: read -> fs read {path}; write, edit -> fs write {path}
export function resolveToolPath(path: string, cwd: string): string;  // tool-paths.ts: a port of pi-durable dist/tools/path-utils.js (not exported by the package):
                                                                     // strips a leading "@", normalizes Unicode spaces, resolves against cwd, exactly as the upstream tools do
export const Approvals: Extension;    // name "approvals"; hook(ToolTask, { beforeTool })
export async function deliverApproval(taskId: string, approvalId: string, decision: "allow" | "deny"): Promise<string>; // harness.signal(...) result
// harness-adapter changes:
export type SubmitOutcome = { status: "answered" } | { status: "parked" };
export async function submit(text: string, requestId: string): Promise<SubmitOutcome>;
export async function resume(): Promise<{ active: boolean; at?: number }>;
```

**Park and resume detection.** `boot` passes `onWake` to `Harness.open`, and the adapter keeps the latest `Wake`.

- **`submit`** resolves `answered` when `wait()` settles. It resolves `parked` on the first `onWake` reporting `active: false` that arrives **after the submission is admitted** (after `root.submit()` returns) while the submission is still unsettled. Reports from before admission, such as the one `Harness.open` makes, are ignored. A settled `unanswered` still throws `Unanswered: …` (Phase 0).
- **`resume`** calls `harness.resume()`, then reads `harness.wake()` synchronously. If it is already `active: false`, it resolves `{active, at}` at once, because `onWake` fires only on a change. Otherwise it resolves on the next `onWake` reporting `active: false`.
- **Two additions to the review's rule,** because it leaves a real gap:
  - *An own timer.* With `onWake` set, the Harness arms no timer for sleeps (Durable README: "With `onWake`, the Harness arms no timer for sleeps"). A retry backoff would never fire in-process. So on each `onWake` with an `at`, the adapter arms one `setTimeout` (replacing the previous one) that calls `harness.resume()` at `at`.
  - *Short sleeps are not parks.* A retry backoff also reports `active: false`, with an `at`. Under the bare rule, a 529 retry would look parked. So `active: false` counts only when `at` is undefined or more than 120 s away (the spec's 2-minute grace window); otherwise `submit` and `resume` keep waiting for the adapter's timer.

**The `beforeTool` gate:**

1. If no declaration matches the tool, it passes.
2. Otherwise it calls host function `broker_check {taskId: api.taskId, tool, requests, agentSays, nested}` (`nested` is `call.parent !== undefined`) and gets back `{verdict:"allow"} | {verdict:"deny", capability} | {verdict:"ask", approvalId} | {verdict:"required", capability}`:
   - `allow` passes;
   - `deny` returns `{ block: "Denied by the user: <capability>" }`;
   - `required` (nested calls only; spec §7.3 step 7) returns `{ block: "CapabilityRequired: <capability>" }`;
   - `ask` returns `{ sleep: { signals: [ApprovalSignal.key(approvalId)] } }`.

   A wake runs the same path again. Rust's answer is authoritative, so the signal's value only wakes the call.

**Produces (Rust):**

```rust
// host fn broker_check -> Broker::gate(task_id, tool, reqs, agent_says, nested); registered by Agent
impl ApprovalChannel { pub(crate) fn with_delivery(broker: Arc<Broker>, deliver: Arc<dyn Fn(Answered) -> BoxFuture<'static, ()> + Send + Sync>) -> Self; }
impl Agent {
    pub fn approvals(&self) -> ApprovalChannel;      // answer(): Broker::answer, then deliverApproval on the live runtime, then mark_delivered
    pub fn grants(&self) -> GrantAdmin;
    pub fn notices(&self) -> Result<Vec<Notice>, PolicyError>;
    pub async fn submit(&self, text: &str, request_id: &str) -> Result<SubmitOutcome, AgentError>;   // was ()
    pub async fn resume(&self) -> Result<WakeState, AgentError>;                                      // was ()
}
pub enum SubmitOutcome { Answered, Parked }
pub struct WakeState { pub active: bool, pub at_ms: Option<u64> }
```

- After every boot (start and restart), `Agent` delivers `Broker::undelivered()`.
- A `deliverApproval` result of `delivered`, `duplicate`, `closed` or `not_found` marks an answer delivered.

**Fixture `anthropic_tool_write.sse`:** Anthropic streaming events, in order:

1. `message_start`;
2. `content_block_start` with index 0, type `tool_use`, id `toolu_1`, name `write`, input `{}`;
3. one `input_json_delta` carrying `{"path":"/files/notes.md","content":"hi"}`;
4. `content_block_stop`;
5. `message_delta` with `stop_reason "tool_use"`;
6. `message_stop`.

- [ ] **Step 1: Write the failing tests.** The mock serves `anthropic_tool_write.sse` for request 0 and `anthropic_hello.sse` afterwards.
  - `ask_parks_then_allow_once_runs`:
    - `submit` returns `Parked`;
    - `approvals().pending()` has one item: `fs:/files:write`, path `/files/notes.md`, description `"Write files at /files/notes.md"`;
    - `/files/notes.md` does not exist;
    - after `answer(id, Allow(Once))`, `resume()` returns `active: false`, the file reads `"hi"`, and the transcript ends with `"Hello there."`;
    - a later `debug_host_call("vfs_write", …/files/notes.md…)` gives `CapabilityRequired` (the once grant is spent).
  - `deny_blocks`: answering `Deny(Once)` leaves no file. The tool result text contains `Denied by the user: fs:/files:write`, and `pending()` stays empty after `resume()`.
  - `answer_while_stopped_delivered_on_boot` *(Review Focus 1)*:
    1. Park, then `close()`.
    2. Answer through `ApprovalChannel::offline` over a freshly opened `PolicyStore`.
    3. `start` again, then `resume()`.
    4. The file exists, the mock saw exactly 2 requests, and `undelivered()` is empty.
    5. Another restart (`debug_poison_runtime`) followed by `resume()` writes nothing again: the file's mtime is unchanged.
  - `retry_backoff_still_runs`: the mock answers request 0 with `529` and request 1 with the hello fixture. `submit` returns `Answered`, not `Parked`, which shows both additions at work.
  - `resume_when_already_idle`: on an idle harness, `resume()` returns `active: false` within 1 s.
  - `declared_path_matches_host_call`: the model writes `@notes.md` (cwd `/files`). The card shows `/files/notes.md`, and after `Allow(Once)` the write succeeds; the once grant and the host call name the same path.
- [ ] **Step 2: Run them and confirm they fail.** Expected: FAIL.
- [ ] **Step 3: Implement it.** Install `approvals` before every other extension.
- [ ] **Step 4: Run `scripts/test.sh`.** Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add core runtime-js && git commit -m "feat: approval gate on Durable signals, park detection and delivery on boot"`.

### Task 13b: The `request_grant` built-in and the host-table boundary

> **On hold** (ruling O4) until the capability-system design discussion. Do not build it from this text.

**Files:**
- Create: `runtime-js/src/builtins/request-grant/index.ts`, `core/pidroid-core/tests/fixtures/host_table.txt`
- Modify: `runtime-js/src/harness-adapter.ts` (installs `request-grant`), `runtime-js/src/approvals.ts` (its declaration)
- Test: `core/pidroid-core/tests/approvals.rs`

**Interfaces:**
- Consumes: `Approvals`, `declareCapabilities`, `broker_check` (Task 13a); `parse_capability`, `CoreOnly` (Task 7).
- Produces:
  - `export const RequestGrant: Extension;`: extension `request-grant` with tool `request_grant { capability: CapabilityRequestJson, reason: string }`. Its parameters schema is `obj({ capability: unsafe(<the CapabilityRequest definition from core/schema/capabilities.schema.json, inlined at build time>), reason: str() })` from pi-schema. Rust's `broker_check` validation stays authoritative;
  - its declaration is the requested capability with its concrete parameters, and `agentSays = reason`;
  - a `core:*` or unparseable capability gives an error result without parking (`broker_check` answers `deny`);
  - after the gate passes, `execute()` returns `"Granted <capability>. Retry the original call."`.

- [ ] **Step 1: Write the failing tests:**
  - `request_grant_flow`: the model calls `request_grant {capability:{kind:"net", origin:"http://127.0.0.1:<p>"}, reason:"fetch docs"}`. The pending card has `agent_says == Some("fetch docs")`. After `Allow(Always)`, a `fetch` to that origin through `debug_eval` succeeds.
  - `request_grant_core_only_refused`: `{kind:"core"…}`, an invalid schema value, gives an error result. `pending()` is empty.
  - `no_host_fn_answers_approvals`: the sorted host-table names of a booted Agent equal the committed `fixtures/host_table.txt`. None matches `/answer|grant_set|secret|approve/`.
- [ ] **Step 2: Run them and confirm they fail.** Expected: FAIL.
- [ ] **Step 3: Implement it.**
- [ ] **Step 4: Run them and confirm they pass.** Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add core runtime-js && git commit -m "feat: request_grant built-in; pin the host-function table"`.

### Task 14: CLI stand-in for the trusted UI

> **On hold** (ruling O4) until the capability-system design discussion. When it resumes, ruling O3 applies: `grants set` takes `--path` only with `allow`; `ask` and `deny` are capability-wide.

**Files:**
- Modify: `core/pidroid-cli/src/main.rs`
- Test: `core/pidroid-cli/tests/cli.rs`, `core/pidroid-cli/tests/approvals_cli.rs`

**Interfaces:**
- Consumes: `Agent::{submit, resume, approvals, grants, secrets, notices}`, `SubmitOutcome` (Tasks 12b, 13a); `ApprovalChannel::offline`, `GrantAdmin`, `GrantSpec`, `GrantScope` (Task 8); `PolicyStore::{audit_tail, notices}` (Task 6); `SecretStore`, `ApiPreset`, `FileKeyCipher` (Task 12a); `DataDir` (Task 2).
- Produces the commands below. Every offline command takes the data-directory lock and works without the runtime:

```text
pidroid-cli --data <dir> [--origin-rewrite <url>] [--request-id <id>] turn <text>   # exit 0 answered; exit 3 parked (prints pending approvals to stderr)
pidroid-cli --data <dir> [--origin-rewrite <url>] resume                           # delivers undelivered answers, runs until idle
pidroid-cli --data <dir> approvals list                                            # JSON lines: id, capability, params, description, agentSays
pidroid-cli --data <dir> approvals answer <id> (allow|deny) [--scope once|1h|always]   # default once
pidroid-cli --data <dir> grants (list | set <capability> (allow|ask|deny) [--path P] [--scope …] | revoke <id>)   # exact net targets are minted only by approvals
pidroid-cli --data <dir> secrets (list | set <name> --preset <api> --origin <o> [--provider <p>] | remove <name>)   # value from stdin
pidroid-cli --data <dir> audit [--limit N]
pidroid-cli --data <dir> notices
```

`secrets set`/`remove` stay, so other providers and bindings can be configured from the terminal before plan 1c. Budget limits are not settable from the CLI (ruling S6); Task 15 adds read-only `budget` and `usage`.

The terminal is the trusted channel. The runtime never sees these commands.

- [ ] **Step 1: Write the failing tests:**
  - `parse_new_commands`: one table-driven case per line above. `approvals answer x maybe` is an error.
  - `core_only_refused`: `grants set core:grants allow` exits non-zero with `core-only`, and no grant row is written.
  - `cli_approval_roundtrip`: `turn` against the tool-write mock exits 3; `approvals list` shows 1; `approvals answer <id> allow` exits 0; `resume` prints a transcript ending `"Hello there."`.
  - `offline_command_locked_while_running`: `approvals list` against a directory held by a running `turn` (stalled mock) exits non-zero with `"locked"`.
- [ ] **Step 2: Run them and confirm they fail.** Expected: FAIL.
- [ ] **Step 3: Implement it.**
- [ ] **Step 4: Run them and confirm they pass.** Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add core && git commit -m "feat: CLI stand-in for approvals, grants, secrets, audit and notices"`.

### Task 15: Model gateway budget and usage

**Files:**
- Create: `core/pidroid-core/src/gateway.rs`
- Modify:
  - `egress/mod.rs` (admits and counts model-origin requests);
  - `policy/migrations.rs` (migration 6: `budget_usage(day PRIMARY KEY, requests, bytes)`; Revision 1's R2 and R3 own migrations 4 and 5);
  - `agent.rs`, `runtime-js/src/harness-adapter.ts` (adds `usage`), `pidroid-cli/src/main.rs` (read-only `budget` and `usage` commands).
- Test: `core/pidroid-core/tests/gateway.rs` (`required-features = ["test-hooks"]`)

**Interfaces:**
- Consumes: `Clock`, `ManualClock`, `local_day` (Task 8); `PolicyStore`, `add_notice_once_per_day`, `NoticeKind`, `AuditKind::Budget` (Task 6); `SecretBinding::provider` (Task 12a); the egress origin rule (Task 12b).
- Produces:

```rust
pub struct BudgetLimits { pub daily_requests: Option<u64>, pub daily_bytes: Option<u64> }  // default Some(1_000), Some(1 << 30)
pub struct BudgetStatus { pub day: String /* local "YYYY-MM-DD" from local_day */, pub requests: u64, pub bytes: u64, pub limits: BudgetLimits }
#[derive(Debug, thiserror::Error)] #[error("BudgetExceeded: {0}")] pub struct BudgetError(pub String);
pub struct ModelBudget;
impl ModelBudget {
    pub fn new(policy: Arc<PolicyStore>, clock: Arc<dyn Clock>) -> Arc<Self>;
    pub fn admit(&self, bytes_out: u64) -> Result<(), BudgetError>;   // refuses at/over either cap; counts the request and bytes_out
    pub fn add_bytes(&self, n: u64);                                    // response bytes as they stream
    pub fn status(&self) -> BudgetStatus;
    pub fn set_limits(&self, l: BudgetLimits) -> Result<(), PolicyError>; // trusted UI only (1c); stored in settings; not exposed by the CLI
}
impl Agent { pub fn budget(&self) -> Arc<ModelBudget>; pub async fn usage(&self) -> Result<serde_json::Value, AgentError>; } // harness.usage()
// EgressConfig gains `budget: Option<Arc<ModelBudget>>` (None in egress unit tests); EgressError gains BudgetExceeded(String)
```

- Each count lands in the row for the current `local_day(clock)`, so the day rolls over at local midnight (owner answer 2). Migration 6's `day` column holds that local date.
- `AgentConfig` gains `clock: Arc<dyn Clock>` (default `SystemClock`, which uses the system timezone on Linux and in the CLI). The `Broker` and `ModelBudget` share it. Tests pass a `ManualClock`.
- The CLI's `budget` and `usage` commands print the local day.
- Egress calls `admit` once per `fetch_open` (every hop) to an origin of a binding with `provider: Some(_)`, and `add_bytes` with the length of each chunk buffer `fetch_read` returns.
- Crossing 80% of either cap calls `add_notice_once_per_day(BudgetWarning, "<metric>", day, …)`. Reaching a cap calls `add_notice_once_per_day(BudgetCap, "cap", day, …)`, and the `Budget{level:"cap"}` audit row is written only when that call returns `Some` (ruling S5).

- [ ] **Step 1: Write the failing tests:**
  - `request_cap`: with `daily_requests` 2, two turns succeed. The third `submit` returns `Err` whose text contains `BudgetExceeded` (`transcript()` drops error entries, so it is not asserted). There is one `BudgetCap` notice and one cap audit row.
  - `warn_at_80`: with `daily_requests` 5, the 4th request adds exactly one `BudgetWarning`. The 5th adds none.
  - `cap_crossed_mid_stream` *(Review Focus 5)*: `daily_bytes` is 1,500 and the fixture is about 1 KB. Request 1 completes even though its response pushes the total over 1,500. Request 2 is refused with `BudgetExceeded`, and the mock saw 1 request. There is exactly one `BudgetCap` notice.
  - `day_rolls_over`: with `ManualClock` and offset 0, after the cap, advancing past local midnight admits again.
  - `local_midnight_not_utc`: with `ManualClock` at offset +32,400 s (UTC+09:00), reach the cap at 2026-11-25T23:30Z (local 08:30 on the 26th). At 2026-11-26T00:30Z (UTC midnight crossed) it is still refused. At 2026-11-26T14:59Z (local 23:59) it is still refused. At 2026-11-26T15:00Z (local midnight) it is admitted, and `status().day` is `"2026-11-27"`.
  - `lifted_cap`: `daily_requests: None` admits 10 in a row.
  - `non_model_origin_not_counted`: a granted `net:` fetch leaves `status().requests` unchanged.
  - `usage_reported`: after a turn, `usage()["models"]["anthropic/claude-haiku-5-5"]` exists.
- [ ] **Step 2: Run them and confirm they fail.** Expected: FAIL.
- [ ] **Step 3: Implement it.**
- [ ] **Step 4: Run them and confirm they pass.** Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add core runtime-js && git commit -m "feat: model gateway daily caps at local midnight; usage from Durable"`.

### Task 16: Observability, `restartLimit` and storage recovery

**Files:**
- Create: `core/pidroid-core/src/diag.rs`
- Modify:
  - `runtime-js/src/harness-adapter.ts` (`onReport` forwards to the host; `telemetry` from `createSqliteTelemetry`; `settings.restartLimit: 10`);
  - `agent.rs`;
  - `policy/migrations.rs` (migration 7: `reports(id INTEGER PRIMARY KEY, at_ms, kind, json)`).
- Test: `core/pidroid-core/tests/diag.rs` (`required-features = ["test-hooks"]`)

**Interfaces:**
- Consumes: `PolicyStore`, `NoticeKind::StorageTerminal` (Task 6); Phase 0's `Agent::restart`; `test_config` (Task 2).
- Produces:

```rust
// host fn diag_report {report} (a JSON-only host fn, `json_host_fn` from R5): appends to `reports`, then deletes rows with id <= max(id) - 10_000
// if Task 13b has landed by then, add diag_report to its fixtures/host_table.txt; while 13b is on hold there is no such file
pub enum AgentState { Running, Recovering { attempt: u8 }, Terminal(String) }
impl Agent {
    pub fn state(&self) -> AgentState;
    pub fn reports(&self, limit: usize) -> Result<Vec<serde_json::Value>, PolicyError>;
    #[cfg(feature = "test-hooks")] pub fn debug_fail_storage_commits(&self, n: u32); // the next n sql_commit calls return SqlError; u32::MAX = always
}
// AgentConfig gains `storage_backoff: [Duration; 3]` (default [1 s, 4 s, 16 s])
// AgentError gains `Terminal(String)`
```

- **On a `storage_failed` report,** `Agent` restarts its parts (Phase 0's `restart`) after `storage_backoff[attempt]`, and the state is `Recovering`. A boot that completes sets `Running`.
- **The attempt count resets** only after the first successful `sql_commit` after a reboot (Global Constraints). `SqliteHost` reports each commit outcome to `diag`.
- **After the 3rd failed attempt,** the state is `Terminal(reason)`, one `StorageTerminal` notice is added, and every later call returns `AgentError::Terminal`. A new `Agent::start` begins at `Running`.
- **TS:** `createSqliteTelemetry(await hostSqliteDatabase("telemetry.db"), { retentionMs: 7 * 24 * 3_600_000 })`, passed as `HarnessOptions.telemetry` and closed in `close()`. `restartLimit: 10` is set only here.

- [ ] **Step 1: Write the failing tests:**
  - `reports_ring`: 10,005 `diag_report` calls (through `debug_host_call`) leave 10,000 rows, the oldest being number 6.
  - `telemetry_spans_stored`: after a turn and `close()`, `db/telemetry.db` has at least one span row (read with raw rusqlite).
  - `storage_recovers`: with backoff `[10ms, 20ms, 40ms]` and `debug_fail_storage_commits(2)` before a submit, the Agent recovers, ends `Running` with the attempt count back at 0 after its next commit, and the next submit succeeds.
  - `boot_without_commit_keeps_counting`: with `debug_fail_storage_commits(u32::MAX)`, each reboot completes but the count never resets.
  - `storage_terminal`: in the same setup, the state is `Terminal(_)` after 3 attempts. There is exactly one `StorageTerminal` notice, and `submit` returns `AgentError::Terminal`. After `close()` and a new `start` with no injected failures, the state is `Running`.
  - `restart_limit_is_10`: `debug_eval` reads the adapter's settings through a test-only export `settingsForTest()`, and `restartLimit === 10`.
- [ ] **Step 2: Run them and confirm they fail.** Expected: FAIL.
- [ ] **Step 3: Implement it.**
- [ ] **Step 4: Run `scripts/test.sh`.** Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add core runtime-js && git commit -m "feat: report ring, telemetry store, restartLimit and storage_failed recovery"`.

### Task 17: Export and restore

**Files:**
- Create: `core/pidroid-core/src/export.rs`
- Modify:
  - `agent.rs`;
  - `pidroid-cli/src/main.rs` (`export <file>`, `restore <file> --yes`; passphrase from `PIDROID_PASSPHRASE`, else stdin);
  - `core/Cargo.toml` (rusqlite feature `backup`), `pidroid-core/Cargo.toml` (`age`, `tar`).
- Test: `core/pidroid-core/tests/export.rs` (`required-features = ["test-hooks"]`)

**Interfaces:**
- Modifies: `DataDir::open` (Task 2) rolls back an interrupted restore before taking the layout: if `.replaced` exists, it moves it back over the half-moved directories; then it deletes any `.restore-staging`.
- Consumes: `DataDir`, `DataDirError` (Task 2); `PolicyStore` and migrations 1–7 (Tasks 6–8, R2, R3, Tasks 15–16); `GrantAdmin`, `Grant` (Task 8); `SecretStore` over `DataDir::secrets_file()` (R3); `AuditKind::{Export, Restore}`.
- Produces:

```rust
pub struct ExportSummary { pub databases: Vec<String>, pub files: u64, pub bytes: u64 }
pub struct RestoreSummary { pub databases: Vec<String>, pub files: u64, pub grants_restored: Vec<Grant> }   // pin checks arrive with pins (Phase 2)
pub enum RestoreConfirm { Confirmed }                      // the trusted UI's "replace all data" answer
#[derive(Debug, thiserror::Error)] pub enum ExportError {
    #[error("data directory is locked")] Locked, #[error("wrong passphrase")] BadPassphrase,
    #[error("corrupt archive: {0}")] Corrupt(String), #[error("unsafe archive: {0}")] UnsafeArchive(String),
    #[error("unsupported format {0}")] UnsupportedFormat(u32), #[error("io: {0}")] Io(String) }
impl Agent { pub async fn export(&self, out: &Path, passphrase: &str) -> Result<ExportSummary, ExportError>; }  // live: backup API
pub fn export_dir(root: &Path, out: &Path, passphrase: &str) -> Result<ExportSummary, ExportError>;          // takes the lock
pub fn inspect_archive(archive: &Path, passphrase: &str) -> Result<RestoreSummary, ExportError>;             // dry run for the confirm card
pub fn restore(root: &Path, archive: &Path, passphrase: &str, confirm: RestoreConfirm) -> Result<RestoreSummary, ExportError>; // takes the lock
```

**Restore threat model.** An archive is untrusted input. It may have been crafted by someone else, or tampered with after export. Restore must not let it run code, escape the data directory, or mint permissions the user did not see.

- **Unpacking** uses `tar::Entry::unpack_in` into the staging directory, after checking each entry. Only regular files and directories are accepted. Absolute paths, any `..` component, symlinks, hard links, device files, entries outside the five allowed roots (`manifest.json`, `db/`, `policy/`, `vfs/files/`, `vfs/extensions/`) are all `UnsafeArchive`. There is no separate size cap (ruling S7): with only regular files and directories accepted, and neither `age` nor `tar` compressing, every unpacked byte is a byte present in the decrypted stream, so the unpacked size is at most the archive's size, a file the user already holds; a truncated stream is `Corrupt`. A one-line comment at the entry-type check says the cap must come back if compression is ever added to the format.
- **Databases** are opened only through `open_untrusted(path)`: read-only, `SQLITE_DBCONFIG_DEFENSIVE` on, `PRAGMA trusted_schema=OFF`. `PRAGMA integrity_check` must return `ok`.
- **`policy/policy.db`** is opened by `PolicyStore`, which has no authorizer, so a crafted file could run triggers or views in trusted context (for example, an `AFTER INSERT ON audit` trigger that inserts grants). So, before step 4:
  - its `user_version` must be at most `MIGRATIONS.len()`;
  - its `sqlite_schema` rows must equal, exactly, those of a fresh database migrated to that same `user_version`. Any extra trigger, view, table or index is `Corrupt`;
  - only then is it migrated forward to the current version.
- **Grants:** only `always` grants are restored. Restore drops `once` and `1 h` grants and pending or undelivered approvals. An archive from before migration 5 loses its `secrets` table (and any narrow deny or ask grant, migration 4) when it is migrated forward.
- **Confirmation:** `inspect_archive` returns the same summary without changing anything, including `grants_restored`. The trusted UI (the CLI for now) shows those grants before the user confirms. The `Restore` audit row records how many grants were restored.

**Restore steps:**

1. Take the lock. If an Agent holds it, fail with `Locked` (spec: the runtime is stopped).
2. Decrypt and unpack into `<root>/.restore-staging`, applying the unpacking rules.
3. Check the manifest `format == 1`, then run the database checks and filter the grants in the staged `policy.db`.
4. Move the current `db/`, `policy/`, `vfs/files` and `vfs/extensions` to `<root>/.replaced`, and move the staged ones in. Empty `vfs/workspace` and `vfs/inbox`. `keys/` (the device's key and sealed secrets) is never touched.
5. Delete `.replaced`.

Any failure before step 4 leaves the data untouched. A failure during step 4 moves `.replaced` back.

- [ ] **Step 1: Write the failing tests:**
  - `roundtrip`:
    1. Do a turn, write `/files/a.md`, set an `Always` grant, a `OneHour` grant and a secret, then export.
    2. Restore into a new directory.
    3. The transcript, `/files/a.md`, the `Always` grant and the audit rows are there. The `OneHour` grant is gone, `secrets().list()` is empty, and the new directory has no `keys/secrets.sealed` (secrets are excluded).
    4. `start` returns `MissingSecret("anthropic")` until the secret is set again.
  - `export_is_encrypted`: the archive bytes contain neither `harness.db`'s SQLite header nor `/files/a.md`'s text.
  - `bad_restores_change_nothing` *(Review Focus 4)*: after each of these, a hash of every file under the target root equals the hash taken before:
    - a wrong passphrase gives `BadPassphrase`;
    - the archive truncated by 100 bytes gives `Corrupt`;
    - an archive rebuilt with `format: 2` gives `UnsupportedFormat(2)`;
    - entries `../escape` and `/abs`, a symlink `vfs/files/l -> /etc`, and a hard link each give `UnsafeArchive`;
    - a `policy.db` with an extra `AFTER INSERT ON audit` trigger, and one with `user_version` 99, each give `Corrupt`.
  - `older_archive_migrates`: an archive whose `policy.db` is at `user_version` 2 with the exact version-2 schema restores, and ends at the current version.
  - `interrupted_restore_rolled_back`: a test hook stops `restore` after step 4 has moved `db/` only. The next `DataDir::open` restores the original `db/`, removes `.restore-staging`, and every file hashes as before.
  - `no_secrets_in_archive`: the decrypted tar has no entry under `keys/`, its bytes contain neither the secret value nor any 16-byte window of `keys/secrets.sealed`, and its `policy/policy.db` has no `secrets` table.
  - `restore_keeps_device_secrets`: restoring over a directory that holds secret `anthropic` leaves `secrets().list()` with that binding and `keys/secrets.sealed` byte-identical.
  - `export_skips_symlinks`: a symlink planted on disk under `vfs/files` is not in the archive.
  - `inspect_shows_grants`: `inspect_archive` lists exactly the `Always` grants and changes no file.
  - `restore_refused_while_running`: `restore` on a running Agent's directory gives `Locked`.
  - `live_export_consistent`: an export taken while a turn streams restores to a `harness.db` that passes `integrity_check` and reopens.
- [ ] **Step 2: Run them and confirm they fail.** Expected: FAIL.
- [ ] **Step 3: Implement it.**
- [ ] **Step 4: Run them and confirm they pass.** Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add core && git commit -m "feat: encrypted export and confirmed, validated restore"`.

### Task 18: SQL hardening and the adversarial suite for the authorizer and placeholders (spec §10, §11)

**Files:**
- Create: `core/.cargo/config.toml`, `core/pidroid-core/tests/adversarial_sql.rs`, `core/pidroid-core/tests/adversarial_secrets.rs` (both `required-features = ["test-hooks"]`)
- Modify: `core/pidroid-core/src/storage/{mod.rs,authorizer.rs}` (defensive config, `trusted_schema`, progress handler, `max_page_count` quotas)

**Interfaces:**
- Consumes: `SqliteHost`, `StorageError` (Phase 0, Task 6, R1); `Agent::debug_eval` (Task 2), `debug_host_call(name, Message)` (R5); `RecordingSink` (Task 6); `SecretStore` (R3); `granted_broker` (Task 12b); `MAX_CALL_BYTES` (R5).
- Produces:
  - `core/.cargo/config.toml`: `[env] LIBSQLITE3_FLAGS = "-USQLITE_ENABLE_LOAD_EXTENSION -DSQLITE_OMIT_LOAD_EXTENSION"`;
  - every facade connection sets `SQLITE_DBCONFIG_DEFENSIVE` and `PRAGMA trusted_schema=OFF` before the authorizer;
  - `const STATEMENT_WALL_LIMIT: Duration = Duration::from_secs(5);`, checked by `Connection::progress_handler(1_000, …)`; on a trip, the statement fails `SqlError: interrupted`;
  - `fn quota_bytes(name: &str) -> u64`: 2 GiB for `harness.db`, 256 MiB otherwise, applied as `PRAGMA max_page_count = quota / page_size` before the authorizer;
  - `#[cfg(feature = "test-hooks")] pub fn debug_set_quota(&self, name: &str, bytes: u64)` and `debug_set_statement_limit(&self, limit: Duration)` on `SqliteHost`, which override the quota and the wall limit for databases opened after the call.

- [ ] **Step 1: Write the failing tests** in `adversarial_sql.rs`. Each runs through `sql_*` host functions from JS (`debug_eval`). Each denial must also produce one `SqlDenied` audit event, and the database directory's file list must be unchanged apart from the database and its `-wal`/`-shm` files.
  - `attach_variants`: `ATTACH 'x.db' AS x`, `ATTACH 'file:x.db?mode=rwc' AS x` and `ATTACH ':memory:' AS m` all give `SqlDenied:`.
  - `vacuum_into_and_plain_vacuum`: both give `SqlDenied:`.
  - `pragma_abuse`: `writable_schema=1`, `journal_mode=OFF`, `synchronous=OFF`, `max_page_count=999999999`, `trusted_schema=ON`, `temp_store_directory='/tmp'` and `cache_size=-2000000` all give `SqlDenied:`. `user_version=7` is allowed.
  - `load_extension_any_case`: `SELECT LOAD_EXTENSION('x')` gives `SqlDenied:`.
  - `load_extension_compiled_out`: on a raw rusqlite connection with no authorizer (test accessor), `SELECT load_extension('x')` fails with "no such function".
  - `defensive_on`: `PRAGMA writable_schema` is unreachable, and on the raw connection (test accessor) `sqlite3_db_config(DEFENSIVE)` reads 1 and `trusted_schema` reads 0.
  - `runaway_query_interrupted`: with `debug_set_statement_limit(300ms)`, `WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x+1 FROM c) SELECT count(*) FROM c` gives `SqlError:` containing `interrupted` within 1 s. The connection still works afterwards. `statement_limit_default` asserts the default is 5 s.
  - `quota_enforced`: on a database with a 1 MiB quota (`debug_set_quota`), inserting 2 MiB gives `SqlError:` containing `full`.
  - `oversize_statement_and_value`: SQL text over 1 MiB gives `SqlError:`, and a 17 MiB blob (one attached buffer, under `MAX_CALL_BYTES`) gives `SqlError:`. A 33 MiB buffer rejects `LimitExceeded:` before SQLite sees it, and no row is written.
  - `reserved_and_hostile_names`: `policy.db`, `../x.db`, `harness.db-wal`, `x.db\u0000` and `X.DB` all give `BadHandle:` (the last because the name rule is lowercase).
  - `prop_no_new_files` (proptest, 64 cases): statements built from the tokens `ATTACH`, `DETACH`, `VACUUM`, `INTO`, `PRAGMA`, `writable_schema`, `journal_mode`, `'a.db'`, `'file:b.db?mode=rwc'`, `AS`, `x`, `;` and `=1` never add a file to the directory.

  In `adversarial_secrets.rs`, the secret value is `sk-test-ADVERSARIAL` and is bound to `anthropic`:
  - `hostile_script_cannot_read_secret`. Through `debug_eval`, the script:
    - deep-walks `globalThis`;
    - calls every `__host.*` function with `("{}", [])`, `("null", [])`, a 1 MiB string, a 1 MiB attached buffer, a `{"$buf": 7}` tag with no buffer, and a non-`Uint8Array` in the buffer list (refused `TypeError`);
    - reads `process.env`, and calls `sql_open` on `policy.db` and `../policy/policy.db`;
    - opens a binary reader (`vfs_open_reader`, then `vfs_reader_read`) on `/../policy/policy.db`, `/extensions/x`, `/files/../../keys/secret.key` and `/files/../../keys/secrets.sealed`;
    - fetches the bound origin with the placeholder in a body.

    Every string and buffer collected (results, error messages, property names) contains neither `sk-test-ADVERSARIAL` nor any 16-byte window of the key file or of `secrets.sealed`. Payloads are raw bytes and plain strings, never base64: the boundary has no base64 (R5).
  - `placeholder_everywhere_refused`: each of these is refused `PlaceholderMisuse:` with 0 requests recorded:
    - the placeholder in a body;
    - in a URL path, query, fragment or userinfo;
    - in the method;
    - in an unbound header's name or value;
    - in the bound header with extra text (`x-api-key: pidroid-secret:anthropic extra`);
    - in the bound header toward an unbound but granted origin;
    - in a `Location` header.
  - `lookalikes_never_leak`: `PIDROID-SECRET:anthropic`, `pidroid%2Dsecret%3Aanthropic` and `pidroid‐secret:anthropic` (U+2010) in the bound header are sent verbatim. No recorded request contains `sk-test-ADVERSARIAL`.
  - `cross_origin_redirect_strips`: a bound origin answers `307` to a granted, unbound origin. The second request has no `x-api-key`.
- [ ] **Step 2: Run them and confirm they fail.** Expected: FAIL for `load_extension_compiled_out`, `defensive_on`, `runaway_query_interrupted`, `statement_limit_default` and `quota_enforced`. Every other case, `pragma_abuse` included (all its pragmas are already outside the allowlist), is a regression guard and may already pass.
- [ ] **Step 3: Implement the hardening.** After adding `core/.cargo/config.toml`, run `cargo clean -p libsqlite3-sys`, so the bundled SQLite rebuilds with the flags. Verify the link: `nm` on the test binary finds no `sqlite3_load_extension` symbol.
- [ ] **Step 4: Run `scripts/test.sh`.** Expected: the whole repository passes, with and without test hooks.
- [ ] **Step 5: Commit.** Run `git add core && git commit -m "feat: SQL hardening; adversarial SQL authorizer and placeholder suites"`.

---

## Rulings and spec interpretations

**Owner answers (binding):**

1. **Env conformance and `exec`.** The six exec cases are a fixed, named list of expected failures (`EXEC_CASES`), and every other generated case must pass. Tasks 10 and 11 assert exact set equality, and that `passed` plus `expectedFailures` (plus `skipped` in Task 10) is the whole generated list.
2. **Daily budgets reset at the device's local midnight, not UTC.** `Clock::local_offset_secs` provides the offset: `SystemClock` reads `localtime_r`'s `tm_gmtoff`, and `ManualClock` has `set_offset_secs`. See Tasks 8 and 15.

**Owner decisions of 2026-11-25 (binding; implemented by [Revision 1](#revision-1-2026-11-25-owner-decisions-o2o10)):**

- **O1.** *Superseded by O2.* Task 4 was deferred to Phase 2.
- **O2.** Task 4 is dropped. The cumulative CPU budget (`CpuAccount`, the leaky bucket, `cpu_window`/`cpu_window_budget`) and the SQLite and VFS CPU charging (R-c) are removed. The per-slice thread-CPU watchdog, the trusted load slice, the heap cap and Task 3's trip fixes stay. Spec §7.1 "CPU budget" now means the per-slice budget only.
- **O3.** A folder grant covers its whole subtree. Deny and ask grants are capability-wide only, so there are no deny or ask grants below an allowed folder, and `check_below`/`has_restrictive_grant_below` are gone (V2, V5 and the below-check half of W2 are void). The per-mount defaults and capability-wide deny stay. `Exact` stays as the target of allow grants that approval cards mint, because one approved write is the approval unit. Precedence is in Global Constraints.
- **O4.** Folder-level path grants stay as they are, and no new permission features are added. Tasks 13b and 14 are on hold until a capability-system design discussion.
- **O5.** Host calls carry raw bytes next to the JSON (`Message { json, bufs }`), with no base64. This extends spec §6.3's "serialized message protocol, no shared objects" to "JSON plus attached byte buffers", which V8 can also implement. The 1 MiB per-call chunking goes (V1 and V6 numbers superseded; caps in Global Constraints), so one `Allow(Once)` grant covers one whole write (13a review, Important 2).
- **O6.** VFS watching uses OS events (`notify`; inotify on Linux and Android) for the app-private mounts, re-scanning only the directories events name. Polling (W1) remains only as the fallback.
- **O7.** Secrets live in one sealed, atomically replaced file, `keys/secrets.sealed`, not in a `policy.db` table (spec §7.3 "secrets live in `policy.db`" is overridden). `secure_delete` and `checkpoint_truncate` go: nothing else needs them. `EgressSecrets` live refresh (E1), `AgentSecrets` and the presets stay.

- **O8.** The capability-system redesign is not happening now (Option C). No grant roots and no `openat2` changes in Phase 1a.
- **O9.** A `once` approval is a lease on one whole tool call: every matching host operation that call makes (all its writes and reads, every redirect hop of its fetches). It ends when the tool call ends (`afterTool`) or after 10 minutes, whichever comes first. Rust enforces it at each host call. The tool call is keyed by its Durable task id, which Rust learns from the gate when the approval is minted. JS attributes host calls through the gate's `Context` (R7).
- **O10.** Grants and leases stay in `policy.db`.

**Controller rulings:**

- **R-a.** `listFiles` is implemented in 1a, because fs-search in 1d needs it, so its four cases are generated and must pass. `symlinks: false` stays. The ruling said two cases drop out; with `listFiles: true` there are three, because the listFiles symlink case is generated only when both options are on. None is generated:
  - `"listFiles lists symbolic links without following them"`: it creates links with `ln -s` through `exec` (unsupported in v1), and the VFS never creates symlinks and refuses any it meets, so there are no links to list.
  - `"binary reader follows symlinks unless noFollow refuses the final one"`: same `exec` dependency. The VFS's rule is the opposite on purpose: a symlink met on disk is `permission_denied`, never followed, so no mount can be escaped (Task 9).
  - `"watch reports changes to the file a watched symbolic link points to"`: same `exec` dependency, and a watched path can never be a link the VFS would follow.
- **R-b.** The `pidroid:*` module plumbing and `pidroid:db` moved to plan 1d, because nothing in 1a consumes them. 1a keeps only the empty `db/ext/` directory, which export covers. The tasks were renumbered.
- **R-c.** *Superseded by O2.* The thread CPU of SQLite and VFS blocking closures was charged to the runtime's cumulative budget through `CpuAccount::charged` (Tasks 3, 9, 10, 11).
- **R-d.** These spike residuals are now handled:
  - abort-before-headers cancellation and a 60 s response-header timeout (proposal) are in Task 5;
  - the Ruling 9 `Intl`-polyfill revisit is in plan 1d;
  - the non-test-hooks device build profile and env conformance on Android are in plan 1b.
- **R-e.** Task 12 is split into 12a (store) and 12b (egress and config), and Task 13 into 13a (gate, signal, park) and 13b (`request_grant`, host-table boundary). The `AgentConfig` constructor change in 12b updates every earlier test through `tests/common::test_config`.

**Simplification rulings** (owner asked for the simpler version of each feature where it does not compromise the core goals):

- **S1 (Task 3).** *Superseded by O2.* A leaky bucket in `CpuAccount` replaced the rolling-window sample ring.
- **S2 (Tasks 9, 10).** The directory reader is built in JS on `vfs_info` and `vfs_list`. The Rust directory-reader table and its three host functions are gone. The binary-reader table stays, because the rename conformance case needs it.
- **S3 (Task 4).** *Void: Task 4 is dropped (O2).* `TextDecoder` keeps Phase 0's Rust decoder table.
- **S4 (Tasks 9, 11).** The VFS has two caps: one handle cap of 256 shared by binary readers and watches, and one 20,000-entry cap across all watches.
- **S5 (Task 15).** Budget notices reuse Task 6's `add_notice_once_per_day`, keyed by local day. The three dedupe columns are gone.
- **S6 (Task 14).** The CLI drops exact `--url`/`--method` grant flags and the setting of budget limits. `secrets set`/`remove` stay, so other providers can be configured from the terminal before plan 1c.
- **S7 (Task 17).** The 8 GiB unpack cap and its test hook are gone. Unpacked size is bounded by the archive size, because only regular files and directories are accepted and nothing is compressed.
- **Rejected (review #3, Task 8).** *Overruled by O3.* Grant precedence was kept specificity-based, so an exact `ask` under a wider `allow` still asked.

**Spike residuals that stay accepted** (Phase 0 report): response bodies are not scrubbed for secrets (a granted provider could echo its own key back), and JS can catch QuickJS out-of-memory errors (the heap probe's 1/16 margin covers it). Since O2 these are also accepted for Phase 1: async runaway is not bounded by a cumulative budget, and timers, fetch requests and SQLite handles have no Rust caps (revisit with extensions in Phase 2). Since O7: a replaced or removed secret's old sealed bytes may remain in freed disk blocks; they are AES-GCM ciphertext under a key kept outside the file.

- **Park detection (review item 19).** Task 13a uses the review's rule, with two additions: the adapter's own `at` timer, and ignoring `active: false` while a sleep is due within 2 minutes. Without them a retry backoff never fires in-process and would look like a park.

**Spec interpretations:**

- **"Usage parsing."** Spec §7.5 rules out per-provider usage parsing in Rust for v1. Spend is read from Durable's `harness.usage()` (Task 15). Rust enforces only request and byte caps.
- **Once-per-tool-call** (R7, O9). A `once` approval is a lease that covers every matching host call of one tool call, for at most 10 minutes. Since R5, one `writeFile` is also one host call at any size up to 32 MiB.
- **Tool capability declarations** are a JS-side map (`declareCapabilities`) for the built-in and upstream tools in 1a. Declarations in `package.json`'s `pidroid` field arrive with the extension loader (Phase 2). Rust re-checks every host call, so a wrong declaration can only cause a refusal, never a grant.
- **The `fs-tools` extension** (upstream `read`/`write`/`edit`, spec §7.7 "used from upstream as-is") is installed in 1a. The approval and env tests need real tool calls. The rest of the built-ins are plan 1d.
- **Notices** are a Rust table and API only. The Inbox UI is plan 1c.

---

## Revision 1 (2026-11-25): owner decisions O2–O10

Tasks 1–3 and 5–13a are built (HEAD `bab8462`). Task 4 is dropped. Tasks 13b and 14 are on hold (O4). These rework tasks apply owner decisions O2–O10 (see [Rulings](#rulings-and-spec-interpretations)) and the Task 13a review to the code as built. Run them in order, before Task 15. Each one ends with `scripts/test.sh` passing on its own. Removals come first.

| Task | Decision | What changes |
|---|---|---|
| R1 | O2 | the cumulative CPU budget and blocking-CPU charging are removed |
| R2 | O3 | folder grants cover the subtree; no deny or ask grants below them |
| R3 | O7 | secrets move to one sealed file |
| R4 | 13a review | `submit` while parked, a fail-closed gate, deny reasons |
| R5 | O5 | the message protocol carries raw byte buffers; no base64, no 1 MiB chunking |
| R6 | O6 | native VFS watching with `notify`; polling only as the fallback |
| R7 | O9 | a once approval becomes a lease on one tool call (10 min at most) |

Ruling P10 (mechanical edits outside a task's Files list) applies to every R task.

### Task R1: Remove the cumulative CPU budget (O2)

**Files:**
- Modify:
  - `core/pidroid-core/src/runtime/{mod.rs,cpu.rs,quickjs.rs,actor.rs}`;
  - `storage/mod.rs`, `vfs/{mod.rs,watch.rs}`, `agent.rs`, `jni.rs`;
  - `policy/mod.rs` (a doc comment names `CpuAccount`).
- Test: `core/pidroid-core/tests/runtime_limits.rs`, `tests/agent_lifecycle.rs`, `tests/storage_facade.rs`, `tests/storage_conformance.rs`

**Interfaces:**
- Consumes: `SliceClock`, `Tripwire`, `ThreadCpuClock` (Task 3).
- Produces:

```rust
pub struct RuntimeLimits { pub heap_bytes: usize, pub cpu_slice: Duration, pub trusted_load_slice: Duration } // cpu_window, cpu_window_budget gone
pub use cpu::ThreadCpuClock;                                   // CpuAccount, Bucket, charged, spawn_blocking gone
pub trait RuntimeFactory: Send + Sync {
    fn spawn(&self, limits: RuntimeLimits, host: HostTable) -> Result<Arc<dyn AgentRuntime>, RuntimeError>; // no `cpu`
}
impl RuntimeHandle { pub fn spawn(limits: RuntimeLimits, host: HostTable) -> Result<Self, RuntimeError>; } // spawn_with_cpu gone
impl SqliteHost { pub fn new(dir: PathBuf, audit: Arc<dyn AuditSink>) -> Self;
                  pub fn in_data_dir(data_dir: Arc<DataDir>, audit: Arc<dyn AuditSink>) -> Self; }
impl Vfs { pub fn new(root: PathBuf, broker: Arc<Broker>) -> Arc<Self>;
           pub fn in_data_dir(data_dir: Arc<DataDir>, broker: Arc<Broker>) -> Arc<Self>; }
```

- `SliceClock` keeps `start_ns`, `limit_ns`, `slice_ns`, `trusted_ns` and `trip`, and loses `charged_ns`, `cpu` and `charge()`:
  - `start()` resets the slice and returns `is_poisoned()`;
  - `check()` trips when the slice's thread CPU exceeds its limit;
  - `refuses_host_call()` is `is_poisoned()`.
- Blocking work in storage, VFS and watch uses `tokio::task::spawn_blocking` directly.

- [ ] **Step 1: Rewrite the one test that tripped through the budget, and delete the budget tests.**
  - `no_host_call_after_trip` keeps its two scenarios and its assertions. The trip now comes from the slice: with `cpu_slice` 100 ms, a `setTimeout(0)` callback burns CPU without end (`__test_cpu_ms` loop, test hooks) while `__host.sleep` (200 ms) is pending.
    - `guarded`: the call returns `Err(CpuBudgetExceeded)`, `count` ran 0 times, and the next call is `Poisoned`.
    - `.then` handlers: `handled()` returns `"1"`, `count` ran 0 times after 1.5 s, the next call is `CpuBudgetExceeded`, and the one after is `Poisoned`.
  - Delete `async_runaway_stopped`, `bounded_bursts_survive` and `blocking_host_cpu_charged`, with their helpers `bucket_limits`, `burn_thread_cpu`, `blocking_host`, `five_blocking_calls` and `burn_and_count`. In `cpu.rs`, delete `bucket_drains_and_trips` and `charged_counts_a_panicking_closure`.
  - These are kept unchanged: `busy_loop_interrupted`, `busy_loop_cannot_catch_interrupt`, `bundled_load_gets_trusted_slice`, `busy_continuation_reports_limit`, `flush_shares_the_command_slice`, the heap tests and the three thread-clock tests.
  - Write the tests against the new API: `runtime_limits.rs`'s `limits()` builds `RuntimeLimits { heap_bytes, cpu_slice, trusted_load_slice }` with no `..Default::default()`, and the `RuntimeFactory` impls in `agent_lifecycle.rs` take `(limits, host)`.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd core && cargo test -p pidroid-core --features test-hooks --test runtime_limits --test agent_lifecycle`. Expected: FAIL to compile (missing fields `cpu_window`, `cpu_window_budget`; `spawn` takes 3 arguments). `no_host_call_after_trip` is a regression guard once it compiles.
- [ ] **Step 3: Remove `CpuAccount`, the two `RuntimeLimits` fields and the `cpu` parameters,** as in the Interfaces block. Update every call site, the test factories in `agent_lifecycle.rs`, and the `SqliteHost::new` calls in `storage_facade.rs`, `storage_conformance.rs` and `jni.rs`.
- [ ] **Step 4: Verify.** Run `scripts/test.sh`. Expected: PASS. Run `grep -rn "CpuAccount\|cpu_window\|spawn_with_cpu\|charged(" core/pidroid-core`. Expected: no match.
- [ ] **Step 5: Commit.** Run `git add core && git commit -m "refactor: drop the cumulative CPU budget; keep the per-slice watchdog (O2)"`.

### Task R2: Folder grants cover the subtree (O3)

**Files:**
- Modify:
  - `core/pidroid-core/src/broker/{mod.rs,grants.rs,approvals.rs}`;
  - `policy/migrations.rs` (migration 4);
  - `vfs/{mod.rs,ops.rs,list.rs,watch.rs}`.
- Test: `core/pidroid-core/tests/broker.rs`, `tests/vfs.rs`, `tests/policy.rs`

**Interfaces:**
- Consumes: `Target`, `Grant`, `GrantSpec`, `GrantAdmin`, `decide`, `Broker::answer` (Task 8); `Vfs::authorize`, `recheck` (Tasks 9, 11).
- Produces:
  - **Removed:** `Broker::has_restrictive_grant_below` and `Vfs::check_below`, with their call sites in `ops::rename`, `ops::remove`, `list::list_files`, `watch::targets` and `watch::recheck`; also `Target::specificity`.
  - `Target` keeps `Any | FsPrefix(String) | Exact(Params)`.
  - `GrantAdmin::set` returns `Err(BrokerError::InvalidGrant("a deny or ask grant must be capability-wide"))` for `mode` Ask or Deny with any target other than `Any`.
  - `Broker::answer` with `Deny(OneHour | Always)` mints `Target::Any` (it minted `Exact(card params)`). `Allow(_)` still mints `Exact(card params)`, or `Any` when the params are `None`.
  - `decide(grants, req)` follows the Global Constraints precedence. Among covering allow grants it picks a non-`Once` one first, then the newest.
  - Migration 4: `DELETE FROM grants WHERE mode <> 'allow' AND json_extract(target_json, '$.kind') <> 'any';`
  - `recheck` (W2) keeps its non-consuming `Broker::check` of each target and its `authorize` on refusal. Only the below-check goes.

- [ ] **Step 1: Write the failing tests.**
  - `broker.rs`:
    - `folder_allow_covers_subtree`: an `Always` allow `FsPrefix("/files/proj")` on `fs:/files:write` gives `Mode::Allow` for `/files/proj/a/b.md` and `Mode::Ask` for `/files/projx`.
    - `allow_beats_capability_wide_ask`: an `Always` ask `Any` on `fs:/workspace:write` plus an `Always` allow `FsPrefix("/workspace/ok")` gives `Allow` under `/workspace/ok` and `Ask` for `/workspace/other`.
    - `lasting_allow_used_before_once`: an `Always` allow `FsPrefix("/files")` and a `Once` allow `Exact(/files/a.md)`. Two `authorize` calls for `/files/a.md` both succeed, and the once grant's `consumed` is still false.
    - `deny_always_mints_deny_grant` (changed): the minted grant's target is `Target::Any`.
    - `admin_set_refuses_bad_specs` (extended): deny `FsPrefix("/files/a")`, ask `Exact(/files/a.md)` and deny `Exact(net …)` each give `InvalidGrant`.
    - Delete `restrictive_grant_below` and `exact_ask_under_capability_wide_allow_asks`. `capability_wide_deny_beats_exact_allow` stays.
  - `policy.rs`: `migration_prunes_narrow_restrictive_grants`. A `policy.db` at `user_version` 3 holds an exact deny, a prefix ask, an `Any` deny and an exact allow. After `PolicyStore::open`, `user_version` is 4 and only the `Any` deny and the exact allow remain.
  - `vfs.rs`:
    - `folder_grant_covers_rename_and_remove`: with an allow `FsPrefix("/files/proj")` on `fs:/files:write`, `vfs_rename /files/proj/d → /files/proj/e` and `vfs_remove /files/proj/e {recursive:true}` succeed with files inside.
    - `watch_stops_after_a_later_deny` (changed): the later deny is capability-wide on `fs:/files:read`, and the test writes a file after setting it. The next `vfs_watch_next` gives a `failed` change with `permission_denied`, then `{stopped:true}`.
    - `watch_needs_read` (changed): keep only the capability-wide deny case.
    - Delete `parent_rename_or_remove_cannot_bypass_grants_below` and `list_files_refuses_a_deny_grant_below`.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd core && cargo test -p pidroid-core --features test-hooks --test broker --test policy --test vfs`. Expected: FAIL.
- [ ] **Step 3: Implement it** as in the Interfaces block.
- [ ] **Step 4: Verify.** Run `scripts/test.sh`. Expected: PASS, with env conformance unchanged. Run `grep -rn "check_below\|restrictive_grant\|specificity" core/pidroid-core/src`. Expected: no match.
- [ ] **Step 5: Commit.** Run `git add core && git commit -m "refactor: folder grants cover the subtree; deny and ask grants are capability-wide (O3)"`.

### Task R3: Secrets in one sealed file (O7)

**Files:**
- Create: `core/pidroid-core/src/secrets/file.rs`
- Modify:
  - `secrets/mod.rs`, `datadir.rs`;
  - `policy/{mod.rs,migrations.rs}` (migration 5; `secure_delete` and `checkpoint_truncate` removed);
  - `agent.rs` (`start`, `store_provider_key`), `pidroid-core/Cargo.toml` (`base64` stays: the file format uses it).
- Test: `core/pidroid-core/tests/secrets.rs`, `tests/policy.rs`, `tests/common/mod.rs`

**Interfaces:**
- Consumes: `SecretCipher`, `FileKeyCipher`, `SecretBinding`, `ApiPreset`, `validate`, `normalized_origin` (Task 12a); `AuditSink`, `AuditKind::SecretChanged` (Task 6); `EgressSecrets::replace_with`, `AgentSecrets` (Task 12b, E1).
- Produces:

```rust
pub const SECRETS_FILE: &str = "secrets.sealed";
impl DataDir { pub fn secrets_file(&self) -> PathBuf; }                  // keys_dir().join(SECRETS_FILE)
impl SecretStore {
    pub fn open(path: PathBuf, cipher: Arc<dyn SecretCipher>, audit: Arc<dyn AuditSink>) -> Self; // replaces new(policy, cipher); a missing file holds no secrets
    // set, remove, list, bindings_with_values (and the test accessor) keep their signatures; list() now needs the key
}
// secrets/file.rs
pub(crate) fn read_entries(path: &Path) -> Result<BTreeMap<String, String /* base64 entry */>, SecretError>;   // missing file -> empty
pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), SecretError>;
```

- **File format** (Global Constraints, Secrets): `{"format":1,"secrets":{name: base64(seal(JSON {binding, value}, aad = name))}}`. A `format` other than 1, or an entry whose decrypted binding names another secret, is `SecretError::Cipher`.
- **`write_atomic`:** create `<path>.tmp` with `O_CREAT|O_TRUNC|O_NOFOLLOW` at mode 0600, `write_all`, `sync_all`, `rename` over `path`, then `File::open(parent)?.sync_all()`.
- **Concurrency:** `SecretStore` serializes read-modify-write with a `Mutex<()>`. Only one process holds the data directory.
- **Migration 5:** `DROP TABLE IF EXISTS secrets;`. Existing development secrets are not carried over: set them again.
- **`PolicyStore::open`** no longer sets `secure_delete`; `checkpoint_truncate` is deleted.
- **The Agent** opens the store with `SecretStore::open(data_dir.secrets_file(), cfg.cipher, policy.clone())`. `store_provider_key` does the same.

- [ ] **Step 1: Write the failing tests** (`secrets.rs`; `store_at` now opens `SecretStore::open(root/keys/secrets.sealed, …)`):
  - `sealed_at_rest` (rewritten): after `set`, the bytes of `secrets.sealed` contain neither the value nor the binding's origin. `list()` has no value field. Reopening with the same key file gets the value back; with a different key file, `bindings_with_values` fails with `Cipher`.
  - `secrets_file_mode`: `secrets.sealed` is mode 0600, and no `secrets.sealed.tmp` remains after `set`.
  - `aad_binds_name` (rewritten): copying secret `a`'s entry string under key `b` in the JSON makes `bindings_with_values` fail with `Cipher`.
  - `stale_temp_ignored`: a garbage `secrets.sealed.tmp` planted before `set` changes nothing that `list()` returns, and is gone after `set`.
  - `remove_and_replace`: after `set(a, v1)` and then `set(a, v2)`, `bindings_with_values` gives `v2`. After `remove("a")`, `list()` is empty and the file holds no entry for `a`. Removing a missing name does nothing. Both changes audit `SecretChanged`. This replaces `remove_secure_deletes` and `replace_scrubs_old_value`.
  - Kept: `key_file_mode`, `origins_stored_normalized`, `presets_bind`, `invalid_binding_refused`.
  - `policy.rs`: `migration_drops_secrets_table`. A `policy.db` at `user_version` 4 with a `secrets` table is at 5 after `open`, has no `secrets` table, and has `PRAGMA secure_delete` = 0.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd core && cargo test -p pidroid-core --features test-hooks --test secrets --test policy`. Expected: FAIL.
- [ ] **Step 3: Implement it.** `tests/common::test_config` keeps storing the test key through `store_provider_key`.
- [ ] **Step 4: Verify.** Run `scripts/test.sh`. Expected: PASS, including Task 12b's live-refresh tests (`AgentSecrets::set`/`remove` reach the running egress) and the CLI kill/resume tests.
- [ ] **Step 5: Commit.** Run `git add core && git commit -m "refactor: secrets in one atomically replaced sealed file; drop the secrets table (O7)"`.

### Task R4: Task 13a review fixes: submit while parked, fail-closed gate, deny reasons

**Files:**
- Modify: `runtime-js/src/harness-adapter.ts` (`submit`), `runtime-js/src/builtins/approvals/index.ts`, `core/pidroid-core/src/broker/approvals.rs`
- Test: `core/pidroid-core/tests/approvals.rs`, `tests/broker.rs`

**Interfaces:**
- Consumes: `Broker::gate`, `GateVerdict`, `check_json` (Task 8, 13a); `isParked`, `submit` (Task 13a).
- Produces:

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DenyReason { Default, Grant, Answer }      // as_str: "default" | "grant" | "answer"
pub enum GateVerdict { Allow, Deny { capability: String, reason: DenyReason }, Ask { approval_id: ApprovalId }, Required { capability: String } }
// broker_check wire: {"verdict":"deny","capability":…,"reason":"default"|"grant"|"answer"}
```

- **Which reason:** `Default` when `evaluate` returns Deny with no grant; `Grant` when a deny grant decided it; `Answer` when this task's newest approval for the request was answered deny.
- **The gate's block text, per reason:**
  - `answer`: `CapabilityDenied: Denied by the user: <cap>` (unchanged);
  - `grant`: `CapabilityDenied: Blocked by a permission setting: <cap>`;
  - `default`: `CapabilityDenied: Not allowed: <cap>`.
- **Fail closed:** the gate's `switch` gets `default: return { block: "CapabilityDenied: unknown gate verdict" }`. The `deny` case does the same for an unknown `reason`.
- **`submit`:** right after `root.submit()` resolves (admission), it returns `{ status: "parked" }` if `isParked(harness.wake())`. `wake()` is synchronous: an idle Harness that admits input reports `active: true`, but input queued behind a parked turn leaves it parked.

- [ ] **Step 1: Write the failing tests.**
  - `approvals.rs`, `submit_while_parked_returns_parked`. The mock serves `anthropic_tool_write.sse`, then `anthropic_hello.sse` twice.
    1. `submit("write it","r1")` returns `Parked`.
    2. `submit("again","r2")` returns `Parked` within 5 s.
    3. After `answer(id, Allow(Once))` and `resume()`, the transcript holds user lines `"write it"` and `"again"` in order, and ends with `"Hello there."`.
  - `broker.rs`, `deny_reasons`:
    - `fs:/extensions:write` gives `Deny { reason: Default }`;
    - after an `Always` deny `Any` on `fs:/files:write`, `/files/a` gives `Grant`;
    - for a new task, after `Deny(Once)` on its approval, the next gate gives `Answer`.
  - `deny_blocks` stays green, still expecting `Denied by the user: fs:/files:write`.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd runtime-js && npm run build && cd ../core && cargo test -p pidroid-core --features test-hooks --test approvals --test broker`. Expected: FAIL (step 2 of `submit_while_parked_returns_parked` times out; `deny_reasons` does not compile).
- [ ] **Step 3: Implement it.**
- [ ] **Step 4: Verify.** Run `scripts/test.sh`. Expected: PASS, including `turn_completes` and `ask_parks_then_allow_once_runs`. That shows an idle Harness is not reported parked.
- [ ] **Step 5: Commit.** Run `git add core runtime-js && git commit -m "fix: submit returns parked behind a parked turn; fail-closed gate; deny reasons"`.

### Task R5: The message protocol carries raw byte buffers (O5)

This task is the largest. The codec changes in one place, so every byte path moves in the same commit.

**Files:**
- Modify:
  - `core/pidroid-core/src/runtime/{mod.rs,quickjs.rs,actor.rs}` (the `Message` type and the bridge), `boundary.rs`;
  - `shims/{natives.rs,globals.js}` (natives take and return `Uint8Array`; fetch bodies as buffers; `__b64` goes);
  - `storage/mod.rs`, `egress/mod.rs`, `vfs/{mod.rs,ops.rs,readers.rs,watch.rs}`, `broker/approvals.rs`, `agent.rs`, `jni.rs`;
  - `runtime-js/src/{boundary.ts,host.ts,vfs-env.ts,conformance.ts}`;
  - `runtime-js/test/{boundary,host,storage}.test.mjs`.
- Test: `core/pidroid-core/tests/runtime_basic.rs`, `tests/shims.rs`, `tests/vfs.rs`, `tests/env_conformance.rs`, `tests/storage_facade.rs`, `tests/egress.rs`, `tests/approvals.rs`, `tests/agent_lifecycle.rs`

**Interfaces:**
- Consumes: `AgentRuntime`, `HostFn`, `HostTable` (Task 2); `SliceClock::refuses_host_call` (R1); `decode_json`/`encode_json`/`revive`/`replace` (Phase 0 `quickjs.rs`); `vfs_write`, `vfs_reader_read` (Task 9).
- Produces (Rust):

```rust
// runtime/mod.rs
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Message { pub json: String, pub bufs: Vec<Vec<u8>> }
impl Message { pub fn json(json: impl Into<String>) -> Self; }            // no buffers
pub const MAX_CALL_BYTES: usize = 32 << 20;                               // total of `bufs`, each direction
pub type HostFn = Arc<dyn Fn(Message) -> BoxFuture<'static, Result<Message, String>> + Send + Sync>;
pub fn json_host_fn<F, Fut>(f: F) -> HostFn
where F: Fn(String) -> Fut + Send + Sync + 'static, Fut: Future<Output = Result<String, String>> + Send + 'static;
    // for host fns that carry no bytes; a message with buffers is refused "BadHandle: <no buffers expected>"
// AgentRuntime::call(&self, module: &str, export: &str, args: Message) -> Result<Message, RuntimeError>
// boundary.rs: B64_TAG, b64_encode, b64_decode, encode_bytes, decode_bytes are removed
pub const BUF_TAG: &str = "$buf";
pub fn attach(bufs: &mut Vec<Vec<u8>>, bytes: Vec<u8>) -> serde_json::Value;          // {"$buf": bufs.len() before the push}
pub fn take_buf(bufs: &mut [Vec<u8>], v: &serde_json::Value) -> Option<Vec<u8>>;      // a valid, untaken index; mem::take
// Agent (test hooks)
pub async fn debug_host_call(&self, name: &str, msg: Message) -> Result<Message, String>;
// debug_eval / debug_call keep JSON strings; a result carrying buffers is Err(AgentError::Runtime(Js("result carries buffers")))
```

- Produces (JS):

```ts
// globalThis.__host.<name>(json: string, bufs: Uint8Array[]): Promise<[string, Uint8Array[]]>
export function encode(value: unknown): [string, Uint8Array[]];   // Uint8Array (any view) or ArrayBuffer -> {"$buf": i}; bigint -> {"$bigint"}
export function decode(json: string, bufs: Uint8Array[]): any;   // {"$buf": i} -> bufs[i]
// natives: utf8Encode(s): Uint8Array; utf8Decode(id, bytes: Uint8Array, stream): string;
//          randomFill(n): Uint8Array; sha(alg, data: Uint8Array): Uint8Array
```

**Tag rule (both codecs).** An object is a buffer tag only if it has exactly the one key `$buf`, its value is an integer index into `bufs`, and no earlier tag in the same message took that index. Anything else stays a plain object. `$bigint` is unchanged.

**The bridge (`quickjs.rs`):**

- **JS → Rust.** The host function takes `(json: String, bufs: Opt<Array>)`. Every element must be a `Uint8Array`, or the call throws `TypeError`. Their bytes are copied out (`TypedArray::<u8>::as_bytes()` then `to_vec()`) before any JS runs. A total over `MAX_CALL_BYTES` throws `Error("LimitExceeded: …")`, and the host function is not called.
- **Rust → JS.** The promise resolves with `[json, Uint8Array[]]`. Each buffer is made with `TypedArray::<u8>::new_copy`: one copy, into memory QuickJS allocates and counts against the heap cap. Never use `TypedArray::new` or `ArrayBuffer::new` here: they adopt the Rust `Vec` outside the memory limit. That includes Phase 0's `revive`. A host result over `MAX_CALL_BYTES` rejects `LimitExceeded: …`.
- **`AgentRuntime::call`.** `decode_json` revives `$buf` from `args.bufs`, and `encode_json` collects result buffers the same way.

**Byte paths.** Each is one message: no chunking, no base64.

| Path | Message |
|---|---|
| `vfs_write` | `{path, data: {"$buf":0}, append}`. One call per `writeFile`/`appendFile`. `VfsExecutionEnv` refuses content over `MAX_CALL_BYTES` with `FileError("invalid", "LimitExceeded: …")` before calling. |
| `vfs_reader_read` | returns `{"$buf":0}`; `MAX_READ_CHUNK` becomes `MAX_CALL_BYTES` (clamped) |
| `readBinaryFile`/`readTextFile` | `MAX_WHOLE_READ` is 32 MiB. One reader read normally; the loop stays for short reads. `CALL_BYTES` is deleted. Text, line and scan readers keep their 64 KiB `CHUNK`. |
| `fetch_open` | `body: {"$buf":0}` or `null` |
| `fetch_read` | `{done:false, chunk:{"$buf":0}}` |
| `sql_run`, `sql_run_counted`, `sql_get`, `sql_all` | blob params are `{"$buf":i}`; blob values in rows are attached buffers |

Every other host function is wrapped with `json_host_fn`.

- [ ] **Step 1: Write the failing tests.**
  - `runtime_basic.rs`:
    - `host_call_carries_buffers`: raw `__host.echo('{"a":{"$buf":0},"b":[{"$buf":1}]}', [u8, u8.subarray(1, 3)])`, where `u8` holds 0..=255. The echo host function sees `bufs == [0..=255, [1, 2]]` and returns them reversed. JS gets `[json, bufs]`, where `bufs` are two `Uint8Array`s holding `[1, 2]` and 0..=255.
    - `buffer_tag_edge_cases`: `{"$buf":5}` with one buffer, `{"$buf":0,"x":1}`, `{"$buf":"0"}`, and a second `{"$buf":0}` in one message each decode as plain objects, in Rust (`take_buf`) and in JS (`decode`).
    - `call_bytes_capped`: exactly `MAX_CALL_BYTES` attached passes. One byte more rejects `LimitExceeded:`, and the host function's call counter stays 0.
    - `result_buffers_count_against_heap`: with `heap_bytes` 16 MiB, a host function returning one 24 MiB buffer to JS that keeps it gives `Err(RuntimeError::HeapExhausted)`.
    - `call_args_and_results_carry_buffers`: `call("m", "tail", Message { json: r#"[{"$buf":0}]"#, bufs: vec![vec![1,2,3]] })` on `export const tail = b => b.subarray(1)` returns json `{"$buf":0}` with `bufs == [[2,3]]`.
  - `shims.rs`: `b64_codecs_agree` becomes `buf_codecs_agree`. It loads `dist/agent.mjs` and sends `{a: Uint8Array 0..=255, b: [new ArrayBuffer(3), u8.subarray(1, 3)], n: 2n ** 70n}` through an echo host function with the bundle's `boundaryEncode`. The echo sees 3 buffers, and `boundaryDecode` of the reply deep-equals the input, compared byte by byte (every buffer comes back a `Uint8Array`), with `n === 2n ** 70n`. Add the assertion `typeof globalThis.__b64 === "undefined"`. The existing TextEncoder, TextDecoder, `crypto.getRandomValues` and `crypto.subtle.digest` tests stay green.
  - `env_conformance.rs`:
    - `once_grant_covers_a_large_write` (13a review, Important 2). Through a new conformance export `probeWriteFile(path: string, size: number): Promise<string>` (writes `size` bytes `i & 255` with `VfsExecutionEnv.writeFile`; returns `"ok"` or `"<code>: <message>"`), with `GrantAdmin::set(allow Exact(/files/big.bin) Once)` on `fs:/files:write`:
      1. `probeWriteFile("/files/big.bin", 8 << 20)` is `"ok"`;
      2. the file on disk is exactly 8 MiB and every byte matches;
      3. a second call returns a string starting `permission_denied: CapabilityRequired`.
    - `oversize_write_refused`: `probeWriteFile("/workspace/x", (32 << 20) + 1)` starts with `invalid: LimitExceeded`, and no file exists.
    - `binary_reader_reads_past_the_per_call_cap`: the file is `(32 << 20) + 5` bytes.
  - `vfs.rs`: the `write` and `read` helpers use `Message` buffers. `reader_read_is_capped_at_1_mib` becomes `reader_read_is_capped_at_call_bytes` (a 40 MiB sparse file; a 40 MiB read returns 32 MiB).
  - `storage_facade.rs`: `blob_roundtrip` (new): a 1 MiB blob param comes back byte-identical as an attached buffer. Storage conformance stays green.
  - `egress.rs`: `large_body_roundtrip`: a 5 MiB request body reaches the server byte-identical, and a 5 MiB response body reads back byte-identical.
  - `runtime-js/test/boundary.test.mjs` and `host.test.mjs`: `encode` collects buffers in first-seen order, and `decode(...encode(v))` round-trips.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd core && cargo test -p pidroid-core --features test-hooks --test runtime_basic --test shims`. Expected: FAIL to compile (`Message` undefined).
- [ ] **Step 3: Implement it.** Do the type and bridge first, then each byte path in the table, then `json_host_fn` for the rest. Update `jni.rs` and the test-local host functions in `runtime_limits.rs` and `agent_lifecycle.rs`.
- [ ] **Step 4: Verify.** Run `scripts/test.sh`. Expected: PASS, with storage and env conformance unchanged. Run `grep -rn 'b64' core/pidroid-core/src runtime-js/src`. Expected: no match outside `secrets/` (the sealed file format uses base64).
- [ ] **Step 5: Commit.** Run `git add core runtime-js && git commit -m "feat: host calls carry raw byte buffers; no base64, no 1 MiB chunking (O5)"`.

### Task R6: Native VFS watching with `notify` (O6)

**Files:**
- Modify:
  - `core/pidroid-core/src/vfs/{mod.rs,watch.rs}`;
  - `agent.rs` (`AgentConfig::debug_watch_polling`, test hooks);
  - `runtime-js/src/vfs-env.ts` (`VfsWatcher.mode` from the reply);
  - `core/Cargo.toml`, `pidroid-core/Cargo.toml` (`notify`).
- Test: `core/pidroid-core/tests/vfs.rs`, `tests/env_conformance.rs`, unit tests in `vfs/watch.rs`

**Interfaces:**
- Consumes: `Snapshot`, `Stat`, `snapshot`, `walk`, `diff`, `recheck`, `remove`, `MAX_WATCH_ENTRIES`, the shared handle table (Tasks 9, 11, R2).
- Produces:

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WatchBackend { #[default] Native, Polling }
impl Vfs { pub fn new(root: PathBuf, broker: Arc<Broker>, backend: WatchBackend) -> Arc<Self>; /* in_data_dir likewise */ }
// AgentConfig (test-hooks): pub debug_watch_polling: bool   -> WatchBackend::Polling
// vfs_watch value: {id, mode: "native" | "polling"}
// watch.rs
struct Watch { /* + */ watcher: Mutex<Option<notify::RecommendedWatcher>>, dirty: Mutex<Dirty>, /* existing fields */ }
struct Dirty { dirs: HashSet<String /* VFS dir */>, all: bool }
fn rescan(old: &Snapshot, targets: &[Target], dirty: &Dirty, limit: usize) -> Result<Snapshot, TooMany>;
fn is_limit_error(e: &notify::Error) -> bool;   // ErrorKind::MaxFilesWatch, or Io with ENOSPC / EMFILE
```

**Native mode:**

- **Starting.** `vfs_watch` creates one `notify::recommended_watcher` per watch. It watches each existing target (`RecursiveMode::Recursive` when the target is recursive), and for a missing target its nearest existing ancestor (`NonRecursive`).
- **Events.** The event handler runs on notify's thread and never touches the snapshot. It maps each event path to the VFS path of its parent directory, adds that to `dirty.dirs`, and calls `wake.notify_one()`. An event with `need_rescan()`, an event in a missing target's ancestor, or any `Err` sets `dirty.all`.
- **`vfs_watch_next`.** It waits on `wake` (no timer, so no idle CPU), then 50 ms more to batch events (Durable's own debounce). It takes `dirty`, runs `recheck` for every target (W2: before reporting any change), then `rescan` (or a full `snapshot` when `dirty.all`), applies the entry cap as before, and diffs. An empty diff waits again.
- **Fallback.** If creating the watcher or adding any path fails, the watch runs Task 11's 200 ms polling loop and reports `mode: "polling"`. So does `WatchBackend::Polling`. A limit error from the event handler later switches that watch to polling. Its `mode` was reported at creation and is not reported again (accepted).
- **Stopping.** `remove` (stop, failure, cap) takes and drops the watcher, which ends its inotify watches.

**`rescan`.** This algorithm is not determined by the signature:

```text
new = old.clone()
for each dirty VFS dir D inside some target T (outermost first):
  re-stat D: gone or not a directory -> drop D and every entry below D; continue
  list D's direct entries (T's exclusions apply):
    an entry in old but not listed -> drop it and every entry below it
    each listed entry -> record its Stat; if it is a directory, T is recursive, and it is
      new or its inode changed -> drop the old entries below it and walk() it
unchanged subdirectories keep their entries: their own inotify watches report their changes
```

- [ ] **Step 1: Write the failing tests.**
  - Unit, in `watch.rs`:
    - `rescan_reads_only_dirty_dirs`: tree `t/{a,b}`. After snapshotting, add `t/a/x` and `t/b/y` on disk. `rescan` with dirty `{t/a}` finds `t/a/x` but not `t/b/y`.
    - `rescan_handles_replaced_and_removed_dirs`: `t/a` is replaced by a new directory (new inode) that holds `z`, and `t/b` is removed. `rescan` with dirty `{t}` contains `t/a/z` and nothing under `t/b`.
    - `limit_errors_detected`: `is_limit_error` is true for `ErrorKind::MaxFilesWatch` and for `Io` errors with `ENOSPC` and `EMFILE`, and false for `PathNotFound`.
  - `vfs.rs`:
    - `watch_mode_native`: `vfs_watch /workspace/d` (recursive) returns `mode: "native"`. A file created with `std::fs` at `/workspace/d/e/f.txt` (`e` new) is reported by `vfs_watch_next` within 2 s, with a path covering it.
    - `watch_mode_polling_fallback`: with `debug_watch_polling: true`, `mode` is `"polling"` and the same change is reported.
    - Kept green: `watch_handles_capped`, `watch_entries_capped` (its growth half now triggered by events), `watch_needs_read`, `watch_stops_after_a_later_deny`, and `watch_under_a_once_grant_ends_on_its_first_poll`, renamed `…_on_its_first_wake` (a write after the first answer wakes it).
  - `env_conformance.rs`: the watch conformance test runs twice with exact set equality, once with the default config (native) and once with `debug_watch_polling: true`.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd core && cargo test -p pidroid-core --features test-hooks --test vfs --test env_conformance`, then `cargo test -p pidroid-core rescan`. Expected: FAIL.
- [ ] **Step 3: Implement it.** Add `notify = { version = "=9.0.0", default-features = false }` to the workspace and to `pidroid-core`.
- [ ] **Step 4: Verify.** Run `scripts/test.sh` with `ANDROID_NDK_HOME` set, so the NDK step checks `notify` for `aarch64-linux-android`. Expected: PASS. If no NDK is available, run `rustup target add aarch64-linux-android && cd core && cargo check -p notify --target aarch64-linux-android` instead. `notify` and `inotify` are pure Rust, so this needs no NDK. Expected: PASS. Record in the commit message which check ran. If 9.0.0 fails, use the nearest version that builds (8.2.2) and record it (Global Constraints rule).
- [ ] **Step 5: Commit.** Run `git add core runtime-js && git commit -m "feat: native VFS watching via notify; re-scan only the directories events name (O6)"`.

### Task R7: A "once" approval is a lease on one tool call (O9)

**Files:**
- Modify:
  - `core/pidroid-core/src/broker/{mod.rs,grants.rs,approvals.rs}`;
  - `vfs/{mod.rs,ops.rs,readers.rs,list.rs,watch.rs}`;
  - `egress/mod.rs` (`fetch_open` takes `call`);
  - `runtime-js/src/{approvals.ts,vfs-env.ts,harness-adapter.ts,conformance.ts}`;
  - `runtime-js/src/builtins/approvals/index.ts`.
- Test: `core/pidroid-core/tests/broker.rs`, `tests/vfs.rs`, `tests/egress.rs`, `tests/approvals.rs`, `tests/env_conformance.rs`

**Interfaces:**
- Consumes:
  - `Broker::{check, authorize, gate, answer, cancel_task, covered_by}`, `GrantScope`, `GrantAdmin::set`, the `approvals` table (Task 8);
  - the `broker_task_ended` call in `afterTool` (Task 13a);
  - `Message`, `json_host_fn` (R5); `WatchBackend`, `recheck` (R2, R6).
- Produces:

```rust
pub const LEASE_MS: u64 = 600_000;     // 10 minutes
// GrantScope::Once now means "a lease on one tool call". No new table and no migration (O10):
// a lease is a `grants` row with scope "once" and an `approval`; its tool call is that approval's task_id.
pub fn check(&self, req: &CapabilityRequest, call: Option<&str>) -> Mode;
pub fn authorize(&self, req: &CapabilityRequest, ext: Option<&str>, call: Option<&str>) -> Result<Authorized, CapabilityError>;
pub fn cancel_task(&self, task_id: &str) -> Result<usize, PolicyError>;   // also ends the task's leases (consumed = 1)
// GrantAdmin::set refuses scope Once: InvalidGrant("only an approval mints a once lease")
// Vfs: ops take fn(&Vfs, &Value, Option<&str> /* call */); resolve(path, op, call); authorize(r, op, call)
```

```ts
// approvals.ts
export function bindCall(context: Context, taskId: string): void;   // WeakMap<Context, string>
export function callOf(context: Context): string | undefined;
// vfs-env.ts
constructor(cwd: string, call?: string);                            // VfsExecutionEnv: every vfs_* call sends `call` when set
export function vfsEnv(target: { cwd?: string | null }, context: Context): VfsExecutionEnv;  // new VfsExecutionEnv(cwd, callOf(context))
```

**What a lease is:**

- **Minting.** An `Allow(Once)` answer mints the same row as before: `Exact(card params)`, or `Any` for `Params::None`, with `approval` set. The tool call is a Durable tool task, so the approval's `task_id` is the call's key. Rust learns it from the gate, which creates the approval.
- **Opening.** When `gate` returns `Allow` for a task, it sets `expires_ms = now + LEASE_MS` on that task's leases that have none. A lease that was answered but never opened matches nothing.
- **Matching.** A host call that carries `call = task_id` matches that task's live (opened, unexpired, unended) leases, alongside the ordinary grants. A lease is not consumed: it covers every host call of its tool call whose capability and target match. That covers several writes, a read and a write of the same capability, and every hop of each `fetch_open`. A host call without `call`, or with another task's, never matches it.
- **Ending.** The lease ends at `broker_task_ended` (`afterTool`, via `cancel_task`: `consumed = 1`) or at `expires_ms`, whichever comes first.
- **Precedence** is otherwise unchanged (Global Constraints). A capability-wide deny still beats a lease. A lasting allow is still used before a lease, which costs nothing now that leases are not consumed.
- **Old rows.** A `once` row without an `approval` (from `GrantAdmin`, before R7) matches nothing.

**Attribution: how a host call names its tool call.** Durable passes the same `Context` object to `beforeTool` and to `HarnessOptions.env(target, context)` when it builds the environment for that call's `execute` (pi-durable 1.6.0 `harness/tool.js`: the `call` handler calls the hook and then `run`, then `runtime.env(context)`, then `harness.buildEnv`).

1. The gate, on an `allow` verdict for a declared tool, calls `bindCall(context, String(api.taskId))`.
2. `vfsEnv` builds `VfsExecutionEnv(cwd, callOf(context))`.
3. That env adds `call` to every `vfs_*` host call.
4. `fetch_open` accepts the same optional `call`, ready for plan 1d's web-fetch through its env. Plain `fetch()` sends none.

This needs no Durable change and no global "current call", so parallel tool calls stay apart. It is sound to the same degree as the gate itself: Rust checks that the lease belongs to the named task and is live, but takes the task id from JS. In 1a all JS is bundled. Accepted: it is revisited with per-extension attribution in Phase 2. A tool re-run that skips `beforeTool` (Durable's `execute` recovery or `parked` resume) has no binding. Its host calls get no lease and fail closed with `CapabilityRequired`.

- [ ] **Step 1: Write the failing tests.**
  - `broker.rs`. Each test answers `Allow(Once)` on task `t1`'s approval, then opens the lease with a second `gate` for `t1`.
    - `lease_covers_every_host_call_of_its_tool_call`: three `authorize(…, Some("t1"))` calls for `/files/a.md` succeed.
    - `lease_serves_only_its_tool_call` (replaces `once_grant_consumed_by_exactly_one_racer`; Review Focus 2): 8 threads authorizing with `Some("t1")` all succeed. `Some("t2")` and `None` give `Err(Required)`.
    - `unopened_lease_unusable`: after the answer, but before the second `gate`, `authorize(…, Some("t1"))` is `Err(Required)`.
    - `lease_ends_with_its_tool_call`: after `cancel_task("t1")`, it is `Err(Required)`, and the next `gate` for `t1` creates a new attempt.
    - `lease_expires_after_ten_minutes`: with a `ManualClock`, valid at open + 9 min 59 s, and `Err(Required)` at open + 10 min 1 s.
    - `capability_wide_deny_beats_lease`.
    - `admin_once_refused`: `GrantAdmin::set` with `Once` gives `InvalidGrant`.
    - Rewrite `once_consumed_by_first_host_call`, `once_covers_redirect_hops` and R2's `lasting_allow_used_before_once` to these semantics, or delete them where a test above covers them.
  - `vfs.rs`:
    - `refused_calls_do_not_spend_once_grants` becomes `lease_needs_its_call`: a `vfs_write` with `call:"t1"` succeeds twice; without `call` it is `permission_denied` `CapabilityRequired`.
    - R6's `watch_under_a_once_grant_ends_on_its_first_wake` becomes `watch_under_a_lease_ends_with_its_tool_call`: a watch started with `call:"t1"` under a read lease reports changes, then fails `permission_denied` at the first wake after `broker_task_ended {taskId:"t1"}`.
  - `egress.rs`: the three `GrantScope::Once` grants become leases on `t1`. `once_grant_follows_redirects` becomes `lease_covers_redirects_and_repeats`: two `fetch_open` calls with `call:"t1"`, one through a `302` to itself, both complete. One without `call` is refused `CapabilityRequired:`.
  - `env_conformance.rs`: R5's `once_grant_covers_a_large_write` mints its grant as a lease on `t1` (through `broker_check` and `answer`), and `probeWriteFile(path, size, call?)` passes `call` to `VfsExecutionEnv`. An 8 MiB write and then a second write with `call:"t1"` both succeed. After `broker_task_ended`, a third is `permission_denied: CapabilityRequired`.
  - `approvals.rs`:
    - `ask_parks_then_allow_once_runs` keeps every assertion. Its write now succeeds only through the context binding, which pins the attribution path end to end. Its last assertion (a later `vfs_write` with no `call` gives `CapabilityRequired`) is unchanged.
    - `parallel_calls_do_not_share_a_lease`. The fixture makes two `write` tool calls in one round, to `/files/a.md` and `/files/b.md`. After `Allow(Once)` on `a`'s card only, `a.md` exists, `b.md` does not, and `b`'s card is still pending.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd runtime-js && npm run build && npm run build:conformance && cd ../core && cargo test -p pidroid-core --features test-hooks --test broker --test vfs --test egress --test approvals --test env_conformance`. Expected: FAIL.
- [ ] **Step 3: Implement it.** The live-grant query gains the lease condition `scope <> 'once' OR (expires_ms IS NOT NULL AND approval IN (SELECT id FROM approvals WHERE task_id = ?call))`. `authorize` no longer consumes anything. Wire `call` through every `vfs_*` host function and `fetch_open`, and through `Watch` for `recheck`. Add the new fixture `tests/fixtures/anthropic_tool_write_two.sse`, modelled on `anthropic_tool_write.sse` with two `tool_use` blocks.
- [ ] **Step 4: Verify.** Run `scripts/test.sh`. Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add core runtime-js && git commit -m "feat: a once approval is a lease on one tool call (O9)"`.

---

## Later plans

- **1b, Android platform:**
  - the `specialUse` foreground service and its 2-minute grace window;
  - the two-path waker (wakelock cap, ~60 s heartbeat, exact alarms) and the user-Stop check;
  - the Keystore `SecretCipher` and `/shared` SAF mounts;
  - JNI providers;
  - Android passes the platform timezone (UTC offset) to the `Clock` over JNI and updates it on `ACTION_TIMEZONE_CHANGED`;
  - bytecode precompilation and device boot measurements;
  - a non-test-hooks device build profile;
  - env conformance run on Android.
- **1c, Flutter shell:** Home from `surfaces.db`, the conversation view from the transcript with tool rows and views, the trusted approval card on `ApprovalChannel` (including the restore confirm card from `inspect_archive`), unlock-required notification approvals, and Settings for grants, activity, budgets, secrets and export/restore.
- **1d, v1 built-in extensions:**
  - the `pidroid:*` module plumbing and `pidroid:db` (moved from 1a, ruling R-b);
  - `pidroid:device`, `pidroid:surface` and `pidroid:model`;
  - the built-ins: a2ui (`render_ui`), fs-search (on `listFiles`), web-fetch, conversation-meta, user-instructions, attachments, device;
  - the Ruling 9 `Intl`-polyfill revisit.

  Skills and mcp-http stay in Phase 2.
