---
id: pid-u6m1
status: open
deps: []
links: []
created: 2026-11-24T22:04:00Z
type: epic
priority: 3
tags: [phase-3]
---
# Phase 3: On-device models (deferred)

Local models and the separate inference process. Deferred: needs the owner's physical device (owner, v2 list 2026-12-07: "the separate inference process stays with Phase 3").

Lessons from v1's local-model work, for spec §7.5 (survey of unmerged v1 branches, 2026-12-03):
- The NPU path needs `<uses-native-library>` for the vendor driver (`libedgetpu_litert.so`); without it `Engine.initialize()` aborts the process (v1 `claude/gemma4-npu-runtime-bundle-pmgxoq`, `docs/architecture/local-llm.md` L522).
- A model is ready when its file matches the SHA-256 recorded at download, not when a download record says so (v1 `claude/qwen3-download-state-bug-t47ajn`).
- The agent prompt needs about 8K context; 2048 overflowed (v1 `claude/local-model-tool-output-h8lm8p`).

## Notes

**2026-12-25T12:07:29Z**

Research report (pid-8w56, 2026-12-25): docs/superpowers/references/2026-12-25-local-models-research.md. Recommendations, owner decisions (section 2) and suggested next steps (section 10).

**2026-12-25T12:45:57Z**

Owner decisions (2026-12-25) on the research report (section 2): build Tensor NPU support in, public releases included, behind a user disclaimer while the licensing question (LiteRT #13409) is open; engines run in a separate :engine process; LiteRT-LM and llama.cpp libraries (with the litert GPU/NPU runtime libraries) approved as dependencies; the owner's Pixel 11 Pro XL has 16 GB; first version text only, designed so image input is an easy follow-up (report section 7.1); audio and speculative decoding deferred. Not ruled on: UIDT vs DownloadManager, copying Ensu code. The NPU disclaimer wording needs owner approval.

**2026-12-25T12:56:26Z**

Research report updated (2026-12-25): model survey and new catalog (MiniCPM5-2B replaces Qwen3.5 2B; LFM3 and Nanbeige4.3 wait for llama-cpp-2 0.1.162), Google AI Edge Gallery comparison, GPU first with CPU fallback and NPU later (our reading of the owner's 'We can start with GPU'). See report sections 1, 2 and 5.

**2026-12-25T13:00:48Z**

Google's LiteRT docs (developers.google.com) list 8192 context for Gemma 4 E2B on Tensor G6, while the published G6 file read shows 4096 at most: settle on the phone. The owner said search summaries are fine for device specs.

**2026-12-25T13:54:52Z**

Owner decision (2026-12-25): the user can download any model from Hugging Face; no security concern since only the user starts downloads. Report updated: catalog becomes a recommended list; rules for unlisted files in section 7.2; llama.cpp in an isolatedProcess, LiteRT-LM GPU rules isolation out (section 7.3). Open for the owner: J (user-picked .litertlm: isolated CPU-only, recommended, or GPU unisolated) and K (Hugging Face token, recommended not in v1).

**2026-12-25T14:28:02Z**

Owner decision (2026-12-25), question J: GPU support is required. LiteRT-LM runs in the ordinary separate :engine process with GPU (CPU fallback) for all .litertlm files, including user-picked ones (accepted risk: an exploit there reaches the app's data and keys); llama.cpp runs in an isolatedProcess, CPU only. No main-process inference and no isolated LiteRT-LM path. Report sections 2 and 7.3. Still open: K (Hugging Face token).

**2026-12-25T14:44:58Z**

Owner (2026-12-25): gated and token-only Hugging Face models are left out; multi-token prediction (MTP) is required in the first version; audio stays deferred. Research report updated: llama.cpp runs on Android GPUs (Vulkan), so 'CPU only' is withdrawn; ship Vulkan with CPU fallback, off by default on PowerVR until checked on the phone, and llama.cpp follows its backend (isolated on CPU, :engine on GPU). V1 never implemented llama.cpp MTP, and its LiteRT-LM 'Auto' left MTP off. Open: B (UIDT), E (Ensu code), N (user-picked GGUF on GPU unisolated, recommended opt-in). See report sections 2, 3.5 and 5.

**2026-12-25T14:47:18Z**

Owner (2026-12-25, decision 36): the user is trusted; a picked model is locked down no more than a recommended one. Report updated (sections 2, 7.2, 7.3): refusals of picked files (NPU, no published hash, missing GGUF template, no tool calling) become information shown first; only technical limits remain; question N is decided (same CPU/GPU switch for every file), which replaces the 'recommended opt-in' in the earlier note.

**2026-12-25T15:59:15Z**

Research update (2026-12-25): llamadart (MIT) read: it refuses llama.cpp Vulkan on PowerVR and Qualcomm drivers, so it gives no GGUF GPU on the Pixel 11 Pro XL; its LiteRT-LM GPU does run there. Practices to adopt in report section 4a (persistent ggml thread pool, crash marker, MTP off on CPU). Owner asked for decision models on both engines (nice to support): pi-ai classifier models; design in section 7.4, proposed as the first follow-up after chat. Open: P (first version or follow-up), Q (MediaPipe Decision Maker dependency).

**2026-12-25T16:08:05Z**

Owner decision (2026-12-25), question P: decision models are a follow-up after local chat ("Follow up is fine"), tracked in pid-30c5; report section 7.4.
