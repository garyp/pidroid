# Browser-Friendly Extension Loader (load-time bundling)

**Date:** 2026-07-22
**Status:** Exploration (no commitment)
**Scope:** Could PiDroid load *multi-file* / dependency-having extensions the way upstream pi loads TypeScript via jiti — i.e. resolve + build at load time in the browser — instead of requiring a single pre-bundled `.js`? Research only. No design approval, no implementation. Captures a discussion so it can later be refined into a spec. Orthogonal to (but interacts with) the phased extension-authoring-security work (`docs/superpowers/specs/2026-07-21-extension-authoring-security-design.md`).

## 1. Background: why PiDroid is single-file today

Upstream pi is a full Node-based extension ecosystem:

- **Multi-file source.** Extensions can be `~/.pi/agent/extensions/<name>.ts` *or* a subdirectory with `index.ts` + helpers (`node_modules/@earendil-works/pi-coding-agent/docs/extensions.md`).
- **A real package manager.** `pi install npm:@foo/bar@1.0.0` / `pi install git:github.com/user/repo@v1` / URLs / local paths. Packages bundle extensions/skills/prompts/themes, are recorded in `settings.json` (`"packages": [...]`), and project settings auto-install on trust. `pi remove` / `pi list` / `pi update` exist.
- **Real dependency resolution.** For local extensions: "add a `package.json` next to your extension (or a parent dir), run `npm install`, and imports from `node_modules/` are resolved automatically." For installed packages: pi runs a production `npm install` (`--omit=dev`) into `~/.pi/agent/npm/` or the git clone dir. **jiti** then transpiles TS and resolves those `node_modules` at load time via ordinary Node resolution.
- **Security is social.** "Pi packages run with full system access… Review source code before installing third-party packages."

**None of that machinery exists on a phone.** No Node, no npm, no jiti, no `pi install`, no on-disk `node_modules`, no shell. So PiDroid's `OPFSResourceLoader` collapses upstream's model to: read a single self-contained `.js` from OPFS and run it through a minimal CJS shim (`new Function("module","exports",source)`) — **no `require`, no module resolution, one file.** Dependencies and multi-file source must be **pre-bundled off-device** into that one file. This is why the Phase-2 hash-pin is `sha256(the one .js)` and why "hashing one file is complete" holds: the file *is* the entire executable unit.

The open question: can we recover pi-like ergonomics (author multi-file locally, `/reload`, no explicit build step) in the browser/WebView?

## 2. Core idea: run esbuild-wasm at load time

There is no jiti in the browser, but **esbuild compiles to WASM and can bundle at runtime.** The ergonomic target is: an extension is a *directory* in OPFS (`resources/extensions/my-ext/index.ts` + helpers); at load/`/reload` we bundle it in-process and hand the resulting JS string to the existing `new Function` shim.

Feasibility rests on esbuild's **plugin API**: supply `onResolve` / `onLoad` hooks whose `onLoad` reads input files **from OPFS** (via the existing `node-fs` stub / `OpfsDriver`). esbuild resolves relative imports against OPFS and emits a single bundle. This directly solves **multi-file extensions + local relative dependencies** — the two things the single-file model gives up — without any Node/npm.

The building blocks already exist in-repo: the app ships WASM engines (QuickJS via `quickjs-emscripten`), an OPFS-backed fs, and async-host/sync-guest bridging patterns. esbuild-wasm is the same *class* of dependency.

## 3. PiDroid-specific wrinkles

1. **Android nested-worker ban.** esbuild-wasm's default browser mode spawns a Web Worker to host the WASM. WebView 148 rejects workers spawned from inside a worker (the reason the JS tool spawns its QuickJS engine from the *main* thread and transfers a port — see `AGENTS.md` "Android WebView nested workers fail"). So esbuild cannot run naively inside the agent worker on Android. Options:
   - `esbuild.initialize({ worker: false })` — runs on the current thread, no nested worker (briefly blocks that thread during a one-shot bundle; acceptable at load/reload).
   - Reuse the QuickJS-style "run on main thread, marshal a port into the worker" pattern.
   - **De-risker:** confirm `worker:false` bundling actually works inside WebView 148.
2. **Payload size.** esbuild-wasm is ~10 MB — a real cost for a mobile app. Mitigations: lazy-load it only when an extension is actually multi-file; use a lighter **transpile-only** path (sucrase / swc-wasm) for single-`.ts` extensions and reserve esbuild for genuine bundling.

## 4. Impact on hash-pinning (the part that reshapes the current design)

Phase 2 pins `sha256(single stored .js)`. Load-time bundling breaks that assumption because "the thing that runs" is now esbuild's *output*, which is **not stable across esbuild versions/settings** — so we must not pin the output. Instead pin the **inputs**:

- **Source manifest pin.** A Merkle-ish hash over every input file: `{ relPath → sha256 }` (plus a top-level digest). The write-approval covers "**this set of source files**"; the loader verifies each input's hash before handing it to esbuild.
- **Optional output cache.** Cache esbuild's output in OPFS keyed by the manifest digest, so we bundle once per source change rather than on every reload (jiti-like DX without re-bundling each time). The cached artifact is derived-from-approved-inputs, not independently trusted.

So load-time bundling moves the pin unit from "single file" to "directory/manifest." This is a schema change to the pin (`hash: string` → `manifest: { files: {path: hash}, digest }`), not a new trust model.

## 5. Security analysis

The containment posture is **preserved**; only the pin unit changes.

- **esbuild transforms, it does not execute.** Running the bundler over hostile source is low-risk: it parses and concatenates, no `eval` of guest code. The bundled output still runs in the worker realm under the same v1 guardrail (spec §7.2, §10 — "guardrail, not a wall"; true enforcement is v2 QuickJS isolation).
- **Network moves to install time, which is *cleaner*.** If dependency resolution ever fetches (URL imports or a WASM-npm step — §6), that fetching happens **at install/bundle time, not runtime**. So fetched dependency bytes are **captured in the pinned artifact/manifest**, which *preserves* the "one approved unit is complete" property, and every fetch routes through the existing Rust per-origin egress allowlist (`net_fetch.rs`; spec §4.1) — npm registry / GitHub become explicitly-approved origins at install. Runtime stays pure, pinned, and offline.

## 6. The third-party / npm layer (deferred, but composes)

Load-time esbuild solves multi-file + *local* deps. It does **not** by itself solve third-party npm packages (no `npm install`). Two future paths, both layerable later:

- **URL imports (Deno-style).** esbuild plugin resolves `https://…` imports by fetching. Fits the browser model better than `package.json`+`npm install`, and composes almost for free with the Rust egress gate. Resolution happens at install → captured in the pinned artifact.
- **WASM npm into OPFS.** Fetch tarballs (over gated egress), extract into an OPFS `node_modules`, let esbuild's OPFS resolver walk it. Heavier; more faithful to npm semantics.

Recommendation if pursued: prefer **URL imports** first (lighter, security-clean, install-time capture) and treat WASM-npm as an optional heavier tier.

## 7. Tradeoffs

| Approach | DX | Cost |
|---|---|---|
| **Ahead-of-time bundle** (today) | none on-device — needs an off-device build step | app stays small; single-file pin unchanged |
| **Load-time esbuild** | jiti-like: author multi-file, `/reload`, no build step | ~10 MB WASM payload; main-thread bundling on Android; pin → source manifest |
| **Hybrid (likely sweet spot)** | jiti-like, bundle once per source change | as above, but esbuild lazy-loaded only when multi-file; output cached by manifest digest |

## 8. Open questions / de-risking spikes

1. **Android spike (highest priority):** esbuild-wasm `initialize({ worker: false })` bundling a 2-file OPFS extension inside WebView 148 — does it run, and what are payload + latency?
2. **Pin schema:** finalize `manifest` shape (per-file hash map + digest), and how the write-approval and loader verify a *set* of files (vs one). How does re-approval work when one helper file changes?
3. **Transpile-only fast path:** is single-`.ts` common enough to justify sucrase/swc-wasm to avoid the esbuild payload for the common case?
4. **Lazy-load + cache:** where does the esbuild WASM live (bundled asset vs fetched-and-cached), and where does the output cache live in OPFS (and is *it* pinned or derived)?
5. **`/reload` interaction:** bundling latency during reload — acceptable synchronously, or does it need progress UI?
6. **Directory extension discovery:** the loader currently iterates `resources/extensions/*.js`. Multi-file means discovering `resources/extensions/<name>/index.ts` (mirroring upstream's subdirectory convention) — a loader + mount-policy touchpoint.

## 9. Relationship to the phased security work

- Phases 1–4 of the extension-authoring-security design assume the **single-file** unit (Phase 2 pins one `.js`; Phase 3 parses a manifest comment in that file; Phase 4 `/reload` re-reads single `.js` bundles).
- This exploration would land **after** that work as a distinct "extension packaging" effort, and its main intersection is Phase 2's pin schema: the single-file `hash` would generalize to a source `manifest`. Nothing here changes the boundary model (Rust sandbox + egress allowlist + hash-pin); it changes the *shape of the approved unit* and adds a build step that runs on approved inputs.
- It does **not** on its own deliver desktop-pi's `pi install npm:@foo/bar` third-party flow — that remains a genuine product gap (§6 is the path to closing it).

## 10. One-line summary

We are **not** forced to pre-bundle: esbuild-wasm with an OPFS resolver can bundle multi-file extensions at load time, jiti-style; the real design consequence is that hash-pinning moves from a single file to a source manifest, and any dependency fetching (URL imports first, WASM-npm later) happens at install time and gets captured in the pinned artifact — keeping the containment model intact.
