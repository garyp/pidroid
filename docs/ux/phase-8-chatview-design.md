# ChatView UX Design — Phase 8

**Status:** Approved for implementation
**Date:** 2026-05-21
**Scope:** ChatView foundations — Header, Footer, WorkingIndicator, WidgetSlot, theme tokens.
**Implements:** Phase 8a Task 1 per `docs/superpowers/plans/2026-05-21-phase-8a-chatview-foundations.md`
**Reference:** Design spec §5.1 in `docs/superpowers/specs/2026-05-16-pidroid-design.md` is the authoritative component list; this doc governs visual and interaction decisions only.

---

## 1. Terminal Aesthetic Constraints

PiDroid's visual language mirrors a high-contrast terminal: near-black backgrounds, muted midtones, a single teal/green accent. Every component decision should be defensible against the question "would this look out of place in a terminal?"

**Colour philosophy.** Dark theme is the only theme in Phase 8. All colours are expressed as CSS custom property references (never hardcoded hex in component files). The token contract is defined in §3. A future light theme swaps values on `:root`; component code never changes.

**Typography.** `font-family: monospace` on every text surface in ChatView. No sans-serif except the tab bar nav (outside ChatView scope). Font sizes:
- Assistant message body: `0.9em`
- User message body: `0.95em`
- Header: `0.85em`
- Footer lines, WorkingIndicator, WidgetSlot: `0.8em`
- Footer line 1 and context%: `0.78em` (slightly tighter to fit three data fields on narrow screens)

**Touch targets.** Any element that responds to tap must be at least 44 × 44 px. Header slots and the Send button satisfy this. Purely informational elements (footer lines, widget rows) are exempt — they are selectable text only, not tappable.

**Density.** Compact padding throughout: `2–8px` vertical, `8px` horizontal. No border radius > `4px`. No drop shadows. No gradient backgrounds. Borders use `1px solid var(--border)` only; no double or decorative borders.

**Hover states.** This is a mobile-first design. Hover states are not defined. `:focus-visible` states are defined for accessibility (external keyboard users on Android). Tap states use `:active` with a brief opacity shift (`opacity: 0.7`, 80 ms transition) for tactile feedback.

**`-webkit-tap-highlight-color`** is set to `transparent` on all buttons and interactive rows. Native WebView tap highlight is replaced by `:active` opacity.

---

## 2. Overall ChatView Layout

The layout is a flex column filling the full viewport height between the tab bar above and the system nav bar below. No horizontal scrolling at the ChatView level.

```
┌──────────────────────────────────────┐
│ Header (session name · model · level)│  44px fixed, bg-elevated
├──────────────────────────────────────┤
│                                      │
│  MessageList (virtualised scroll)    │  flex: 1 1 0, overflow-y scroll
│                                      │
├──────────────────────────────────────┤
│ WorkingIndicator (spinner + msg)     │  24px | shown when streaming; 0px otherwise
├──────────────────────────────────────┤
│ WidgetSlot[above]                    │  auto height | 0px when empty
├──────────────────────────────────────┤
│ Editor (textarea + Send button)      │  auto height, min 2 rows
├──────────────────────────────────────┤
│ WidgetSlot[below]                    │  auto height | 0px when empty
├──────────────────────────────────────┤
│ Footer (3 lines of status)           │  ~48px, bg-elevated
└──────────────────────────────────────┘
```

**CSS structure.** The outer `.chat` div is `display: flex; flex-direction: column; height: 100%`. MessageList is `flex: 1 1 0; overflow-y: auto; min-height: 0` — the `min-height: 0` is required so flex children can shrink below their content size and the list actually scrolls.

**Safe areas.** On Android with gesture navigation, the `padding-bottom` on Footer accounts for `env(safe-area-inset-bottom)` so content is not obscured by the system gesture bar. This is applied as `padding-bottom: max(2px, env(safe-area-inset-bottom))` on the footer element.

**Virtual keyboard.** The `<meta name="viewport">` tag uses `height=device-height` (not `initial-scale=1, viewport-fit=cover` alone) so that when the software keyboard opens the viewport shrinks and ChatView reflows: MessageList shrinks, Editor stays anchored to keyboard top. This is the standard Tauri/WebView expected behaviour — no JS resize handler is needed.

---

## 3. Theme Tokens

