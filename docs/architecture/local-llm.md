# On-Device LLM (LiteRT-LM + llama.cpp)

How PiDroid runs pi-coding-agent against a model executing entirely on-device, with no
network dependency at inference time. Read this before touching `src-tauri/plugins/tauri-plugin-local-llm/`,
`src-tauri/plugins/tauri-plugin-file-downloader/`, `src/local-llm/`, `src/extensions-default/local-model-provider.ts`,
or `src/agent/local-llm/`.

**Two engines, one plugin.** `tauri-plugin-local-llm` hosts TWO on-device inference engines behind
one Rust trait: the original **LiteRT-LM** engine (a thin forwarder into a Kotlin/JNI host, Android
only) and a newer **llama.cpp** engine (Rust-native via `llama-cpp-2`, every platform the crate
targets — Android, Linux, macOS, Windows). Which one runs a given catalog entry is a per-entry (and
per hardware-variant) **catalog field**, not something sniffed from the file — see "Two runtimes
behind one plugin" below. **The shipping catalog now carries both**: four `litert-lm` entries
(`qwen3-0.6b`, `qwen3-8b`, `gemma-4-e2b-it`, `gemma-4-e4b-it`) and four `llama-cpp` GGUF entries
(`qwen3.5-0.8b`, `qwen3.5-9b`, `gemma-4-e2b-it-gguf`, `gemma-4-e4b-it-gguf` — pinned by HF revision
SHA, see `docs/superpowers/decisions/2026-08-01-llama-cpp-model-catalog.md`). The llama.cpp path is
therefore no longer dormant, but it has still **never been verified on a real Android device or
emulator**, and constrained decoding is gated OFF by default for it — see "llama.cpp's own
constrained decoding" and "What remains unverified" below.

Most of this document — everything under "The `pidroid-local` provider seam" through "Speculative
decoding (MTP) knob" — describes the **LiteRT-LM engine specifically** and is marked as such in each
section's heading. Sections that apply to both engines, or exist only for llama.cpp, say so
explicitly.

**Related docs:**
- `docs/superpowers/specs/2026-07-24-local-llm-litert-design.md` — original (LiteRT-LM-only) design +
  validation log.
- `docs/superpowers/specs/2026-07-31-local-llm-llama-cpp-design.md` — the llama.cpp runtime's design spec.
- `docs/superpowers/decisions/2026-07-31-llama-cpp-android-build-spike.md` — the build/toolchain spike
  that proved `llama-cpp-2` links and runs on `aarch64-linux-android` before Task 5 committed to it.
- `docs/superpowers/decisions/2026-08-01-llama-cpp-version-choice.md` — why `llama-cpp-2`/
  `llama-cpp-sys-2` are pinned at exactly `=0.1.153`, the `common_chat_*` shim rationale, and (§10) what
  Task 6 measured about `n_rs_seq`/KV-prefix reuse on Qwen3.5.
- `docs/superpowers/decisions/2026-08-01-llama-cpp-model-catalog.md` — the locked GGUF artifacts
  (repo/revision/quant/sha256) for every llama.cpp catalog entry, including the Android-emulator test
  model this document's "Test-model provisioning" section describes.
- `docs/architecture/security.md` (capability gating referenced below).
- `docs/superpowers/decisions/2026-05-20-shadow-dir-vs-tauri-plugin.md` (why these two features are
  Tauri plugins, not shadow-dir code).

---

## Two plugin boundaries

Two new Tauri mobile plugins live under `src-tauri/plugins/`, each an independent Gradle library
module wired in by Tauri's own build system (`build.rs`'s `.android_path("android")`) — **not** by
`scripts/sync-android-sources.sh`'s shadow-dir rsync, which only ever touches
`src-tauri/gen/android/app/`. This is what makes them safe where the reverted 2026-05-20 plugin
attempt wasn't: `MainActivity`/`AgentService` reference Gradle-generated app-module types
(`TauriActivity`, `WryActivity`) that can't live in a library module, but neither of these plugins
touches PiDroid or generated types at all.

- **`tauri-plugin-file-downloader`** — generic background downloads via Android `DownloadManager`.
  Model-agnostic: moves `(url, headers) → file` and knows nothing about LLMs.
- **`tauri-plugin-local-llm`** — the on-device engine host (load, generate, cancel, status), now
  hosting BOTH the LiteRT-LM engine (Kotlin/JNI, Android only) and the llama.cpp engine (Rust-native,
  every platform) behind one dispatcher — see "Two runtimes behind one plugin" below.

**Self-contained, future-standalone.** Both are structured for later extraction into their own
repositories: own workspace crate, standard plugin layout (Rust core, `android/`, `guest-js/`,
`permissions/`, README), and Kotlin that uses `applicationContext` only — never a reference to
`MainActivity`/`AgentService` or a Gradle-generated type. Anything PiDroid-specific (the model
catalog, Settings UI, the worker provider, capability grants) lives in the app, never in a
plugin. Both plugins' commands are ACL-granted via `file-downloader:default` / `local-llm:default`
in `src-tauri/capabilities/default.json` — `service_ipc.rs` documents the mechanism (the service
WebView's direct-Rust-dispatch path, which honors the same registered command handler and ACL as
the main WebView) but is not itself where the grant lives. This is what keeps both plugins working
when the worker is hosted in the foreground-service WebView (`applicationContext`, not the
Activity, is exactly what makes that safe — see `docs/architecture/foreground-service.md`).

### K2 (KGP 2.4.10) is required, at runtime, for the local-llm plugin

`litert-lm-android:0.14.0`'s classes are compiled by Kotlin 2.3.x, but `tauri android init`
generates a root `build.gradle.kts` pinning `kotlin-gradle-plugin:1.9.25`. Compiling under 1.9 with
`-Xskip-metadata-version-check` *looked* sufficient (it built cleanly), but the first real
on-device `generate()` crashed with:

```
NoSuchMethodError: No static method close$default(...)Z in class Lkotlinx/coroutines/channels/SendChannel;
  at com.google.ai.edge.litertlm.Conversation$JniMessageCallbackImpl.onDone(Conversation.kt:384)
```

litert-lm emits the interface default-arg synthetic as a static-on-interface method (the Kotlin
2.3 convention); only `kotlinx-coroutines-android >= 1.11.0` exposes it that way, and 1.11.0's
transitive stdlib is Kotlin-2.2 metadata a 1.9 compiler can't model. So the fix is a real Kotlin
Gradle Plugin bump, not a compiler flag. `scripts/sync-android-sources.sh` applies it on every
sync, since `tauri-cli` offers no hook and its own vendored Android modules (`:tauri-android`,
`tauri-plugin-deep-link`, `tauri-plugin-opener`) aren't K2-ready in the pinned 2.11.5 release:

1. `sed`s the generated root `build.gradle.kts`'s `kotlin-gradle-plugin` version to `2.4.10`
   (fails loudly if the expected classpath line is missing).
2. Copies each of the three third-party modules out of the read-only cargo registry into a
   gitignored vendored tree, rewrites their K2-incompatible `kotlinOptions {}` String DSL to
   `compilerOptions {}`, and repoints the Gradle projects at the copies via a generated
   `k2-vendor.gradle` hooked into the root `settings.gradle` (applied *after* the generated
   `tauri.settings.gradle`, since that file is regenerated by `cargo_mobile2` after this
   pre-build sync runs and would otherwise clobber a direct edit).

Both steps are idempotent and version-agnostic, and the vendoring step no-ops once a module is
already K2-clean — delete the whole block once a released Tauri ships the `compilerOptions`
migration. Full detail and citations: `src-tauri/plugins/tauri-plugin-local-llm/README.md`
("Toolchain").

---

## Two runtimes behind one plugin

`src-tauri/plugins/tauri-plugin-local-llm/src/engine.rs` defines one trait, `LocalLlmEngine`
(`load`/`generate`/`cancel_generation`/`unload`/`status`/`runtime`), implemented by two structs:

- **`LiteRtLmEngine`** (`litertlm_engine.rs`) — a thin forwarder to the Kotlin/JNI host
  (`LiteRtLmEngineHost.kt`), Android only. Everything from "The `pidroid-local` provider seam" through
  "Speculative decoding (MTP) knob" below describes this engine.
- **`LlamaCppEngine`** (`llama_cpp_engine.rs` + the `llama/` submodule) — Rust-native, built directly
  against `llama-cpp-2`/`llama-cpp-sys-2` (pinned `=0.1.153`) plus a hand-written `extern "C"` shim
  over llama.cpp's own `common_chat_*` C++ API. No Kotlin, no JNI, no second Gradle module — it
  compiles for every platform the plugin's `Cargo.toml` targets (`android`, `linux`, `macos`,
  `windows`), which is what makes it directly testable on a development host via `cargo test`, not
  only on-device (see "What remains unverified" at the end of this document and
  `docs/superpowers/decisions/2026-08-01-llama-cpp-version-choice.md`).

**Dispatch.** `LocalLlm` (also `engine.rs`) holds `RwLock<Option<Box<dyn LocalLlmEngine>>>` — **at
most one engine resident at a time**, across both types. `load_model` parses the request's
`runtime` field first (`Runtime::parse`, from `models.rs`), and if it differs from whatever is
currently resident, releases the old engine (its own `unload()`, which is what actually frees
multi-gigabyte weights) BEFORE constructing the new one — never the other way around, since two
resident engines at once is the OOM this design exists to prevent on a phone. This is a hard
memory constraint, not a style choice, and it is why llama.cpp lives inside this plugin rather than
as a second plugin: two plugins would mean two independent locks with no shared view of what is
resident. See `engine.rs`'s own extensive doc comments (`load_into_slot`) for the ordering guarantees
and their unit-test coverage.

