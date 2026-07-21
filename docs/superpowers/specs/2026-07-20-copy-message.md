# Copy Message Spec

**Date:** 2026-07-20
**Status:** Approved (brainstorming complete)
**Scope:** Let a user copy a user or assistant message's text to the clipboard from PiDroid's transcript. PiDroid-UI-only; independent of the Pi version bump. (Pi shipped a terminal equivalent — `Ctrl+X` copies the last/selected message, 0.80.7 — but this is a native mobile-UI feature, not an adoption of a Pi API.)

## 1. Motivation

Mobile users routinely want to copy an assistant answer (a code block, a command, an explanation) to paste elsewhere. Today PiDroid has **no copy affordance** on any message — the only clipboard use in the codebase is inbound paste in `src/ui/Editor.tsx`. This is a table-stakes gap for a chat UI.

## 2. Current state

- `src/ui/renderers/UserMessage.tsx` and `src/ui/renderers/AssistantMessage.tsx` render message text (plain / sanitized-markdown HTML) with no interaction.
- `src/ui/MessageList.tsx` maps transcript entries to renderers.
- No copy button, menu, or handler exists anywhere in `src/ui/renderers/` or `MessageList.tsx`/`ChatView.tsx`.

## 3. Design

**Interaction (mobile-first):** a **tap-and-hold (long-press)** on a message reveals a small action affordance ("Copy"); also expose a persistent, low-emphasis copy icon on hover/focus for pointer/desktop-webview parity. Keep it unobtrusive — the transcript stays dense per the terminal aesthetic.

**Component:** a small `CopyButton`/`useCopyToClipboard` hook in `src/ui/` used by both `UserMessage` and `AssistantMessage`. It:
- Copies the message's **source text**, not rendered HTML. For assistant messages that render sanitized markdown, copy the original markdown/plain source (thread the raw text into the renderer if it isn't already available), so pasted content is clean.
- Uses `navigator.clipboard.writeText()` with a graceful fallback path (guard for environments where the async clipboard API is unavailable; surface a brief failure state rather than silently no-op — "fail fast, fail clear").
- Shows a transient "Copied" confirmation (checkmark/label for ~1.5s).

**Scope of what's copyable:** whole-message copy in v1. Per-code-block copy buttons (common in chat UIs) are a natural follow-up but **out of scope** here to keep it small; note the extension point in the code.

**Clipboard on Android WebView:** verify `navigator.clipboard.writeText` works in the Wry/Android WebView under PiDroid's CSP and origin. If the async Clipboard API is gated, fall back to a Tauri command that writes the system clipboard (there may already be clipboard plumbing from image paste — check before adding). This is the main platform risk and must be validated on-device.

## 4. Test matrix

- **Unit:** the copy hook (writeText called with the correct source text; fallback path on rejection; "Copied" state toggles and resets).
- **Playwright E2E:** long-press / click copy on a user and an assistant message; assert `navigator.clipboard.writeText` received the expected source text (mock/read clipboard); assert the confirmation appears. **Required — user-visible UI.**
- **Android emulator:** copy an assistant message on-device and confirm the system clipboard actually receives the text (this is where a WebView clipboard-permission gap would surface — exactly the kind of bug unit/Playwright miss). **Required.**

## 5. Risks & open questions

- **WebView clipboard permissions/CSP** on Android — primary risk; may force the Tauri-command fallback. Validate early.
- **Raw source availability** — assistant rendering may only have sanitized HTML at the renderer; ensure the raw markdown/text is threaded through (small wire/prop change if not already present).
- Long-press must not conflict with existing gestures (scroll, text selection). Confirm against `ChatView`/`MessageList` gesture handling.