All tokens are declared as CSS custom properties on `:root` in `src/ui/theme.css`. No component imports colours directly; every colour reference is `var(--token-name)`. This table is the contract — `tests/theme.test.ts` validates every token is present in `theme.css`.

| Token | Dark Default | Purpose |
|---|---|---|
| `--bg` | `#0d0d0d` | Primary background (MessageList, chat body) |
| `--bg-alt` | `#141414` | Alternating row / subtle distinction surface |
| `--bg-elevated` | `#1a1a1a` | Header, Footer, WidgetSlot background |
| `--fg` | `#d4d4d4` | Primary foreground text |
| `--fg-dim` | `#8a8a8a` | Secondary text: footer labels, working indicator |
| `--fg-muted` | `#555555` | Tertiary text: footer line 3 extension entries, placeholder text |
| `--border` | `#2a2a2a` | All dividers (header bottom, footer top, widget borders) |
| `--border-focus` | `#4a4a4a` | Editor textarea `:focus-visible` outline |
| `--accent` | `#4ec9b0` | Thinking-level badge, active state accent |
| `--accent-dim` | `#2a7a6a` | Dimmed accent for less prominent badges |
| `--ok` | `#4ec9b0` | Success state indicator |
| `--warn` | `#e5c07b` | Warning state indicator |
| `--error` | `#e06c75` | Error state indicator, error message text |
| `--info` | `#61afef` | Informational highlight, tool pending state |
| `--thinking-off` | `#2a2a2a` | Editor border when thinking level = off |
| `--thinking-low` | `#2a4a3a` | Editor border when thinking level = low |
| `--thinking-medium` | `#3a4a2a` | Editor border when thinking level = medium |
| `--thinking-high` | `#4a3a2a` | Editor border when thinking level = high |
| `--thinking-xhigh` | `#4a2a2a` | Editor border when thinking level = xhigh |
| `--ctx-ok` | `#4ec9b0` | Context% colour when ≤ 70% |
| `--ctx-warn` | `#e5c07b` | Context% colour when > 70% and ≤ 90% |
| `--ctx-crit` | `#e06c75` | Context% colour when > 90% |
| `--tool-pending` | `#61afef` | Tool call block border/indicator: in progress |
| `--tool-ok` | `#4ec9b0` | Tool call block border/indicator: success |
| `--tool-error` | `#e06c75` | Tool call block border/indicator: error |
| `--code-bg` | `#1a1a2e` | Code block background |
| `--code-fg` | `#abb2bf` | Code block foreground text |
| `--banner-bg` | `#2a2a1a` | Compaction/info banner background |
| `--banner-fg` | `#e5c07b` | Compaction/info banner text |
| `--user-bg` | `transparent` | User message bubble background (flat, no bubble) |
| `--user-fg` | `#d4d4d4` | User message text |
| `--assistant-bg` | `transparent` | Assistant message background (flat) |
| `--assistant-fg` | `#d4d4d4` | Assistant message text |
| `--thinking-bg` | `#0d1a1a` | ThinkingBlock background tint |
| `--thinking-fg` | `#8a8a8a` | ThinkingBlock text (italic, dim) |
| `--selection-bg` | `#264f78` | Text selection highlight |
| `--link` | `#61afef` | Hyperlink colour in rendered markdown |
| `--scrollbar-thumb` | `#2a2a2a` | Custom scrollbar thumb (webkit) |
| `--scrollbar-track` | `transparent` | Custom scrollbar track |

**Scrollbar styling.** Applied globally in `theme.css`:
```
::-webkit-scrollbar { width: 4px; }
::-webkit-scrollbar-thumb { background: var(--scrollbar-thumb); border-radius: 2px; }
::-webkit-scrollbar-track { background: var(--scrollbar-track); }
```

**Token total:** 38 tokens. Future additions (light theme, accent variants) append to this list without modifying existing tokens.

---

## 4. Header

### Intent

A fixed 44 px bar at the top of ChatView showing the session's identity (name), the active model, and the thinking level. All three are set by the agent worker via Pi RPC events; none require direct user interaction in Phase 8. Tapping the title or model badge is deferred to Phase 8c UX review and Phase 9 respectively.

### Visual Treatment

