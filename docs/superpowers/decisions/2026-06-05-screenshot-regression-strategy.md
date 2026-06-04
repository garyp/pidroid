# Screenshot / Visual Regression Test Strategy

**Date:** 2026-06-05
**Status:** Decision — snapshot tests deferred indefinitely; DOM assertions retained as primary layer

## Context

The A2UI spec's test coverage section flags screenshot/visual-regression testing
as "optionally deferrable to a separate project — snapshot baselines need
per-platform regeneration (font/rendering differences between CI and Android
WebView), so the maintenance cost may outweigh the value until the catalog
stabilizes." The catalog (`urn:pidroid:catalog:v1`) is now stable as of Phase 7.
This decision document evaluates whether to adopt snapshot tests now that the
catalog is stable.

## What we have

- DOM-assertion E2E tests via Playwright (Phases 1–7 and gap-resolution specs).
  These verify element presence, ARIA attributes, data-testid hooks, bounding-box
  dimensions, and full behavioral contracts (autoCommit round-trips, overlay
  dimensions, icon text content, etc.).
- Android emulator tests that verify surface operations over real Tauri IPC.
- No snapshot baselines (no `tests/e2e/__snapshots__/` directory exists).

## CI environment facts

1. **Runner OS**: `ubuntu-latest` — a floating label that GitHub upgrades across
   Ubuntu LTS releases (currently 24.04). This is not a pinned image.
2. **Playwright Chromium**: Installed via `npx playwright install --with-deps chromium`
   with the version pinned to `@playwright/test` in `package.json`. Chromium
   rendering is therefore consistent *within a given Playwright version*, but
   will shift on any Playwright upgrade.
3. **Fonts**: The app loads Material Symbols from Google Fonts CDN. CSP in E2E
   tests (`PIDROID_E2E=1`) may block this CDN request, which causes font
   subsetting differences between CI and local. Existing icon tests (`SC5` in
   `a2ui-phase2.spec.ts`) already account for this by asserting element presence
   and bounding-box dimensions rather than ligature rendering.
4. **No Docker image**: There is no fixed Docker image being pulled for E2E runs.
   `actions/setup-node` and `npx playwright install` fetch versioned artifacts,
   but the OS-level font stack (anti-aliasing, hinting, system fonts) is whatever
   `ubuntu-latest` provides on the day of the run.
5. **Retries**: The CI config sets `retries: 2` in CI mode. Flaky pixel-diff
   failures on retry would be swallowed silently but would add latency and
   obscure real failures.

## Catalog component characteristics

The `urn:pidroid:catalog:v1` catalog contains:

| Component | Rendering | Style source |
|---|---|---|
| Text | `<p>` / `<span>` | basicCatalog inline styles |
| Row / Column | `<div>` flexbox | basicCatalog inline styles |
| Button | `<button>` | basicCatalog inline styles |
| Card | `<div>` | basicCatalog inline border/background |
| Image | `<img>` | src attribute only |
| Icon | `<span class="material-symbols-outlined">` | Google Fonts ligature |
| Divider | `<div>` | 1px inline style |
| ProgressBar | custom `<div role="progressbar">` | PiDroid-defined inline styles |
| CheckBox | `<input type="checkbox">` | browser default |
| TextField | `<input type="text">` | basicCatalog inline styles |
| ChoicePicker | `<input type="radio">` per option | browser default |
| DateTimeInput | `<input type="date">` | browser default |
| Slider | `<input type="range">` | browser default |

Key observation: most components use `basicCatalog` inline styles (no CSS
variables or design tokens). The only PiDroid-custom component with meaningful
visual logic is `ProgressBar`, whose fill width is driven by `aria-valuenow`
(already asserted by DOM tests). Input components (`CheckBox`, `Slider`,
`DateTimeInput`, `ChoicePicker`) use browser-native rendering — pixel-perfect
snapshots of these would be unstable across Ubuntu releases even with a pinned
Chromium because the browser draws them using OS-level UI primitives.

## Options

### Option A — Playwright `toHaveScreenshot()` on Chromium only (CI-safe)

Playwright's built-in `toHaveScreenshot()` takes a PNG of a page or element and
diffs it against a committed baseline. Baselines are stored in
`tests/e2e/__snapshots__/` and committed to the repository.

**Pros:**
- Zero extra tooling; Playwright already installed.
- Catches unintentional CSS regressions.
- Straightforward to add to the existing Chromium project.

**Cons:**
- **Font instability**: Material Symbols font may load differently on different
  Ubuntu runner versions or fail to load entirely (CDN blocked by CSP). Icon
  rendering would produce false positives unless the Gallery fixture loads the
  font from a local file.
- **OS font stack**: Browser-native input widgets (Checkbox, Slider, DateTimeInput)
  render with OS primitives. Any Ubuntu upgrade on `ubuntu-latest` can shift
  these pixels, requiring baseline regeneration for unrelated reasons.
- **Floating runner OS**: `ubuntu-latest` is not pinned. A CI run immediately
  after a runner OS upgrade would fail with pixel diffs — requiring all baselines
  to be regenerated in a follow-up commit unrelated to any code change.
