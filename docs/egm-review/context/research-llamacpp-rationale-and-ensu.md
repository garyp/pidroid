# Research: why PiDroid started llama.cpp work, and what Ente's Ensu uses (2026-11-24)

This is a subagent fact report.

## A. Rationale on branch `claude/local-llm-llama-cpp-2f5ksi`

### Primary motivations

From `docs/superpowers/specs/2026-07-31-local-llm-llama-cpp-design.md:13-20`:

1. **GGUF availability.** "The LiteRT-LM catalog is four community conversions, one of which we had to convert ourselves … to get a usable chat template."
2. **Real tool calling** (the most heavily weighted reason). "A stripped-template `.litertlm` artifact returns tool calls as plain text, and even a jinja-preserving one depends on `enableConversationConstrainedDecoding` behaving … the difference between 'the agent sometimes works' and 'the agent works'."
   - The evidence is in `docs/architecture/local-llm.md:236-245` on main: with a stripped-template conversion, `enableThinking=false` did not suppress `<think>`, and tool calls came back as plain text.

### Secondary benefits

- Desktop/Linux support and testability (real inference driven from Playwright).
- Simpler prefix reuse. This was later undercut: Qwen3.5 gets no reuse.
- A better fit for the event wire format.
- No Kotlin/JNI.

### Explicitly not reasons

- Performance (CPU only on Android).
- Multimodal.
- MTP.

### Earlier history

The 2026-07-24 LiteRT design chose LiteRT-LM because it is "the only runtime with a supported acceleration path on Google Tensor". It named llama.cpp as a possible future additional provider.

### Reference implementation

The llama.cpp work used Ente's Ensu as its reference implementation.

## B. Ensu (ente/ente, `android/apps/ensu`, HEAD `a6f25f6` 2026-11-24)

- **Runtime:** llama.cpp via the Rust crate `llama-cpp-2 =0.1.158` (features `common`, `mtmd`), in `rust/crates/ensu`. Its Tauri desktop app shares the same Rust core. ONNX Runtime is used only for speech. There is no LiteRT, MLC, MediaPipe or ExecuTorch.
- **Integration:** a Rust cdylib exposed through UniFFI Kotlin bindings, built by a Gradle task that runs `build-rust.sh`.
- **Models:** single-file GGUFs pinned by Hugging Face revision: LFM2.5-350M / LFM2.5-VL-1.6B, Qwen3.5 0.8B/2B/4B, Gemma-4 E2B/E4B. Most have `mmproj` (vision). A RAM-based ladder picks the model.
- **Android backend:** CPU only (`nGpuLayers=0`, mmap on). It ships several ARM CPU builds of ggml and picks one at runtime. 16 KB page alignment. Linux uses Vulkan; macOS/iOS use Metal. No NPU.
- **Optimizations:**
  - common-prefix KV reuse;
  - separate context for title generation;
  - preloading;
  - thread tuning;
  - memory-pressure handling;
  - long-conversation context budgets.

  It has no speculative decoding (MTP).
- **Tool calling:** hand-written per model family. The chat template is identified by hash (LFM / Gemma / Qwen), each family has its own declaration rendering and parser, and a hand-built GBNF grammar constrains decoding. Other templates fall back to chatml.
- **Recent changes:** todo-list tools (2026-11-24); llama-cpp-2 bump plus validated Android CPU backends (2026-10-13); low-RAM support (2026-10-12); memory optimization (2026-10); time to first token (2026-09); notes/RAG with embeddings (2026-09-08).
