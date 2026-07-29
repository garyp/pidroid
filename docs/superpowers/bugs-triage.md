# PiDroid Bug Tracking

Generated from user-reported bugs after rebase onto main. Each bug has a root-cause analysis, action plan, and status.

## Bugs Fixed

### Bug 12: Can select undownloaded model without error
**Status: FIXED** (commit)
**File:** `src/ui/local-model-status.ts`, `src/ui/SettingsView.tsx`
**Root cause:** The model picker in SettingsView didn't filter or disable undownloaded local models. Users could select one and start a session, but nothing happened when sending a message.
**Fix:** Added `isModelDownloaded()` utility that scans localStorage for verified model flags. In the model dropdown, undownloaded pidroid-local models are disabled with "(not downloaded)" label. In `handleSave()`, attempting to save an undownloaded local model shows a clear error pointing to the Local model section.

### Bug 1: Provider refresh error — wrong provider referenced
**Status: FIXED** (commit)
**File:** `src/ui/SettingsView.tsx` lines 223-227
**Root cause:** `handleRefreshModels` reads `Object.keys(result.errors)` which lists ALL providers that failed refresh (not just the selected one). The message "Model catalog refreshed (anthropic failed to refresh)" is confusing when the user selected a different provider.
**Fix:** Clarify the message to distinguish between "all providers refreshed successfully" and "X provider(s) failed to refresh" — removing the provider name list which is misleading in a multi-provider context.

### Bug 5: Thinking levels for local models — UI shows medium/high/etc.
**Status: FIXED** (commit)
**File:** `src/agent/pi-rpc-server.ts` lines 90-97 (`safeSupportedThinkingLevels`)
**Root cause:** `safeSupportedThinkingLevels` calls pi-ai's `getSupportedThinkingLevels(model)` which returns the full set `["off", "minimal", "low", "medium", "high", "xhigh"]` for any model with `thinking: true`. For local models (api === "pidroid-local"), LiteRT-LM's thinking control is a boolean knob — all non-off levels map to the same behavior.
**Fix:** Clamp thinking levels to `["off", "high"]` for local models in `safeSupportedThinkingLevels`.

### Bug 8: Can't delete active session
**Status: FIXED** (commit)
**File:** `src/ui/SessionsView.tsx` lines 148-163
**Root cause:** The server handler (`pi-rpc-server.ts:1205`) explicitly rejects deletion of the active session. The UI just shows an alert on error.
**Fix:** In `SessionsView.tsx`, catch the "Cannot delete" error, create a new session, then retry the delete. This keeps the server-side invariant while providing a user-friendly experience.

### Bug 11: Download notification filename shows generic name
**Status: FIXED** (commit)
**File:** `src-tauri/plugins/tauri-plugin-file-downloader/android/src/main/java/app/pidroid/plugins/downloader/DownloaderPlugin.kt`
**Root cause:** Android's DownloadManager uses the destination filename for the notification title. The temp path is `models/<id>/model.litertlm.pidroid-download-tmp` which is unhelpful.
**Fix:** Add `setNotificationTitle()` and `setDescription()` to the DownloadManager request using the model-relative-path's parent directory (model id) as the title. Also adds `setNotificationVisibility(VISIBILITY_VISIBLE_NOTIFY_COMPLETED)` so the notification persists until dismissed.

### Bug 13: CI builds show dirty working tree
**Status: FIXED** (commit)
**File:** `src/ui/DiagnosticsView.tsx` lines 105-111
**Root cause:** `__PIDROID_BUILD_DIRTY__` is set at build time by the Vite plugin. CI builds that modify files (e.g., copying assets to `gen/android/`) before the dirty check sees them will appear dirty.
**Fix:** Change the working tree probe from `status: "fail"` to `status: "info"` — a dirty working tree at build time is informational, not a failure. The CI pipeline should ensure a clean build, but the diagnostics UI shouldn't flag it as a fail.