- **Maintenance on intentional changes**: Every visual change to a catalog
  component requires baseline regeneration. In an agent-driven catalog this is
  high friction.
- **Gallery fixture cost**: A realistic snapshot gallery would require a standalone
  React page with static props (no worker), routing or a dedicated Vite entry,
  and fixture maintenance as the catalog evolves.
- **Additive, not blocking**: Visual regressions in this project (an agent-driven
  UI where the catalog renders data, not design tokens) are unlikely to be silent
  — they'd also break ARIA attribute assertions or bounding-box checks.

**Assessment**: High maintenance cost, moderate instability risk, low unique value.

### Option B — Perceptual diff with a threshold (e.g., pixelmatch + 1% tolerance)

Same as Option A but with a configured threshold to absorb sub-pixel differences.

**Pros:**
- Absorbs minor anti-aliasing variation.
- Still catches large regressions.

**Cons:**
- All the same cons as Option A apply for major rendering shifts (new Ubuntu,
  font-load failures).
- Threshold selection is arbitrary; too tight → flakes, too loose → misses real
  regressions.
- Requires an additional dependency or Playwright's built-in threshold (which
  uses the same PNG diff internally).

**Assessment**: Does not resolve the root problems with Option A; just softens
the pixel-exact requirement slightly. Still the wrong tradeoff here.

### Option C — Skip snapshot tests; rely on DOM assertions (status quo)

Retain the existing Playwright DOM-assertion suite as the authoritative E2E
layer. Continue to use ARIA attributes, `data-testid` hooks, bounding-box
dimension checks, and behavioral round-trip assertions (autoCommit, updateDataModel,
deleteSurface) as the primary acceptance criteria.

**Pros:**
- Assertions are rendering-engine-independent — they pass regardless of font,
  anti-aliasing, or OS widget rendering.
- No baseline regeneration when Ubuntu runner version changes.
- No Gallery fixture required.
- Covers what actually matters for an agent-driven UI: structural contracts and
  behavioral correctness, not pixel-level appearance.
- Already comprehensively covers the catalog: every component type has at least
  one assertion on its DOM shape or behavioral contract (see `a2ui-phase2.spec.ts`,
  `a2ui-phase3.spec.ts`, `a2ui-phase4.spec.ts`, `a2ui-phase5.spec.ts`,
  `a2ui-phase6.spec.ts`, `a2ui-gap-resolution.spec.ts`).

**Cons:**
- A purely cosmetic regression (e.g., wrong ProgressBar color, wrong font size)
  would not be caught unless it changes a bounding box or ARIA attribute. However,
  such changes are unlikely to be silent: the codebase uses TypeScript strict mode
  and inline-style objects that would produce type errors or render-time exceptions
  on most non-trivial style changes.

**Assessment**: Best tradeoff given current CI infrastructure, component
characteristics, and project maintenance budget.

## Decision

**Option C** — skip snapshot tests; rely on DOM assertions.

### Reasoning

The DOM-assertion suite already provides high confidence that catalog components
render correctly:

- `ProgressBar`: ARIA role, `aria-valuenow`, `data-testid="progress-fill"`,
  fill width driven by value, live-update via `updateDataModel`.
- `Icon`: `span.material-symbols-outlined` present, text content = ligature name,
  non-zero bounding box.
- `Image`: `<img>` with `data:` URI src.
- `Card`, `Divider`: verified by presence/absence of child elements (tree
  containment assertions).
- `Button`: ARIA `button` role, text, click triggers `$action`.
- `CheckBox`, `TextField`, `ChoicePicker`, `Slider`, `DateTimeInput`: all
  verified via autoCommit round-trip (the only behavioral contract that matters).

A screenshot baseline adds value when:
(a) there are design tokens / CSS variables that could silently drift, or
(b) the rendering environment is stable enough that baselines don't become
    a maintenance burden.

Neither condition holds here. The catalog uses basicCatalog inline styles (no
token layer), and `ubuntu-latest` is not a pinned image. The maintenance cost
of keeping baselines green through OS and Playwright upgrades exceeds the value
of the visual regression signal for a component set of this kind.

## Conditions for revisiting

Revisit this decision if any of the following occur:

1. **Design token system adopted**: If the catalog components switch from
   inline styles to CSS custom properties or a shared token file, visual drift
   becomes harder to catch via DOM assertions and snapshots become worthwhile.

2. **Pinned CI image**: If the CI switches from `ubuntu-latest` to a pinned
   Docker image (e.g., `ubuntu:24.04` with a fixed font stack and a committed
   Chromium binary), the baseline stability concern is resolved.

3. **Component library expansion**: If the catalog grows to include complex
   composite components with significant visual logic (charts, rich text, etc.)
   where behavior and structure assertions are insufficient.

## Non-decision: Android WebView snapshots

Android WebView screenshots are separately out of scope. The Android emulator
suite runs on `ubuntu-latest` with a bundled WebView APK; pixel-exact snapshots
from the Android WebView (Blink rendering + Android widget theming) would be even
less stable than Chromium desktop snapshots. The Android test suite's strength
is exercising JSPI, WASM instantiation, MessagePort transfers, and real Tauri IPC
— not visual fidelity.
