# PiDroid v2 Phase 2f (Follow-up Built-ins) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The user starts reusable prompts from the composer, saves or shares a conversation as one Markdown file, and imports the skills and prompts of a Pi package through the 2d import review.

- **Prompt templates.** Any `/files/prompts/<name>.md` is a quick action in the composer's `/` sheet. Upstream's format and expansion (pi-coding-agent 1.8.0), ported to JS; typed text becomes the arguments.
- **Markdown export.** The conversation's overflow menu has **Share as Markdown** and **Save as Markdown…**. A JS formatter reads Durable's raw entries; Rust caps and stages the file; Android shares or saves it.
- **Pi package import.** Settings → Skills → Import also takes an `npm pack` `.tgz` or a `.zip` of a package. Rust resolves its skills and prompts as upstream does, shows them on one review screen, and writes exactly what was reviewed, never replacing anything the user has.

**Architecture:**

- **JS owns templates and the export text** (owner: change behavior without Rust or APK builds). The `prompt-templates` built-in ports upstream's `parseCommandArgs`, `substituteArgs` and `loadTemplateFromFile` over Durable's `ExecutionEnv`, as 2d ported the skill loader. `export-md.ts` pages `Conversation.entries()` and reuses `ui-feed.ts`'s `shapeEntry` with export caps.
- **Rust is the boundary.** It caps and cleans the template list, checks names, caps and stages the export, and does all archive parsing, resolution, review staging and writing for packages. Import stays core-only (spec L362). No capability, grant kind or card kind is added.
- **Package import extends 2d, not a second path.** `read_archive` becomes `read_import`; the `pi` manifest reading is split out of `parse_manifest`; 2d's skill resolver (`ext/skills.rs`) is generalized from a `Snapshot` to a path list and gains a prompt sibling; the staged review grows to a list.

**Tech Stack:** Rust 1.97.0; runtime-js on Pi Durable, pi-ai, pi-codemode, chord, pi-schema and pi-mcp **1.8.0** (pinned and latest, `npm view` 2026-12-05); Flutter 3.50.1, frb 2.13.0, pigeon 30.0.4; Rust crates already in the workspace: `tar` 0.4.46, `flate2` 1.1.11, `zip` 9.9.0, `globset` 0.4.22 (all crates.io latest, `cargo search` 2026-12-05). **No new dependency.**

**Spec:** [`2026-12-05-pidroid-v2-phase2f-follow-up-builtins-design.md`](../specs/2026-12-05-pidroid-v2-phase2f-follow-up-builtins-design.md) (binding, with its Decisions for the owner 1–9 and controller calls C0–C5), and the architecture spec [`2026-11-24-pidroid-v2-architecture-design.md`](../specs/2026-11-24-pidroid-v2-architecture-design.md) §11 L838–846, Appendix B L1025–1030, §7.3 L362 and L393–401, §7.4 L458–459, §7.6 L510, §7.7 L527.

**Inputs:**

- the [2d plan](2026-12-04-pidroid-v2-phase2d-skills.md) and [rulings](2026-12-04-pidroid-v2-phase2d-skills-rulings.md) (skill format port, `config/skills.json`, import review, composer invocation: this phase builds on all four);
- the [2e plan](2026-12-04-pidroid-v2-phase2e-mcp-http.md) and [rulings](2026-12-04-pidroid-v2-phase2e-mcp-http-rulings.md) (format of this plan; ruling 10: runtime text only inside `AgentContentFrame`);
- `CLAUDE.md` (upstream first, dependencies, pre-release data policy, testing cadence, autonomy).

---

## Decisions (owner may override)

The owner asked for phases to be planned and started without review (`CLAUDE.md`, "Autonomy between phases"). The spec decided the product questions (its Decisions 1–9, C0–C5). These are the questions the spec left to the planner, and one controller call.

1. **C5 (controller call, 2026-12-05): staged package reviews stay in memory, capped at 16 MiB of extracted items.**
   - **Question:** C3 left 8 staged reviews of up to 64 MiB each (512 MiB). Stage on disk, or cap?
   - **Decision:** in memory; a package whose importable items pass 16 MiB of extracted bytes is refused (`The package is over 16 MiB of skills and prompts`). 8 staged reviews → 128 MiB worst case.
   - **Why:** simpler than on-disk staging (no files to clean up or race), and bounded.
   - **Cost if wrong:** a package with more than 16 MiB of skill content is refused. Recorded in the spec as C5.
2. **Package writes never replace.**
   - **Question:** the spec's Writing section says each item is written "through 2d's `replace_at`", which replaces a folder that is there; C0 says an import never replaces anything. Which wins?
   - **Decision:** C0. A new `Snapshot::create_at` writes a skill to a hidden temporary directory and renames it in, failing if the target exists; a prompt is written to a hidden temporary file and hard-linked to its name (`link(2)` fails on an existing name), then the temporary file is removed. Both are still atomic.
   - **Why:** the check just before the write (C4) leaves a window; `replace_at` would close it by destroying what appeared in it.
   - **Cost if wrong:** none; `replace_at` stays for 2d's own flows.
