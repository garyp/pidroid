---
name: Getting a model reply in the debug app by hand
description: Save the key `test-key` and use `pidroid-call:` to script the mock's reply on a run.cloud emulator
last-checked: 2026-12-28
---

- The debug APK needs a stored key and a model before it sends: Settings, Providers, Anthropic, key `test-key`; the
  first send then asks for a model and a thinking level (both, or Continue stays disabled).
- For chosen text in an assistant reply, send `pidroid-call:codemode {"code":"return '<text>'"}` (the mock's markers
  are documented in `core/test-support/src/mock_provider.rs`); the reply echoes the text after a preamble, with
  Markdown marks dropped, so a bare URL survives and `[label](url)` does not.
- The first `type_text` into the composer lost characters once: read the field back before sending.
- For a reply slow enough to act during, send `pidroid-perf:400:0:150:a` (400 chunks, 150 ms apart, about 60 s). In a
  scheduled run's `prompt` inside `pidroid-call:`, write the hyphen as `\u002d`, or the mock streams at once.
