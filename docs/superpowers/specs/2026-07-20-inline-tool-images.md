# Inline Tool-Returned Images Spec

**Date:** 2026-07-20
**Status:** Approved (brainstorming complete)
**Scope:** Render images **returned by tools** inline in the transcript, reusing PiDroid's existing `InlineImage` component. PiDroid-UI-only; independent of the Pi version bump. (Pi improved terminal inline-image rendering across this range; this is the native-UI analog.)

## 1. Motivation

PiDroid already renders **user-pasted** images inline, and the protocol layer already carries tool/assistant image content — but a tool that returns an image (e.g. a screenshot, a rendered chart, an image read from disk) currently shows only its text output, never the image. Closing this gap makes image-producing tools actually useful on mobile.

## 2. Current state

- `src/ui/renderers/InlineImage.tsx` — a working `<img>` renderer, column-width-constrained, with a scheme allowlist (`data:`/`blob:`/`http:`/`https:`).
- `src/ui/MessageList.tsx` — the transcript already supports an `image` entry kind (`case "image": return <InlineImage … />`).
- `src/ui/ChatView.tsx` — the **only** place an `image` transcript entry is created today is user paste (`alt: "pasted image"`).
- Tool-result images exist at the protocol layer: `src/agent/pi-rpc-server.ts` builds `{ type:"image", data, mimeType }`, and the A2UI catalog has an `Image` component — but `src/ui/renderers/ToolCallBlock.tsx` renders tool output only as `TruncatedText`, never as an image.

So the rendering primitive and the transcript entry kind already exist; the missing link is **surfacing tool-result image content into the transcript/tool card**.

## 3. Design

**Where images render:** inside the tool card (`ToolCallBlock.tsx`) for the tool that produced them, so provenance is clear (an image belongs to its tool call), rather than as free-floating transcript entries. Reuse `InlineImage` for the actual `<img>`.

**Data flow:**
1. Tool results in pi-coding-agent can include image content parts. Confirm how tool-result image parts arrive over Pi RPC to `ToolCallBlock` — the wire type for a tool result must carry image parts (`{type:"image", data, mimeType}`), not just text. If the current wire projection drops images (it renders `TruncatedText` only), extend the tool-result wire type + the `toWire…` projection in `pi-rpc-server.ts` to include image parts. (This is a wire-shape change — guard with a round-trip test.)
2. `ToolCallBlock` renders any image parts via `InlineImage` (as a `data:<mimeType>;base64,<data>` URL) alongside/above the text output, respecting the existing collapse/expand behavior (images hidden when collapsed, shown when expanded — or a small thumbnail when collapsed; pick the simpler of the two in implementation).

**Constraints:** keep the existing scheme allowlist; cap rendered size to column width (already done by `InlineImage`); guard against very large base64 payloads (lazy render only when the card is expanded to avoid decoding cost on long transcripts).

**Out of scope:** assistant-message markdown `![]()` images (a separate DOMPurify/markdown path in `AssistantMessage`) and re-plumbing user-paste (already works).

## 4. Test matrix

- **Unit:** the tool-result wire projection includes image parts; `ToolCallBlock` maps image parts to `InlineImage` props (correct data-URL construction, scheme guard).
- **Playwright E2E:** drive a tool (or a mock tool result) that returns an image and assert an `<img>` with the expected `data:` src renders inside the tool card, and that collapse/expand hides/shows it. **Required — user-visible UI.**
- **Android emulator:** confirm a real tool-returned image decodes and renders on-device in the WebView (base64→`data:` URL rendering under CSP, and image-size handling on a real device). **Required** if the wire projection change touches `pi-rpc-server.ts` (worker-side).

## 5. Risks & open questions

- **Wire projection:** whether tool-result image parts already reach the renderer or are dropped — determines whether this is a pure-UI change or also a `pi-rpc-server.ts` wire change (the latter triggers mandatory Android testing). Confirm first.
- **Payload size / performance:** large images on a long transcript — mitigate with expand-gated rendering.
- **CSP:** `data:` image URLs must be permitted by PiDroid's CSP; verify (user-pasted images already render via `data:`/`blob:`, so likely fine).
