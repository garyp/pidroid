---
name: An arm64 APK crashes at startup on run.cloud
description: Under run.cloud's ARM translation the arm64 core panics in Native.init; a translation artifact, not an app bug
last-checked: 2026-12-24
---

- The released arm64-v8a APK (2.0.0, 2.1.0, and a debug arm64 build) crashes on a run.cloud x86_64 emulator: an NPE
  parsing JSON at `Core.init`, after `jni` panics with "Expected an exception after ExceptionCheck".
- Cause: the arm64 code tests the whole return register of JNI `ExceptionCheck` (a `jboolean`), and the translator
  leaves the upper bits dirty. A build that masks the result to its low byte reaches Home (2026-12-24).
- run.cloud has no ARM Android device, so nothing here runs the shipped file: the owner's phone is its first run.
  Test with x86_64 builds.