- **Height:** exactly 44 px (satisfies the touch-target minimum for future tappable elements).
- **Background:** `var(--bg-elevated)`.
- **Border:** `1px solid var(--border)` on the bottom edge only.
- **Layout:** single-row flexbox, `align-items: center`, `gap: 8px`, `padding: 0 8px`.
- **Left slot — session name:** `flex: 1 1 0`, `overflow: hidden`, `text-overflow: ellipsis`, `white-space: nowrap`, `font-size: 0.85em`, `color: var(--fg)`. Truncates with ellipsis on narrow screens.
- **Centre slot — model short-name:** `white-space: nowrap`, `color: var(--fg-dim)`. Rendered as plain text. In Phase 8, the model name is the full string from the Pi RPC event (e.g. `claude-3-7-sonnet`); a short-name map may be added in Phase 8c.
- **Right slot — thinking level badge:** `white-space: nowrap`, `color: var(--accent-dim)`, format `[low]` / `[medium]` / `[high]` / `[xhigh]`. Hidden entirely when thinking level is `off` (no `[off]` text rendered — it is the default state and showing it would be visual noise).
- **Reserved right area:** a 44 × 44 px invisible region at the far right is reserved for an action menu (v2). No visible control is rendered in Phase 8.

### Interactive States

- **Default:** as described above.
- **Active (tap feedback, v2 only):** when the title slot becomes a rename target, `:active` lowers opacity to `0.7`.
- **Focus (external keyboard):** `:focus-visible` outline of `1px solid var(--border-focus)` on the tappable region. In Phase 8 there is no focusable element in the header, so no focus style is needed yet.

### Accessibility

- The header `<div>` has `role="banner"`.
- The session name `<span>` has `aria-label="Session: {name}"`.
- The thinking level badge has `aria-label="Thinking level: {level}"` and `aria-hidden="true"` for the `[low]` text (the aria-label on the parent span carries the semantic).
- Touch target note: the header is 44 px tall. Individual spans are not independently tappable in Phase 8.

### Test Fixtures

**Unit tests (`tests/header.test.ts`):**
- Renders session name in left slot.
- Renders model name in centre slot.
- Renders `[high]` badge when `thinkingLevel="high"`.
- Does not render `[off]` when `thinkingLevel="off"`.
- Long session names truncate (overflow ellipsis — verifiable via `scrollWidth > clientWidth` in jsdom with a fixed container width).

**Playwright tests (`tests/e2e/chatview-foundations.spec.ts`):**
- `.chat-header` is visible on page load.
- Header height is 44 px (`getBoundingClientRect().height === 44`).

---

## 5. Footer

### Intent

Pi's signature three-line status bar, adapted for mobile. It is informational only in Phase 8 — no line is tappable. All three lines live in a `var(--bg-elevated)` band at the bottom of ChatView, separated from the Editor by a `1px solid var(--border)` top edge.

### Visual Treatment

- **Background:** `var(--bg-elevated)`.
- **Border:** `1px solid var(--border)` on the top edge.
- **Padding:** `2px 8px`, plus `padding-bottom: max(2px, env(safe-area-inset-bottom))`.
- **Font:** `font-family: monospace`.

**Line 1 — location and session identity:**
- Content: `{cwd}  {gitBranch}  {sessionName}`
- Font size: `0.78em`, colour: `var(--fg-dim)`.
- All three fields are space-separated (two spaces between each). When `gitBranch` is absent (no git repo), that field is omitted entirely — no phantom double space.
- Truncation order when narrow: session name truncates first (right side), then cwd (left side). `gitBranch` is never truncated — it is short by nature.
- Implementation note: this is a single `<div>` with `overflow: hidden; text-overflow: ellipsis; white-space: nowrap`. True per-field truncation is a Phase 8c enhancement.

**Line 2 — token and model stats:**
- Content: `{tokenCount} / {contextPct}%  {cost}  {model}  [{thinkingLevel}]`
- Font size: `0.78em`.
- `{contextPct}%` is a `<span data-testid="ctx-pct">` with inline `color`:
  - `> 90%`: `var(--ctx-crit)`
  - `> 70%`: `var(--ctx-warn)`
  - `≤ 70%`: `var(--ctx-ok)`
- `{cost}` is formatted as `$0.0042` (4 decimal places). Omitted if `costUsd` is undefined.
- `{model}` is the full model string from `SessionStats`.
- `[{thinkingLevel}]` always rendered on this line (unlike the Header, where `[off]` is hidden).