**Selection is a catalog field, known before the file exists.** `src/local-llm/catalog.ts`'s
`LocalLlmRuntime = "litert-lm" | "llama-cpp"` is authored per `LocalModelEntry` AND, independently,
per `LocalModelVariant` (a hardware-specific artifact can run a DIFFERENT engine than its parent
entry — `runtimeForSlot(entry, soc)` resolves the effective runtime for a given SoC slot, falling
back to the entry's own `runtime` for the portable slot or an unrecognized SoC; `backendsForSlot`
does the analogous thing for the backend list). The runtime decides the artifact's file EXTENSION
(`artifactFileName`: `model.litertlm` vs `model.gguf`) but lands in the exact same
`downloads/models/<id>/<soc>/` directory layout either way — see "Model storage path" below, which
applies to both engines unchanged. `local-model-provider.ts` reads `runtimeForSlot` once per load and
sends it on the wire (`load_model`'s `runtime` field, plus `contextSize: entry.contextWindow` for a
`llama-cpp` slot only — a LiteRT-LM artifact bakes its context length in at conversion time, so the
field is meaningless for that runtime and always omitted).

**The wire protocol needed NO per-runtime changes.** `LlmEvent` (`text_delta` / `thinking_delta` /
`tool_call` / `usage` / `done` / `error`) is the same tagged union for both engines — this was a
deliberate Task 3 design goal, not an accident, and it is why `src/agent/local-llm/event-adapter.ts`
and `src/agent/local-llm/request-mapping.ts` needed zero edits to add the second engine. Both engines
independently produce the SAME shapes: LiteRT-LM's Kotlin host hand-builds them
(`LocalLlmPlugin.toJSObject`); llama.cpp's Rust engine builds them from
`common_chat_parse`/`common_chat_msg_diff`'s structured output (`generate.rs`'s
`chat_delta_to_events`) — see "Output text is scanned, not passed through" below for why that
matters (llama.cpp does NOT need an equivalent of `response-text-scanner.ts`).

**`constrainedDecoding`/`enableThinking`/`speculativeDecoding` are shared REQUEST fields with
per-engine INTERPRETATIONS**, not per-engine fields — see each field's own section below for what each
engine actually does with it. `speculativeDecoding` is the one exception worth flagging up front:
`LlamaCppEngine`'s `LoadModelRequest` construction never reads it at all — a documented no-op for
`llama-cpp`, not a bug (llama.cpp v1 scope excludes speculative decoding entirely; see "Speculative
decoding (MTP) knob" below).

### Build and toolchain (llama.cpp only)

`llama-cpp-sys-2` is a CMake-based sys crate — it compiles llama.cpp's C/C++ sources, not just links
a prebuilt library. Two consequences worth knowing before touching `Cargo.toml` or the Android build:

- **`ANDROID_NDK_ROOT` is load-bearing.** The CMake invocation needs it to find the NDK's toolchain
  file; `source scripts/android-env.sh` sets it (see AGENTS.md). Without it, the sys crate's build
  script fails during `cargo build --target aarch64-linux-android`, not silently.
- **`libc++_shared.so` packaging.** The crate's `android-shared-stdcxx` feature (default-on for this
  plugin — see `Cargo.toml`'s comment) makes CMake set `ANDROID_STL=c++_shared` and emit
  `cargo:rustc-link-lib=c++_shared`, which is what makes `cargo_mobile2` auto-package
  `libc++_shared.so` into the APK's `jniLibs` alongside `libpidroid_lib.so`. Confirmed via
  `llvm-readelf -d`: the linked `.so`'s `DT_NEEDED` includes `libc++_shared.so` (plus `libdl.so`/
  `libm.so`/`libc.so`) — see the version-choice decision doc §2.2 for the full on-device-target build
  log this was verified against.
- **The `common_chat_*` shim, and the symbol-linkage trap it guards against.** The pinned
  `llama-cpp-2` release deleted its own OpenAI-compat tool-calling FFI upstream (PR #1037), so
  `shim/chat_shim.cpp` compiles directly against llama.cpp's own `common/chat.h` and links
  `common_chat_*` symbols out of `libllama-common.a` (still built by the crate's default `common`
  feature). Because `libpidroid_lib.so` is a **cdylib**, rustc applies no `-Wl,--no-undefined` —
  if nothing in the Rust link graph referenced `llama_cpp_2`, the crate's rlibs (and the
  `common_chat_*` symbols with them) would silently drop out of the final `.so`, and the build would
  report success while every model load fails with a `dlopen` error far from the actual cause.
  `scripts/check-llama-shim-symbols.sh` is the guard: it inspects the built `.so` with `llvm-nm` and
  fails loudly if `common_chat_*` is undefined, or if neither `common_chat_*` nor the shim's own
  `pidroid_chat_*` symbols are defined at all (which would mean the check passed vacuously against a
  library that never linked the shim in the first place). It runs automatically via the npm `post*`
  hooks on `test:android:build`/`build:apk` — see the script's own header comment for the full
  rationale and where else it can be pointed.
- **The pin itself is `=0.1.153`, a floor we own a shim for, not a frozen dead end.** See
  `docs/superpowers/decisions/2026-08-01-llama-cpp-version-choice.md` for the full version-choice
  writeup (why not `0.1.146`, what `0.1.153` unlocked for Qwen3.5's `n_rs_seq`/recurrent-state
  rollback) and AGENTS.md's "Critical gotchas" for the one-paragraph summary.

---

## The `pidroid-local` provider seam

Engine-agnostic — this section describes the ONE code path both engines share on the JS/worker side.
`src/extensions-default/local-model-provider.ts` registers a `pi.registerProvider("pidroid-local",
{...})` extension — the same **documented custom-streaming-API path**
(`pi-coding-agent`'s `docs/custom-provider.md`) `anthropic-oauth-provider.ts` uses, not a fork of
the request pipeline:

- `streamSimple(model, context, options)` is the entire integration point. It resolves the
  catalog entry for `model.id`, resolves the effective slot runtime (`runtimeForSlot(entry,
  preferred.soc)` — see "Two runtimes behind one plugin" above), lazily loads its file into the
  native engine (`plugin:local-llm|load_model`, backend `"auto"`, plus `runtime` and — for a
  `llama-cpp` slot only — `contextSize: entry.contextWindow`), mints a fresh `requestId`, and invokes
  `plugin:local-llm|generate` with a Tauri `Channel` whose events are adapted
  (`src/agent/local-llm/event-adapter.ts`) into pi-ai's `AssistantMessageEventStream` — unchanged by
  which engine actually produced them, since `LlmEvent` is one wire shape for both (see above).
- **No `llm_request`, no `provider_hosts` allowlist entry, no HTTP.** The transport is Tauri
  `invoke()` calls through the worker's already-proxied `@tauri-apps/api/core` (the same `invoke`
  `worker.ts` uses for `approval_enforce`/`pin_extension`) — never the `fetch` shim. This means
  `PIDROID_MOCK_LLM=1` (which swaps `globalThis.fetch` for canned SSE) has **no effect** on this
  provider: it never touches `fetch`, so unit/E2E coverage mocks the plugin's `invoke` surface
  directly (`deps.invoke` DI, mirroring `net-host-api.ts`'s `InvokeFn` pattern) rather than the
  LLM-fetch mock.
- **Settle-on-reject.** If `invoke()` rejects before any wire event ever arrives (missing model
  file, `UNSUPPORTED_PLATFORM` on desktop, any native failure with no stable error code), the
  `try/catch` around the whole call always resolves the stream with one `{ type: "error" }` event
  — otherwise the agent loop would hang waiting for a `done`/`error` that never comes. There is no
  stable, parseable "missing file" error code coming back from the Kotlin host, so every
  non-`UNSUPPORTED_PLATFORM` failure collapses to the same readable
  `"Download this model in Settings → Local model"` message.
- The model appears in `SettingsView`'s picker via `ModelRegistry` automatically — every catalog
  entry is registered regardless of pinned/downloaded state, so unpinned/undownloaded models are
  visible but fail generation readably rather than being hidden.

### `register-provider`, not `network` — the local-provider guarantee

`local-model-provider` declares `capabilities: ["register-provider"]` in `worker.ts`, deliberately
**without** `network`. This is PiDroid's own extension-capability layer (`extension-host.ts`'s
`wrapPiForExtension`/`METHOD_CAP` table, see `docs/architecture/security.md`), not
`pi-coding-agent`'s own gating: `pi.registerProvider`/`unregisterProvider` are gated by their own
`register-provider` capability (split out from `network` specifically so a local, on-device
provider can be declared, and audited, without ever holding network access).

