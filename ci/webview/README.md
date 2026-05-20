# CI WebView APK

Google-signed `com.google.android.webview` for x86_64, bundled here so the
`Android (emulator)` workflow can install a recent enough WebView (Chromium
137+ required for JSPI / `WebAssembly.Suspending`) on the CI emulator.

## Why bundled

The CI emulator's bundled WebView is at Chromium 134 — too old for JSPI.
Replacing it requires a Google-signed APK with x86_64 native libs.

Sources tried:
- `JonaNorman/WebViewPackage` — only ships arm32 / arm32+64 / x86 builds.
  No x86_64 variant; `pm install --abi x86` is rejected on API 36 x86_64
  with `ABI x86 not supported on this device` (Android 12+ dropped 32-bit).
- `android.googlesource.com/.../chromium-webview` — AOSP test-key signed,
  doesn't match the `google_apis` system image's Google production key
  → `INSTALL_FAILED_UPDATE_INCOMPATIBLE`.
- APKMirror has Google-signed x86_64 WebView builds, but Cloudflare +
  token-gated download URLs make it impractical to script in CI.

So the APK is downloaded manually from APKMirror once, sha-verified, and
committed via git-lfs.

## Updating

When bumping versions:
1. Download a new x86_64 Google-signed WebView APK from APKMirror.
2. Drop it into this directory.
3. Compute SHA-256: `sha256sum *.apk`
4. Update `.github/workflows/android.yml`:
   - The `Stage WebView APK for emulator install` step's APK filename + SHA-256
   - The `Step 7: verify WebView ≥ 137 is active` regex if the major version moves
5. Remove the old APK from the directory + git-lfs.
6. Commit.

## Why git-lfs

The APK is ~330 MB. git-lfs keeps it out of pack files so clones don't
balloon. The `.gitattributes` entry `ci/webview/*.apk filter=lfs ...` ensures
any future APK landed here gets the same treatment.