**Line 3 — extension entries (optional):**
- Only rendered when `footerEntries.length > 0`.
- Entries sorted by key ascending, joined with `  ` (two spaces).
- Font size: `0.78em`, colour: `var(--fg-muted)`.
- No explicit line height: inherits `line-height: 1.4` from the footer container.

**Loading state:** When `stats` is `undefined` (before first `get_session_stats` response), line 1 shows `initialising…` in `var(--fg-dim)`. Lines 2 and 3 are not rendered.

### Interactive States

Lines are selectable text only. No tap target. No hover or focus states.

### Accessibility

- The footer `<div>` has `role="contentinfo"`.
- `data-testid="ctx-pct"` on the context% span (for both unit and Playwright tests).
- Screen readers will announce the entire footer text on focus when the element is tabbed to. No special `aria-live` region — session stats update every turn, not every second, so live-region spam is not a concern.

### Test Fixtures

**Unit tests (`tests/footer.test.ts`):**
- Renders cwd and session name on line 1 from `SessionStats`.
- Renders token count, model, and cost on line 2.
- Context% span has `var(--ctx-warn)` colour when `contextPct = 75`.
- Context% span has `var(--ctx-crit)` colour when `contextPct = 92`.
- Context% span has `var(--ctx-ok)` colour when `contextPct = 50`.
- Extension entries rendered on line 3, sorted by key.
- Line 3 absent when `footerEntries` is empty.
- `initialising…` shown when `stats` is undefined.

**Playwright tests (`tests/e2e/chatview-foundations.spec.ts`):**
- `.chat-footer` is visible on page load.
- `[data-testid="ctx-pct"]` is present and has a colour (not default/unset).
- After a mock LLM turn completes, footer line 2 is non-empty.

---

## 6. WorkingIndicator

### Intent

A slim 24 px strip that appears below MessageList during streaming and collapses to zero height when the agent is idle. It shows a Unicode braille spinner to the left of a text message. The message is `"thinking…"` by default; extensions can override it via `setWorkingMessage` (Phase 9). The spinner is Unicode-only — no CSS keyframe animation — to avoid adding animation dependencies and to keep the component trivially testable.

### Visual Treatment

- **Height when visible:** 24 px.
- **Height when not streaming:** component returns `null`; zero DOM presence.
- **Background:** inherits `var(--bg)` (no distinct background — blends into chat body).
- **Border:** `1px solid var(--border)` on the top edge (separates from the last message).
- **Padding:** `2px 8px`.
- **Layout:** `display: flex; align-items: center; gap: 6px`.
- **Spinner:** a `<span aria-hidden="true">` cycling through the braille frames `⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏` at 100 ms per frame using `setInterval`. The interval starts on mount (when `streaming` becomes `true`) and clears on unmount or when `streaming` becomes `false`. Frame state resets to 0 when streaming starts.
- **Message text:** `font-size: 0.8em`, `font-family: monospace`, `color: var(--fg-dim)`.

**Design rationale for Unicode spinner vs CSS animation:** CSS animations require a stylesheet or `@keyframes` block that lives outside the component. Unicode frame-cycling is self-contained, testable in node env (the frame value is predictable), and degrades gracefully if the component renders in an environment with no animation support. The braille Unicode block (`U+2800–U+283F`) renders cleanly in the monospace font stack on all target platforms (Android API 26+, modern desktop WebKit).

### Interactive States

No interactive states. The component is purely informational.

### Accessibility

- Outer `<div>` has `aria-live="polite"` so screen readers announce the message when streaming starts.
- Spinner `<span>` has `aria-hidden="true"` — the braille glyphs are decorative; the message text carries the semantic content.
- When `streaming` is `false`, the component returns `null` and the `aria-live` region is removed from the DOM, silencing any further announcements.

### Test Fixtures

**Unit tests (`tests/working-indicator.test.ts`):**
- Returns `null` (no DOM) when `streaming={false}`.
- Renders default `"thinking…"` when `streaming={true}` and `message={undefined}`.
- Renders custom message when `streaming={true}` and `message="searching codebase…"`.
- Spinner `<span>` has `aria-hidden="true"`.

**Playwright tests (`tests/e2e/chatview-foundations.spec.ts`):**
- `.working-indicator` is not visible at page load.
- After a user message is sent, `.working-indicator` becomes visible within 3 s (mock LLM streams immediately).
- `.working-indicator` disappears after the mock turn completes.