Holding `register-provider` alone is not a rubber stamp, though: `wrapPiForExtension` additionally
runs **registration-time validation** on every `pi.registerProvider(...)` call from an extension
that lacks `network`. First, an unconditional guard rejects the call outright if the provider id is
a pi-ai **built-in** or was already registered by a **different** extension this load pass — this
matters because pi-coding-agent's `composeModelProvider` only routes a model through the
extension's own `streamSimple` when `model.api === extension.api`; overriding a built-in id (or
grafting onto another extension's registration) with no `models[]` of its own would otherwise keep
the built-in's whole model list — and its credentials — routed through pi-ai's *real* HTTP client at
an attacker-controlled `baseUrl`, `streamSimple` never invoked. Second, for a brand-new,
extension-owned, non-built-in id, a config-shape check rejects any config carrying an HTTP-transport
or credential marker (`oauth`, `headers`, `authHeader`, `refreshModels` unconditionally;
`baseUrl`/`api`/`apiKey` unless paired with BOTH `streamSimple` AND a non-empty `models[]`; any
`models[]` entry's own `baseUrl`/`api`/`headers` unconditionally). `local-model-provider`'s real
config (`src/extensions-default/local-model-provider.ts`) DOES set top-level `baseUrl`/`apiKey`/`api`
alongside `streamSimple` and its own `models[]` — those top-level fields are placeholders required by
`pi-coding-agent`'s own `validateExtensionProvider` bookkeeping ("`baseUrl` is required when defining
custom models", "no authentication method configured"), never actually used for a network request:
`composeModelProvider` only ever invokes this provider's own `streamSimple` (backed by Tauri
`invoke()` to the on-device local-llm plugin — whichever engine the entry's `runtime` names — never
`pi.fetch` or pi-ai's built-in HTTP client)
because `local-model-provider`'s id has no built-in base, its `api` matches every one of its own
`models[]` entries, and none of them overrides its own `baseUrl`/`api`. That combination — no
built-in base, `api` matching all of the provider's own models — is what makes "`register-provider`
without `network`" a genuinely enforced guarantee for THIS provider specifically; read it as a
layered JS-realm guardrail (same "honest-but-buggy, not deliberately-malicious in-realm" scope as
the rest of Phase 3's capability model, see `docs/architecture/security.md`), backstopped in Rust by
the `provider_hosts` allowlist (`src-tauri/src/llm_request.rs`), not as an unconditional sandbox
around every possible `registerProvider` shape.

Omitting `register-provider` entirely makes every `pi.registerProvider()` call throw at
extension-load time in every environment (production, E2E, unit tests) — this was a real regression
caught by `tests/default-extensions-capabilities.test.ts`'s dogfood suite and 4 previously-red
Playwright specs when the two capabilities were still unified under `network`. `anthropic-oauth`,
by contrast, declares `["register-provider", "network"]`: its `oauth` config is exactly the marker
the validator rejects for a `network`-less caller, since a real OAuth login/refresh round-trip and
Bearer-token Anthropic Messages-API traffic genuinely leave the device.

---

## Output text is scanned, not passed through (LiteRT-LM only)

`src/agent/local-llm/response-text-scanner.ts` sits between the plugin's wire `text_delta`
events and `event-adapter.ts`'s pi-ai event emission. It exists because a raw on-device decode
gives us two things a hosted provider's API would have resolved server-side:

- **Inline reasoning.** LiteRT-LM has no separate reasoning channel, so a reasoning model emits
  its chain-of-thought as literal `<think>…</think>` text on the same channel as the answer.
  The scanner segments it, and the adapter emits `thinking_*` events + a `ThinkingContent`
  block, which `ChatView.tsx` already renders as a collapsible thinking block. Whether the
  model reasons at all is a separate control — see "Thinking is a setting" below.
- **Stop markers.** The decode terminates on the stop-token set baked into the `.litertlm`
  artifact. When that set doesn't match what the model actually emits, the token is
  detokenized into the text stream verbatim *and generation continues past the end of the
  turn*. `litert-community/Qwen3-0.6B` does exactly this with `<|endoftext|>` — Qwen3's
  `eos_token` moved from `<|im_end|>` to `<|endoftext|>` between tokenizer revisions, so
  conversions built against one revision mis-declare the other. The field report was a stray
  `<|endoftext|>` followed by a run-on continuation (the model enumerating its own tool list).
  `SamplerConfig` exposes only topK/topP/temperature/seed — there is no stop-sequence knob —
  so `STOP_MARKERS` is enforced here instead.

**Why app-side and not in `LiteRtLmEngineHost.kt`:** a table of per-model-family chat-template
tokens is PiDroid-specific knowledge, and both plugins are deliberately model-agnostic and
structured for extraction (see "Self-contained, future-standalone" above).

On a stop marker the adapter settles the stream with a normal `done`, drops everything after
it, and calls `PumpOptions.onEarlyStop`; `local-model-provider.ts` wires that to
`plugin:local-llm|cancel_generation`. Cancelling is what protects the **next** turn:
`LiteRtLmEngineHost.generate`'s `CancellationException` arm discards the conversation, so the KV
cache holding the dropped run-on text is thrown away and the following request replays a clean
history. Letting the decode finish instead would leave that garbage in the engine's context for
the rest of the session, because the prefix-delta rule below matches the engine's own turn by
role and never re-sends it. Cost: one conversation rebuild per affected turn.

Markers can arrive split across wire deltas, so the scanner withholds any trailing partial
match and releases it on `flush()` (called on `done`/`error`/`tool_call`) — no output is
dropped, only delayed.

### llama.cpp needs no equivalent scanner

Both problems this section solves are structural non-issues for the llama.cpp engine, because
llama.cpp's own `common_chat_parse` (via the `common_chat_*` shim — see "Two runtimes behind one
plugin" above) already separates a turn into `content` / `reasoning_content` / `tool_calls` using the
model's OWN embedded chat template as the parser's grammar, rather than us re-deriving that structure
from raw text after the fact:

- **Reasoning** arrives as its own `reasoning_content` diff (`generate.rs`'s `chat_delta_to_events`),
  emitted directly as `LlmEvent::ThinkingDelta` — never inline `<think>` text needing to be
  segmented out. There is no artifact-shape split to reason about either (unlike LiteRT-LM's
  stripped-vs-jinja-preserving distinction below): every llama.cpp GGUF carries its full chat
  template, so the parser's separation always applies (or does not, uniformly, for a template with no
  reasoning support at all — see "Thinking is a setting" below).
- **Stop/tool-call syntax** never reaches the visible text stream in the first place: `chat_shim`'s
  PEG-arena parser (`common_chat_templates_apply`'s `parser` output) is what turns raw generated text
  into a structured `tool_calls` array; only genuine `content` becomes `text_delta` events. There is
  no analogue of `STOP_MARKERS`' "wrong EOS token" failure mode, because llama.cpp's own EOG-token
  detection (`model.is_eog_token`) is read from the GGUF's own vocabulary metadata, not a
  separately-declared stop-token SET that can drift out of sync with a specific conversion.

---

## Thinking is a setting

`enableThinking` is a shared wire field (`LocalLlmRequest.enableThinking` — see "Two runtimes behind
one plugin" above), but the two engines carry it to the model by different mechanisms. This section
(through "The Settings thinking-level control is model-driven") describes the **LiteRT-LM** mechanism,
`extraContext`; llama.cpp's own mechanism is its own subsection near the end of this section.

A reasoning model's template decides for itself whether to emit a `<think>` block, gated on an
`enable_thinking` variable — Qwen3's is:

```jinja
{%- if not enable_thinking|default(true) %}{{- '<think>\n\n</think>\n\n' }}{%- endif %}
```

**`default(true)`** — so a model whose template reads this variable *thinks unless told not to*.
LiteRT-LM carries the variable through `extraContext`, on both `ConversationConfig.extraContext`
and the `extraContext` argument to `sendMessageAsync` (v0.14.0). `LiteRtLmEngineHost` passes it in
**both** places: the config's covers the preface and the `initialMessages` replay, while
`sendMessageAsync`'s covers the message carrying the generation prompt — the one that actually
decides whether the empty think block is pre-filled. Passing only the former would leave every
append-fast-path turn rendering with the template default. It is also part of
`ConversationSignature`, so flipping it forces a rebuild rather than mixing two renderings in
one KV cache.

The value comes from the session's existing **thinking level**. pi-agent-core collapses that to
exactly the signal the provider needs (`agent.js`): `reasoning: thinkingLevel === "off" ?
undefined : thinkingLevel`. So `SimpleStreamOptions.reasoning === undefined` means off, anything
else means on. LiteRT-LM's knob is a boolean, not a token budget, so the graded levels
(minimal/low/medium/high) are all equivalent here.

**`LocalModelEntry.thinking` gates the whole thing**, and drives the registered model's pi-ai
`reasoning` flag. That flag is load-bearing in a non-obvious way: `getSupportedThinkingLevels`
returns `["off"]` for a `reasoning: false` model and `sdk.js` clamps the session level against
that list — so a blanket `false` pins every local session to "off" *and* makes the Settings
control inert. Entries whose template does not read `enable_thinking` keep `thinking: false`,
so we never advertise a control that silently does nothing.

`thinking` says nothing about which **delimiters** a model wraps its thinking in, and the two
can disagree. Gemma 4 is a thinking model that thinks by default, but is documented as using
`<|channel>thought … <channel|>` rather than `<think>` — a pair the scanner does not know. If
that holds for the LiteRT-LM conversion, its thinking renders as answer text even though the
on/off control works. Confirm against a real generation and extend
`THINKING_OPEN_MARKERS`/`THINKING_CLOSE_MARKERS` if so.

### The `enable_thinking` control only binds when the artifact preserves the Jinja template

Whether `enable_thinking` does anything depends on how the `.litertlm` artifact was **converted**,
not on any app-side code. `litert-torch`'s `export_hf` has a `use_jinja_template` flag:

- **`use_jinja_template=False`** (the default community recipe, e.g. `litert-community/Qwen3-0.6B`)
  stores only a stripped prefix/suffix template. It contains **no** `enable_thinking` conditional
  and **no** tool-rendering block, so `extraContext`'s `enable_thinking` binds to nothing (it is
  silently inert — an unused Jinja variable) and the model never learns the `<tool_call>` output
  convention. On-device verification (Qwen3-0.6B) confirmed both symptoms: `enableThinking=false`
  did **not** suppress the `<think>` block, and tool calls came back as plain text.
- **`use_jinja_template=True`** stores the model's full Jinja `chat_template` into
  `llm_metadata.jinja_prompt_template`. Then `enableThinking=false` genuinely suppresses thinking
  (verified: ~10× fewer completion tokens vs. `true`), and tool calls surface as structured
  `tool_call` events. Self-converting Qwen3-0.6B this way is CPU-only, no GPU, ~3.5 min.

So a catalog entry's `thinking: true` is only truthful for a jinja-preserving artifact. If we ship
a stripped-template artifact, its thinking control is inert (see the "never advertise a control
that silently does nothing" rule above).

### Thinking surfaces two ways: inline `<think>` text, or the host "thought" channel

How the model's thinking reaches the UI also depends on the artifact:

- **Stripped-template artifact** — thinking comes inline as literal `<think>…</think>` text in the
  answer stream. `response-text-scanner.ts` splits those runs out into `thinking_*` events.
- **Jinja-preserving artifact** — LiteRT-LM routes thinking onto a separate **"thought" channel**
  (`Message.channels["thought"]`), *not* into the answer text. The plugin host (`LiteRtLmEngineHost.kt`)
  reads that channel and forwards each incremental fragment as a distinct **`thinking_delta`**
  wire event; `event-adapter.ts` maps it to the same `thinking_start`/`_delta`/`_end` +
  `ThinkingContent` pipeline the scanner uses, so both artifact kinds render identically in the
  collapsible thinking block. Without this the channel content would be dropped (the host only
  forwards `Content.Text`), and the reasoning would vanish even though the model produced it.

Both `thinking_delta` (channel) and inline `<think>` text (scanner) feed the **same** provider-neutral
pi-ai `ThinkingContent` path — the one Anthropic and other remote providers already use. A given
artifact only produces one of the two, so there is no double-rendering.

### The Settings thinking-level control is model-driven

`list_models` ships `ModelInfo.thinkingLevels` — `getSupportedThinkingLevels(model)` computed
worker-side, because the authority is the full `Model<Api>` in the ModelRegistry and that never
crosses the wire. `SettingsView` renders exactly those options and snaps its selection back into
range when the model changes; the hardcoded seven-level list is now only a fallback for a model
that declares none (including the "Custom…" free-text path). This applies to remote providers
too — before it, the picker offered levels `clampThinkingLevel` would silently discard, so the
UI and the session could disagree about what was set.

`getSupportedThinkingLevels` isn't one fixed list, either — pi-ai's `Model.thinkingLevelMap` lets
each model opt individual levels in or out (`null` excludes a level; `xhigh`/`max` are excluded
by default unless explicitly mapped), and remote providers use this for real: Bedrock's Claude
model defs (`@earendil-works/pi-ai/providers/amazon-bedrock.models.js`) declare different subsets
per model, and `anthropic-messages.js`'s `mapThinkingLevelToEffort` lets a model's map override
which provider-side effort string a level sends. **Local models set `thinkingLevelMap` too** —
`local-model-provider.ts`'s `LOCAL_LLM_THINKING_LEVEL_MAP` nulls out `minimal`/`low`/`high`,
leaving exactly `["off", "medium"]` for a reasoning-capable entry. This isn't cosmetic: without
it, `getSupportedThinkingLevels` falls back to its full default list (nothing filtered out except
the opt-in-only `xhigh`/`max`), so Settings offered five graded levels for a control whose actual
signal — `enableThinking` on `LocalLlmRequest` — is boolean (see "Thinking is a setting" above).
Picking "medium" vs "high" for a local model changed nothing on-device; the map makes the picker
honest about that instead of implying a token-budget-style spectrum LiteRT-LM doesn't have.
`LOCAL_LLM_THINKING_LEVEL_MAP` is applied to a registered model regardless of which engine runs it —
both engines' thinking control is a boolean, so this map is correct for a `llama-cpp` entry too, not
LiteRT-LM-specific despite living in the same file as the rest of this section's LiteRT-LM mechanism.

### llama.cpp's own `enable_thinking` mechanism

No `extraContext`, no separate "thought channel" concept, no artifact-shape split (stripped vs.
jinja-preserving) — a llama.cpp GGUF always carries its full chat template, so the mechanism above's
whole "only binds when the artifact preserves the Jinja template" caveat does not apply here. Instead:

- `LocalLlmRequest.enableThinking` is threaded straight into `chat_shim`'s template inputs
  (`common_chat_templates_inputs.enable_thinking` — `generate.rs`'s `build_template_inputs`) on every
  request. Unlike LiteRT-LM's request-shaped `Option<bool>`, this defaults to `true` when the request
  omits it (`request.enable_thinking.unwrap_or(true)`) — matching the template convention above
  (`enable_thinking|default(true)`) directly rather than leaving an absent value for the template's
  own Jinja default to resolve, since llama.cpp's `chat_shim` always supplies a concrete boolean.
  Whether this actually toggles anything is, exactly as for LiteRT-LM, entirely up to whether the
  model's own template reads the variable — a template that doesn't is silently unaffected, never an
  error.
- The parser's output already separates `reasoning_content` from `content` structurally (see
  "llama.cpp needs no equivalent scanner" above) — `chat_delta_to_events` turns a `reasoning_content`
  diff into `LlmEvent::ThinkingDelta` directly. There is no second path to keep in sync the way
  LiteRT-LM's inline-`<think>`-vs-thought-channel split requires, because there is only ever one path.
- `reasoning_content` extraction is requested UNCONDITIONALLY, regardless of `enableThinking`
  (`generate.rs`'s `reasoning_extraction_is_always_requested` test) — this only matters for a template
  that emits reasoning content the request didn't ask for (not the common case), and keeps the parser
  behaviour uniform rather than branching on the same field twice.

### Constrained decoding is a Settings toggle — shared field, per-engine mechanism

`constrainedDecoding: "auto" | "on" | "off"` is a single wire field and a single Settings control
(Settings → Local model), but the two engines act on it completely differently. This subsection
covers the LiteRT-LM mechanism; llama.cpp's own is its own subsection right after, and it carries
**the single largest residual risk in this whole feature** — read it before shipping any
`runtime: "llama-cpp"` catalog entry.

`ExperimentalFlags.enableConversationConstrainedDecoding` ("primarily used for function calling",
upstream default `false`) used to be hardwired on whenever a request declared tools. It is now a
three-way request field, `constrainedDecoding: "auto" | "on" | "off"`, surfaced in Settings →
Local model. `"auto"` keeps the tools-present heuristic, so the default behaviour is unchanged;
`"on"`/`"off"` force it so the flag can be A/B'd on-device without a rebuild. It joins
`ConversationSignature`, so changing it rebuilds the conversation.

The mode is main-thread state (`src/lib/local-llm-settings.ts`, localStorage) pushed over Pi RPC
— it is PiDroid's own knob, and pi's `SettingsManager` is a typed upstream surface with no
generic key/value API to hang it on. The consequence is that the worker's copy is module state
that a worker restart resets to `"auto"`, so **`App.tsx` re-pushes it at boot** rather than
relying on the Settings screen having been opened. That is the "re-apply path" bug shape from
`docs/dev/test-infrastructure.md`; `tests/local-llm-constrained-decoding.test.tsx` covers it.

Whether this wants to become a per-model setting is an open question. It plausibly does — the
flag's usefulness depends on the model's tool-call grammar, and the catalog already carries
per-model capability columns (`toolCalling`, `thinking`, `backends`). The reason it is global
today is that there is no evidence yet about which models it helps: one on-device A/B is what
turns this into a `LocalModelEntry` column with a per-entry default, exactly as `thinking` is.

**Historical note.** Before this was wired, PiDroid set neither `extraContext`, so every local
turn ran with the template default (thinking ON) and no way to change it, while
`reasoning: false` simultaneously pinned the Settings level to "off". On Qwen3-0.6B that
produced turns spent entirely on reasoning with no answer and no tool call.

### llama.cpp's own constrained decoding — and the `GGML_ASSERT` abort risk

`constrained_decoding_enabled(request)` in `generate.rs` reads the same three-way
`"auto"/"on"/"off"` REQUEST FIELD LiteRT-LM does, and resolves it completely differently. **The two
engines never share a resolver**: `litertlm_engine.rs` forwards the raw string across JNI and the
Kotlin host applies its own rule; `generate.rs` applies the one below. So this is one wire field with
two independent meanings, not one rule with an exception.

**llama.cpp** (`constrained_decoding_enabled_for`, which `constrained_decoding_enabled` calls with
this module's own `Runtime::LlamaCpp`):

| `constrained_decoding` | resolves to |
|---|---|
| absent / `"auto"` / unrecognized | **disabled** — the abort gate below |
| `"on"` | enabled |
| `"off"` | disabled |

That `"auto"` row is the `GGML_ASSERT` gate described two subsections down: off by default, with
`"on"` the deliberate opt-in that arms the grammar. Before the gate the rule was the
runtime-independent `!matches!(request.constrained_decoding.as_deref(), Some("off"))`. The function
still takes a `Runtime` and still has a `litert-lm` arm — that is what makes it legible and testable
as a runtime-KEYED gate rather than a bare default flip in a llama-only file — but **that arm is
exercised by unit tests only** and is not a claim about how LiteRT-LM behaves.

**LiteRT-LM**, for contrast, resolves the same field in Kotlin
(`LiteRtLmEngineHost.kt`'s `constrainedDecodingFor`): `"on"`/`"off"` force the flag, and anything
else — including absent and unrecognized — falls back to a **tools-present heuristic**, i.e. on iff
the turn declares tools. It also toggles something else entirely
(`ExperimentalFlags.enableConversationConstrainedDecoding`, not a grammar sampler).

Back to llama.cpp. Whether the grammar sampler is
actually ADDED to the chain is gated separately, at the call site
(`!applied.grammar.is_empty() && constrained_decoding_enabled(request)`) — unchanged by the gate: a
template that produced a grammar AND a request the table above resolves to enabled. **There is no
"declares tools" condition anywhere in this check** — a tool-FREE request against a template that
happens to emit a grammar (uncommon today, but not something this function rules out) is treated
exactly the same as a tool-declaring one. This matters for the abort risk two
subsections down: do not read "auto" as "only engages when tools are declared." What it toggles is
completely different from LiteRT-LM's flag, too: whether llama.cpp's own **grammar sampler**
(`LlamaSampler::grammar`/`grammar_lazy_patterns`) is added to the sampling chain at all. The grammar
itself is not PiDroid's — `common_chat_templates_apply` derives it from the model's OWN embedded
template (its tool-call syntax section), and, for templates that gate tool-call syntax behind a
trigger phrase (Qwen3.5's is the literal string `<tool_call>`), a set of **trigger patterns** that
arm the grammar lazily so free-form prose before the trigger is not constrained at all — only text
after the model has committed to calling a tool is. `grammar_triggers_to_sampler_inputs` (`generate.rs`)
converts the template's declared triggers into what `LlamaSampler::grammar_lazy_patterns` needs;
Task 6's fix round 2 corrected a bug there that silently dropped `WORD`-type triggers (Qwen3.5's own
trigger type), which had made `constrained_decoding: "on"` a no-op for most tool-tuned model families
until then — see the plan doc's `CORRECTED 2026-08-01` note on its Task 6 Step 5 for the fuller
story, plus task-6-report.md's fix-round-2 writeup.

**The risk, precisely.** Once the grammar is genuinely armed (post fix round 2), it is on a **live**
decode path for the first time. If the model emits tool-call-shaped text that the grammar then
REJECTS — a template/grammar mismatch, or the model going off-script after the trigger fires — the
grammar's internal parse stacks can go empty, and llama.cpp's `llama_grammar_accept` trips
`GGML_ASSERT(!stacks.empty())` (`llama-grammar.cpp:940`). **`GGML_ASSERT` calls `abort()`.** This is a
hard process-level abort, not a Rust panic or a `Result::Err` — `llama_cpp_engine.rs`'s
`catch_unwind` around the decode thread (see "Two runtimes behind one plugin" above, "Contract for
engine implementors") cannot intercept it, because there is no Rust unwinding to catch. A grammar
rejecting post-trigger text kills the WHOLE APP PROCESS, not just the one turn — on Android this is a
crash the user sees, not a readable `{type: "error"}` event `event-adapter.ts` could turn into a
message.

One reachable route to this WAS found during Task 6 (the double-`sampler.accept()` bug — see
`generate.rs`'s comment at the token-sampling loop) and is now fixed and covered by a unit test. What
has **not** been ruled out is a grammar/template pairing that rejects legitimate model output for a
reason unrelated to that specific bug — e.g. a model that drifts from its own template's expected
tool-call syntax under sampling temperature, or a template whose grammar is simply too strict for
what the model actually tends to emit. `llama_cpp_engine.rs`'s
`a_tool_tuned_model_emits_a_structured_tool_call` cargo test (env-gated on
`PIDROID_GGUF_TEST_MODEL_TOOLS`) has exercised the grammar-armed path successfully against
Qwen3.5-0.8B, greedy-sampled, on a development host — see task-10-report.md for that run's real
output — but that is ONE model, ONE prompt, ONE (deterministic, temperature-0) sampling configuration,
and it has never run on an Android device or emulator, where the process-level blast radius (does an
abort() inside the foreground service's hidden WebView process take the visible activity down with
it, or only the background one?) is also unverified — see "What remains unverified" at the end of
this document.

**The gate that landed, and what retires it.** This was documented-only through Task 10 (a
Settings-default flip would have been unobservable while no shipping catalog entry was
`runtime: "llama-cpp"`). Task 11 landed the four GGUF entries, so it landed the gate in the same
change, in the shape this section prescribed: **runtime-keyed, inside
`constrained_decoding_enabled` itself**, not a Settings default. A global localStorage toggle was the
wrong shape precisely BECAUSE "auto" arms the grammar for any grammar-producing template regardless
of whether the request declares tools (see the correction above) — it cannot distinguish "this
catalog entry's template is known to arm a grammar, gate it" from "this one never produces a grammar,
there's nothing to gate", and it would have gated LiteRT-LM's unrelated flag along with it.

`constrained_decoding_enabled_for` is unit-tested over the whole three-way x two-runtime table
(`llama::generate::tests::auto_is_runtime_keyed_while_on_and_off_mean_the_same_everywhere`), plus a
second test that this module's own decode path really routes through the `llama-cpp` key rather than
retaining the old unkeyed rule.

**What retires it:** real device testing — sampled (not just greedy), across several catalog models
(both Qwen3.5 sizes at minimum, ideally a Gemma 4 entry too, since Gemma 4 uses an entirely different
parser, `COMMON_CHAT_FORMAT_PEG_GEMMA4`) — exercising tool-calling without triggering this abort.
Until then, `constrained_decoding: "on"` is how that testing reaches the armed path; it is what
`a_tool_tuned_model_emits_a_structured_tool_call` sets, which is why that test still exercises the
grammar under the gate. Note what the gate costs while it is on: llama.cpp's tool-call PARSING is
unaffected (`common_chat_parse` and the PEG arena run either way — the env-gated tool test passes
with the grammar armed *or* not), so what is given up is the sampler-level guarantee that post-trigger
text is well-formed, not tool calling itself.

---

## Conversation-state mapping (prefix-delta rule) (LiteRT-LM only)

pi-ai sends the full message history on every request; a LiteRT-LM `Conversation` holds native
KV-cache state. `LiteRtLmEngineHost.kt` keeps one live `Conversation` plus a record of the message
prefix it has already ingested, so most turns can append just the delta instead of replaying the
whole history:

- **Fast path** — the incoming history extends the ingested prefix *and* the conversation was
  built with the same system prompt / tool set / sampling config: send only the delta, as one
  `Message` in exactly one of two shapes — a single `user` message, or all pending tool results
  folded into one `Message.tool` (order is the contract; tool-call ids don't route, since
  LiteRT-LM keys `ToolResponse` by name and `ToolCall` carries no id).
- **Rebuild (correctness fallback)** — anything else (edited history, changed tools/config, new
  session, a delta not expressible in one of the two shapes above): close the conversation and
  replay it, with all but the final message passed as `initialMessages` and the last one sent.

**The `EngineTurn` cap.** Positions where the *engine* produced the reply can't be content-matched
— the model's answer sits in the KV cache and there's no guarantee the caller re-serializes it
byte-identically — so those positions are matched by role instead, capped at *N* consecutive
assistant messages, where *N* is exactly how many the engine's own turn emitted (one per tool
call, or one for a text-only turn — the flat wire `LlmMessage` shape carries at most one tool call
per message, so a turn with parallel tool calls becomes several consecutive assistant messages).
The cap exists because an *uncapped* role-match would silently swallow any assistant message an
adapter injected at that position, treating caller-supplied content as if the engine had produced
it. **Guarantee, precisely:** a content mismatch on any caller-supplied message costs a replay,
never a wrong answer; the capped role-matched positions are weaker — an inserted assistant message
landing exactly within the count is treated as the engine's own output and not re-sent. Adapters
must never synthesize assistant messages the engine didn't produce; anything that would overflow
the cap falls back to a replay, which is safe.

**Reasoning content the caller never replays back.** Field report: `nativeSendMessageAsync` threw
`INTERNAL: The new rendered template string does not start with the previous rendered template
string` on the append immediately following a turn whose answer opened with thinking. Root cause is
the same underlying fact surfacing through two different mechanisms, depending on how the loaded
`.litertlm` artifact packages reasoning (see "Thinking surfaces two ways" above) — and PiDroid's
catalog ships **both** kinds:

- **Stripped-template** (`litert-community`'s defaults, e.g. `litert-community/Qwen3-0.6B`): the
  model emits `<think>…</think>` as literal inline `Content.Text` — real reasoning, or on a trivial
  prompt an empty stub the model produces on its own initiative — **regardless of the
  `enable_thinking` request field**, since a stripped template never reads that variable at all
  (see "The `enable_thinking` control only binds when the artifact preserves the Jinja template"
  above). `response-text-scanner.ts` splits that block out before `request-mapping.ts`'s
  `mapAssistantMessage` ever sees it (mapping decision 5: `ThinkingContent` dropped, no marker).
- **Jinja-preserving** — including `gbpeck/Qwen3-0.6B-litertlm-jinja`, **the entry PiDroid's own
  catalog actually ships for Qwen3 0.6B** (`src/local-llm/catalog.ts`; built specifically so
  `enable_thinking` and tool-calling work, unlike the stripped default): the same kind of reasoning
  instead rides LiteRT-LM's separate "thought" channel (`Message.channels["thought"]`), never
  touching `Content.Text` at all. `event-adapter.ts` maps the resulting `thinking_delta` wire events
  to the same dropped-on-replay `ThinkingContent` path.

Either way, the very next turn's reported text for that position is shorter (or entirely missing
channel content) than what LiteRT-LM's own KV cache actually holds for it.

Two layers guard against this, in order:

1. **Proactive.** `LiteRtLmEngineHost` records, per engine-produced turn, both the exact
   `Content.Text` it streamed (`IngestedEntry.EngineTurn.rawText`) and whether any wire chunk
   carried non-empty channel data (`EngineTurn.hadChannelContent`) — both captured before any
   JS-side post-processing. `appendPlan` refuses the fast path past a turn whenever
   `hadChannelContent` is true (unconditional — there is no text to compare a channel against) or
   `rawText` does not match what the caller reports back. This is the same "role-matched positions
   are weaker, so verify what you can" principle the `EngineTurn` cap above already uses, and it's
   knowable the moment a turn finishes streaming, without any native round trip — the fix that
   actually avoids the error rather than recovering from it.
2. **Backstop.** `generate()` still recognizes this one native failure signature (message-substring
   matched, since `LiteRtLmJniException` carries no error code) and retries once via a forced
   rebuild, transparent to the caller, in case some other divergence neither proactive check
   anticipates reaches the native layer. Safe to retry the whole request rather than resume
   mid-stream — "Failed to start nativeSendMessageAsync" means the check runs before any token is
   decoded, so no `HostEvent` has been emitted yet.

Expect the proactive checks (not the backstop) to be what actually fires: essentially every turn on
a thinking-capable Qwen3 catalog entry — stripped or jinja-preserving — opens with at least an
empty thinking block, so essentially every append attempt following one would need one of the two.

## Token-prefix reuse (llama.cpp)

llama.cpp has no equivalent of a `Conversation` object with its own prefix-tracking bookkeeping —
`request-mapping.ts` re-sends the full message history on every request (never edited to do
otherwise — see the Global Constraints on this file), and `LlamaCppEngine`'s job is to avoid
re-DECODING the tokens it has already decoded, working directly against the KV cache:

- **`append_only_prefix_len(cached, prompt_tokens)`** (`stream_decode.rs`) is deliberately simple: it
  returns the length of the previously-cached token sequence ONLY IF the new turn's tokenized prompt
  is byte-for-byte identical over that whole prefix and strictly longer; otherwise `0`. No
  longest-common-subsequence search, no partial-match heuristics — a token-level strict-extension
  check.
- **`reuse_kv_prefix`** (`generate.rs`) acts on that answer via `llama_memory_seq_rm`, which — for an
  ATTENTION kv cache — can truncate at any position for free (rows past the cut are simply dropped).
  So the removal it issues is always one of exactly two shapes: `[len, ∞)` (remove nothing, because
  the prefix already covers the whole cache) or a full clear. **A PARTIAL rollback (removing some but
  not all of the trailing rows) is never requested** — reuse is all-or-nothing, matched or not,
  never today a "trim the tail" operation.
- **`n_rs_seq` is NOT the prefix-reuse enabler it looks like it should be** — see
  `context.rs`'s `N_RS_SEQ` doc comment (the authoritative source) and the version-choice decision
  doc's §10 amendment for the full story of how this was originally misdiagnosed. In short:
  `n_rs_seq` bounds how far a **recurrent** (Gated-Delta-Net / hybrid) architecture's state can be
  ROLLED BACK by a snapshot ring — but `reuse_kv_prefix` never requests a rollback (it only ever asks
  for "nothing" or "everything," per the point above), so `n_rs_seq` is irrelevant to whether prefix
  reuse fires, for EVERY architecture, attention or hybrid. Its one real upstream consumer is
  **speculative decoding** (`common_params_speculative::need_n_rs_seq()` returns the drafted-token
  count for MTP, `0` otherwise) — a mechanism this runtime does not implement (v1 scope excludes
  speculative decoding entirely; see "Speculative decoding (MTP) knob" below). The constant is
  therefore `N_RS_SEQ = 0` — not "2," an earlier value that was wrong for both the (never-actually-
  needed) reuse purpose AND for MTP's real default (`draft.n_max` defaults to 3). A non-zero value has
  a real, measured cost: `llama_memory_recurrent` allocates its ENTIRE recurrent-state buffer sized
  `1 + n_rs_seq`, so `n_rs_seq = 2` cost ~38 MiB extra RAM on a Qwen3.5-0.8B load and ~100 MiB on the
  9B, for a rollback capability nothing ever used.
- **What Task 6 actually measured about Qwen3.5.** Qwen3.5 (`qwen35`/`qwen35moe` — the only
  architectures llama.cpp's own `llm_arch_supports_rs_rollback` lets `n_rs_seq` apply to at all;
  every other catalog entry, including the SmolLM2 emulator-test model, pays nothing regardless of
  this constant) is hybrid-recurrent. Its chat template appends `<think>\n\n</think>\n\n` to the
  GENERATION prompt but omits it when re-rendering that same turn as HISTORY on the next turn — so a
  second turn's tokenized prompt diverges from the first turn's cached tokens by that block (~5
  tokens) plus every token the model generated, and `append_only_prefix_len` correctly reports `0`
  (no reuse) on turn 2. Measured directly: `keep=0 tokens, n_rs_seq=0` in the real cargo-test log
  (`llama_cpp_engine::tests::append_only_reuse_declines_a_qwen35_second_turn` — see task-10-report.md
  for a fresh run's output). This is a property of Qwen3.5's TEMPLATE, not a bug in the reuse logic:
  covering it would need `n_rs_seq ≈ 69` for a 64-token turn (~1.2 GB on the 0.8B alone), which is
  why the decision doc's §10 amendment concluded prefix reuse is inert for Qwen3.5 on this runtime
  "whatever `n_rs_seq` is" — not a version-specific limitation Task 4 could have avoided by choosing
  differently. SmolLM2 (plain, non-recurrent `llama` architecture) DOES reuse its prefix on a second
  turn with unchanged history (`keep=49 tokens` observed in the same log), since its template has no
  equivalent divergence.
- **When MTP eventually lands, `n_rs_seq` must be DERIVED from the load request, never hardcoded
  again** — see `context.rs`'s doc comment for exactly where to plumb it through
  (`Context::new`/`ContextParams`).

---

## Model storage path

Downloaded model files live under the app's **external-files-dir downloads root**
(`context.getExternalFilesDir(null)/downloads/` on Android), resolved via
`plugin:file-downloader|get_downloads_root`. This is not a preference — Android's
`DownloadManager` (which the downloader plugin uses so downloads survive process death and resume
across metered/interrupted transfers) **cannot write into internal app storage**
(`app_data_dir`/`filesDir`), only into external/scoped storage. Model files are therefore outside
the `fs_bridge.rs` sandbox that governs agent file writes — this is intentional and fine, since
they're opaque binary artifacts the agent never reads or writes through the fs tools, only the
engine (Kotlin host or, for `llama-cpp`, the Rust engine itself) loads them by absolute path.

This layout is identical for both engines — only the final path segment's EXTENSION differs
(`artifactFileName(runtime)`: `model.litertlm` vs `model.gguf`), driven by the SLOT's own effective
runtime (`runtimeForSlot`, see "Two runtimes behind one plugin" above), not the parent entry's. The
`llama-cpp` engine additionally verifies the file's magic bytes match the declared runtime at load
time (`llama_cpp_engine.rs`'s `Model::load` rejects a non-GGUF file before llama.cpp itself ever
sees it — see `model.rs`'s `accepts_a_gguf_header`/`rejects_a_non_gguf_header` tests), so a
mis-authored `llama-cpp` catalog entry (or the wrong file sitting in the slot) fails loudly and
specifically, not with a generic native crash. `LiteRtLmEngineHost` (Kotlin) does **not** perform an
equivalent check — a mis-authored `litert-lm` entry fails inside LiteRT-LM itself, not with an
attributable "wrong file type" error.

`src/local-llm/catalog.ts`'s `modelRelativePath(entry, soc)` (`models/<id>/<soc>/model.litertlm` or
`.../model.gguf`) is joined onto the downloads root by both `local-model-provider.ts` (before
`load_model`) and the
download UI (before `startDownload`), so the two agree on where a given catalog entry's file lives
without either hardcoding the root. `soc` is a `ResolvedArtifact.soc` value — `"portable"` or a
vendor/SoC-specific string (see `src/local-llm/select-variant.ts`) — so each variant of a model
gets its own slot on disk. A device may therefore have **both** the `portable` build and one
hardware-optimized build of the same catalog entry downloaded at once; toggling the
hardware-acceleration setting switches between them without a redownload when both slots are
already populated, and each slot is deleted independently. This replaced an earlier design where
`modelRelativePath` took no `soc` and returned one fixed variant-independent path per entry —
see `docs/superpowers/specs/2026-07-31-local-model-variant-coexistence-design.md` for the
rollout (including startup cleanup of downloads left behind by that old fixed-path layout).

Nothing hardcodes which slot is active. Both `local-model-provider.ts` (worker-side, before
`load_model`) and the download/settings UI resolve the artifact to use via
`selectArtifact(entry, deviceSoc, preferHardware)` (`src/local-llm/select-variant.ts`), where
`preferHardware` comes from `LocalModelProviderDeps.getPreferHardwareModels()` — backed by the
persisted hardware-acceleration setting — re-read on every call rather than cached, so a setting
change taking effect on the next load doesn't require re-deriving the deps object.
`selectArtifact` falls back to the `"portable"` artifact whenever hardware acceleration is off,
the device SoC is unknown, or no pinned variant matches the device's vendor/SKU.

---

## Test-model provisioning (Android emulator specs)

Both engine specs need a real, small model file on device — never a fake fixture — and both use the
SAME TOFU-sidecar mechanism in `tests/android/global-setup.ts`, one function per engine, downloading
once on the host, caching, and pushing to the emulator so repeat runs don't re-download.

### LiteRT-LM: `tests/android/local-llm.spec.ts` / `ensureLocalLlmModelCached()`

- **Default: `litert-community/SmolLM2-135M-Instruct`** (~100-140 MB), not the originally-planned
  Qwen3-0.6B — chosen to keep the download/push size down for routine CI-shaped runs. Override
  with `PIDROID_LOCAL_LLM_MODEL_REPO` (e.g. escalate to `litert-community/Qwen3-0.6B` for
  tool-calling-quality investigation; SmolLM is not tool-tuned, so its tool-call sub-checks are
  expected to hit the documented capability-gap path, not a plumbing failure).
  `PIDROID_LOCAL_LLM_MODEL_FILENAME` optionally forces which sibling file the picker chooses.
- **TOFU sidecar, not a hardcoded hash.** The exact filename is discovered from the HF API *at
  provision time* — never hardcoded. The integrity hash is HF's own declared `lfs.sha256` when the
  API response includes one (verified strictly, mismatch = hard error); otherwise a
  trust-on-first-download baseline computed locally and logged as such. Either way it's cached in
  a sidecar meta file (`~/.cache/pidroid-test-models/<repo>.meta.json`) next to the model file, so
  every subsequent run — on any machine — verifies with zero network I/O once the cache is warm.
  Delete the sidecar (or the whole cache dir) to force re-discovery against a different repo/file.

### llama.cpp: `tests/android/local-llm-llama.spec.ts` / `ensureLocalLlmLlamaModelCached()`

- **Default: `unsloth/SmolLM2-135M-Instruct-GGUF`, quant `Q8_0`** (~138 MiB) — the SAME model
  FAMILY as the LiteRT-LM spec's default (Task 10 brief: keeps the two engine specs directly
  comparable and the download small), but a different repo (a community GGUF conversion, not a
  litert-community one) and — unlike the LiteRT-LM default, which was an educated guess when Task 5
  wrote it — the EXACT repo/quant Task 1 locked from a real, verified Hugging Face read (see
  `docs/superpowers/decisions/2026-08-01-llama-cpp-model-catalog.md` §7, which also confirms from the
  GGUF header itself that this artifact's chat template has zero tool-calling support — see
  `local-llm-llama.spec.ts`'s own header comment). Overrides:
  `PIDROID_LOCAL_LLM_LLAMA_MODEL_REPO` (a different repo), `PIDROID_LOCAL_LLM_LLAMA_MODEL_QUANT` (a
  different quant token — must be the exact token, e.g. `Q4_K_M`, present in exactly one repo-root
  `.gguf` filename), `PIDROID_LOCAL_LLM_LLAMA_MODEL_FILENAME` (bypasses quant selection, forces one
  file).
- **Same TOFU-sidecar contract** as the LiteRT-LM path, with one difference: the HF API call adds
  `?blobs=true`, which is what makes `siblings[].lfs.sha256` arrive on that ONE call for a GGUF repo
  (verified by hand: every GGUF repo checked while building this omits `lfs` from a plain
  `/api/models/<repo>` response, same as the litert-community repos above) — without it this path
  would ALWAYS fall through to trust-on-first-download, never the strict HF-declared-hash path.
- **File selection reuses Task 8's own rule**, `selectGgufSibling(siblings, quant)`
  (`scripts/pin-local-models.mjs`) — the exact quant-token matching (repo-root-only, `mmproj-`/`mtp-`
  excluded, `\b`-bounded, throws on a multi-part shard/no-match/ambiguous-match) the shipping
  catalog's pin script uses, so this spec's model selection and a future shipping catalog entry's
  selection are governed by ONE tested rule, not two independently-maintained ones.
- **Separate cache identity, separate on-device directory.** The sidecar meta path is derived from
  BOTH repo and quant (`MODEL_META_PATH_LLAMA`), and the artifact lands in its own device
  subdirectory (`modelRelativePathLlama`, namespaced under `MODEL_SLUG_LLAMA`) — running both specs
  never has one engine's test artifact collide with or shadow the other's.
- **Provisioned by a real download, never `adb push`.** Both engines' Android specs put the model on
  the device by fetching it through the app's own `tauri-plugin-file-downloader`
  (`tests/android/helpers/model-download.ts`, shared by `local-llm.spec.ts`,
  `local-llm-llama.spec.ts` and `local-llm-llama-tools.spec.ts`), from the host's Vite dev server
  over `adb reverse`, with the on-device sha256 verified against the cached host file's. PR #103
  moved the LiteRT-LM path across; the llama.cpp path followed. `adb push` reports success while
  writing through a scoped-storage view the app's own FUSE mount never observes on the nightly CI
  image, and the `run-as <pkg> cp` fallback cannot traverse `/storage/emulated` there — a
  green-locally / red-on-nightly failure shape. The download must run AFTER `clearAppData()` (which
  wipes the app's external app-specific directory) and AFTER `startApp()` (it goes through the app's
  own Tauri IPC).
- **Not the same env vars as `llama_cpp_engine.rs`'s own cargo tests.** `PIDROID_GGUF_TEST_MODEL` /
  `PIDROID_GGUF_TEST_MODEL_TOOLS` drive a plain `cargo test -p tauri-plugin-local-llm` run directly
  against a manually- or TOFU-populated `~/.cache/pidroid-test-models/` path — no Android involved at
  all. Both mechanisms happen to read from the same cache directory by convention (so a warm cache
  serves both), not by any code sharing.

---

## Speculative decoding (MTP) knob (LiteRT-LM only)

`speculativeDecoding` is a wire field `LlamaCppEngine`'s `LoadModelRequest` construction never even
READS — a documented no-op for `runtime: "llama-cpp"`, not a bug (llama.cpp v1 scope excludes
speculative decoding entirely; see "Deliberately deferred" in the plan doc's self-review notes). This
whole section, including "Also a Settings toggle," describes LiteRT-LM's mechanism only. **llama.cpp
CAN, in principle, do MTP** — the catalog's `qwen3.5`/`qwen3.5-9b` entries bundle MTP weights as
`blk.%d.nextn.*` tensors inside the main GGUF (no separate artifact needed, unlike Gemma 4's
`mtp-*.gguf` siblings) — but it needs a two-context, two-sided-KV-rollback decode-loop feature
(`MtpSpeculative`) this runtime does not implement yet; see the plan's "Deliberately deferred" note
for why it is considered the cheaper of the two v1 follow-ups (vs. multimodal). When it lands,
`context.rs`'s `N_RS_SEQ` constant is the first thing that must change — see "Token-prefix reuse
(llama.cpp)" above for exactly how.

`loadModel(opts)` accepts `speculativeDecoding?: "auto" | "on" | "off"` (default `"auto"`),
mapped onto LiteRT-LM's `ExperimentalFlags.enableSpeculativeDecoding: Boolean?` — a
**process-global** flag read only at `Engine` creation, re-set immediately before every
backend-fallback attempt:

- **`"auto"`** — leaves the flag `null` ("use the model's default"); the pre-4b behaviour.
- **`"on"`** — force-enables it. If the model file has no MTP (multi-token prediction) head,
  upstream throws inside `Engine.initialize()`, surfaced as a normal `loadModel` rejection (an
  informative early failure, not a silent no-op). A `Capabilities(modelPath)` probe runs once
  *before* the backend-fallback loop to fail fast on a definite "unsupported," rather than burning
  up to 3× the ~10 s init cost across `npu → gpu → cpu` for an outcome already determined before
  the first attempt; a probe *failure* (as opposed to a definite "unsupported") falls through and
  lets `Engine.initialize()` remain authoritative.
- **`"off"`** — force-disables it.

Both `loadModel`'s response and `status()` additionally report `supportsSpeculativeDecoding?:
boolean`, introspected from the model file itself via LiteRT-LM's `Capabilities` wrapper —
best-effort telemetry that never gates `loadModel` succeeding. **MTP support is the exception, not
the rule**: community conversions (`litert-community/*`, including the default SmolLM/Qwen test
models) generally lack an MTP head; official Google-published Gemma LiteRT-LM builds are the more
likely carriers. Full reasoning (including why classifying `Engine.initialize()`'s exception
instead of a separate probe was rejected — LiteRT-LM's JNI layer throws one generic
`LiteRtLmJniException` with no distinguishable code for "unsupported" vs. any other init failure):
`src-tauri/plugins/tauri-plugin-local-llm/README.md` ("Speculative decoding (MTP)").

### Also a Settings toggle

The knob above is now user-facing: Settings → Local model exposes an Auto/On/Off control
(`data-testid="local-model-speculative-decoding"`), backed by `src/lib/local-llm-settings.ts`'s
`getSpeculativeDecodingMode`/`setSpeculativeDecodingMode` — main-thread `localStorage` state, not a
`SettingsManager` field, for the same reason as constrained decoding above (PiDroid's own knob,
no generic key/value API on the upstream typed surface). It's pushed to the worker via the
`set_local_llm_speculative_decoding` Pi RPC command, and `App.tsx` re-pushes it at boot for the
same "re-apply path" reason constrained decoding does — a worker restart resets the module state
to `"auto"`.

**One deliberate asymmetry vs. constrained decoding**: because this flag is applied at
`load_model` time rather than read per-request, `set_local_llm_speculative_decoding`'s RPC handler
also calls `resetLocalModelLoad()` (the same reset `set_prefer_hardware_accelerated_models` uses)
so an already-loaded model picks up a changed mode on its *next* load. Constrained decoding needs
no such reset — it's read fresh on every `generate()` call regardless of `loadedModelKey`.

Settings also gained a per-entry "Load now" button (only rendered once an entry is downloaded and
`ready`) that explicitly triggers a load via a new `load_local_model` Pi RPC command /
`loadEntryNow` on the worker side, so MTP-unsupported and other load failures surface immediately
in Settings instead of only on the next chat turn. Covered by
`src/extensions-default/local-model-provider.ts`, `src/ui/LocalModelSection.tsx`,
`tests/local-model-provider.test.ts`, `tests/local-llm-speculative-decoding.test.tsx`,
`tests/e2e/local-llm-speculative-decoding.spec.ts`, and `tests/e2e/local-model-settings.spec.ts`.

---

## Tensor NPU dispatch library (bundled at build time)

Running an AOT-compiled `.litertlm` on the Pixel Tensor NPU needs a vendor **dispatch library**
(`libLiteRtDispatch_GoogleTensor.so`) that the `litertlm-android` AAR does *not* ship. LiteRT
resolves it at `Engine.initialize()` time by **walking the directory** `Backend.NPU` is pointed at
(`nativeLibraryDir`) and `dlopen`ing whichever `libLiteRtDispatch*.so` it finds — not by soname —
so the file must be a real regular file in that directory or every NPU attempt fails with
`No dispatch library found`.

- **Acquisition:** `scripts/fetch-npu-runtime.sh` downloads the pinned `google-ai-edge/LiteRT`
  release asset (version + TOFU sha256 in `scripts/android-versions.env`) and extracts the single
  arm64 `.so` into the local-llm plugin's `src/main/jniLibs/arm64-v8a/` (gitignored). Wired into the
  `pre-android:*` npm hooks and `android:init`; `PIDROID_SKIP_NPU_RUNTIME=1` opts out (CI cargo-check
  jobs, and the sandbox whose GitHub gateway can't reach release assets).
- **Packaging:** the app module sets `packaging { jniLibs { useLegacyPackaging = true } }` so native
  libraries are *extracted* to `nativeLibraryDir` at install time; with AGP's default they stay
  uncompressed inside the APK and LiteRT's directory walk finds nothing.
- **Diagnostics:** `LiteRtLmEngineHost` probes for the library before the NPU attempt. With
  `backend:"auto"` a miss logs why NPU was skipped and falls through to gpu → cpu instead of burning
  ~10 s on a doomed `Engine.initialize()`; with an explicit `backend:"npu"` it rejects with an
  attributed "NPU dispatch library not bundled" error.
- **Scope:** Google Tensor only. Not Qualcomm (needs the whole QNN stack + Play split delivery), not
  MediaTek/Samsung (no catalog variant targets them), not the JIT compiler plugin (the catalog is
  AOT). Full design + root cause:
  `docs/superpowers/specs/2026-08-03-tensor-npu-runtime-bundling-design.md`.

---

## Model catalog

`src/local-llm/catalog.ts` (pure data/functions, no Tauri imports — safe for both the UI and
worker bundles) + `src/local-llm/catalog-data.json` (network-derived fields, filled in by
`npm run pin-local-models`). See the design spec's "Model catalog (v1)" table for the full
model/backend/tool-calling matrix, and the spec's "Validation results" section for what's
confirmed vs. still pending. `runtime` is authored per entry AND, independently, per hardware
variant (see "Two runtimes behind one plugin" above) — **every entry in the SHIPPING catalog is
`runtime: "litert-lm"` today**; the four llama.cpp models
`docs/superpowers/decisions/2026-08-01-llama-cpp-model-catalog.md` locked (`qwen3.5-0.8b`,
`qwen3.5-9b`, `gemma-4-e2b-it`, `gemma-4-e4b-it`) are fully specified — repo, revision, quant, size,
sha256, all pin-script-ready via `selectGgufSibling`/`buildGgufPinnedRecord`
(`scripts/pin-local-models.mjs`) — but none has actually been added to `AUTHORED_MODELS` yet. Adding
the first one is a real product decision, not a mechanical step: see "What remains unverified" below
for what should be resolved first.

---

## What remains unverified (llama.cpp runtime)

Every task on this branch (Tasks 1-10) developed and tested the llama.cpp runtime without a real
Android device or emulator — Rust unit tests, host-side `cargo test` runs against real GGUF models
(see `llama_cpp_engine.rs`'s env-gated tests and this document's "Test-model provisioning" section),
`cargo check --target aarch64-linux-android`, and Playwright/vitest coverage of the JS-side plumbing
with the plugin's `invoke()` surface mocked. **None of that is the same as the real Tauri IPC hop,
the real JNI-free-but-still-cross-language `.so` boundary, or a real phone's memory/thermal
envelope.** This is the single largest residual risk in the whole feature, and it is deliberately
recorded here rather than left implicit in a "should be fine" assumption:

- **The Tauri IPC hop for the new plugin surface has never round-tripped on a device.**
  `plugin:local-llm|load_model`/`generate`/`cancel_generation`/`status` all gained a `runtime` (and,
  for `load_model`, `contextSize`) argument and `status()`'s `runtime` response field — every
  Android-specific serialization/deserialization step (Rust `serde` ↔ Tauri's Android IPC bridge ↔ the
  guest-js `invoke()` call) for those specific new fields is exercised by
  `tests/android/local-llm-llama.spec.ts` in principle, but that spec has only ever been TYPE-CHECKED
  and hand-reviewed (see task-10-report.md), never actually RUN — see AGENTS.md's "Android
  verification is mandatory" for why (`npm run test:android` needs a KVM-capable emulator this
  environment does not have).
- **`scripts/check-llama-shim-symbols.sh` has never run against a real Android build of this
  branch.** Precisely: it asserts zero UNDEFINED `common_chat_*` symbols in the built
  `libpidroid_lib.so` (trap T5-A — the actual guard) AND at least one DEFINED `common_chat_*` symbol
  AND at least one DEFINED `pidroid_chat_*` symbol (so the first assertion can't pass vacuously
  against a `.so` that never linked the shim at all). That third check is a coarse presence probe
  over the WHOLE `pidroid_chat_*` prefix, not a check that the shim's four functional entry points
  specifically (`pidroid_chat_templates_init`, `pidroid_chat_templates_apply`, `pidroid_chat_parse`,
  `pidroid_chat_compute_diffs` — `shim/chat_shim.h` declares three more: `pidroid_chat_smoke`, a
  standalone smoke test, and `pidroid_chat_templates_free`/`pidroid_chat_string_free`, lifecycle
  cleanup) are each individually linked. It runs automatically via
  `npm run test:android:build`'s `post*` npm hooks, but `test:android:build` itself has never
  completed in this environment (no Android SDK/NDK/JDK pre-installed here — see AGENTS.md's
  "Toolchain missing?" for how to provision them, ~20 min, and then the build itself, ~10 min more).
  `cargo check --target aarch64-linux-android -p tauri-plugin-local-llm` (which DOES run here) proves
  the `#[cfg(target_os = "android")]` code type-checks; it proves NOTHING about whether the shim
  actually links, because `cargo check` does not link.
- **The `GGML_ASSERT(!stacks.empty())` abort risk (see "llama.cpp's own constrained decoding" above)
  has not been exercised on-device, across multiple catalog models, or under sampled (non-greedy)
  decoding.** This is the risk most likely to matter in practice: it is a hard process abort, not a
  recoverable error, and it can only be ruled out empirically, not by code review. **The recommended
  gate is now LANDED** (Task 11, in the same change as the four GGUF catalog entries): `"auto"` — the
  default, and what every request the app sends today carries — resolves to `false` for
  `runtime: "llama-cpp"` inside `constrained_decoding_enabled_for`, so the grammar sampler is not
  armed unless a request explicitly asks for `"on"`. That converts this from an open risk into a
  closed-by-default one; what stays unverified is the underlying hazard, and the gate is what should
  be REMOVED once on-device, sampled, multi-model tool-calling has exercised the armed path without
  aborting.
- **On-device performance and memory are unmeasured.** Every real-GGUF `cargo test` run in this
  environment ran on an x86-64 development host with no memory pressure and (per-test) `max_tokens:
  64` prompts — nothing here says anything about decode throughput on an actual ARM phone CPU, peak
  RSS while a multi-gigabyte Q4_K_M GGUF (Gemma 4 E4B is ~4.6 GiB, Qwen3.5-9B ~5.3 GiB) is resident
  alongside the rest of the app, or thermal throttling over a long generation. The catalog decision
  doc's `contextWindow` values (§8) are explicitly flagged there as "a recommendation, not a
  measurement" for the same reason.
- **The foreground service's interaction with the new decode thread is untested.** The Android
  foreground service can host the whole agent worker — including a resident llama.cpp engine — in a
  hidden WebView so it survives backgrounding (see `docs/architecture/foreground-service.md`).
  `LlamaCppEngine::generate` spawns a plain OS thread per decode (not a coroutine/executor pool the
  way the Kotlin host's `scope.launch` is) and holds the dispatcher's READ lock for the RPC call only
  (see `engine.rs`'s "Contract for engine implementors"), so nothing in the design obviously conflicts
  with the foreground service's own threading — but nothing has confirmed that empirically either:
  whether a decode thread survives a service restart, how it interacts with Android's process-priority
  demotion for a backgrounded app, and whether an abort() inside the service's hidden WebView process
  (see the `GGML_ASSERT` point above) takes the visible Activity down with it or only the background
  one, are all open questions belonging to on-device testing that has not happened.

The four `runtime: "llama-cpp"` catalog entries have now landed (Task 11), so "before the first
entry is added" is no longer the deadline for any of the above — the two items that were named as
must-precede-that-entry (the `GGML_ASSERT` gate, and CI coverage for the release-before-load OOM
invariant) were closed in that same change. Everything still listed above remains open and needs a
real Android device or emulator; it should be worked in roughly the order listed, and none of it is
reachable from this environment (no KVM).