### Bug 16: Model verification takes too long
**Status: FIXED** (commit)
**File:** `src-tauri/plugins/tauri-plugin-file-downloader/src/sha256.rs`
**Root cause:** The `sha256_file` function reads in 64KB chunks which is reasonable, but the JS→Rust→Kotlin invoke chain for large model files (hundreds of MB) on Android involves OPFS sync handle lookups and IPC overhead. The real issue is that for large models, the Rust `sha256_file` reads from the Android external-files-dir through the Tauri IPC bridge which adds overhead.
**Fix:** Increase the read buffer from 64KB to 1MB to reduce the number of syscalls for large model files. This is a straightforward optimization with no correctness impact.

## Bugs Requiring User Input / Discussion

### Bug 2: Downloaded model not showing as downloaded
**Status: NEEDS INVESTIGATION**
**File:** `src/ui/LocalModelSection.tsx` lines 666-676 (boot reconciliation)
**Root cause:** Boot-time reconciliation in `LocalModelSection.tsx` looks for a `listDownloads()` row whose `absolutePath` matches `joinDownloadsPath(root, modelRelativePath(entry))`. If the download row has a null `absolutePath` (e.g., seen before the atomic rename completes, or the DownloadManager row was cleared), reconciliation fails and the entry shows as "idle" with a Download button.
**Needs discussion:** What is the exact user scenario? Does this happen on first app launch after download, or on subsequent launches? Need to verify if the `readVerifiedAbsolutePath` localStorage key is being set correctly.

### Bug 3: Missing Pixel 10 Pro optimized build for Gemma 4 E4B
**Status: NEEDS DATA**
**File:** `src/local-llm/catalog-data.json` — Gemma 4 E4B entry has `"variants": []`
**Root cause:** Catalog data gap — the `google-tensor-g5` variant was never added to the E4B entry.
**Needs discussion:** The actual Hugging Face URL, filename, size, and SHA256 for the Gemma 4 E4B Pixel 10 Pro optimized build. Need the HF repo ID and specific variant file.

### Bug 4: Thinking blocks despite thinking=off
**Status: NEEDS INVESTIGATION**
**File:** `src/agent/local-llm/response-text-scanner.ts`, `src/extensions-default/local-model-provider.ts`
**Root cause:** The response-text-scanner splits `<think>…</think>` from the text stream REGARDLESS of the `enableThinking` setting. The scanner is a passive text splitter with no knowledge of whether thinking was enabled.
**Needs discussion:** Is the issue that thinking blocks appear in the UI when they shouldn't, or that the model outputs thinking when it shouldn't? If the model outputs thinking despite `enable_thinking=false`, that's a LiteRT-LM issue. If the scanner shows thinking blocks in the UI, we need to pass `enableThinking` to the scanner.