---

## 7. WidgetSlot

### Intent

A flexible multi-line surface for extension-controlled status widgets, rendered in two placements relative to the Editor: `"above"` (between WorkingIndicator and Editor) and `"below"` (between Editor and Footer). When no widgets are registered for a placement, the slot contributes zero height and no visible border. This zero-height guarantee is critical for the layout: the Editor must touch WorkingIndicator directly when there are no widgets, and must touch Footer directly when there are none below.

### Visual Treatment

- **When empty:** component returns `null`. No border, no padding, no DOM presence.
- **When non-empty:**
  - **Border:** `1px solid var(--border)` on the top edge (separates from whatever is above it).
  - **Background:** inherits `var(--bg-elevated)` (matches Footer/Header band).
  - **Padding:** `2px 8px`.
  - **Font:** `font-family: monospace; font-size: 0.8em; color: var(--fg-dim)`.
  - Each widget's lines are rendered as individual `<div className="widget-row">` elements. One `<div>` per line string.
  - Multiple widgets are sorted by key ascending before rendering. Within a single widget, lines appear in the order the extension provided them.

### Widget API (as consumed by WidgetSlot)

```typescript
interface Widget {
  key: string;       // sort key; unique per extension per placement
  lines: string[];   // one or more display lines
}
```

The `ChatView` state maintains two `Widget[]` arrays: `widgetsAbove` and `widgetsBelow`. Phase 9's `ExtensionUIHost` wires `setWidget(key, lines, placement)` calls into these arrays (upsert by key).

### Interactive States

Widget rows are selectable text only. No tap target.

### Accessibility

- The outer `<div>` has no explicit role (default `generic`). Extension content is free text; no structural role is appropriate.
- Widget rows do not receive focus. If an extension wants an interactive widget it must use a different extension UI method (`select`, `confirm`, etc.).

### Test Fixtures

**Unit tests (`tests/widget-slot.test.ts`):**
- Returns `null` when `widgets=[]`.
- Renders all lines when a single widget with multiple lines is passed.
- Sorts widgets by key: widget `"z"` renders after widget `"a"`.
- Each line gets `className="widget-row"`.

**Playwright tests (`tests/e2e/chatview-foundations.spec.ts`):**
- `.widget-slot` is absent (not in DOM or not visible) at page load with no active extensions.

---

## 8. Mobile-Specific Affordances

### Virtual Keyboard Handling

The `<meta name="viewport">` tag must include `height=device-height` in addition to `width=device-width, initial-scale=1`. Without `height=device-height`, some Android WebView versions do not resize the viewport when the software keyboard opens, causing the Footer and Editor to be obscured behind the keyboard.

The Editor (`src/ui/Editor.tsx`) already uses `rows={2}` as the minimum. It should grow with content by setting `overflow-y: hidden` and adjusting `height` dynamically via a `useEffect` that reads `scrollHeight` on each value change. The growth is uncapped (the flex layout handles it — MessageList shrinks as Editor grows).

### Scroll-to-Bottom Behaviour

MessageList auto-scrolls to the bottom on every new message append. Auto-scroll is suspended when the user scrolls up (detected by comparing `scrollTop + clientHeight < scrollHeight - threshold`, where threshold is 32 px). Auto-scroll resumes when the user scrolls back to within the threshold of the bottom. This is Phase 8b's concern (MessageList is outside Phase 8a scope) but is documented here to define the contract.

### Long-Press Gestures

Long-press on message bubbles is deferred to Phase 8b (context menu: copy, quote, react). Not implemented in Phase 8a.

### Swipe Gestures

Horizontal swipe gestures (e.g., swipe to switch sessions) are deferred to v2. Not implemented in Phase 8.

### Tap Highlight

All `<button>` elements and future tappable rows set `-webkit-tap-highlight-color: transparent` in the global CSS. Tap feedback is delivered via `:active { opacity: 0.7 }` with an 80 ms ease-out transition.

### Touch Target Enforcement

All interactive elements must meet the 44 × 44 px minimum. The Send button in the Editor is `min-width: 44px; min-height: 44px`. The Header has `height: 44px` (its entire width is the eventual tap target for the right-side action menu). The tab bar buttons (outside ChatView) are also 44 px tall by existing CSS.

---

## 9. Interaction Patterns

These decisions apply globally to all ChatView components.

