# Decision: Bundle Google-signed WebView 148 APK via git-lfs

**Status:** Accepted (2026-05-20)
**Commit:** `e38e3b0`
**Related:** `ci/webview/` directory, `ci/webview/README.md`, `.github/workflows/android.yml`

## Context

The Android emulator CI suite requires Android System WebView 137+ for JSPI (`WebAssembly.Suspending`). System images at API 36 bundle WebView 134 as the stub. We need to install a newer WebView on the emulator at CI time. Several approaches were tried over ~15 commits before landing on the git-lfs bundle.

## Approaches tried and abandoned

### AOSP `default` target + download from googlesource

`1496e00`: Switched to the AOSP `default` system image (signed with AOSP test platform key), downloaded a com.android.webview 138 APK from `android.googlesource.com` (~332 MB wire, Gitiles base64-gzipped). The download worked but the APK landed on `/product/app/webview/` which is overlayfs-backed by scratch space on the super partition. The 332 MB APK exhausted that scratch space with "No space left on device."

### Various bind-mount / system-image-patch approaches

`5daaeb2`, `6fbd346`, `7ab68b5`, `2d4b510`, etc.: Tried patching `system.img` / `product.img` offline before boot (via `kpartx`, direct mount, `packages.xml` removal to force PM rescan), bind mounts, and overlayfs disable. Each had a different failure mode (overlayfs space, `pm` ABI mismatch, `disable-verity` not working on all targets).

### `google_apis` target + JonaNorman/WebViewPackage

`7029c57`: Switched to the `google_apis` userdebug image, which ships `com.google.android.webview` (Google-signed) and places it under `/system` (more free space). Used the [JonaNorman/WebViewPackage](https://github.com/JonaNorman/WebViewPackage) releases to download a Google-signed WebView 146 APK via curl. Problem: JonaNorman ships arm and x86 only, no x86_64. The API 36 x86_64 emulator rejects `--abi x86` with "ABI x86 not supported on this device" (Android 12+ dropped 32-bit user-space support for 64-bit-only system images).

APKMirror has x86_64 builds but is Cloudflare-gated and impractical to script reliably in CI.

## Decision

Bundle the APK once via git-lfs (`e38e3b0`). The `ci/webview/` directory contains the 143 MB APK (Google-signed WebView 148.0.7778.120, x86_64). The CI workflow does a `cp + SHA-256 verify` instead of a curl download.

**CI image choice:** `google_apis` (userdebug, GMS, no Play Store). This is correct because:
- Ships `com.google.android.webview` (Google-signed stub); the bundled APK is also Google-signed (production Chrome WebView build), so `pm install -r` accepts it as a signature-compatible upgrade.
- `google_apis_playstore` would also work but ships with Play Store, which can auto-update the WebView to an unpinned version during a test run — nondeterministic.
- `default` (AOSP) uses a different signing key, so `pm install -r` would reject the Google-signed APK without `-d` (downgrade flag); `-d` disables signature mismatch checks which is a wider gate than needed.

## Consequences

**Positive:**
- Deterministic: SHA-256 pinned, no network dependency during test run (after LFS checkout).
- `pm install -r` succeeds cleanly on `google_apis` — no `disable-verity`, no image patching, no bind mounts.
- Update procedure is simple: download new APK, replace `ci/webview/*.apk`, update SHA in the workflow, commit.

**Negative:**
- 143 MB LFS object in the repo. LFS quota and bandwidth costs grow with each APK update.
- Requires `git lfs pull` on the CI runner (handled by `actions/checkout` with LFS enabled).
- Updating WebView version requires a manual download + LFS push (can't be automated from APKMirror due to Cloudflare). See `ci/webview/README.md` for the update procedure.

## Reversibility

If a reliable scriptable source for x86_64 Google-signed WebView APKs becomes available (e.g., a public GCS bucket, an official API), replace the `cp` step with a `curl` step and remove the LFS object. Until then, the bundled APK is the most stable option found.
