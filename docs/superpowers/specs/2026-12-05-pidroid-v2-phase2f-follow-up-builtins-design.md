# PiDroid v2 Phase 2f: Follow-up Built-ins (design)

- **Date:** 2026-12-05. Written and adopted without owner review (`CLAUDE.md`, "Autonomy between phases"); every open
  question is decided below and listed under [Decisions for the owner](#decisions-for-the-owner).
- **Spec:** [architecture design](2026-11-24-pidroid-v2-architecture-design.md) §11 "Follow-up built-ins" (L838–846),
  Appendix B (L1025–1030), §7.3 (core-only set L362, Secrets L393–401), §7.4 export (L458–459), §7.6 composer (L510),
  §7.7 (`pi` key, L527).
- **Inputs:** [Phase 2 overview](../plans/2026-11-28-pidroid-v2-phase2-overview.md); the
  [2d plan](../plans/2026-12-04-pidroid-v2-phase2d-skills.md) and
  [rulings](../plans/2026-12-04-pidroid-v2-phase2d-skills-rulings.md) (skill import, review, `pi.skills` resolution,
  composer invocation: this phase builds on all four); the [2e plan](../plans/2026-12-04-pidroid-v2-phase2e-mcp-http.md)
  and [rulings](../plans/2026-12-04-pidroid-v2-phase2e-mcp-http-rulings.md) (ruling 10: runtime text only inside
  `AgentContentFrame`); the [post-v1 backlog](../decisions/post-v1-backlog.md).
- **Upstream checked 2026-12-05 (`npm view`):** pi-coding-agent, pi-durable, pi-ai and pi-mcp are all still **1.8.0**
  (the version runtime-js pins, `runtime-js/package.json` L17–22), so pinned and latest agree. pi-coding-agent 1.8.0 is
  packed at `scratchpad/picoding/package`; citations below are to that copy.

## Intent

Phase 2 replaced pi-coding-agent's features with built-ins; the spec left four for "any time after Phase 2". Phase 3
is blocked on the owner's phone, so 2f does the follow-ups that need no device. The owner's order is agent behavior and
tools, then app screens, then security rules, and he wants to change things from the phone without Rust or APK builds
where possible. That order picks the scope:

- **Prompt templates as quick actions**: reusable prompts the user starts from the composer. Upstream's format and
  expansion, ported to JS.
- **Markdown export of a conversation**: save or share a conversation as one `.md` file. The formatter is JS.
- **Importing Pi packages**: the skills (and prompt templates) of a Pi package, through the 2d import review. Rust,
  because import is a core-only action (spec L362), but almost all of it already exists from 2d.

**Deferred to the next phase (2g): the custom-provider settings UI.** Reasons:

- It changes security rules, which the owner ranks last: every new provider adds a secret binding with new origins
  (spec L396), and those origins join the model budget cap (§7.5). That is Rust and trusted UI, not JS.
- It overlaps the backlog item "Several AI providers" (keys for more than one provider, provider and model chosen per
  conversation). The settings page only pays off with the per-conversation choice, and the two should be one design.
  Today boot refuses any provider but Anthropic (`runtime-js/src/harness-adapter.ts` L371) and model ids are
  checked per single provider (`core/pidroid-core/src/models.rs`).
- Size: with it, 2f would be about 16 tasks. Without it, 2f is about 10.

The virtual-model router stays in Phase 3, as the spec says.

## Goals

1. **Prompt templates.** A Markdown file in `/files/prompts/<name>.md` is a quick action. The composer's `/` picker
   lists it with its description, and the user can type arguments after picking it. The turn sent is upstream's
   expansion of the template.
2. **Export.** From a conversation's menu, **Share as Markdown** or **Save as Markdown…** writes the whole
   conversation (every entry, not the watch window) as GitHub-flavored Markdown.
3. **Pi package import.** Settings → Skills → Import also takes a Pi package (`npm pack` `.tgz`, or a `.zip` of the
   package directory). Rust resolves its skills and prompts as upstream does, shows them on one review screen, and
   writes exactly what was reviewed.
4. Agent docs say how templates work, so the agent can write one when asked.

## Non-goals

- Custom providers and several providers (2g, above). The virtual-model router (Phase 3).
- Installing Pi packages from npm or git by name, or from a URL. Import is from a file on the phone.
- A Pi package's `pi.extensions` or themes. They target pi-coding-agent's extension API, which PiDroid does not run
  (spec L527), and PiDroid has no themes.
- PiDroid extensions shipping prompt templates (`pi.prompts` in an extension's own `package.json`). 2d added this for
  skills. Prompts can follow the same way when someone needs it.
- Importing conversations (upstream `/import` of JSONL), HTML or JSONL export, `/share` links.
- An agent tool for export or for templates. The agent writes a template with the ordinary `write` tool.
- Template variables in custom instructions (backlog, "Ideas to discuss"). That is a different feature: those
  variables would be filled by the app at request time, not typed by the user.

## Anti-goals

- A JS-side check that matters for security (spec L128). The template list and the export text come from the
  runtime. They are untrusted display data, and Rust caps them.
- A second import path. Pi packages go through the 2d import screen and review record (`config/skills.json`), not a new one.
- PiDroid-only formats where upstream has one. Templates are upstream's files with upstream's substitution rules,
  and package resources are resolved by upstream's rules.

## Constraints

- **Rust is the only security boundary** (spec §7.3). This phase adds no capability, no grant kind and no card kind.
  Import stays core-only (L362). Export and template use are user actions in trusted UI that the runtime cannot
  start.
- **Trusted UI.** Text that comes from files or the runtime (template names, descriptions and hints; package skill
  text; an export preview, if any) is plain text inside `AgentContentFrame`, with card-unsafe characters replaced
  (2e ruling 10; `broker/capability.rs` `card_unsafe`).
- **No migration code** (`CLAUDE.md`). No stored format changes. Templates are ordinary files under `/files`, which
  export and restore already cover (spec L458). `config/skills.json` keeps version 1: imported skills are user skills,
  `user/<name>`.
- **Dependencies:** none new. `tar` 0.4.46, `flate2` 1.1.11, `zip` 9.9.0 and `globset` 0.4.22 are already in the
  workspace (`core/Cargo.toml` L39–53), and `yaml` 2.9.1 is already in runtime-js (2d). The share and save paths
  use AndroidX `FileProvider` (already declared, `AndroidManifest.xml` L89–97) and `ActivityResultContracts`.
- **Testing cadence** (`CLAUDE.md`): each task runs its focused tests. The full `scripts/test.sh` and the emulator
  journeys run at the end of the phase, plus once mid-phase after the template tasks.

## Approaches

### 1. Prompt templates

**Where the templates live and who reads them.**

- **(a) Files in `/files/prompts/`, discovered and expanded in JS (chosen).** This is upstream's conventional
  `prompts/` directory with direct `.md` children only (`docs/prompt-templates.md` L55; `dist/core/prompt-templates.js`
  L151–186). A new `prompt-templates` built-in ports `parseCommandArgs` (L11–63), `substituteArgs` (L77–101) and
  `loadTemplateFromFile` (L102–147) over Durable's `ExecutionEnv`, as 2d ported the skill loader. It reuses the
  `parseFrontmatter` port in `builtins/skills/format.ts`. Rust only passes the list through and caps it. The owner can
  change the behavior by changing JS.
- (b) Files, discovered by Rust (like `config/skills.json`'s hashing), expanded in JS. Rust then has a second
  frontmatter reader, and every change needs a Rust build. Rejected: there is nothing to enforce (see (d)).
- (c) A Settings editor that stores templates in `config/prompts.json`. That needs a new store and a new screen, and
  it drops upstream's file format, so Pi templates would not drop in. Rejected.

**Review gate.**

- **(d) No review gate (chosen).** A skill reaches every conversation's system prompt without the user doing
  anything, so 2d gates it on review. A template does nothing until the user picks it. When the user sends it, the
  expanded text is the user's own message, shown in full in the transcript. A template the agent wrote under
  injection is a menu entry the user can see and ignore. The agent's `write` to `/files` still asks on a card (spec
  L350).
- (e) The skills review rule (hash, approve, `Changed since review`). That adds a Settings flow and a record per
  template, for a risk the user already sees. Rejected. The cost if wrong is under Decision 2.

**How the user picks one and passes arguments.**

- **(f) The `/` picker gets a Prompts section, and a chip holds the choice (chosen).** It works like 2d's skill
  chip (`ui/lib/composer.dart` L122–145). The text typed with the chip becomes the arguments, as `/name args` does
  upstream (`docs/prompt-templates.md` L27–49). JS expands it at admission with upstream's code.
- (g) Picking a template pastes its body into the text field for editing. That is transparent, but placeholders
  such as `${1:-default}` would show as raw syntax, so argument templates break. Rejected.
- (h) A form with one field per argument. `argument-hint` is free text (L21), so the fields cannot be derived from
  it. Rejected.

### 2. Markdown export

- **(a) A JS formatter over Durable's raw entries (chosen).** Rust calls a runtime function `exportMarkdown`. It pages
  `Conversation.entries()` (pi-durable 1.8.0 `dist/harness/types.d.ts` L897), the raw history that compaction never
  changes (README L784). It formats each entry the way the transcript shows it, reusing `ui-feed.ts`'s entry reading
  (`shapeEntry`) with export caps instead of the feed's display caps. Rust caps the text, stages it as a file, and
  Android saves or shares it. Node tests cover it, and changing it needs no Dart.
- (b) Dart, over the feed pages the UI already has (`entries_before`, `core/pidroid-core/src/agent.rs` L1038). Those
  entries are cut to UI caps, so long outputs would be lost, and every change needs an APK. Rejected.
- (c) An agent tool that writes the Markdown to `/files`, plus `device:share`. The user has to ask in chat and
  answer two cards. That makes export a model behavior when it should be a menu action. Rejected. The JS formatter
  can back such a tool later.

Upstream has no Markdown export. `/export` writes HTML or JSONL (`docs/sessions.md` L74, `docs/slash-commands.md`
L37–42). PiDroid follows upstream's HTML export for what it includes: thinking blocks shown, tool outputs
collapsed (`dist/core/export-html/template.js` L1363–1366, L1946–1947). The collapsed parts use `<details>`, which
GitHub-flavored Markdown renders.

### 3. Pi package import

- **(a) Extend Settings → Skills → Import (chosen).** `read_archive` (`core/pidroid-core/src/skills.rs` L762) learns
  to recognize a package: a gzip tarball whose top folder is `package/` (`npm pack`), or a zip with `package.json`
  at its root or in its one top folder. Then:
  - the existing `pi` manifest reading (`ext/manifest.rs` L89–100, split so it needs no `pidroid` key and no
    extension-name rule) finds the package's resources;
  - the existing resolver (`ext/skills.rs` L72 `extension_skills`: upstream's `collectPackageResources`,
    `dist/core/package-manager.js` L2016–2061) finds the skills;
  - a sibling resolver finds the prompts (`FILE_PATTERNS.prompts` `/\.md$/`, L90; conventional `prompts/` scanned
    recursively by `collectFiles`, L178–218, L479–487).
  The review screen lists every skill and prompt found, and the items it skips.
- (b) A separate "Pi packages" Settings page that records installed packages and updates them. That is a package
  manager (records, updates, removal by package) for what are, after import, ordinary user skills and prompts.
  Rejected (YAGNI). It can be added later on top of (a).
- (c) Fetching by name from the npm registry. That needs a new trusted egress path to `registry.npmjs.org`, outside
  the runtime's grants. Rejected for 2f: the user can download the `.tgz` in a browser.

## Design

### Prompt templates

**Format (upstream, unchanged).**

- A file is `/files/prompts/<name>.md`. Its name is the file name without `.md` (`prompt-templates.js` L123).
- Optional frontmatter holds `description` and `argument-hint`. Without a description, the first non-empty body
  line is used, cut to 60 characters plus `...` (L124–134).
- The body is the template. Substitutions are `$1`…, `$@`, `$ARGUMENTS`, `${N:-default}`, `${@:-default}`,
  `${@:N}` and `${@:N:L}`, with shell-like quoting of arguments (`docs/prompt-templates.md` L38–49). Substitution
  is not recursive (L74–75).
- PiDroid's limits: a name of 1–64 characters of `[A-Za-z0-9._-]` (the VFS segment rule; other files are skipped
  with a diagnostic), a file of at most 64 KiB, and at most 200 templates (the skills discovery cap). The name is
  case-sensitive, as upstream's is.

**Where it lives.**

- **JS, the `prompt-templates` built-in** (`runtime-js/src/builtins/prompt-templates/`). It ports the four functions
  above and lists `/files/prompts` through the `ExecutionEnv`, with the list cached and invalidated by
  `ExecutionEnv.watch`, as `skills` does. It adds no prompt section and no tool.
  - Entry function `templates()`: `[{name, description, argumentHint?}]`, sorted by name, plus diagnostics.
  - `submit(text, requestId, conversation, attachments, skill, template)` gains `template`. With one, the user
    message is `expandTemplate(content, text)`: upstream's `substituteArgs(content, parseCommandArgs(text))`.
  - **One PiDroid difference** (Decision 3): when the body has no argument placeholder and the typed text is not
    empty, the typed text is appended after a blank line. Upstream drops it (`expandPromptTemplate`, L268–282), which
    would lose what the user typed without telling them.
  - The expanded text is fixed at admission, like the skill block (`harness-adapter.ts` L719–752), and stored with
    entry data `{template: {name}}` beside `skill` and `attachments`.
  - With both a skill and a template, the skill block comes first and the expanded template follows it in the
    place of the skill's arguments. Upstream expands a skill command before a template (`agent-session.js`
    L1782–1784) but cannot combine the two in one message, since the skill block no longer starts with `/`; this
    order keeps upstream's precedence.
  - Errors: `NotFound: no prompt named <name>`; `LimitExceeded: the prompt expands to <n> bytes; at most 262144`.