### Focus Management

On initial render, focus goes to the Editor textarea. After a slash command selection from the dropdown, focus returns to the textarea. After a form submit, focus remains on the textarea (not cleared to document body). When a modal sheet opens (ExtensionUIHost — outside Phase 8 scope), focus moves to the sheet; when dismissed, focus returns to the textarea.

The `autoFocus` attribute is not used because it conflicts with Tauri's WebView focus handling on Android cold start. Instead, a `useEffect` calls `textareaRef.current?.focus()` on mount after a 0 ms defer (`setTimeout(..., 0)`) to allow the layout pass to complete first.

### Keyboard Handling (External Keyboard)

- `Enter` (without Shift): submit.
- `Shift+Enter`: newline in textarea.
- `Escape`: dismiss slash command dropdown if open; otherwise no-op at ChatView level.
- `ArrowUp` / `ArrowDown`: navigate slash command dropdown when visible.
- `Tab`: select highlighted slash command when dropdown is visible.

These are already implemented in `src/ui/Editor.tsx`. Phase 8 does not change keyboard handling.

### Scroll-to-Bottom on New Message

When a new message is appended to MessageList (either by `message_start` or by a local user message), scroll to bottom if auto-scroll is active. This is Phase 8b's domain. The ChatView prop interface in Phase 8a must accommodate a future `onNewMessage` callback that MessageList uses to signal when a scroll-to-bottom should occur — Phase 8b defines this.

### Streaming Abort

The existing Editor `disabled={isStreaming}` prop greys the textarea and disables Send during streaming. Phase 8 adds a dedicated Abort button (44 × 44 px, `color: var(--error)`) that becomes visible in place of the Send button during streaming. It calls `client.sendAbort()`. This surfaces the abort action without requiring the user to know the `/abort` command. **Decision:** the Abort button replaces Send (not placed alongside it) to avoid layout width pressure on narrow screens.

### Error Display

When `sendPrompt` rejects, the error is appended to MessageList as a synthetic assistant message with `isError: true`. The message text is `var(--error)` colour. This is already implemented in `ChatView.tsx`; Phase 8 carries it forward.

---

## 10. Open Questions / Deferred to v2

The following are explicitly deferred. They are design-resolved where possible; implementation is out of scope for Phase 8.

**Header: session rename on tap.**
Design intent: tapping the session name in the Header opens an inline rename input (single-line text field, keyboard auto-opens, confirm on Enter, cancel on Escape). Deferred to Phase 8c UX review. In Phase 8a the name is read-only.

**Header: model cycling on tap.**
Design intent: tapping the model short-name in the Header cycles to the next available model via `client.sendCycleModel()`. Deferred to Phase 8c UX review. In Phase 8a the model is read-only.

**Header: action menu (right slot).**
The 44 × 44 px right slot is reserved. Contents TBD in Phase 8c: candidates include a session branch/fork trigger, export, and extension list. Deferred.

**Footer: per-field truncation on line 1.**
Line 1 is a single `<div>` with CSS ellipsis. True field-level truncation (session name truncates first, then cwd) requires either measuring text widths in JS or a CSS Grid approach with `minmax`. Deferred to Phase 8c; documented truncation order is session name first.

**Footer: `(sub)` and `(auto)` suffixes.**
The design spec §5.1 notes `(sub)` for OAuth subscription and `(auto)` for auto-compaction on the context line. These depend on `SessionStats` fields not yet in the Pi RPC protocol. Deferred to Phase 9 when OAuth and auto-compaction stats are wired.

**WorkingIndicator: per-extension spinner frames.**
The design spec §5.1 notes extensions can customise frames. The Phase 8a implementation uses the fixed braille frame set. A `frames?: string[]` prop can be added when Phase 9 wires `setWorkingMessage` with frame override support.

**Swipe gestures.**
Deferred to v2. The horizontal swipe zone (left edge → right: open session list; right edge → left: close) is reserved but no gesture recogniser is installed.

**Long-press on messages.**
Deferred to Phase 8b (context menu: copy text, quote, react).

**Open question: abort button placement.**
This doc decided: Abort replaces Send during streaming. An alternative is a persistent "stop" icon in the Header right slot. The Header right slot is reserved for action menu (v2), so the replace-Send approach is preferred. If the header right slot design changes in Phase 8c this decision should be revisited.