3. **One staged list for both review kinds.** `Skills.staged` holds `StagedReview::Skill` or `StagedReview::Package`, at most `MAX_STAGED_REVIEWS` (8) in all, oldest dropped. **Cost:** a burst of package reviews can drop an open single-skill review (it says `This review is no longer open; review again`, as today).
4. **Template list while the runtime starts.** `prompt_templates()` fails `not running`; the `/` sheet's Prompts section shows `Starting…`. **Why:** the list is the runtime's (spec Decision 9); an empty list would claim there are none. **Cost:** none once started.
5. **UI API names.** `prompt_templates()` and `export_markdown(…)` (the spec says `ui_templates`, `ui_export_markdown`), following `ui/api/mod.rs`, whose functions have no `ui_` prefix (`skills()`, `import_skill()`).
6. **`shapeEntry` gets a caps parameter** (`ShapeCaps`, default `FEED_CAPS`, the feed's current values), and the export's one-line tool summary is a port of the fallback row's `argsSummary` (`ui/lib/conversation/overlay.dart` L90–107 with `oneLine`, `tool_view.dart` L55–62: `key: value, …`, 120 characters). **Cost:** none for the feed (its tests run unchanged).
7. **The export's time comes from Dart.** `export_markdown(conversation_id, exported_at)` takes the phone's local time as `yyyy-mm-dd hh:mm` (Rust checks the shape). **Why:** neither Rust nor QuickJS knows the phone's time zone; Dart's `DateTime.now()` does. The file name's date is its first 10 characters.
8. **Save target: a sibling, not a generalization.** `pickSaveTarget(mime, suggestedName)` is a new pigeon method beside `pickExportTarget`; only `text/markdown` is accepted (its `CreateDocument` launcher is registered in `onCreate`). The backup path is untouched. If the process dies while the picker is up, the Markdown save is dropped (logged); the backup's resume-by-route is not copied. **Cost:** the user picks again after a rare process death.
9. **Export staging** is `<cache>/export/` (`AppConfig::export_staging`, set by the JNI init beside `attachments_staging`), exposed to the `FileProvider` as `<cache-path name="export" path="export/" />`. Agent shares cannot name it: `device:share` paths are VFS paths Rust resolves (`file_paths.xml` comment).
10. **The `prompt-templates` built-in is installed** as an extension with no tools and no sections: `build-plugin.mjs` `checkBuiltins` (L136–180) requires every `src/builtins/<dir>` to export one extension of that name, and the name is then reserved for installed extensions (`ext::is_reserved_name`).
11. **Template diagnostics** (bad names, files over 64 KiB, past 200) are logged by Rust (`pidroid::templates`, at most 32 a call, each cut to 300 characters), not shown: the spec has no copy for them.
12. **The `/` sheet**: title `Prompts and skills`; both sections' rows inside `AgentContentFrame` (skill rows too: they come from skill files; ruling 10).
13. **Overflow menu tooltip** `Conversation options`; while the runtime is not running the menu has one disabled item `Starting…`.
14. **Package `name` and `version`** must be strings in `package.json` (`npm pack` always writes both); otherwise `Not a skill or Pi package: package.json has no name` (or `version`). They are cleaned and cut (214 and 64 characters) for display only.
15. **A skill with one bad file is skipped whole** (C2 "path or symlink rule broken inside its root"): the item is the skill's root; the reason names the file.
16. **The export's user text is what the transcript shows** (`shapeEntry`'s text, which keeps the attachments' path lines), followed by the labels line. The path lines and the `Attachments:` line may repeat a name; nothing is stripped.

---

## Upstream cross-check (2026-12-05)

**Versions:** pi-coding-agent, pi-durable, pi-ai and pi-mcp are **1.8.0**, pinned and latest (`npm view`, 2026-12-05; spec header). pi-coding-agent 1.8.0 is packed at `scratchpad/picoding/package` (citations below). Crates: `cargo search` 2026-12-05 gives `tar` 0.4.46, `zip` 9.9.0, `flate2` 1.1.11, `globset` 0.4.22, the workspace pins.

| Area | Checked | Finding | Used in |
|---|---|---|---|
| Template parsing | pi-coding-agent 1.8.0 `dist/core/prompt-templates.js` L11–63 (`parseCommandArgs`), L77–101 (`substituteArgs`, regex L78), L102–147 (`loadTemplateFromFile`: name L123, description fallback 60 + `...` L124–134, `argument-hint` L135) | Ported verbatim; parity recorded from upstream's own functions. | 1 |
| Template discovery | same file L151–186 (`loadTemplatesFromDir`: direct `.md` children, symlinks followed), L238–255 (explicit paths: a directory, or a file ending `.md`); `docs/prompt-templates.md` L55 ("direct `.md` children only") | `/files/prompts` direct children; the VFS has no symlinks. | 2 |
| Expansion | same file L268–282 (`expandPromptTemplate`: `/name args`; args dropped without placeholders); `docs/prompt-templates.md` L27–49 (substitutions and quoting) | PiDroid's one difference: spec Decision 3 (append). | 1 |
| Skill before template | `dist/core/agent-session.js` L1782–1784; L1850–1874 (`_expandSkillCommand`) | Skill block first, the expansion as its arguments. | 2 |
| Frontmatter | `dist/utils/frontmatter.js` L18; PiDroid's port `runtime-js/src/builtins/skills/format.ts` L61 | Reused. | 1 |
| Watch | pi-durable 1.8.0 `dist/env/index.d.ts` L61–96, L222 (`ExecutionEnv.watch`), as `builtins/skills/index.ts` L307–335 uses it | Same cache rule as skills. | 2 |
| Raw entries | pi-durable 1.8.0 `dist/harness/types.d.ts` L897 (`Conversation.entries(query, limit, cursor, context)`); README L784 (compaction never changes raw history); `dist/entries.js` L11–30 (`pi.user`, `pi.assistant`, `pi.tool-result`, `pi.compaction`) | Export pages ascending, 100 a page. | 4 |
| Export contents | pi-coding-agent 1.8.0 `dist/core/export-html/template.js` L1363–1366, L1946–1947 (thinking shown, tool output collapsed); `docs/sessions.md` L74, `docs/slash-commands.md` L37–42 (HTML/JSONL only; share warning) | No upstream Markdown export; PiDroid follows the HTML export's choices with `<details>`. | 4 |
| Package resources | pi-coding-agent 1.8.0 `dist/core/package-manager.js` L86–92 (`RESOURCE_TYPES`, `FILE_PATTERNS.prompts` `/\.md$/`), L178–218 (`collectFiles`: recursive, skips `.` names and `node_modules`), L479–487 (`collectResourceFiles`), L490–492 (`hasManifestResourceFields`), L2016–2061 (`collectPackageResources`), L2137–2146, L2243–2261 (manifest entries; a file entry is taken as is) | Prompt resolver = `collectFiles` + manifest entries; a file entry not ending `.md` matches no prompt (the loader takes only `.md`, `prompt-templates.js` L248). | 6 |
| Skill resources | PiDroid's port `core/pidroid-core/src/ext/skills.rs` L72 (`extension_skills`), L120–200 (`Tree`), L210–250 (`explicit`) | Generalized to a path list; lenient mode for packages (C2). | 6 |
| Tar | `tar` 0.4.46 `src/entry.rs` L87 (`path_bytes`, PAX/GNU long names applied), L150 (`size`); `src/header.rs` L721 (`entry_type`); `src/entry_type.rs` L128–153 (`is_file`, `is_hard_link`, `is_symlink`, `is_dir`) | Entry type and raw name per entry; content counted as read through `flate2::read::GzDecoder`. | 6 |
| Zip | `zip` 9.9.0 `src/path.rs` L235–274 (`enclosed_name` normalizes), as `skills.rs` `read_archive` (L762) already relies on | The same name rule inside roots. | 6 |
| Android | AndroidX `FileProvider` `<cache-path>`; `ActivityResultContracts.CreateDocument(mimeType)` (one launcher per MIME type, registered before STARTED, as `MainActivity.kt` L35–41 does); `ShareCompat.IntentBuilder` as `DeviceProvider.kt` L105–126 | Share and save reuse the existing patterns. | 5 |

**What upstream has no equivalent for, so PiDroid builds it:** the Markdown formatter (upstream exports HTML/JSONL); archive reading of a package file (upstream installs from npm or git into a directory); the review screen and per-item skip rules (upstream trusts packages it installs); the composer sheet (upstream types `/name`).

**Where PiDroid differs from pi-coding-agent 1.8.0:**

| pi-coding-agent 1.8.0 | PiDroid | Why |
|---|---|---|
| `/name args` typed in the editor | Picked from the `/` sheet; typed text with the chip is the arguments | Spec Approach 1(f). |
| Arguments dropped when the template has no placeholder | Appended after a blank line | Spec Decision 3. |
| Global and project prompt dirs, settings paths, `/reload` | `/files/prompts` only; the list follows the files by watch | No projects on the phone. |
| Any name, any file size | Name `[A-Za-z0-9._-]{1,64}`; 64 KiB per file; 200 templates | VFS segment rule; caps bound every listing. |
| Packages installed from npm/git; all resource types | A `.tgz`/`.zip` file; skills and prompts only; extensions and themes ignored, said so | Spec Approach 3, Non-goals. |
| Manifest entry outside the package or matching nothing: skipped silently | Shown as a skipped item | C2. |
| A package resource with a taken name: the later one loses with a diagnostic | Never written; shown as skipped | C0. |

## Security and prompt-injection exposure

- **Templates are user-triggered text** (spec Decision 2). A template does nothing until the user picks it; what it sends is shown in full as the user's message. The agent writing `/files/prompts/x.md` still asks on the `fs` write card (spec L350).
- **Runtime text on trusted screens** (template names, descriptions, hints; package names, versions, skill and prompt text; skip reasons quoting archive paths) is cleaned by Rust (`card_unsafe` characters replaced, cut) and shown only inside `AgentContentFrame`. Rust-authored text (the Copy table) sits on the screens themselves.
- **Package archives are hostile input.** All parsing is Rust, with whole-archive caps checked while reading (a gzip bomb stops at 64 MiB of output). Files outside the resolved roots are never extracted or read (C1). Package code is never read, extracted, transpiled or run.
- **No overwrite.** An import never changes or deletes an existing skill or prompt (C0; Decision 2's no-replace writes).
- **Export** writes only what the conversation holds; secrets never enter the runtime (spec L393–401), so none can be exported. The runtime cannot start an export, a share or a save; the staging directory is outside the VFS and cleared before each export.

## Global Constraints

### Carried (still binding)

- **The Global Constraints of plans 1a–2e apply unchanged:** exact pins; build Rust from `core/`; no real API keys in tests (`test-key` against loopback mocks); the runcloud CLI on API 36 for the emulator, never the MCP upload tools (`CLAUDE.md`); frb API without data enums or `u64`; commits by explicit path, never `git add -A`.
- **Trusted UI (2e ruling 10):** any template, package or agent text rendered on a trusted screen goes inside `AgentContentFrame`; Rust-authored text only on cards, notices and the screens' own labels.
- **Journeys follow UI changes (2e lesson):** a task that changes a control a journey finds (a tooltip, a button text, an app bar) or adds a Settings row greps `ui/integration_test/app_test.dart` for it and updates the journey in the same task. This phase adds no Settings row; Task 3 renames the composer's `Skills` button (J28), Task 5 adds app-bar actions, Task 8 changes the Skills page header (J29, J31).
- **Testing cadence (CLAUDE.md, owner 2026-12-04):** each task runs only the tests named in its steps. The full `scripts/test.sh` runs at the milestone (Task 3, step 7) and in Task 10, with the emulator `ui` and `all` suites. Before any `scripts/test.sh` or emulator run: `export PATH=$HOME/.cache/pidroid-flutter/3.50.1/flutter/bin:$PATH ANDROID_HOME=/opt/android-sdk ANDROID_NDK_HOME=/opt/android-sdk/ndk/30.0.16248370`.
- **Rust is the only security boundary** (spec §7.3, §4 L128). The template list and the export text are untrusted display data that Rust caps.
- **Core-only** (spec L362): import is a trusted-UI action with no host function.
- **No migration code** (CLAUDE.md): no stored format changes. `config/skills.json` stays version 1; templates are ordinary files under `/files`, which export and restore already cover (spec L458).
- **Upstream first:** port with a comment naming each upstream file and lines; list every divergence in the table above.

### Caps and values

| What | Value |
|---|---|
| Template dir / name | `/files/prompts`, direct `.md` children; name = file name without `.md`, 1–64 of `[A-Za-z0-9._-]`, not `.` or `..`, case-sensitive |
| Template file (`MAX_TEMPLATE_BYTES`) / count (`MAX_TEMPLATES`) | 64 KiB / 200 (first 200 by name) |
| Description fallback | first non-empty body line, 60 characters + `...` (upstream) |
| Rust caps on the list | description 1024 characters, argument hint 200, card-unsafe characters replaced |
| Expanded prompt (`MAX_EXPANDED_BYTES`) | 262144 bytes (UTF-8) |
| Export output (`MAX_EXPORT_BYTES`) | 8 MiB (JS stops; Rust re-checks) |
| Export page / tool output | 100 entries / 16 KiB per output, then `[… <n> bytes not exported]` |
| Export file name | title with each of `/\:*?"<>|` and control characters → `-`, whitespace runs → one space, trimmed of spaces and dots, cut to 60 characters; empty → `Conversation`; then ` <yyyy-mm-dd>.md` |
| Export staging | `<cache>/export/`, cleared before each export |
| Package archive (`MAX_IMPORT_PACKAGE_BYTES`) | 16 MiB compressed (single skills keep 8 MiB, `MAX_IMPORT_ARCHIVE_BYTES`) |
| Package entries / content / `package.json` | 4096 / 64 MiB counted as read / 1 MiB |
| `pi.prompts` entries (`MAX_PROMPT_ENTRIES`) | 64 (as `pi.skills`, `MAX_SKILL_ENTRIES`) |
| Per item | skills: `SKILL_RULES` (256 files, 1 MiB each, 4 MiB, depth 8), `SKILL.md` ≤ 256 KiB (`MAX_REVIEW_TEXT_BYTES`); prompts ≤ 64 KiB |
| Per package (C3) | 32 skills, 32 prompts, 2 MiB of review text, user templates ≤ 200 after import |
| Extracted items per package (C5, `MAX_PACKAGE_EXTRACTED_BYTES`) | 16 MiB; past it the package is refused |
| Staged reviews | 8 of either kind (`MAX_STAGED_REVIEWS`) |
| Display name / version | 214 / 64 characters, cleaned |

### Copy (exact)

| Where | Text |
|---|---|
| Composer button tooltip / sheet title | `Prompts and skills` |
| Sheet sections | `Prompts`, `Skills` |
| Empty Prompts / runtime starting | `No prompts yet. Ask the agent to make one, or add a .md file to /files/prompts.` / `Starting…` |
| Empty Skills (unchanged) | `No skills are on. Review them in Settings → Skills.` |
| Composer chip / delete tooltip | `Prompt: <name>` / `Remove prompt` (the skill chip stays `Skill: <name>` / `Remove skill`) |
| Transcript label | `Prompt: <name>` |
| Template errors (runtime) | `NotFound: no prompt named <name>`; `LimitExceeded: the prompt expands to <n> bytes; at most 262144` |
| Conversation menu | tooltip `Conversation options`; `Share as Markdown`, `Save as Markdown…`; not running: `Starting…` (disabled) |
| Export snackbars | `Saved <name>`; an error with code `invalid`, `not_running`, `limit` or `model_unavailable` shows its (Rust-worded) message, any other shows `Couldn't send that; try again.` (final-review fix wave) |
| Export error (runtime and Rust) | `LimitExceeded: the conversation is over 8 MiB as Markdown` |
| Export file | spec "Markdown export → Format", verbatim: `# <title>`, `Exported from PiDroid on <yyyy-mm-dd hh:mm>. Model: <model id>.`, `## You`, `## PiDroid`, `<details><summary>Thinking</summary>`, `**Tool \`<name>\`** \`<summary>\``, `<details><summary>Result</summary>` (an error result: `<summary>Error</summary>`), `*Generated UI (not exported)*`, `<details><summary>Summary of earlier turns</summary>` for a compaction, `*Stopped*`, `*Error: <text>*`, `*Thinking redacted*`, labels line `*Prompt: <name>* · *Skill: <name>* · Attachments: \`a.jpg\`` |
| Import subtitle (Skills page) | `A skill (.zip, .skill) or a Pi package (.tgz, .zip)` |
| Package review app bar / header / sections | `Import package` / `Import from` followed by `<package name> <version>` inside `AgentContentFrame` / `Skills`, `Prompts`, `Skipped` |
| Package review buttons | `Import`, `Not now`; after Import: `Done` |
| Ignored parts | `This package also has extensions or themes. PiDroid imports only its skills and prompts.` |
| Name clash (C0) | `You already have a skill named <name>` / `You already have a prompt named <name>` / `Name taken by a built-in skill` |
| Other skip reasons | `Not UTF-8: <path>`; `Over 256 KiB: SKILL.md`; `Over 64 KiB: <path>`; `No description`; `<path>: symbolic link`; `<path>: hard link`; `<path>: not a regular file`; `<path>: encrypted`; `<path> holds more than the <n> bytes it declares` (and `fewer`); 2d's path-rule texts (`check_path_within`); `validate_name`'s texts joined with `; `; `pi.skills: <entry> is outside the package`; `pi.skills: <entry> matches no skill`; `pi.prompts: <entry> is outside the package`; `pi.prompts: <entry> matches no prompt`; `Another prompt in this package is named <name>`; `Another skill in this package is named <name>` |
| Over the package limits | `Not shown: the package has more than fits one review`; `You have 200 prompts; delete some to import more` |
| Result | `Imported` / `Failed: <reason>`, per item |
| Refusals | `Not a skill or Pi package: <reason>`; `This package has no skills or prompts PiDroid can import.`; `The package is over 16 MiB compressed`; `The package is over 4096 entries`; `The package is over 64 MiB uncompressed`; `The package's package.json is over 1 MiB`; `The package is over 16 MiB of skills and prompts` (C5) |

## Review Focus

1. **An import never changes or destroys anything the user has** (C0), including a skill or prompt that appears between the review and **Import**, and an earlier import whose folder the user deleted but whose record remains. *Task 7: `existing_items_never_changed`, `name_appearing_after_review_fails_that_item`, `recorded_name_counts_as_taken`.*
2. **A hostile archive costs bounded work and reads nothing outside the roots:** a gzip bomb, 5000 entries, traversal and links inside a root, and files outside the roots with `../` names, symlinks, devices, non-UTF-8 names or huge sizes. *Task 6: `refuses_gzip_bomb_over_64_mib`, `refuses_over_4096_entries`, `outside_roots_never_read`, `per_item_skips`.*
3. **Untrusted text stays framed and cleaned on trusted screens:** template names/descriptions/hints with U+202E or newlines, a package named `@scope/../../x`, skill text with control characters. *Task 2: `template_list_capped_and_cleaned`; Task 3: `prompt_rows_inside_agent_frame`; Task 7: `review_text_cleaned`; Task 8: `untrusted_text_framed`.*
4. **Typed text is never silently lost:** a template without placeholders gets the text appended; a template deleted between pick and send refuses the turn and the composer keeps the chip and the text; template plus skill keeps both. *Task 1: `expand_appends_text_without_placeholder`; Task 2: `missing_template_refuses_turn`, `template_and_skill_together`; Task 3: `send_failure_restores_prompt_chip_and_text`.*
5. **Export of an odd conversation is correct or refused, never broken:** output containing `~~~` or backticks, more than 100 entries, over 8 MiB, a title with `/` or only dots, a second export while the first file is staged. *Task 4: `fence_longer_than_content_tildes`, `pages_past_100_entries`, `over_8_mib_refused`; Task 5: `file_name_cleaned`, `staging_cleared_each_export`.*

---

## File structure

| Path | Change | Task |
|---|---|---|
| `runtime-js/src/builtins/prompt-templates/{format.ts,index.ts,package.json}` (new), `discover.ts` (new) | port, discovery, list, read | 1, 2 |
| `runtime-js/scripts/templates-parity.mjs` (new), `runtime-js/test/fixtures/prompt-templates/{files/*.md,pi-1.8.0.json}` (new), `runtime-js/test/prompt-templates.test.mjs` (new) | parity with upstream | 1, 2 |
| `runtime-js/src/{harness-adapter.ts,entry.ts,ui-feed.ts}`, `runtime-js/test/ui-feed.test.mjs` | install, `submit` template, `promptTemplates`, `template` on user entries; `shapeEntry` caps | 2, 4 |
| `core/pidroid-core/src/templates.rs` (new), `src/{lib.rs,agent.rs}`, `src/ui/{app.rs,conversation.rs}`, `src/ui/api/{mod.rs,types.rs}`, `frb_generated.rs`, `ui/lib/src/rust/**` | list caps, submit, UI API | 2, 5, 7 |
| `core/pidroid-core/tests/templates.rs` (new) | | 2 |
| `ui/lib/{composer.dart,shell.dart}`, `ui/lib/conversation/conversation_page.dart`, `ui/lib/gateway/{gateway.dart,rust_gateway.dart}`, `ui/test/{fake_gateway.dart,composer_test.dart,conversation_test.dart}` | `/` sheet, chips, label | 3 |
| `runtime-js/src/export-md.ts` (new), `runtime-js/test/export-md.test.mjs` (new), `runtime-js/test/fixtures/export-md/*` (new) | formatter | 4 |
| `core/pidroid-core/src/{app.rs,jni/mod.rs}`, `core/pidroid-core/tests/export_markdown.rs` (new) | staging, `export_markdown` | 5 |
| `ui/pigeons/host.dart`, `ui/lib/src/host_api.g.dart`, `ui/android/app/src/main/java/app/pidroid/{HostApi.g.kt,HostChannel.kt,MainActivity.kt,ExportFiles.kt (new)}`, `res/xml/file_paths.xml`, `src/test/java/app/pidroid/ExportFilesTest.kt` (new), `ui/lib/host.dart`, `ui/test/{fake_host.dart,shell_test.dart}` | save and share | 5 |
| `core/pidroid-core/src/pi_package.rs` (new), `src/ext/{manifest.rs,skills.rs}`, `core/pidroid-core/tests/pi_package.rs` (new) | reading and resolution | 6 |
| `core/pidroid-core/src/{skills.rs,ext/snapshot.rs}`, `core/pidroid-core/tests/package_import.rs` (new) | staging, C0/C3/C5, writes | 7 |
| `ui/lib/settings/{package_review_page.dart (new),skills_page.dart}`, `ui/test/{package_review_page_test.dart (new),skills_page_test.dart}` | review screen | 8 |
| `ui/integration_test/app_test.dart`, `docs/testing/user-journeys.md` | J28 update, J34–J36, records | 3, 5, 8, 10 |
| `runtime-js/agent-docs/docs/prompt-templates.md` (new), `agent-docs/README.md`, `runtime-js/test/agent-docs.test.mjs` | agent docs | 9 |
| `docs/superpowers/specs/2026-11-24-pidroid-v2-architecture-design.md` | §7.4, §7.6, §7.7, §11, Appendix B | 9 |

---

### Task 1: Template format and expansion: port of pi-coding-agent 1.8.0 with recorded parity

**Files:**
- Create: `runtime-js/src/builtins/prompt-templates/format.ts`, `index.ts`, `package.json` (`{"name":"prompt-templates","version":"1.0.0","private":true}`); `runtime-js/scripts/templates-parity.mjs`; `runtime-js/test/fixtures/prompt-templates/files/*.md`, `runtime-js/test/fixtures/prompt-templates/pi-1.8.0.json`; `runtime-js/test/prompt-templates.test.mjs`.

**Interfaces:**
- **Consumes:** `parseFrontmatter` (`builtins/skills/format.ts` L61).
- **Produces** (`format.ts`, header comment citing the upstream lines in the cross-check table):
  - `export function parseCommandArgs(argsString: string): string[]` (L11–63, verbatim logic);
  - `export function substituteArgs(content: string, args: readonly string[]): string` (L77–101, the same regex);
  - `export const PLACEHOLDER: RegExp`: upstream's L78 regex without the `g` flag;
  - `export function expandTemplate(content: string, text: string): string`: `substituteArgs(content, parseCommandArgs(text))`; when `!PLACEHOLDER.test(content)` and `text.trim() !== ""`, the result is `${content}\n\n${text.trim()}` (spec Decision 3);
  - `export type PromptTemplate = { name: string; description: string; argumentHint?: string; content: string; filePath: string }`;
  - `export type TemplateDiagnostic = { message: string; path: string }`;
  - `export function templateFromText(filePath: string, raw: string): { template: PromptTemplate | null; diagnostics: TemplateDiagnostic[] }` (L102–147 over text already read; a frontmatter parse error is a diagnostic and no template);
  - `export const MAX_TEMPLATE_NAME = 64; export function isTemplateName(name: string): boolean` (`/^[A-Za-z0-9._-]{1,64}$/`, not `.` or `..`).
  - `index.ts`: `export const PromptTemplates = defineExtension({ name: "prompt-templates" })` (Decision 10; Task 2 fills the module).
  - `templates-parity.mjs`: run as `node scripts/templates-parity.mjs <path to pi-coding-agent 1.8.0>` (header as `skills-parity.mjs` L1–15; checks name and version). It writes `pi-1.8.0.json` with `parse` (input → upstream `parseCommandArgs`), `substitute` ([content, args] → upstream `substituteArgs`) and `load` (each fixture file → upstream `loadPromptTemplates({ cwd, agentDir, promptPaths: [fixtures/files], includeDefaults: false })`'s `{name, description, argumentHint, content}`, paths made relative).

- [ ] **Step 1: Write the fixtures and the failing tests.**
  - Fixture files: `with-frontmatter.md` (`description`, `argument-hint: <file> [focus]`), `no-description.md` (first body line of 70 characters), `blank-first-lines.md`, `empty.md`, `bad-frontmatter.md` (unclosed `---` block).
  - Parse inputs (the documented cases, `docs/prompt-templates.md` L38–49): `a b`, `  a   b  `, `"a b" c`, `'x y' z`, `doesn't work`, `"unclosed arg`, `"the \"fast\" path"`, `'it\'s'`, `a "" b`, `""`, `back\slash`, `x"y"`.
  - Substitute cases: `$1 and $2`, `$@`, `$ARGUMENTS`, `${1:-def}` with `[]` and `[""]`, `${@:-all}`, `${ARGUMENTS:-x}`, `${@:2}`, `${@:2:1}`, `${@:0}`, `$10` with 10 args, `$3` with 1 arg, non-recursion (`$1` with args `["$2", "b"]`).
  - Run the parity script once against the packed upstream and commit its output.
  - `prompt-templates.test.mjs`:
    - `parse_args_matches_upstream`, `substitute_matches_upstream`, `load_matches_upstream`: every recorded case equals PiDroid's result;
    - `expand_appends_text_without_placeholder`: `expandTemplate("Review the code.", " focus on tests ")` is `"Review the code.\n\nfocus on tests"`; `expandTemplate("Review the code.", "   ")` is `"Review the code."`; `expandTemplate("Review $1", "a b")` is `"Review a"`;
    - `not_recursive`: `expandTemplate("$1", "'$2' x")` is `"$2"`;
    - `template_names`: `isTemplateName` accepts `a`, `A.b-c_1`, 64 characters; refuses `""`, `.`, `..`, `a b`, `a/b`, `é`, 65 characters.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd runtime-js && node --test test/prompt-templates.test.mjs`. Expected: FAIL (module not found).
- [ ] **Step 3: Implement** `format.ts` and `index.ts` as above.
- [ ] **Step 4: Run the tests.** The same command, then `cd runtime-js && npm run build && node --test test/bundle.test.mjs`. Expected: PASS (the build's built-in check accepts `prompt-templates`).
- [ ] **Step 5: Commit.** Run `git add runtime-js/src/builtins/prompt-templates runtime-js/scripts/templates-parity.mjs runtime-js/test/fixtures/prompt-templates runtime-js/test/prompt-templates.test.mjs && git commit -m "feat(templates): prompt template format and expansion, ported from pi-coding-agent 1.8.0"` (add `runtime-js/dist/builtins.json` if it is tracked and changed).

---

### Task 2: Template list and submit with a template (JS and Rust)

**Files:**
- Create: `runtime-js/src/builtins/prompt-templates/discover.ts`; `core/pidroid-core/src/templates.rs`; `core/pidroid-core/tests/templates.rs`.
- Modify: `runtime-js/src/builtins/prompt-templates/index.ts`, `runtime-js/src/{harness-adapter.ts,entry.ts,ui-feed.ts}`, `runtime-js/test/{prompt-templates.test.mjs,ui-feed.test.mjs}`; `core/pidroid-core/src/{lib.rs,agent.rs}`, `src/ui/{app.rs,conversation.rs}`, `src/ui/api/{mod.rs,types.rs}`, `src/frb_generated.rs`, `ui/lib/src/rust/**` (regenerated), and every caller of `Agent::submit_skill` / `App::submit_composer` (tests included).

**Interfaces:**
- **Consumes:** Task 1's `templateFromText`, `expandTemplate`, `isTemplateName`; `invocationContent` (`builtins/skills/invoke.ts` L38); `skills::clean` (`skills.rs` L511).
- **Produces:**
  - `discover.ts`: `export async function discoverTemplates(env: ExecutionEnv, root: string, context: Context): Promise<{ templates: PromptTemplate[]; diagnostics: TemplateDiagnostic[] }>`: direct children of kind `file` ending `.md`, in name order; a bad name, a file over `MAX_TEMPLATE_BYTES` (by `FileInfo.size` before reading) or an unreadable file is skipped with a diagnostic; past `MAX_TEMPLATES` the rest are not read (one diagnostic). A missing root gives nothing.
  - `index.ts`: `PROMPTS_DIR = "/files/prompts"`, `MAX_TEMPLATES = 200`, `MAX_TEMPLATE_BYTES = 64 * 1024`, `MAX_EXPANDED_BYTES = 262144`;
    - `export async function promptTemplates(): Promise<{ templates: { name: string; description: string; argumentHint?: string }[]; diagnostics: TemplateDiagnostic[] }>`: cached, the cache dropped by `ExecutionEnv.watch` on `PROMPTS_DIR` exactly as `builtins/skills/index.ts` L307–335 does (watch first, then scan; no cache without a watch);
    - `export async function templateContent(name: string, context: Context): Promise<PromptTemplate>`: a fresh read of `PROMPTS_DIR/<name>.md` (never the cache), `NotFound: no prompt named <name>` when the name is bad, the file is missing or over `MAX_TEMPLATE_BYTES`;
    - `export function primeTemplates(): void`, `export async function stopTemplates(): Promise<void>`, `export async function debugTemplatesDeps(partial?: { env?: () => ExecutionEnv }): Promise<void>` (tests, as `debugSkillsDeps`).
  - `harness-adapter.ts`:
    - installs `PromptTemplates` with `installBuiltin` after `skills`; calls `primeTemplates()` beside `primeSkills()` and `stopTemplates()` beside `stopSkills()`;
    - `submit(text, requestId, conversationId?, attachments?, skill?, template?: string | null)`: with a template, `typed = expandTemplate((await templateContent(template)).content, text)`; over `MAX_EXPANDED_BYTES` UTF-8 bytes → `LimitExceeded: the prompt expands to <n> bytes; at most 262144`; then, with a skill, `invocationContent(skill, typed, …)`. The entry is `USER_INPUT_KIND` with `data.template: { name }` beside `skill` and `attachments`. The list title (`touch`) is the typed text when not blank, else `Prompt: <name>`, else `Skill: <name>`.
  - `entry.ts`: `export { promptTemplates } from "./builtins/prompt-templates/index.ts"`.
  - `ui-feed.ts`: the user `FeedEntry` gains `template?: string` (from `data.template.name`, cut as an id), with and without a skill.
  - **Rust `crate::templates`:** `pub const PROMPTS_DIR: &str = "/files/prompts"; pub const MAX_TEMPLATES: usize = 200; pub const MAX_TEMPLATE_BYTES: usize = 64 * 1024; pub const MAX_TEMPLATE_DESCRIPTION_CHARS: usize = 1024; pub const MAX_ARGUMENT_HINT_CHARS: usize = 200;`
    - `pub fn is_template_name(name: &str) -> bool` (`ext::snapshot::is_segment` and at most 64 characters);
    - `pub fn cap_templates(v: &serde_json::Value) -> Result<Vec<UiTemplate>, String>`: drops entries whose name fails `is_template_name` or repeats; `skills::clean` on description and hint with the caps above; sorted by name; at most `MAX_TEMPLATES`; logs the diagnostics (Decision 11).
  - `Agent::prompt_templates(&self) -> Result<Vec<UiTemplate>, AgentError>` (calls `promptTemplates`).
  - `Agent::submit_skill` becomes `Agent::submit_input(&self, text: &str, request_id: &str, conversation: Option<&str>, attachments: &[String], skill: Option<&str>, template: Option<&str>)`; a template name failing `is_template_name` is refused before the call with `NotFound: no prompt named <name>` (error code `invalid`); the runtime's `NotFound: no prompt …` maps to `invalid` and its `LimitExceeded: the prompt …` to `limit` (`ui/api/mod.rs` L130–150).
  - `App::submit_composer(text, attachments, skill, template: Option<String>)`; `App::prompt_templates()` (`AppError::NotRunning` while the runtime is not running, Decision 4).
  - **frb:** `pub struct UiTemplate { pub name: String, pub description: String, pub argument_hint: Option<String> }`; `pub async fn prompt_templates() -> Result<Vec<UiTemplate>, UiError>`; `submit(text, attachments, skill, template: Option<String>)`; `UiItem.template: Option<String>` (cleaned like `skill`, `ui/conversation.rs` L580–590).

- [ ] **Step 1: Write the failing tests.**
  - `prompt-templates.test.mjs` (a fake `ExecutionEnv`, as `skills.test.mjs` uses):
    - `discover_direct_children_only`: `a.md`, `sub/b.md`, `c.txt`, a directory `d.md` → `["a"]`;
    - `discover_skips_bad_names_and_large_files`: `a b.md`, `..md`, a 65 KiB `big.md` → skipped, one diagnostic each;
    - `discover_caps_at_200`: 205 files → the first 200 by name and one diagnostic;
    - `list_follows_watch`: a reported change drops the cache (the next call scans again); without a watch every call scans.
  - `ui-feed.test.mjs`: `user_entry_carries_template`: `data.template.name` shows as `template`, with and without `data.skill`.
  - `core/pidroid-core/tests/templates.rs` (the real runtime over a temporary VFS, the skills tests' helpers):
    - `template_list_capped_and_cleaned`: `/files/prompts/a.md` with a description holding U+202E and 2000 characters, `b.md` with a 300-character `argument-hint` → `prompt_templates()` gives `a` (description 1024 characters, U+202E replaced) then `b` (hint 200 characters); and `cap_templates` on hand-made JSON drops `a b`, `..` and a repeated name, and keeps 200 of 201;
    - `submit_with_template_expands_and_labels`: `t.md` = `Do $1 then $2`; submit `"x y" z` with template `t` → the request's user message is `Do x y then z`, the transcript item has `text == "Do x y then z"` and `template == Some("t")`;
    - `template_and_skill_together`: a seeded skill `notes` and `t` → the message is the skill block followed by the expansion; the item has `skill == "notes"`, `template == "t"` and the expansion as text;
    - `missing_template_refuses_turn`: template `gone` → `invalid` with `NotFound: no prompt named gone`, nothing admitted; template `a/b` → the same refusal from Rust, no runtime call;
    - `oversize_expansion_refused`: `$@ $@ $@ $@ $@` with 60 KiB of typed text → `limit`, `LimitExceeded: the prompt expands to … bytes; at most 262144`;
    - `templates_not_running`: before start, `prompt_templates()` is `AppError::NotRunning`.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd runtime-js && node --test test/prompt-templates.test.mjs test/ui-feed.test.mjs` and `cd core && cargo nextest run -p pidroid-core --test templates`. Expected: FAIL.
- [ ] **Step 3: Implement** the signatures above, then regenerate frb (`cd ui && flutter_rust_bridge_codegen generate`) and update the Dart callers of `submit` to pass `template: null` (Task 3 wires it).
- [ ] **Step 4: Run the tests.** The same commands, plus `cd core && cargo nextest run -p pidroid-core --test skills --test ui_conversation` and `cd runtime-js && node --test test/skills-invoke.test.mjs`. Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add runtime-js/src/builtins/prompt-templates runtime-js/src/harness-adapter.ts runtime-js/src/entry.ts runtime-js/src/ui-feed.ts runtime-js/test/prompt-templates.test.mjs runtime-js/test/ui-feed.test.mjs core/pidroid-core/src/templates.rs core/pidroid-core/src/lib.rs core/pidroid-core/src/agent.rs core/pidroid-core/src/ui/app.rs core/pidroid-core/src/ui/conversation.rs core/pidroid-core/src/ui/api core/pidroid-core/src/frb_generated.rs core/pidroid-core/tests/templates.rs ui/lib/src/rust` plus each `submit` caller this task changed, by path, then `git commit -m "feat(templates): list /files/prompts and submit a turn from a template"`.

---

### Task 3: The composer's `/` sheet, prompt chip and transcript label, with journey J34 and the milestone run

**Files:**
- Modify: `ui/lib/composer.dart`, `ui/lib/shell.dart`, `ui/lib/conversation/conversation_page.dart`, `ui/lib/gateway/{gateway.dart,rust_gateway.dart}`, `ui/test/{fake_gateway.dart,composer_test.dart,conversation_test.dart}`, `ui/integration_test/app_test.dart` (J28, J34), `docs/testing/user-journeys.md`.

**Interfaces:**
- **Consumes:** Task 2's `promptTemplates()` (Dart `promptTemplates()`), `submit(…, template)`, `UiItem.template`; `AgentContentFrame`.
- **Produces:**
  - `Gateway.promptTemplates(): Future<List<UiTemplate>>`; `Gateway.submit(text, attachments, {String? skill, String? template})`.
  - `ComposerState.template: ValueNotifier<String?>` and `ComposerState.templateHint: ValueNotifier<String?>`; `Composer({…, required Future<List<UiTemplate>> Function() templates})`; `onSend(String text, List<StagedFile> files, String? skill, String? template)`.
  - The `/` button (tooltip `Prompts and skills`) and `/` typed first in an empty field open one sheet: title `Prompts and skills`, section `Prompts` (rows: name, description, argument hint; inside one `AgentContentFrame`; the empty text, or `Starting…` when `promptTemplates()` throws `not running`), then section `Skills` (the skills that are on, inside one `AgentContentFrame`; the existing empty text). The sheet pops `(kind, name)`.
  - Picking a prompt sets the `Prompt: <name>` chip (delete tooltip `Remove prompt`) and makes the field's `hintText` the argument hint; both chips may be set. A failed send restores both chips, the hint and the text (as the skill chip is restored today, `composer.dart` L160–170).
  - `_UserBubble` gains `template`: a `Prompt: <name>` label above the text (key `ValueKey('template')`), beside the existing `Skill:` chip, inside the bubble's `AgentContentFrame`.

- [ ] **Step 1: Write the failing tests.**
  - `composer_test.dart` (replace the `Skills` tooltip and `Use a skill` finders in the existing tests with `Prompts and skills` and the `Skills` section):
    - `slash_sheet_lists_prompts_then_skills`: both section headers, in that order, with a prompt row's name, description and hint;
    - `empty_prompts_text` and `prompts_starting_when_not_running` (the fake gateway throws `not running`);
    - `prompt_chip_and_hint`: picking `review` shows `Prompt: review` and the hint `<file> [focus]`; `Remove prompt` clears both;
    - `both_chips_sent`: a prompt and a skill picked, Send → `onSend(text, [], "notes", "review")`;
    - `send_failure_restores_prompt_chip_and_text`;
    - `prompt_rows_inside_agent_frame`: every row text is a descendant of an `AgentContentFrame`.
  - `conversation_test.dart`: `prompt_label_above_user_text`.
  - **J34 "Make a prompt and use it"** (`ui:prompt_template_use`) in `app_test.dart`, and its row in `user-journeys.md` (coverage "not (new in plan 2f; desktop `templates.rs`, widget tests in `composer_test.dart`)"):
    - New conversation: `pidroid-call:write {"path":"/files/prompts/j34.md","content":"---\ndescription: Journey 34 prompt\nargument-hint: <marker>\n---\n$1 (J34-EXPANDED)\n"}`; the write card, Allow Once; `Tool result:`.
    - Tap `Prompts and skills`; the `Prompts` section lists `j34` with `Journey 34 prompt`; tap it; the chip `Prompt: j34` shows; type `"pidroid-probe-user:J34-EXPANDED"`; Send.
    - **Expected:** the answer `Probe found`; the user bubble shows `Prompt: j34` and `pidroid-probe-user:J34-EXPANDED (J34-EXPANDED)`.
  - **J28:** tap `Prompts and skills` and wait for the `Skills` section instead of `Use a skill`.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd ui && flutter test test/composer_test.dart test/conversation_test.dart`. Expected: FAIL.
- [ ] **Step 3: Implement** the sheet, chips, hint and label; pass `_gateway.promptTemplates` from `shell.dart`.
- [ ] **Step 4: Run the tests.** The same command, plus `cd ui && flutter analyze` and `grep -n "byTooltip('Skills')\|Use a skill" ui/integration_test/app_test.dart` (Expected: no match). Expected: PASS.
- [ ] **Step 5: Run the journeys.** With the PATH/ANDROID_HOME/ANDROID_NDK_HOME export, run `scripts/emulator-selftest.sh ui` (run.cloud API 36, runcloud CLI per `CLAUDE.md`). Expected: `failed=0`, J28 and J34 among the passes.
- [ ] **Step 6: Commit.** Run `git add ui/lib/composer.dart ui/lib/shell.dart ui/lib/conversation/conversation_page.dart ui/lib/gateway ui/test/fake_gateway.dart ui/test/composer_test.dart ui/test/conversation_test.dart ui/integration_test/app_test.dart docs/testing/user-journeys.md && git commit -m "feat(ui): prompts in the composer's / sheet; journey J34"`.
- [ ] **Step 7: Milestone.** With the export above, run `scripts/test.sh`. Expected: every step passes (and its Flutter and Android steps ran, not skipped). A failure here is fixed in this task before Task 4.

---

### Task 4: The Markdown formatter (JS)

**Files:**
- Create: `runtime-js/src/export-md.ts`, `runtime-js/test/export-md.test.mjs`, `runtime-js/test/fixtures/export-md/{every-kind.json,every-kind.md}`.
- Modify: `runtime-js/src/ui-feed.ts`, `runtime-js/src/harness-adapter.ts`, `runtime-js/src/entry.ts`.

**Interfaces:**
- **Consumes:** `shapeEntry` (`ui-feed.ts` L351); `pi.compaction` (`CompactionEntry`, pi-durable `dist/entries.js` L30); the conversation's list row (title) and configured model (`FeedAgent.modelId`, `shapeAgent`).
- **Produces:**
  - `ui-feed.ts`: `export type ShapeCaps = { text: number; json: number }`; `export const FEED_CAPS: ShapeCaps = { text: MAX_UI_TEXT, json: MAX_UI_JSON }`; `export function shapeEntry(e: EntryRecord, caps: ShapeCaps = FEED_CAPS): FeedEntry | undefined` (the `Cut` class takes the caps; feed output unchanged).
  - `export-md.ts` (header citing the export-html lines of the cross-check table):
    - `export const MAX_EXPORT_BYTES = 8 * 1024 * 1024; export const MAX_TOOL_OUTPUT_BYTES = 16 * 1024; export const EXPORT_PAGE = 100; export const EXPORT_CAPS: ShapeCaps = { text: MAX_EXPORT_BYTES, json: 64 * 1024 };`
    - `export type ExportMeta = { title: string; modelId: string; exportedAt: string }`;
    - `export function toolSummary(args: unknown): string`: the port of Decision 6 (`key: value` joined by `, `, strings raw and others as JSON, whitespace runs → one space, cut to 120 characters ending `…`, never splitting a surrogate pair);
    - `export function fenced(content: string): string`: a `~~~` fence one longer than the longest run of `~` in `content` (at least 3), and `export function codeSpan(text: string): string`: a backtick run one longer than the longest in `text`, padded with spaces when `text` starts or ends with a backtick (CommonMark code spans);
    - `export async function exportPages<C>(meta: ExportMeta, page: (limit: number, cursor: C | undefined) => Promise<{ items: readonly EntryRecord[]; next?: C }>): Promise<string>`: pages ascending `EXPORT_PAGE` at a time (map `next` to the field Durable's `Page` uses), shapes each entry with `EXPORT_CAPS`, writes the spec's format, and throws `LimitExceeded: the conversation is over 8 MiB as Markdown` as soon as the output passes `MAX_EXPORT_BYTES`.
    - Format rules beyond the spec's sample: `## You` / `## PiDroid` only when the role changes (tool results belong to PiDroid; UI action and error turns are `## You` with their shown text); a tool result's `<details>` follows its call's `**Tool …**` line in entry order; an error result's summary is `Error`; a `render_ui` result is `*Generated UI (not exported)*`; image blocks are their names, never bytes; a compaction entry is `<details><summary>Summary of earlier turns</summary>` with its summary text, where it sits.
  - `harness-adapter.ts`: `export async function exportMarkdown(conversationId: string, exportedAt: string): Promise<{ title: string; markdown: string }>` (`NotFound: …` for an unknown conversation; title `Conversation` when empty), exported from `entry.ts`.

- [ ] **Step 1: Write the failing tests** in `export-md.test.mjs`:
  - `golden_every_entry_kind`: `every-kind.json` (entry records with: plain user text; thinking; redacted thinking; text with a tool call `web_fetch {"url":"https://example.com"}` and its result; a 20000-byte output; an error result; `render_ui` call and result; a user entry with `data.attachments` `["/inbox/attachments/c/a.jpg"]`, `data.skill` and `data.template`; a compaction entry; an `aborted` and an `error` assistant turn) formatted with meta `{title:"Trip plan", modelId:"claude-test", exportedAt:"2026-12-05 09:30"}` equals `every-kind.md` byte for byte;
  - `tool_output_cut_at_16_kib`: the 20000-byte output keeps 16384 bytes, then `[… 3616 bytes not exported]`;
  - `fence_longer_than_content_tildes`: an output holding `~~~~` is fenced with `~~~~~`; a summary holding a backtick uses a double-backtick span;
  - `pages_past_100_entries`: a fake pager over 250 entries is asked 3 times, ascending, and every entry appears in order;
  - `over_8_mib_refused`: 600 user entries of 16 KiB each → throws `LimitExceeded: the conversation is over 8 MiB as Markdown`, having asked for no page after the one that passed;
  - `tool_summary_matches_fallback_row`: `{path:"a", n:3}` → `path: a, n: 3`; 200 characters → 120 ending `…`.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd runtime-js && node --test test/export-md.test.mjs`. Expected: FAIL.
- [ ] **Step 3: Implement** the signatures above.
- [ ] **Step 4: Run the tests.** The same command, plus `cd runtime-js && node --test test/ui-feed.test.mjs test/ui-feed-switch.test.mjs test/tool-views.test.mjs && npm run build`. Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add runtime-js/src/export-md.ts runtime-js/src/ui-feed.ts runtime-js/src/harness-adapter.ts runtime-js/src/entry.ts runtime-js/test/export-md.test.mjs runtime-js/test/fixtures/export-md && git commit -m "feat(export): Markdown formatter over Durable's raw entries"`.

---

### Task 5: Export from the conversation menu: Rust staging, Android save and share, Flutter menu, journey J35

**Files:**
- Create: `core/pidroid-core/tests/export_markdown.rs`; `ui/android/app/src/main/java/app/pidroid/ExportFiles.kt`; `ui/android/app/src/test/java/app/pidroid/ExportFilesTest.kt`.
- Modify: `core/pidroid-core/src/{agent.rs,app.rs,jni/mod.rs}`, `src/ui/{app.rs}`, `src/ui/api/{mod.rs,types.rs}`, `frb_generated.rs`, `ui/lib/src/rust/**`; `ui/pigeons/host.dart`, `ui/lib/src/host_api.g.dart`, `ui/android/app/src/main/java/app/pidroid/{HostApi.g.kt,HostChannel.kt,MainActivity.kt}`, `ui/android/app/src/main/res/xml/file_paths.xml`, `ui/android/app/src/main/AndroidManifest.xml` (the provider comment); `ui/lib/{host.dart,shell.dart}`, `ui/lib/gateway/{gateway.dart,rust_gateway.dart}`, `ui/test/{fake_host.dart,fake_gateway.dart,shell_test.dart}`; `ui/integration_test/app_test.dart`, `docs/testing/user-journeys.md`.

**Interfaces:**
- **Consumes:** Task 4's `exportMarkdown`; `check_conversation_id`; `buildShareIntent`'s pattern (`DeviceProvider.kt` L105–126); `Routes.isPickedTarget`; `ResumedActivity.start`.
- **Produces:**
  - Rust: `pub const EXPORT_STAGING_DIR: &str = "export"; pub const MAX_EXPORT_BYTES: usize = 8 * 1024 * 1024;` (in `ui/app.rs` or a small `ui/export_md.rs`); `pub fn export_file_name(title: &str, date: &str) -> String` (Caps table rule); `AppConfig::export_staging: Option<PathBuf>` (JNI: `cache_dir.join(EXPORT_STAGING_DIR)`); `Agent::export_markdown(&self, conversation: &str, exported_at: &str) -> Result<(String, String), AgentError>`; `App::export_markdown(&self, conversation: &str, exported_at: &str) -> Result<UiExportFile, AppError>`: checks the id and `exported_at` (`^\d{4}-\d{2}-\d{2} \d{2}:\d{2}$`, else `invalid`), needs the runtime (`NotRunning` otherwise), re-checks `MAX_EXPORT_BYTES`, clears the staging directory (creating it), writes `<name>` there and returns it.
  - frb: `pub struct UiExportFile { pub path: String, pub name: String, pub bytes: i64 }`; `pub async fn export_markdown(conversation_id: String, exported_at: String) -> Result<UiExportFile, UiError>`.
  - Pigeon (`PidroidHostApi`): `@asyncCallback String? pickSaveTarget(String mime, String suggestedName);` (only `text/markdown`; another MIME fails `Unsupported type`); `@TaskQueue(type: TaskQueueType.serialBackgroundThread) void copyToTarget(String uri, String path);` (the picked target only, once; `path` must pass `ExportFiles.staged`); `void shareFile(String path, String mime);` (main thread: a chooser over a `FileProvider` URI named by the file's name, started with `ResumedActivity.start`; fails `Open PiDroid to share.` when no activity is resumed).
  - `ExportFiles.kt`: `object ExportFiles { const val DIR = "export"; fun staged(ctx: Context, path: String): File }`: the canonical file must be a regular file directly inside the canonical `cacheDir/export`, else `IllegalArgumentException("Not an exported file.")`.
  - `file_paths.xml`: `<cache-path name="export" path="export/" />`.
  - `Host`: `pickSaveTarget`, `copyToTarget`, `shareFile`; `Gateway.exportMarkdown(String conversationId, String exportedAt): Future<UiExportFile>`.
  - `shell.dart`: app-bar `actions` with a `PopupMenuButton` (tooltip `Conversation options`) while the Chat tab shows a conversation: `Share as Markdown`, `Save as Markdown…`, or the disabled `Starting…` while the status is not running. Save: export, `pickSaveTarget('text/markdown', name)`, `null` → nothing, else `copyToTarget`, snackbar `Saved <name>`. Share: export, `shareFile(path, 'text/markdown')`. Any error: a snackbar worded as `sendFailure` words it (Rust-worded codes show their message; others a fixed text; final-review fix wave).

- [ ] **Step 1: Write the failing tests.**
  - `tests/export_markdown.rs`:
    - `export_writes_staged_file`: a conversation with one turn → the file under `<cache>/export/` starts `# <title>\n\nExported from PiDroid on 2026-12-05 09:30. Model: ` and `bytes` equals its length;
    - `file_name_cleaned`: `export_file_name("a/b: c*?", "2026-12-05")` is `a-b- c-- 2026-12-05.md`; `"..."` and `""` give `Conversation 2026-12-05.md`; a 100-character title is cut to 60;
    - `staging_cleared_each_export`: a stray file in the staging dir and the previous export are gone after the next export;
    - `unavailable_without_runtime`: `NotRunning` before start; `bad_exported_at_refused`: `2026-12-05T09:30` is `invalid`; `unknown_conversation_refused`.
  - `ExportFilesTest.kt`: `staged_accepts_only_direct_children` (a direct file passes; `export/../x`, `export/sub/x`, a symlink to outside, a directory and a path outside `cacheDir` fail).
  - `shell_test.dart`: `conversation_menu_items`, `menu_starting_when_not_running`, `save_shows_snackbar` (fake host returns a URI; `copyToTarget` called with the staged path), `save_cancel_does_nothing`, `share_calls_host`, `export_error_snackbar`.
  - **J35 "Save a conversation as Markdown"** (`ui:conversation_save_markdown`), after J34 in the same conversation (it holds the `write` tool row): `Conversation options` → `Save as Markdown…`; `drive('sleep 2 ; tap Show roots ; tap PiDroid test docs ; press SAVE')` (as `export_restore`); snackbar `Saved <name>`; the newest `.md` in `$_testdocs` starts with `# ` and contains `**Tool \`write\`**` and `J34-EXPANDED`. Its row in `user-journeys.md` (coverage "not (new in plan 2f; desktop `export_markdown.rs`, widget tests in `shell_test.dart`)").
- [ ] **Step 2: Run them and confirm they fail.** Run `cd core && cargo nextest run -p pidroid-core --test export_markdown`, `cd ui && flutter test test/shell_test.dart`, and `cd ui/android && ./gradlew -Ppidroid.abis=x86_64 :app:testDebugUnitTest --tests app.pidroid.ExportFilesTest`. Expected: FAIL.
- [ ] **Step 3: Implement**, then regenerate pigeon (`cd ui && dart run pigeon --input pigeons/host.dart`) and frb.
- [ ] **Step 4: Run the tests.** The same commands, plus `cd ui && flutter analyze` and `grep -n "byType(AppBar)\|PopupMenuButton\|byTooltip('Show menu')" ui/integration_test/app_test.dart` (each match still finds one widget with the new actions; fix a journey that would now find two). Expected: PASS.
- [ ] **Step 5: Run the journeys.** With the export, run `scripts/emulator-selftest.sh ui`. Expected: `failed=0`, J34 and J35 among the passes.
- [ ] **Step 6: Commit.** Run `git add core/pidroid-core/src core/pidroid-core/tests/export_markdown.rs ui/pigeons/host.dart ui/lib ui/android/app/src/main ui/android/app/src/test/java/app/pidroid/ExportFilesTest.kt ui/test ui/integration_test/app_test.dart docs/testing/user-journeys.md && git commit -m "feat(export): Share and Save as Markdown from the conversation menu; journey J35"`.

---

### Task 6: Pi package reading and resolution (Rust, pure)

**Files:**
- Create: `core/pidroid-core/src/pi_package.rs`, `core/pidroid-core/tests/pi_package.rs`.
- Modify: `core/pidroid-core/src/{lib.rs,ext/manifest.rs,ext/skills.rs}`.

**Interfaces:**
- **Consumes:** `read_archive` (`skills.rs` L762, unchanged for single skills); `check_path_within`, `is_segment`, `Snapshot`, `SKILL_RULES`, `validate_name`, `frontmatter`, `skills::clean`; `templates::is_template_name`, `MAX_TEMPLATE_BYTES` (Task 2).
- **Produces:**
  - `ext/manifest.rs`: `pub struct PiResources { pub skills: Option<Vec<String>>, pub prompts: Option<Vec<String>>, pub extensions: bool, pub themes: bool }` and `pub fn pi_resources(pi: Option<&Value>) -> Result<PiResources, String>` (`skills`/`prompts` are `Some` exactly when `pi` lists any of `PI_RESOURCES`, L135; `pi.prompts` is checked like `pi.skills`, at most `MAX_PROMPT_ENTRIES` = 64). `parse_manifest` calls it and keeps its behavior (refuses `pi.extensions`; uses `skills`).
  - `ext/skills.rs`: `Tree::from_paths(paths: &BTreeSet<String>)` (the snapshot's keys); `pub struct Resolved { pub found: Vec<String>, pub notes: Vec<String> }`; `pub fn resolve_skill_roots(paths: &BTreeSet<String>, entries: Option<&[String]>) -> Resolved` (conventional `skills/` or the manifest entries; an entry outside the package or matching nothing is a note, not an error); `pub fn resolve_prompt_files(paths: &BTreeSet<String>, entries: Option<&[String]>) -> Resolved` (conventional `prompts/`, recursive, `.md` files, skipping segments that start with `.` and `node_modules`; manifest entries: a directory is collected the same way, a file counts only if it ends `.md`, globs over visible paths, then `!`/`+`/`-` via `apply_patterns`; notes `pi.prompts: <entry> is outside the package` / `matches no prompt`). `extension_skills` uses `resolve_skill_roots` and still refuses on its first note (its tests unchanged).
  - `pi_package.rs`:
    - consts: `MAX_IMPORT_PACKAGE_BYTES: u64 = 16 << 20; MAX_PACKAGE_ENTRIES: usize = 4096; MAX_PACKAGE_CONTENT_BYTES: u64 = 64 << 20; MAX_PACKAGE_JSON_BYTES: u64 = 1 << 20; MAX_DISPLAY_NAME_CHARS: usize = 214; MAX_DISPLAY_VERSION_CHARS: usize = 64;`
    - `pub enum Import { Skill(Snapshot), Package(PackageRead) }`;
    - `pub enum ImportRefusal { NotImportable(String), Refused(String) }` (`NotImportable` is shown as `Not a skill or Pi package: <reason>`; `Refused` carries the Copy table's whole-package texts);
    - `pub fn read_import(archive: &[u8]) -> Result<Import, ImportRefusal>`: gzip magic `1f 8b` → tar package (every entry under `package/`, else `NotImportable`); a zip with `SKILL.md` at the root or in its one top folder → `read_archive` (its refusals keep 2d's `Not a skill: <reason>`); a zip with `package.json` at the root or in its one top folder → zip package; else `NotImportable`;
    - `pub struct PackageRead { pub name: String, pub version: String, pub ignored_parts: bool, pub skills: Vec<PackageSkill>, pub prompts: Vec<PackagePrompt>, pub skipped: Vec<Skipped> }` (`name`/`version` cleaned and cut; `ignored_parts` when `pi.extensions`, `pi.themes`, or a top-level `extensions/` or `themes/` directory exists);
    - `pub struct PackageSkill { pub root: String, pub name: String, pub description: String, pub snapshot: Snapshot }` (files relative to the root; name from the frontmatter, else the root's last segment; `validate_name`; a description; `SKILL.md` UTF-8 and at most `MAX_REVIEW_TEXT_BYTES`; the root within `SKILL_RULES`);
    - `pub struct PackagePrompt { pub path: String, pub name: String, pub text: String }` (name = file name without `.md`, `is_template_name`; UTF-8; at most `MAX_TEMPLATE_BYTES`);
    - `pub struct Skipped { pub item: String, pub reason: String }` (the item is a skill root, a prompt path or a manifest entry; texts from the Copy table).
    - **Two passes** (spec "Reading"): pass 1 reads `package.json` (≤ 1 MiB) and every entry's raw path, type and size, counting entries and content (tar: bytes out of the gzip stream, so a bomb stops at 64 MiB; zip: declared sizes, then bytes read); paths outside the package prefix or not UTF-8 are kept only for the counts. Resolution runs on the UTF-8 paths. Pass 2 reads only entries under a resolved skill root or equal to a resolved prompt file, applying 2d's per-entry rules to those only; a broken entry skips its whole item (Decision 15). Within the package, the first skill or prompt of a name (by path) wins; later ones are skipped (`Another … in this package is named <name>`).
    - No items found and no skips → `Refused("This package has no skills or prompts PiDroid can import.")`.

- [ ] **Step 1: Write the failing tests** in `tests/pi_package.rs` (archives built in the test with `tar::Builder` + `flate2::write::GzEncoder` and the `zip` writer the 2d tests use):
  - `npm_pack_tgz_layout`: `package/package.json`, `package/skills/a/SKILL.md`, `package/prompts/p.md`, `package/dist/index.js` → one skill `a`, one prompt `p`, nothing skipped;
  - `zip_layouts_root_and_one_folder`: `package.json` at the root, and inside `pkg/` → the same result;
  - `skill_zip_still_single_skill`: `SKILL.md` at the root (with and without a `package.json`) → `Import::Skill`; a broken single-skill zip keeps its `Not a skill: …` refusal;
  - `scoped_and_odd_names_display_only`: name `@scope/../../x\u{202e}` and a 300-character version → `name` cleaned (U+202E replaced), version 64 characters;
  - `manifest_globs_and_exclusions`: `pi.skills: ["skills/*", "!skills/b"]`, `pi.prompts: ["prompts/*.md", "-prompts/x.md"]` → skills `a`, `c`; prompts all but `x`;
  - `conventional_dirs_prompts_recursive`: `prompts/a.md`, `prompts/sub/b.md`, `prompts/.hidden/c.md`, `prompts/node_modules/d.md`, `prompts/e.txt` → `a`, `b`;
  - `manifest_entry_outside_or_matching_nothing_noted`: `pi.skills: ["../x", "nothing/"]` plus a good entry → two skipped items with the Copy texts, the good skill kept;
  - `refuses_over_16_mib_compressed`, `refuses_over_4096_entries`, `refuses_gzip_bomb_over_64_mib` (65 MiB of zeros in one file outside the roots), `refuses_big_package_json`, `refuses_no_name`, `refuses_nothing_found`;
  - `outside_roots_never_read`: `dist/` entries with a `../evil` name, a symlink, a character device, a 10 MiB file and a non-UTF-8 name → the package reads, none of them in `skipped`;
  - `per_item_skips`: inside roots, a `skills/t/../../x` name, a symlink, a hard link, a device entry (tar), an encrypted entry and a size lie (zip), a non-UTF-8 `SKILL.md`, no description, name `Bad_Name`, a 300 KiB `SKILL.md`, a 65 KiB prompt, two prompts named `p` → each skipped with its Copy text; one good skill and prompt remain;
  - `ignored_parts_flagged`: `pi.extensions`, then an `extensions/` directory, then `themes/` → `ignored_parts`.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd core && cargo nextest run -p pidroid-core --test pi_package`. Expected: FAIL (unresolved `pidroid_core::pi_package`).
- [ ] **Step 3: Implement** the signatures above.
- [ ] **Step 4: Run the tests.** The same command, plus `--test ext_skills --test ext_manifest --test skills_import --test ext_store`. Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add core/pidroid-core/src/pi_package.rs core/pidroid-core/src/lib.rs core/pidroid-core/src/ext/manifest.rs core/pidroid-core/src/ext/skills.rs core/pidroid-core/tests/pi_package.rs && git commit -m "feat(skills): read and resolve Pi packages (.tgz, .zip) as upstream does"`.

---

### Task 7: Package review staging, name and size rules, per-item writes and the import API (C0, C3, C4, C5)

**Files:**
- Create: `core/pidroid-core/tests/package_import.rs`.
- Modify: `core/pidroid-core/src/{skills.rs,templates.rs,ext/snapshot.rs}`, `src/ui/app.rs`, `src/ui/api/{mod.rs,types.rs}`, `frb_generated.rs`, `ui/lib/src/rust/**`, `ui/lib/gateway/{gateway.dart,rust_gateway.dart}`, `ui/lib/settings/skills_page.dart` (only to compile against `UiImport`; Task 8 adds the screen), `ui/test/fake_gateway.dart`.

**Interfaces:**
- **Consumes:** Task 6's `read_import`, `PackageRead`; `Skills::{stage, approve, builtin_exists, has_review, user_root}`; `review_view`'s cleaning (`clean`, `clean_text`).
- **Produces:**
  - `skills.rs`: `pub const MAX_PACKAGE_SKILLS: usize = 32; pub const MAX_PACKAGE_PROMPTS: usize = 32; pub const MAX_PACKAGE_REVIEW_TEXT_BYTES: usize = 2 << 20; pub const MAX_PACKAGE_EXTRACTED_BYTES: usize = 16 << 20;`
    - `staged: Mutex<Vec<(String, StagedReview)>>` with `enum StagedReview { Skill(Staged), Package(StagedPackage) }` (Decision 3) and `struct StagedPackage { skills: Vec<(String, Snapshot, [u8; 32])>, prompts: Vec<(String, String)> }`;
    - `pub enum ImportReview { Skill(UiSkillReview), Package(UiPackageReview) }`; `Skills::import(&self, archive: &[u8]) -> Result<ImportReview, SkillsError>`; new errors `SkillsError::NotImportable(String)` (`Not a skill or Pi package: <reason>`) and `SkillsError::PackageRefused(String)` (shown as is), both code `invalid`;
    - **Selection** (path order, skills first): a skill whose name is a built-in's, has a `/files/skills/<name>` entry of any type, or has a record entry `user/<name>` → skipped with the C0 text; a prompt whose `/files/prompts/<name>.md` exists → skipped; then items past 32 of their kind or past 2 MiB of review text (`SKILL.md` and prompt text bytes) → `Not shown: …`; prompts that would take `templates::user_template_count` past 200 → `You have 200 prompts; …`. Nothing selected → `PackageRefused("This package has no skills or prompts PiDroid can import.")`. Selected items' extracted bytes (all skill files plus prompt text) over 16 MiB → `PackageRefused("The package is over 16 MiB of skills and prompts")` (C5). The archive bytes and unselected items are dropped before staging.
    - `pub fn approve_package(&self, id: &str) -> Result<Vec<UiImportResult>, SkillsError>`: takes the staged review (once; `This review is no longer open; review again` otherwise); under `writing`, for each item in order: re-check C0; a skill is written with `Snapshot::create_at(<files>/skills/<name>, &SKILL_RULES)`, read back, its digest compared with the staged one, then `approve(user/<name>, USER_VERSION, hash)` (on); a prompt with `templates::write_new_template`. A failure is that item's `error`; earlier items stay (C4).
  - `ext/snapshot.rs`: `pub fn create_at(&self, dir: &Path, rules: &Rules) -> std::io::Result<()>`: `write_tree` into the hidden `.pidroid-new-<name>` beside `dir` (as `replace_at`), then `rename` into `dir` after checking `dir` is absent; `AlreadyExists` if it is (Decision 2).
  - `templates.rs`: `pub fn user_template_count(files_root: &Path) -> std::io::Result<usize>` (direct `.md` regular files of `prompts/` whose names pass `is_template_name`); `pub fn write_new_template(files_root: &Path, name: &str, text: &str) -> std::io::Result<()>` (creates `prompts/`, writes and syncs a hidden `.pidroid-new-<name>.md`, `hard_link`s it to `<name>.md`, failing `AlreadyExists`, removes the temporary file).
  - `App::import_skill` reads up to `MAX_IMPORT_PACKAGE_BYTES` + 1 and returns `UiImport`; `App::approve_package(review_id)` runs `approve_package` and then the same skills-changed push as `approve_skill`.
  - **frb:** `UiImport { skill: Option<UiSkillReview>, package: Option<UiPackageReview> }`; `UiPackageReview { id, name, version, ignored_parts: bool, skills: Vec<UiPackageSkill>, prompts: Vec<UiPackagePrompt>, skipped: Vec<UiSkippedItem> }`; `UiPackageSkill { name, description, skill_md, files: Vec<UiSkillFile> }`; `UiPackagePrompt { name, text }`; `UiSkippedItem { item, reason }`; `UiImportResult { kind: String /* "skill" | "prompt" */, name: String, error: Option<String> }`. `import_skill(path) -> Result<UiImport, UiError>`; `pub async fn approve_package(review_id: String) -> Result<Vec<UiImportResult>, UiError>`. All package text cleaned as the 2d review cleans it (`card_unsafe` replaced; names and reasons cut to 300 characters). `Gateway.importSkill` returns `UiImport`; `Gateway.approvePackage(String id)`.

- [ ] **Step 1: Write the failing tests** in `tests/package_import.rs` (packages built as in Task 6; `App` with an attachments staging dir, as `skills_import.rs` L610–630):
  - `package_review_lists_items_and_skips`: 2 skills, 2 prompts, 1 bad skill → `UiPackageReview` with both lists, full `skill_md` and prompt text, and one skipped item;
  - `existing_items_never_changed`: a user skill `a`, a built-in's name, an existing `/files/prompts/p.md` → all three skipped with the C0 texts; after Import their bytes are unchanged and the record is unchanged for `a`;
  - `recorded_name_counts_as_taken`: a record entry `user/r` with no folder → `r` skipped;
  - `name_appearing_after_review_fails_that_item`: `p.md` and `skills/n/` created between `import` and `approve_package` → those two are `Failed: You already have …`, their files are the ones created, the other items `Imported`;
  - `partial_failure_keeps_earlier_items`: `/files/prompts` made a regular file before Import → the skill is `Imported`, recorded and on; the prompt `Failed: …`;
  - `imported_skills_on_and_reviewed`: state `on`, hash equals the review's, no `Needs review`;
  - `limit_33rd_skill_not_shown`, `review_text_cap_2_mib` (9 skills with 250 KiB `SKILL.md`s: the ninth `Not shown`), `template_cap_200` (198 existing prompts, a package with 3: the third `You have 200 prompts; …`);
  - `refuses_over_16_mib_extracted` (C5: 5 skills of 4 files × 900 KiB), `refuses_when_all_skipped`;
  - `review_text_cleaned`: U+202E in a description, `SKILL.md` and a prompt is replaced;
  - `staged_reviews_capped_at_8`: 9 imports, then approving the first → `This review is no longer open; review again`;
  - `staged_file_cap_16_mib`: a 17 MiB staged file → refused; a 9 MiB package reads.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd core && cargo nextest run -p pidroid-core --test package_import`. Expected: FAIL.
- [ ] **Step 3: Implement**, then regenerate frb.
- [ ] **Step 4: Run the tests.** The same command, plus `--test skills_import --test skills --test skills_propose --test pi_package`, and `cd ui && flutter analyze && flutter test test/skills_page_test.dart`. Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add core/pidroid-core/src core/pidroid-core/tests/package_import.rs ui/lib/src/rust ui/lib/gateway ui/lib/settings/skills_page.dart ui/test/fake_gateway.dart && git commit -m "feat(skills): stage and import a Pi package's skills and prompts, never replacing yours"`.

---

### Task 8: The package review screen, with journey J36

**Files:**
- Create: `ui/lib/settings/package_review_page.dart`, `ui/test/package_review_page_test.dart`.
- Modify: `ui/lib/settings/skills_page.dart`, `ui/test/skills_page_test.dart`, `ui/integration_test/app_test.dart`, `docs/testing/user-journeys.md`.

**Interfaces:**
- **Consumes:** Task 7's `UiImport`, `UiPackageReview`, `Gateway.approvePackage`; `AgentContentFrame`; `SkillReviewPage`'s layout for one skill (`skill_review_page.dart`).
- **Produces:**
  - `PackageReviewPage({required Gateway gateway, required UiPackageReview review})`: app bar `Import package`; header `Import from` followed by `<name> <version>` inside an `AgentContentFrame` (the package's name is untrusted, so it is not in the app bar); the ignored-parts line; sections `Skills` (per skill: name, description, file list, full `SKILL.md`), `Prompts` (name and full text), `Skipped` (item and reason); every package-derived string inside `AgentContentFrame`; buttons `Import` (`FilledButton`) and `Not now`. After Import, each item shows `Imported` or `Failed: <reason>` and the buttons become `Done`.
  - `SkillsPage`: the `Import` button keeps its text; a caption `A skill (.zip, .skill) or a Pi package (.tgz, .zip)` sits beside it. `UiImport.skill` opens `SkillReviewPage` (unchanged); `UiImport.package` opens `PackageReviewPage`.
  - `app_test.dart`: `List<int> storedTgz(Map<String, List<int>> files)`: a ustar archive (512-byte headers, `package/` prefix supplied by the caller) gzipped with `dart:io` `gzip.encode`.

- [ ] **Step 1: Write the failing tests.**
  - `package_review_page_test.dart`: `header_sections_and_full_text`, `skipped_items_with_reasons`, `ignored_parts_line`, `untrusted_text_framed` (every name, version, description, file path, `SKILL.md`, prompt text and skip reason is a descendant of an `AgentContentFrame`), `import_shows_per_item_results`, `not_now_pops`.
  - `skills_page_test.dart`: `import_routes_package_to_package_review`, `import_subtitle_shown`.
  - **J36 "Import a Pi package"** (`ui:pi_package_import`) and its row (coverage "not (new in plan 2f; desktop `package_import.rs`, widget tests in `package_review_page_test.dart`)"): the test's `download` puts `j36-pack.tgz` (`storedTgz` of `package/package.json` `{"name":"@j36/pack","version":"1.0.0"}`, `package/skills/j36-skill/SKILL.md`, `package/prompts/j36-prompt.md`, `package/dist/index.js`, `package/extensions/x.ts`) in Downloads; Settings → Skills → `Import`; `drive('sleep 2 ; tap Show roots ; tap Downloads ; sleep 2 ; pick j36-pack.tgz')`; the review shows `@j36/pack 1.0.0`, both items and the ignored-parts line; `Import`; both `Imported`; `Done`. **Expected:** Settings → Skills shows `j36-skill` with chip `On`; the composer's `/` sheet lists `j36-prompt`.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd ui && flutter test test/package_review_page_test.dart test/skills_page_test.dart`. Expected: FAIL.
- [ ] **Step 3: Implement** the screen and the routing.
- [ ] **Step 4: Run the tests.** The same command, plus `cd ui && flutter analyze` and `grep -n "'Import'" ui/integration_test/app_test.dart` (J29 and J31 still find `TextButton 'Import'`; J36 uses `FilledButton 'Import'`). Expected: PASS.
- [ ] **Step 5: Run the journeys.** With the export, run `scripts/emulator-selftest.sh ui`. Expected: `failed=0`, J29, J31 and J36 among the passes.
- [ ] **Step 6: Commit.** Run `git add ui/lib/settings/package_review_page.dart ui/lib/settings/skills_page.dart ui/test/package_review_page_test.dart ui/test/skills_page_test.dart ui/integration_test/app_test.dart docs/testing/user-journeys.md && git commit -m "feat(ui): Pi package review screen; journey J36"`.

---

### Task 9: Agent docs and spec text

**Files:**
- Create: `runtime-js/agent-docs/docs/prompt-templates.md`.
- Modify: `runtime-js/agent-docs/README.md`, `runtime-js/test/agent-docs.test.mjs`, `docs/superpowers/specs/2026-11-24-pidroid-v2-architecture-design.md`.

- [ ] **Step 1: Write the failing test.** `agent-docs.test.mjs`: `prompt_templates_doc_listed_and_linked`: `README.md` links `docs/prompt-templates.md`; the doc names `/files/prompts/`, `argument-hint`, `$1`, `$@`, `${1:-default}`, `${@:N:L}` and "picks it from the composer", and does not contain `/reload` or `.pi/prompts`.
- [ ] **Step 2: Run it and confirm it fails.** Run `cd runtime-js && node --test test/agent-docs.test.mjs`. Expected: FAIL.
- [ ] **Step 3: Edit the docs and the spec.**
  - **`prompt-templates.md`:** adapted from pi-coding-agent 1.8.0 `docs/prompt-templates.md` (format, substitution table and quoting, L1–49), with: the path `/files/prompts/<name>.md` (direct children; names of letters, digits, `.`, `_`, `-`; at most 64 KiB; 200 listed); "The user picks a prompt from the composer's `/` sheet and types its arguments; you cannot run a prompt yourself"; "Typed text with a prompt that has no placeholder is added after a blank line"; "Write a prompt with the `write` tool when the user asks for one (the user approves the write)"; no project scope, trust or `/reload`. Note the upstream origin under the existing `LICENSE-pi-coding-agent.md`.
  - **Spec:**
    - §11 "Follow-up built-ins" (L838–846): prompt templates, Markdown export and Pi package import are marked done in plan 2f; the custom-provider UI moves to 2g with "Several AI providers"; the router stays in Phase 3.
    - Appendix B (L1025–1030): `prompt templates | Yes | /files/prompts, the composer's / sheet (plan 2f)`; `export/import | Partial | Markdown export from the conversation menu (plan 2f); no JSONL/HTML, no conversation import`; `Pi packages | Partial | Import of a package file's skills and prompts in Settings → Skills (plan 2f); no extensions or themes`.
    - §7.7 L527: "PiDroid reads only `pi.skills` (an extension's skills, plan 2d) and, when importing a Pi package file, `pi.skills` and `pi.prompts` (plan 2f)".
    - §7.6 L510 (Composer): adds "a `/` sheet of prompts and skills".
    - §7.4: `<cache>/export/` holds the last Markdown export only (cleared before each; not exported).
- [ ] **Step 4: Run the test.** The same command. Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add runtime-js/agent-docs runtime-js/test/agent-docs.test.mjs docs/superpowers/specs/2026-11-24-pidroid-v2-architecture-design.md && git commit -m "docs(templates): agent docs from pi-coding-agent 1.8.0; spec follows plan 2f"`.

---

### Task 10: Full run and records

**Files:**
- Modify: `docs/testing/user-journeys.md` (the "Last runs" paragraph) and this plan (the "Entry record").

- [ ] **Step 1: Run the suites.** With `export PATH=$HOME/.cache/pidroid-flutter/3.50.1/flutter/bin:$PATH ANDROID_HOME=/opt/android-sdk ANDROID_NDK_HOME=/opt/android-sdk/ndk/30.0.16248370`, run `scripts/test.sh`, then `scripts/emulator-selftest.sh ui` and `scripts/emulator-selftest.sh all` (run.cloud, API 36, runcloud CLI per `CLAUDE.md`). Expected: PASS, with the Flutter and Android steps run; `ui` `failed=0` with J34, J35 and J36 among the passes (44 tests if none were added elsewhere); `all` every suite OK.
- [ ] **Step 2: Record** the counts, durations, date and commit in `user-journeys.md` and below.
- [ ] **Step 3: Commit.** Run `git add docs/testing/user-journeys.md docs/superpowers/plans/2026-12-05-pidroid-v2-phase2f-follow-up-builtins.md && git commit -m "test(android): phase 2f full run"`.

---

## Entry record

- 2026-12-06, at 56b2ab5 (code; the records follow): `scripts/test.sh` all steps passed in 17m21s, the Flutter and
  Android steps included (core 187 without test hooks and 1297 with them, 2 skipped; Flutter 346; Android unit tests,
  x86_64 APKs and library checks; runtime-js build, conformance and typecheck).
- Emulator (run.cloud API 36): `ui` 44 of 44 (failed=0, 18 drives OK, 12m47s), J34, J35 and J36 among the passes; its
  first run stopped at drive 14, the known J9 picker flake (`"plan.txt" still shows after 3 taps`), and was re-run
  once. `all` 44 of 44 (failed=0, both drives OK, 4m46s). Every emulator was released.

---

## Dependencies

- **None new.** `tar` 0.4.46, `flate2` 1.1.11, `zip` 9.9.0 and `globset` 0.4.22 are already workspace dependencies of `pidroid-core` (`core/Cargo.toml` L39–53) and are crates.io's latest (`cargo search`, 2026-12-05). runtime-js uses only the packages it has. Android uses AndroidX `FileProvider`, `ShareCompat` and `ActivityResultContracts`, already in the app. The J36 tarball is built with `dart:io`'s `gzip`.

## Known gaps after 2f

- **Custom providers and several providers** (2g); the virtual-model router (Phase 3).
- **No package manager:** an imported package is not recorded as a package; updating one means deleting its skills and prompts and importing again (C0).
- **Prompts from extensions** (`pi.prompts` in an extension's `package.json`) are not read (spec Non-goals).
- **Template diagnostics** are logged, not shown (Decision 11): a misnamed file just does not appear.
- **A Markdown save is dropped** if the process dies while the save picker is up (Decision 8).
- **An imported skill whose name an active extension's skill also has** imports, and Settings shows 2d's `Name taken by extension <name>` for it (C0 names only the user's skills and built-ins).
- **Export repeats attachment names** in the path lines and the labels line (Decision 16).

## Self-review

- **Spec coverage:**

  | Spec item | Task |
  |---|---|
  | Goal 1, Prompt templates: format, substitutions, limits, Decision 3 | 1, 2 |
  | Template list in JS, Rust caps, submit with `template`, skill + template order, entry data | 2 |
  | Composer `/` button and sheet, chips, hint, transcript label, Copy | 3 |
  | Goal 2, Markdown export: format, caps, fence rule, paging, 8 MiB | 4 |
  | `ui_export_markdown`, staging, `NotRunning`, pigeon save and share, menu, snackbars | 5 |
  | Goal 3, Pi package recognition, whole-archive caps (C1), two passes, identity, resolution, ignored parts | 6 |
  | Skips (C2, C3), C0 names, staging (C3, C5), review screen data, writing (C4) | 7 |
  | Review screen, import subtitle, Copy | 8 |
  | Goal 4, agent docs; spec §11, Appendix B, §7.7 L527 | 9 |
  | Testing: Node, Rust, Flutter, J34–J36, full run | 1–8 (each), 3 (milestone), 10 |
  | Constraints: trusted UI | 3, 7, 8 (framing tests) |
  | Constraints: no migration, no new dependency | Global Constraints; Dependencies |

- **Step scan:** each code step names its file, signatures and the spec's values; test steps name their assertions with the Copy table's texts. Bodies appear only where the algorithm is not determined by the signature (expansion append rule, selection order, no-replace writes), and upstream code is cited by file and lines instead of copied.
- **Type consistency:**
  - `parseCommandArgs`, `substituteArgs`, `expandTemplate`, `templateFromText`, `isTemplateName` (Task 1) are used by Task 2.
  - `promptTemplates`, `templateContent`, `PROMPTS_DIR`, `MAX_TEMPLATE_BYTES` (Task 2, JS) and `templates::{is_template_name, MAX_TEMPLATE_BYTES, MAX_TEMPLATES}`, `UiTemplate`, `Agent::submit_input`, `UiItem.template` (Task 2, Rust) are used by Tasks 3, 6 and 7.
  - `ShapeCaps`, `FEED_CAPS`, `shapeEntry`, `exportPages`, `exportMarkdown` (Task 4) are used by Task 5.
  - `UiExportFile`, `export_markdown`, `pickSaveTarget`, `copyToTarget`, `shareFile`, `ExportFiles.staged` (Task 5) are used only there and in J35.
  - `read_import`, `Import`, `ImportRefusal`, `PackageRead`, `PackageSkill`, `PackagePrompt`, `Skipped`, `pi_resources`, `resolve_skill_roots`, `resolve_prompt_files` (Task 6) are used by Task 7.
  - `ImportReview`, `approve_package`, `Snapshot::create_at`, `user_template_count`, `write_new_template`, `UiImport`, `UiPackageReview`, `UiPackageSkill`, `UiPackagePrompt`, `UiSkippedItem`, `UiImportResult` (Task 7) are used by Task 8.
- **Review Focus:** each line has its tests in the owning tasks: 1 → Task 7; 2 → Task 6; 3 → Tasks 2, 3, 7, 8; 4 → Tasks 1, 2, 3; 5 → Tasks 4, 5.
- **Proportion:** decisions, signatures, caps, copy and test names; no implementation bodies.
- **Spec gaps and conflicts found:**
  1. **`replace_at` vs C0.** The Writing section says items are written through 2d's `replace_at`, which replaces a folder that appeared since the check. C0 forbids replacing. Resolved for C0: `Snapshot::create_at` and a hard-linked prompt file (Decision 2).
  2. **C3's open memory bound** (512 MiB): settled by controller call C5 (16 MiB per package, 128 MiB in all), added to the spec's decisions.
  3. **UI API names** `ui_templates`/`ui_export_markdown` follow the frb module's convention as `prompt_templates`/`export_markdown` (Decision 5).
  4. **Where the export's time comes from** is unstated; neither Rust nor QuickJS knows the phone's time zone, so Dart passes it (Decision 7).
  5. **The review screen's title** `Import from <package name> <version>` would put untrusted text in the app bar, outside `AgentContentFrame` (ruling 10). Resolved: the app bar says `Import package`; the header says `Import from` with the name and version framed.
  6. **Copy the spec does not give** (sheet title, menu tooltip, `Starting…` in the sheet, `Done`, the exact whole-archive refusal texts and per-item texts beyond the examples) is fixed in the Copy table above.

- **Still for the owner** (decided above; the owner may override): C5; Decision 2 (no-replace writes); Decision 8 (a sibling save picker without process-death resume); Decision 12 (skill rows framed in the `/` sheet).
