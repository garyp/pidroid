# Survey of unmerged PiDroid branches (as of 2026-11-24)

This is a fact report from a subagent. It contains no architecture proposals.

## Relevant branches

| Branch | Last commit | Purpose | State |
|---|---|---|---|
| `claude/local-llm-llama-cpp-2f5ksi` | 2026-08-10 | Adds llama.cpp as a second on-device engine next to LiteRT-LM (+21.7k/−0.7k lines) | Finished, emulator suite green (102/102), never merged |
| `claude/extension-encapsulation-cleanups` | 2026-08-10 | Turns the permission gate into a real default extension and hardens it; writes down principles | Finished, not on main |
| `claude/a2ui-agent-docs-nwxzq` | 2026-06-21 | Docs: runtime UI guides; spec for aligning the agent↔renderer link with upstream RPC | Spec/WIP |
| `claude/pidroid-pi-extension-conversion-76p3l3` | 2026-07-30 | Audit: inventory of all code by role, and which roles could become extensions | Finished survey |
| `claude/gemma4-npu-runtime-bundle-pmgxoq` | 2026-08-07 | Docs: LiteRT-LM on the Tensor NPU **verified working on a Pixel 10 Pro**, with manifest fix | Finished (docs) |

## llama.cpp branch in detail

- **Placement:** it sits next to LiteRT-LM and does not replace it.
  - One plugin holds two engines behind a Rust trait, `LocalLlmEngine` (`load` / `generate` / `cancel` / `unload` / `status`).
  - One engine is loaded at a time under an `RwLock`; the old one is unloaded before the new one loads.
  - Each catalog entry has a `runtime` field.
- **Build:**
  - Pure Rust, using `llama-cpp-2` / `llama-cpp-sys-2` pinned at `=0.1.153`. No Kotlin or JNI.
  - The sys crate builds llama.cpp with CMake and the NDK toolchain, so `ANDROID_NDK_ROOT` is required.
  - `libc++_shared.so` is packaged automatically.
  - Size: about 3.1 MiB of llama/ggml plus 8.9 MiB of libc++ per ABI.
  - The same engine runs on desktop; tests drive it through tauri-driver.
- **GPU backends:** none. CPU only.
- **Model format:**
  - GGUF single-file quants, pinned by Hugging Face revision SHA (publishers have broken templates in place).
  - Catalog: Qwen3.5 0.8B and 9B (Q4_K_M) and Gemma 4 E2B/E4B (unsloth QAT), all with `n_ctx` 32768.
  - Gemma "E2B" is 4.6B total parameters, so budget RAM against the full size.
- **Tool calling:**
  - Upstream `llama-cpp-2` removed its tool-calling API.
  - The branch adds an `extern "C"` shim (`shim/chat_shim.cpp`) over llama.cpp's `common_chat_*`. That gives template-derived tool-call parsing, with dedicated parsers for gemma4, lfm2 and others.
  - A lazy grammar constrains output once a trigger token appears.
  - **Hazard:** a grammar rejection hits `GGML_ASSERT` and calls `abort()`, which kills the process (`catch_unwind` can't catch it). So constrained decoding is **off** for llama.cpp; tool calls are still parsed.
  - A symbol-check script guards against an unlinked shim.
- **KV / prefix reuse:**
  - Strict token-prefix match.
  - It does nothing for Qwen3.5: the template drops `<think>` on history, so measured reuse was `keep=0`. SmolLM2 does reuse (`keep=49`).
- **Why it was added:**
  - GGUF is where open models are actually published.
  - Real tool calling.
  - Desktop support and testability.
  - LiteRT-LM is kept because it is the only route to the Tensor NPU/GPU.
- **Performance:**
  - SmolLM2-135M runs at about 37 tok/s on an x86 emulator CPU.
  - A Qwen3.5-0.8B tool round-trip took about 24 s on the emulator.
  - **No real-device measurements.**
- **Open problems:**
  - No real-device run.
  - The 9B model was never loaded.
  - The Gemma 4 grammar path is untried.
  - Text only.
  - MTP / speculative decoding is not implemented.
  - Behaviour under the foreground service is untested.

## Other branches: key ideas

- **extension-encapsulation-cleanups:**
  - Built-in extensions should use only the public extension API; any host wiring they need marks a gap in that API.
  - Gaps found: rich confirmation UI, OAuth, native-plugin access, host-invokable commands.
  - For ordinary writes and for `javascript`, the JS permission gate is the only approval; Rust only gates writes to extensions, settings and exports.
  - Fixed two bugs: a check-then-use gap (approved arguments could be changed afterwards, now frozen) and fail-open when the gate didn't load (now fails closed).
  - Open question it raised: should a security control be an extension at all?
- **pi-extension-conversion:** about 44k production lines, sorted into eight roles. It names re-implementations of upstream TUI-only features as the best candidates for extensions.
- **a2ui-agent-docs:**
  - A `display_ui` tool backed by the full A2UI catalog.
  - Custom components get their own catalog.
  - Stop silently overriding upstream extension API methods.
  - Align the agent↔renderer link with upstream RPC.
- **gemma4-npu-runtime-bundle:**
  - The Tensor NPU needs `libLiteRtDispatch_GoogleTensor.so` (bundled) plus the system library `libedgetpu_litert.so`, declared with `<uses-native-library>` in the manifest. Without that entry the process aborts instead of falling back.
  - The NPU artifact is compiled for G5.
  - 16 KB page alignment is required on Pixel 10.
