---
name: Testing real network traffic on an emulator
description: The debug APK answers model calls from a mock server; build the dev variant to test real HTTPS
last-checked: 2026-12-24
---

- The debug APK rewrites provider origins to its mock server, so a reply there says nothing about TLS. Use the `dev`
  variant (release code, real network, signed with the debug key).
- In `ui/`: `flutter build apk --release --config-only` (it drops `integration_test` from the plugin registry, without
  which `assembleDev` fails to compile), then in `ui/android`:
  `./gradlew -Ppidroid.abis=x86_64 -Ptarget-platform=android-x64 :app:assembleDev`. About 10 minutes.
- Save a dummy Anthropic key and send a message: a `401 invalid x-api-key` shows the TLS path works, with no real key.
- After a build with `CARGO_TARGET_DIR=core/target` from a temporary worktree, run `cargo clean`: build scripts keep
  the removed worktree's paths.
