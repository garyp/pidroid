# Remove askerName (pid-oto7)

**Goal:** who a dialog's header says asks comes from the call, with no manifest key (owner decision 35).

**Rule**, applied by Rust when the dialog is shown (`ui_custom_show`, `core/pidroid-core/src/ui_runs.rs`), which is
when the build's derived facts are sure to be set:

| Who opened it | `asker` | Header | Notification title |
|---|---|---|---|
| A built-in's tool | `Assistant` | Assistant asks | Assistant has a question |
| An installed extension's tool | `Assistant (<name> extension)` | Assistant (quiz extension) asks | Assistant (quiz extension) has a question |
| A command or tap of extension `<name>`, built-in or installed | `<name> extension` | quiz extension asks | quiz extension has a question |

"Built-in" is the build's `builtins` list, not a name in the code; installed extensions cannot take those names.
The header wraps rather than being cut, so a long name is never hidden. A header too tall for the
dialog's cap scrolls with the dialog (`ui/lib/conversation/ui_slots.dart`).

## Steps

1. Tests first: `core/pidroid-core/tests/ui_runs.rs` (tool question of an installed extension, command dialog) and
   `ui/test/ui_slots_test.dart` (a long asker is shown whole). Watch them fail.
2. Derive `asker` in `ui_runs.rs`; drop `asker_names` (`core/bundle`, `jsbuild/derived.rs`, `ext/loader.rs`) and the
   key in `builtins/ask-user/package.json`; let the header wrap; regenerate the Dart doc comment.
3. Update `runtime-js/agent-docs/docs/extension-ui.md`.
4. Focused tests, `scripts/pr-checks.sh`, emulator screenshots.