- **Rust.**
  - `Agent::templates()` calls the runtime and caps the result: names checked against the rule above, descriptions
    and hints cut to 1024 and 200 characters, card-unsafe characters replaced, at most 200 entries.
  - `submit_skill` becomes a submit with `template: Option<&str>` (name syntax checked only; there is no record
    to check against).
  - New UI API: `ui_templates()`.
- **Flutter.**
  - The composer's Skills button becomes one `/` button (tooltip `Prompts and skills`). Typing `/` first in an empty
    composer opens the same sheet.
  - The sheet has two sections, **Prompts** then **Skills**. A prompt row shows the name, the description and the
    argument hint, inside `AgentContentFrame`.
  - Picking a prompt sets a chip `Prompt: <name>` and puts the argument hint in the text field's hint text. A
    prompt chip and a skill chip may both be set.
  - The transcript shows the expanded message as ordinary user text, with a small `Prompt: <name>` label above it
    from the entry data. Unlike a skill body, a template's text is the user's own message, so it is shown.
- **Agent docs.** `agent-docs/docs/prompt-templates.md` is adapted from upstream's `docs/prompt-templates.md`, with
  the path `/files/prompts/`, picking from the composer instead of typing `/name`, no project scope or trust, and
  no `/reload`. `README.md` links it.

