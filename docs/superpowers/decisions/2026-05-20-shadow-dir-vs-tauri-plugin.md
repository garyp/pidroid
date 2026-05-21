# Decision: Shadow-dir sync pattern for Android customization (not a local Tauri plugin)

**Status:** Accepted (2026-05-20)
**Commits:** `eca79e5` (plugin approach, reverted), `83d5833` (revert to shadow-dir)
**See also:** AGENTS.md — "Shadow-dir pattern" section for operational details

## Context

PiDroid requires custom Android files that `tauri android init` would normally overwrite: `MainActivity.kt`, `AgentService.kt`, `MainWebViewHolder.kt`, `ic_agent_notification.xml`, and a merged `AndroidManifest.xml`. The generated `src-tauri/gen/android/` tree is gitignored by default. We need these files to survive both re-inits and CI rebuilds.

Two approaches were considered:

## Alternatives considered

### Local Tauri plugin (`tauri-plugin-pidroid-android`)

A separate Cargo crate under `src-tauri/crates/` that ships PiDroid's `AndroidManifest.xml` fragment (foreground service permissions, `AgentService` declaration) and is auto-wired into Gradle by Tauri's build script via manifest merge.

**The fundamental problem:** The Kotlin files (`MainActivity.kt`, `AgentService.kt`, `MainWebViewHolder.kt`) cannot live inside the plugin crate because they reference `TauriActivity`, `Rust`, and `WryActivity` — all of which are generated into the app module. A separate library module cannot depend on those generated types without creating a circular Gradle dependency: `app → plugin → app`.

This means the plugin approach only solves the manifest fragment problem. The Kotlin files still need to live in `src-tauri/gen/android/app/…` and must be tracked via `.gitignore` exceptions — the same fragility the plugin was meant to eliminate.

Net result: ~100 lines of plugin scaffolding for a single benefit (Gradle manifest merge) while retaining the `gen/`-tracking complexity.

### Shadow-dir sync (chosen)

All custom Android files live under `src-tauri/android/` (tracked in git). `scripts/sync-android-sources.sh` rsyncs them into the gitignored `src-tauri/gen/android/` before each Android build. The `pre-android:*` npm hooks ensure the sync always runs before `tauri android build` or `tauri android dev`.

The `AndroidManifest.xml` in `src-tauri/android/` is the full merged manifest (foreground service permissions, `AgentService` entry, deep-link intent filter) — it replaces the baseline `gen/` manifest on sync.

## Decision

Use the shadow-dir sync pattern. It is simpler (one script, pre-build hooks), has no Cargo scaffolding, and solves all four file types (manifest + three Kotlin files) uniformly. The circular-dependency blocker makes the plugin approach invalid for the Kotlin files regardless.

## Consequences

**Positive:**
- All custom Android files are in git under `src-tauri/android/` — visible, diffable, no exceptions gymnastics.
- `tauri android init` can be re-run safely; the sync step restores customizations before every build.
- No additional Cargo crate to maintain.

**Negative:**
- The sync step can be forgotten if someone runs `tauri android build` directly without the npm wrapper. CI uses the npm scripts so this is only a local-dev footgun.
- The full merged manifest must be kept manually in sync with `gen/`'s baseline if Tauri adds new manifest entries in future versions. A mismatch would silently drop Tauri-required entries.

## Reversibility

If Tauri ever provides a first-class mechanism for custom Android source files that survives `tauri android init` (e.g., an override directory), we can migrate. Until then, shadow-dir is the stable baseline.
