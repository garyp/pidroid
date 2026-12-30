---
name: Getting a model reply in the debug app by hand
description: Save the key `test-key` and use `pidroid-call:` to script the mock's reply on a run.cloud emulator
last-checked: 2026-12-30
---

- The debug APK needs a stored key and a model before it sends: Settings, Providers, Anthropic, key `test-key`; the
  first send then asks for a model and a thinking level (both, or Continue stays disabled). **Also make this the default** is
  on already: a tap turns it off, and every new conversation asks again.
- For chosen text in an assistant reply, send `pidroid-call:codemode {"code":"return '<text>'"}` (the mock's markers
  are documented in `core/test-support/src/mock_provider.rs`); the reply echoes the text after a preamble, with
  Markdown marks dropped, so a bare URL survives and `[label](url)` does not.
- The first `type_text` into the composer lost characters once: read the field back before sending.
- For a reply slow enough to act during, send `pidroid-perf:400:0:150:a` (400 chunks, 150 ms apart, about 60 s). In a
  scheduled run's `prompt` inside `pidroid-call:`, write the hyphen as `\u002d`, or the mock streams at once.
- The debug APK sends only the built-in providers to the mock: Tinfoil (an extension's provider) talks to its real
  server. To test a scheduled run on it, make the schedule on Anthropic with
  `pidroid-call:schedule_create {"label":"Brief","prompt":"…","after":"5m"}`, then switch the conversation to a Tinfoil
  model saved with a dummy key: a real `401 invalid_api_key` shows the run got past the model lookup. `terminate-app`
  cancels alarms, so relaunch the app shortly before the schedule is due (2026-12-28).
- `pidroid-probe:<needle>` checks what the model is sent (tool descriptions included). Use it as a conversation's first
  message: sent later in one, it answered `Probe missing` even for text that was found before (cause not looked into).
  A tool result's echo stops at 600 characters; `read` with `offset` shows a later part of a file (2026-12-29).
- For a reply too long for the feed (to open **Show all**), send `pidroid-perf:40000:0:0:a`: about 400 KB with no line
  break, done in under a minute (2026-12-30).
- A session made with `runcloud android create` stops after 60 s without input: keep sleeps shorter, or send input
  (2026-12-30).