**Copy.**

| Where | Text |
|---|---|
| Composer button tooltip | `Prompts and skills` |
| Sheet sections | `Prompts`, `Skills` |
| Empty Prompts section | `No prompts yet. Ask the agent to make one, or add a .md file to /files/prompts.` |
| Composer chip / delete tooltip | `Prompt: <name>` / `Remove prompt` |
| Transcript label | `Prompt: <name>` |
| Errors | as above |

### Markdown export

**Format.** One file, UTF-8, named `<title> <yyyy-mm-dd>.md`. The title is cleaned to file-safe characters and cut
to 60; without a title the name is `Conversation`.

```markdown
# <title>

Exported from PiDroid on <yyyy-mm-dd hh:mm>. Model: <model id>.

## You
<text>
*Prompt: <name>* · *Skill: <name>* · Attachments: `a.jpg`, `notes.pdf`   (only those that apply)

## PiDroid
<details><summary>Thinking</summary>

<thinking text>

</details>

<assistant text>

**Tool `web_fetch`** `https://example.com`  (the tool row's one-line summary)
<details><summary>Result</summary>

~~~
<output text, at most 16 KiB; then "[… <n> bytes not exported]">
~~~

</details>
```

- A skill invocation exports as its label and the typed text, not the skill body, as the transcript shows it.
- A `render_ui` result exports as `*Generated UI (not exported)*`. Images in results or attachments export as their
  names, never as bytes.
- A compaction summary exports as a collapsed `Summary of earlier turns` block where it sits. An assistant turn
  that ended `aborted` or `error` keeps its text and adds `*Stopped*` or `*Error: <text>*`.
- Thinking that the provider redacted exports as `*Thinking redacted*`.
- Code fences use `~~~`, longer than any run of `~` in the content, so output text cannot close the fence.

**Where it lives.**

- **JS:** `exportMarkdown(conversationId)` in a new `runtime-js/src/export-md.ts`, beside `ui-feed.ts`. It is runtime
  glue like `entriesBefore`, not an extension. It pages all entries in ascending order, 100 at a time. It returns
  `{title, markdown}` and stops with `LimitExceeded` past 8 MiB of output.
- **Rust:** `ui_export_markdown(conversation)`.
  - It checks the id, calls the runtime, re-checks the 8 MiB cap and cleans the file name.
  - It writes the text to a staging file `cache/export/<name>.md`, clearing that directory first, and returns the
    path and name.
  - It needs the runtime running. Otherwise it fails `NotRunning`, and the menu item shows `Starting…`.
- **Android (pigeon):**
  - `pickSaveTarget(mime, suggestedName)` generalizes `pickExportTarget`. `MainActivity.kt` L39 registers
    `CreateDocument("application/octet-stream")`; it gains a `text/markdown` contract.
  - `copyToTarget(uri, path)`.
  - `shareFile(path, mime)`: a chooser over a `FileProvider` URI, reusing `DeviceProvider`'s share-intent builder
    (`device/DeviceProvider.kt` L173) with the staging directory added to the provider's paths.
- **Flutter:** a conversation overflow menu in the shell's `AppBar` while a conversation is shown, with
  `Share as Markdown` and `Save as Markdown…`. A snackbar reports `Saved <name>`, or an error: Rust-worded codes (`invalid`, `not_running`, `limit`,
  `model_unavailable`) show their message, any other a fixed text.

**Security.**

- The file holds what the conversation holds: prompts, tool arguments and outputs, file contents. Secrets never
  enter the runtime (placeholders only, spec L393–401), so none can be exported.
- Where the file goes is the user's choice in Android's own UI, and the runtime cannot start an export. Upstream's
  warning applies (`docs/slash-commands.md` L42). The menu has no extra dialog for it.

### Pi package import

Controller calls C0–C5 ([Decisions for the owner](#decisions-for-the-owner)) set the rules in this section.

**Recognizing a package** (`read_archive` → `read_import`).

| Archive | Read as |
|---|---|
| zip with `SKILL.md` at the root or in its one top folder | one skill (2d, unchanged) |
| zip with `package.json` at the root or in its one top folder | Pi package |
| gzip tar (magic `1f 8b`) whose entries are all under `package/` | Pi package (`npm pack`) |
| anything else | `Not a skill or Pi package: <reason>` |

2d's single-skill import keeps its behavior, including refusing the whole archive on any rule. Everything below
applies to packages only.

**Whole-archive caps (C1).** Past any of these the package is refused. The package is also refused when nothing
importable is left (C2).

- At most 16 MiB compressed (`MAX_IMPORT_PACKAGE_BYTES`; single skills keep 8 MiB).
- At most 4096 entries.
- At most 64 MiB of entry content in all. For a tar this is counted as the gzip stream is read; for a zip it is
  counted over the declared sizes and then over the bytes actually read.
- `package.json` at most 1 MiB.

**Reading, in two passes over the in-memory archive.**

1. Read `package.json` and the list of entry paths and sizes. Paths outside the skill and prompt roots are
   ignored (C1): they are never extracted or read, and no path-segment, symlink or entry-type rule applies to them.
   A package may hold anything there (code, `dist/`, `node_modules/`).
2. Resolve the resources (below). Then read only the files under each resolved skill root and each resolved prompt
   file. Inside a root, 2d's archive rules apply per item:
   - entry names exactly as safe-normalized, segments `[A-Za-z0-9._-]`, no `.`/`..` and no absolute path;
   - no symlink, hard link or device entry (tar), no encrypted entry (zip);
   - sizes checked as declared and as read.
   An item that breaks a rule is skipped with a note (C2).

**Package identity (C1).** `name` and `version` from `package.json` are for display only. Any npm name is accepted,
scoped included, and `ext/manifest.rs`'s `is_name` does not apply. They are never used as a path. The review screen
shows them as untrusted text inside `AgentContentFrame`. The `pi` manifest reading is split from `parse_manifest`
(`ext/manifest.rs` L89–100), so it needs neither a `pidroid` key nor a valid extension name.

**Resolution (upstream's rules).** If `pi` lists any resource field, `pi.skills` and `pi.prompts` name exactly what
is imported (paths, globs, `!`/`+`/`-`). Otherwise the conventional `skills/` and `prompts/` directories are used.

- Skills come from 2d's resolver, generalized from a `Snapshot` to a path list.
- Prompts are `.md` files, scanned recursively, skipping names that start with `.` and `node_modules`
  (`collectFiles`).
- PiDroid's differences, as in `ext/skills.rs`:
  - a manifest entry that is outside the package, or that matches nothing, is shown on the screen as a note naming
    the entry; the other items stay importable (C2);
  - when two prompts in the package share a name, the first by path is kept and the other is skipped with a note.

**Skipped items (C2, C3).** Each skipped item is listed on the review screen with a reason Rust wrote, and it is
never imported.

- **Per item:**
  - a name that breaks the rule (skills: 2d's `validate_name`; prompts: the template name rule);
  - a name the user already has: their own, an earlier import, or a built-in (C0);
  - no description (skills);
  - text that is not UTF-8 (`SKILL.md`, a prompt);
  - a path or symlink rule broken inside its root;
  - over its size cap: `SKILL_RULES`, `SKILL.md` over 256 KiB (`MAX_REVIEW_TEXT_BYTES`), a prompt over 64 KiB.
- **Per package:** more than 32 skills or 32 prompts; more than 2 MiB of review text on the screen; a prompt that
  would take the user's templates past 200. Items are taken in path order until a limit is hit. The rest show
  `Not shown: the package has more than fits one review` (the 200 cap: `You have 200 prompts; delete some to import
  more`).

**Ignored parts, said so.** If the package has `pi.extensions`, an `extensions/` directory, `pi.themes` or a
`themes/` directory, the screen says `This package also has extensions or themes. PiDroid imports only its skills
and prompts.`

**Review screen.** This is 2d's import review, grown to a list.

- A header shows the package name and version.
- Then one block per importable skill: name, description, file list and the full `SKILL.md` text, as the 2d review
  screen shows one skill. Then one block per importable prompt: name and full text.
- Then the skipped items with their reasons.
- Everything is inside `AgentContentFrame`.
- Buttons: `Import` and `Not now`. With nothing importable the package is refused instead (C2).
- Every importable item is shown in full, because the caps above guarantee it, and every item is new (C0). So each
  imported skill is recorded as reviewed and `On`. No cut path and no `Needs review` state come from this import.

**Staging (C3, C5).** A staged package review holds only the items to import, already extracted, in memory; the
archive bytes are dropped after pass 2. Each review holds at most 32 skills × 4 MiB (`SKILL_RULES`) and 32 prompts ×
64 KiB, and C5 caps the extracted bytes of a package's importable items at **16 MiB**: past it the package is refused
(`The package is over 16 MiB of skills and prompts`). Staging keeps at most 8 reviews (2d's `MAX_STAGED_REVIEWS`,
oldest dropped), so the worst case is 8 × 16 MiB = **128 MiB** of memory.

**Writing (C4).**

- On **Import**, Rust re-checks the staging id (2d's staged review), then writes the items one by one in path
  order, skills first.
- Each item is written atomically through 2d's `replace_at`: a temporary directory or file, then a rename. A skill
  goes to `/files/skills/<name>/` and is recorded in `config/skills.json`; a prompt goes to
  `/files/prompts/<name>.md`.
- Each item's name is checked again just before its write. One that has appeared since the review fails with the
  C0 reason and is not written.
- There is no rollback. When one item fails, the items already written stay.
- The result lists each item as `Imported` or `Failed: <reason>`. The screen shows it and Settings → Skills
  refreshes.

**Copy.**

| Where | Text |
|---|---|
| Import button subtitle | `A skill (.zip, .skill) or a Pi package (.tgz, .zip)` |
| Screen title | `Import from <package name> <version>` |
| Sections | `Skills`, `Prompts`, `Skipped` |
| Name clash (C0) | `You already have a skill named <name>` / `You already have a prompt named <name>` / `Name taken by a built-in skill` |
| Other skip reasons | Rust's reason, e.g. `Not UTF-8: <path>`, `Over 256 KiB: SKILL.md`, `No description`, `<path>: symbolic link`, `pi.skills: <entry> is outside the package`, `pi.prompts: <entry> matches no prompt` |
| Over the package limits | `Not shown: the package has more than fits one review` |
| Ignored parts | as above |
| Result | `Imported` / `Failed: <reason>`, per item |
| Refusals | `Not a skill or Pi package: <reason>`; `This package has no skills or prompts PiDroid can import.`; whole-archive caps: `The package is over <cap>`; C5: `The package is over 16 MiB of skills and prompts` |

**Security.** Import adds no new kind of exposure.

- Skills go through the 2d review rule unchanged: each is shown in full before it is recorded. Prompts are
  user-triggered text (Approach 1(d)).
- Package code is never read, extracted, transpiled or run. Files outside the roots are not even extracted (C1).
- Archive parsing runs in Rust with the caps above, before the screen.
- An import never changes or deletes an existing skill or prompt (C0).
- Import stays a core-only trusted-UI action, and the agent has no route to it.

## Testing

- **Node (`npm test`).**
  - `prompt-templates.test.mjs`: parity with upstream through a `scripts/templates-parity.mjs`, as
    `skills-parity.mjs` does. Its cases are upstream's documented ones (quoting, apostrophes, unclosed quotes,
    escaped quotes, every substitution form, non-recursion), compared with pi-coding-agent 1.8.0's own
    `parseCommandArgs`/`substituteArgs`.
  - Also: discovery over a fake env (direct children only, bad names skipped, caps); the appended-text difference;
    skill plus template; the admission entry data.
  - `export-md.test.mjs`: golden files for a conversation with each entry kind (thinking, redacted thinking, tool
    call and result, a long output, `render_ui`, attachments, skill, prompt, compaction, aborted and error turns);
    the fence rule against content with `~~~`; the 8 MiB cap; paging past 100 entries.
- **Rust (focused `cargo nextest`).**
  - The template list caps and name check, and submit with a template.
  - `ui_export_markdown`: caps, file-name cleaning, staging cleared, `NotRunning` without a runtime.
  - Package reading: `.tgz` and `.zip` layouts; scoped and odd npm names shown, never used as a path;
    `pi.skills`/`pi.prompts` with globs and exclusions; conventional directories.
  - Whole-archive refusals: over 16 MiB compressed, 4096 entries or 64 MiB of content (a gzip bomb), more than
    16 MiB of importable items (C5), and nothing importable.
  - Files outside the roots, with hostile names, symlinks or device entries, are ignored and never read (C1).
  - Per-item skips: traversal, symlink, hard link or device entry inside a root; size lie; non-UTF-8; no
    description; bad name; existing, earlier-imported or built-in name (C0); entry outside the package or matching
    nothing (C2).
  - Limits: the 33rd skill, the 2 MiB review-text cap, the 200-template cap (C3).
  - Per-item writes: a failure part-way keeps the earlier items, and the result lists each (C4). Existing skills and
    prompts are never changed (C0).
- **Flutter widget tests.** The `/` sheet with both sections and empty states, the prompt chip and hint, both chips
  together, the transcript label, the conversation menu's two items, and the package review screen (skipped
  items with reasons, ignored-parts line, per-item result).
- **Emulator journeys.**
  - **J34:** the debug model writes `/files/prompts/j34.md` (Allow on the card); the user picks it from `/`, types
    an argument, sends; the transcript shows the expansion and the label.
  - **J35:** Save as Markdown to `TestDocumentsProvider`; the saved bytes start with the title heading and hold the
    tool row.
  - **J36:** import a fixture `.tgz` with one skill and one prompt; both appear (Settings → Skills `On`; the
    prompt in the `/` sheet).
  - The full `ui`/`all` run at phase end.

## Left to the planner

- Task split and order. Suggested: template port and parity; template list and submit (JS and Rust); composer
  sheet, chip, label and J34 (then the mid-phase run); export formatter; export Rust, Android and Flutter with J35;
  package reading and resolution; package review screen with J36; agent docs and spec text (§11 follow-ups and
  Appendix B rows, §7.7 L527 now reads `pi.skills` and `pi.prompts` on import); full run and records. That is
  9–10 tasks.
- Where `shapeEntry`'s caps become a parameter, and the export's exact one-line tool summary (reuse the fallback
  row's summary).
- Whether `pickExportTarget` is generalized or a sibling is added.
- The exact staged-review structure for a list. It is 2d's, keyed by one staging id for the whole package.
- Whether `ui_templates` waits for the runtime or answers empty while it starts.

## Decisions for the owner

Each was an open question. The phase proceeds on the decision as written.

1. **Scope: custom-provider settings deferred to 2g.**
   - **Question:** do all four follow-ups go in 2f?
   - **Decision:** no. Templates, export and package import are in 2f. The custom-provider UI goes to 2g, designed
     together with the backlog's "Several AI providers".
   - **Why:** it is the only one that changes security rules (bindings, origins, budget), the owner ranks those
     last, and it is half a feature without a per-conversation provider choice.
   - **Cost if wrong:** you wait one more phase to use a second provider.
2. **Templates are not reviewed like skills.**
   - **Question:** should a template be listed only after you approve its exact text?
   - **Decision:** no review gate. Any `.md` in `/files/prompts` is listed.
   - **Why:** a template acts only when you pick it, and what it sends is shown in full as your message. Skills are
     gated because they reach every conversation without your doing anything.
   - **Cost if wrong:** an injected template with a misleading name could send text you did not mean to send, though
     every side effect still asks on its card. Adding a gate later reuses `config/skills.json`'s hashing, about one
     task.
3. **Typed text with a template that has no placeholders is appended.**
   - **Question:** upstream silently drops the arguments when the template has no `$` placeholder. Do we too?
   - **Decision:** append them after a blank line. This is the only divergence from upstream's expansion.
   - **Why:** on a phone the chip and the text field look like "template plus my message", so dropping the text loses
     input without a word.
   - **Cost if wrong:** a template meant to ignore extra input gets it appended. Removing the rule is one line.
4. **Package import is from a file only, and includes prompts.**
   - **Question:** fetch from npm or git? Import only `pi.skills`, as the spec says?
   - **Decision:** file only (`.tgz` or `.zip`), and both `pi.skills` and `pi.prompts`.
   - **Why:** fetching needs a new trusted egress path. Prompts come almost free once templates exist, and packages are
     how Pi users share them.
   - **Cost if wrong:** you download the `.tgz` in a browser first. Prompt import is about a third of the import
     task's work.
5. **Name clashes on import: superseded by controller call C0 below.**
   - **Question:** what happens on a name clash with an existing user skill or prompt?
   - **Decision:** the first draft said replace. Controller call C0 overrides it: an import never replaces anything.
6. **Export contents.**
   - **Question:** what goes into the export?
   - **Decision:** the transcript as the app shows it: thinking and tool results collapsed in `<details>`, each tool
     output capped at 16 KiB, skill bodies and generated UI left out, images as names.
   - **Why:** this is upstream's HTML export choice, kept readable for sharing.
   - **Cost if wrong:** you may want full outputs or skill bodies. The caps are constants in `export-md.ts`.
7. **Export: both Share and Save.**
   - **Question:** offer share, save, or both?
   - **Decision:** both menu items.
   - **Why:** share reaches other apps, and save reaches Files and Drive folders the share sheet often lacks. Both
     reuse existing Android paths.
   - **Cost if wrong:** one menu item too many.
8. **No templates ship with the app.**
   - **Question:** should some starter templates be bundled?
   - **Decision:** none. The empty state says how to make one.
   - **Why:** YAGNI. Which quick actions you want is a product choice.
   - **Cost if wrong:** an empty Prompts section on first use. Bundling some later is a `/resources/prompts`
     directory and one discovery root.
9. **Template list and expansion in JS, not Rust.**
   - **Question:** should Rust read and expand templates?
   - **Decision:** JS reads and expands them, and Rust only caps the list.
   - **Why:** nothing about a template is a security decision, and you want to change behavior without Rust builds.
   - **Cost if wrong:** the Prompts list needs the runtime running (it is up whenever a conversation can be sent).

### Controller calls (builder check, 2026-12-05)

The controller made these calls on the builder check's questions. They bind the planner, and the owner reviews them
with the rest.

C0. **No import replaces anything the user has** (overrides draft decision 5).
   - **Question:** what happens to an imported skill or prompt whose name the user already has: their own, an earlier
     import, or a built-in?
   - **Decision:** it is not written. The review screen shows it as skipped: `You already have a skill named <name>`,
     `You already have a prompt named <name>` or `Name taken by a built-in skill`.
   - **Why:** an import must never destroy the user's work. It also removes the question of what state a replaced
     skill keeps: every imported item is new, recorded as reviewed and `On`.
   - **Cost if wrong:** to update a package's skill, you delete yours first and then import again.
C1. **Files outside the skill and prompt roots are ignored, and the package name is display-only.**
   - **Question:** which archive rules apply to a package's other files, and must its `name` pass the extension-name
     rule?
   - **Decision:**
     - Files outside the roots are never extracted or read, and no path-segment or symlink rule applies to them.
     - The whole archive keeps the entry-count and total-size caps (4096 entries, 64 MiB of content, 16 MiB
       compressed), and is refused past them.
     - Inside the roots, 2d's archive rules apply per item.
     - `name` and `version` are display-only: any npm name, scoped included, is accepted, never used as a path, and
       shown as untrusted text inside `AgentContentFrame`. `is_name` does not apply.
   - **Why:** real npm packages carry code and `node_modules` that PiDroid never uses. Refusing the package over
     those files would refuse most packages, and they matter only if read.
   - **Cost if wrong:** none for safety, since nothing outside the roots is read. A malformed archive is caught by
     the whole-archive caps.
C2. **A bad item is skipped with a note; the rest stay importable.**
   - **Question:** should one bad skill or prompt refuse the whole package?
   - **Decision:** no. Per-item failures show as skipped, with a reason Rust wrote:
     - name rule; built-in or existing name; no description;
     - non-UTF-8 text; path or symlink rule inside its root;
     - over its size cap; a manifest entry outside the package or matching nothing.
     The package is refused only when nothing importable remains, or on a whole-archive cap. 2d's single-skill import
     keeps refusing on any rule; only this path changes.
   - **Why:** packages often bundle many skills. One odd skill should not block the rest, and the screen says what was
     left out.
   - **Cost if wrong:** you might miss a skip note and expect a skill that never arrived. The result list repeats it.
C3. **Per-package caps.**
   - **Question:** how much can one package review hold?
   - **Decision:**
     - at most 32 skills and 32 prompts, and 2 MiB of review text across the screen;
     - items past either limit are skipped with `Not shown: the package has more than fits one review`;
     - per-item caps stay (256 KiB `SKILL.md`, 64 KiB prompt);
     - prompts that would take you past 200 templates are skipped with a note;
     - a skipped item is never imported;
     - staging keeps at most 8 reviews.
   - **Why:** every imported item must be shown in full on one screen, which is what makes the import a review.
   - **Bound that follows:** C5 below: at most 16 MiB of extracted items per staged review, 128 MiB for 8.
   - **Cost if wrong:** a very large package needs several imports of trimmed copies.
C4. **Per-item writes, no rollback.**
   - **Question:** if writing one item fails part-way through, what happens to the items already written?
   - **Decision:** each item is written atomically (temporary directory or file, then rename) and recorded. Items
     already written stay when a later one fails. The result lists each item as `Imported` or `Failed: <reason>`.
   - **Why:** every item is independent and new (C0), so a partial import leaves nothing inconsistent, and a
     rollback would add code for no gain.
   - **Cost if wrong:** after a failure you have part of a package. You can delete the imported items in Settings →
     Skills, or import again: items you already have are skipped (C0).
C5. **Staged package reviews stay in memory, capped at 16 MiB of extracted items** (controller call at plan time,
   2026-12-05; settles C3's open bound).
   - **Question:** C3 left 8 staged reviews of up to 64 MiB each (512 MiB). Keep staged items on disk under `cache/`,
     or cap them?
   - **Decision:** staged reviews keep their extracted items in memory, capped at 16 MiB of extracted item bytes per
     package. A package whose importable items (after per-item skips and the C3 limits) pass 16 MiB is refused with
     `The package is over 16 MiB of skills and prompts`. 8 staged reviews come to at most 128 MiB.
   - **Why:** simpler than on-disk staging (no files to clean up, nothing on disk the agent could race), and bounded.
   - **Cost if wrong:** a package with more than 16 MiB of skill content is refused; the user imports a trimmed copy.