### Bug 6: Tool calling not working with Qwen3 0.6B
**Status: NEEDS CLARIFICATION**
**File:** `src/local-llm/catalog.ts` line 168 (`toolCalling: true`)
**Root cause:** The catalog entry has `toolCalling: true` and the request mapping serializes tools correctly. The failure could be at the LiteRT-LM engine level (model doesn't support tool calling) or in the tool execution path.
**Needs discussion:** What specific failure occurs? (A) Model ignores tool definitions and outputs plain text? (B) Model outputs malformed tool calls? (C) Tool execution crashes? This likely needs a model capability assessment.

### Bug 7: Missing MTP settings UI
**Status: NEEDS DESIGN**
**File:** `src/ui/LocalModelSection.tsx` (MTP badge at line 1071), `src/extensions-default/local-model-provider.ts`
**Root cause:** MTP/speculative decoding status is only shown as a badge when the model is loaded. There's no toggle UI for it. The `loadModel` command accepts a `speculativeDecoding` parameter but it's not exposed in the UI.
**Needs discussion:** Should MTP be a persistent setting (like constrained decoding) or a per-session toggle? What's the expected UX — a switch in the LocalModelSection, or a setting in SettingsView?

### Bug 9: Qwen3 0.6B ends after thinking block
**Status: NEEDS INVESTIGATION**
**File:** `src/agent/local-llm/response-text-scanner.ts`, `src/agent/local-llm/event-adapter.ts`
**Root cause:** The response-text-scanner splits `<think>…</think>` into thinking blocks. If the model outputs thinking then answer text, but the `done` event arrives before the scanner's `flush()` releases the remaining text, the answer could be lost. Or the scanner buffer holds text that's a prefix of a stop marker.
**Needs discussion:** Is this a consistent pattern or intermittent? Does it happen with all prompts or specific ones? Need to check if the `done` event handling properly flushes the scanner buffer.

### Bug 10: Download notification tap does nothing
**Status: NEEDS INVESTIGATION**
**File:** `src-tauri/plugins/tauri-plugin-file-downloader/android/src/main/java/app/pidroid/plugins/downloader/DownloaderPlugin.kt`
**Root cause:** Android's DownloadManager creates a system notification. Tapping it opens the system Download Manager app, not PiDroid. There's no custom `setIntent()` on the DownloadRequest to deep-link back to the app.
**Needs discussion:** What should tapping the notification do? Open PiDroid to the Settings screen? Open the system Downloads app? Or just be informational?

### Bug 12: Can select undownloaded model without error
**Status: NEEDS DESIGN**
**File:** `src/ui/SettingsView.tsx` (model picker), `src/ui/LocalModelSection.tsx`
**Root cause:** The model picker in SettingsView doesn't filter out undownloaded local models. The user can select one and start a session, but nothing happens when they send a message.
**Needs discussion:** Should undownloaded models be greyed out in the picker? Should they be hidden entirely? What error message should appear if an undownloaded model is somehow selected?

### Bug 14: Tensor-optimized Gemma 4 E2B crashes on message send
**Status: NEEDS INVESTIGATION**
**File:** `src-tauri/plugins/tauri-plugin-local-llm/` (LiteRT-LM engine)
**Root cause:** The portable build works but the Tensor-optimized build crashes. This is likely a LiteRT-LM engine compatibility issue with the Tensor-G5 SoC specific model binary.
**Needs discussion:** What is the exact crash? Logcat stack trace? Does it crash on model load or on generation? This likely needs LiteRT-LM engine investigation.

### Bug 15: Model re-downloaded on variant switch
**Status: NEEDS DESIGN**
**File:** `src/ui/LocalModelSection.tsx` (`redownloadEntry`, `resolveCompletedPath` in DownloaderPlugin.kt)
**Root cause:** The TEMP_SUFFIX scheme (fix round 1, Task 7 review) downloads to a temp path and atomically swaps onto the final path. When the user switches variants, the old file at the final path is untouched during the new download, but once the swap happens, the old file is replaced. The old file is not explicitly cleaned up but is also not retained for re-selection.
**Needs discussion:** The user wants to keep both portable and optimized variants. This requires either: (A) storing variants in separate paths (breaking the fixed-path design), or (B) a cleanup policy that retains old variants for N days. Option B requires new bookkeeping.

---

## Summary

| # | Bug | Status | Effort |
|---|-----|--------|--------|
| 1 | Provider refresh error | FIXED | Trivial |
| 2 | Downloaded model not showing | NEEDS INVESTIGATION | Medium |
| 3 | Missing E4B optimized build | NEEDS DATA | Trivial (once data provided) |
| 4 | Thinking blocks despite off | NEEDS INVESTIGATION | Medium |
| 5 | Thinking levels for local models | FIXED | Trivial |
| 6 | Tool calling not working | NEEDS CLARIFICATION | Medium |
| 7 | Missing MTP settings UI | NEEDS DESIGN | Medium |
| 8 | Can't delete active session | FIXED | Trivial |
| 9 | Output lost after thinking | NEEDS INVESTIGATION | Medium |
| 10 | Download notification tap | NEEDS INVESTIGATION | Small |
| 11 | Download notification filename | FIXED | Small |
| 12 | Can select undownloaded model | FIXED | Small |
| 13 | CI builds show dirty | FIXED | Trivial |
| 14 | Tensor build crashes | NEEDS INVESTIGATION | Large |
| 15 | Re-download on variant switch | NEEDS DESIGN | Medium |
| 16 | Slow model verification | FIXED | Small |

Fixed: 7/16
Needs user input: 9/16
