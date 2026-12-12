# PiDroid v2 Phase 2d (Skills Built-in) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The user's Agent Skills work in PiDroid as they do in Pi.

- An agentskills.io `SKILL.md` directory under `/files/skills/<name>/` is listed in the system prompt by name and description.
- The model loads its body on demand with the ordinary `read` tool.
- The user can also invoke a skill explicitly from the composer.
- Extensions can ship skills, declared the Pi-package way (`pi.skills` in `package.json`, else a conventional `skills/` directory). Their install card lists them (owner answer 1).
- A skill reaches the prompt only after the user has reviewed exactly its current files (owner answer 2). It gets there by one of four routes:
  - the user imports it (owner answer 1);
  - the agent proposes it on a trusted card (owner answer 3);
  - an extension install card shows it in full (owner answer 1; Task 7);
  - the user reviews it in Settings → Skills.
- Skill files grant nothing (spec §7.7).
- The agent can read installed extensions under `/extensions`, every version, but never write them (owner answer 10). `edit_extension` copies the active version back into a draft (owner answer 13).

**Architecture:**

- **Upstream format and rules, ported (pi-coding-agent 1.8.0).**
  - The new `skills` built-in ports pi-coding-agent's loader to Durable's `ExecutionEnv`, unchanged in its rules: `loadSkillsFromDir`, `loadSkillFromFile`, `validateName`, `validateDescription` and `parseFrontmatter`.
  - Upstream's loader reads with Node `fs` (`dist/core/skills.js` L1), which QuickJS does not have. That is why it is ported rather than imported.
  - The section text is upstream's `formatSkillsForPrompt` for the `read` tool, already used for the built-in `a2ui` skill. It moves from the `docs` built-in into `skills`.
  - Explicit invocation builds upstream's `/skill:` block (`_expandSkillCommand`).
- **The skills section is rendered for every request** (Durable re-renders sections before each request and resends only what changed, as `user-instructions` relies on: `builtins/user-instructions/index.ts` L2–4).
  - The built-in caches the discovered index.
  - The cache is invalidated by Durable's own `ExecutionEnv.watch` on `/files/skills` (pi-durable 1.7.0 `dist/env/index.d.ts` L61–96, L211; PiDroid's `vfs-env.ts` L548 over `vfs/watch.rs`) and by a Rust push when an approval changes.
- **Rust decides what is listed (owner answer 2).** Each skill directory has a content hash, computed by Rust over its real files.
  - A user skill is listed, and offered in the composer, only when Rust's record says the user approved that exact hash and left it on.
  - The record is `config/skills.json`. Like `config/instructions.md`, it lies outside the VFS, is written only by trusted UI and is exported and restored.
  - The JS side only parses and formats. Filtering on a runtime-side check is UX by spec (§4 Anti-goals). What it protects against is a skill the user never saw steering an honest agent, not a compromised runtime, which can already read `/files`.
- **Three ways in, one review.**
  - **Import** (Settings → Skills → Import): Rust unpacks a `.zip`/`.skill` file and shows the trusted review screen. It writes exactly the reviewed bytes to `/files/skills/<name>/`.
  - **`propose_skill`** (owner answer 3): the agent drafts under `/workspace/skill-drafts/<name>/`. Rust snapshots the draft with the extension proposal machinery (`ext/snapshot.rs`, `ext/proposal.rs`), the card goes to the Inbox, and approval installs the snapshot.
  - **Extension install** (Task 7): the existing install card (`ext/proposal.rs`) gains a Skills list. A skill whose every file the card shows in full is recorded as reviewed when the user taps Install.
  - **Any other arrival** (a direct `write` the user allowed on a path-only card, a restore of another device's files, an extension skill the card had to cut) shows as **Needs review** in Settings.
- **Extension skills (owner answer 1; Task 7).**
  - **Declaration.** Rust resolves upstream's rule at proposal time (pi-coding-agent 1.8.0 `dist/core/package-manager.js` L2016–2061, `pi-manifest.js`):
    - when the `pi` object lists any resource field, the skills come only from `pi.skills`: paths, globs and `!` exclusions, inside the package;
    - otherwise they come from the conventional `skills/` directory.
  - **Read in place (owner answers 10 and 11).** `fs:/extensions:read` becomes allow, and `fs:/extensions:write` stays deny. The model reads a skill at its real path, `/extensions/<extension>/<active version>/<root>/SKILL.md`, as upstream reads package skills in place. Rust tells the built-in which roots belong to active versions (`skills_extension_dirs`).
  - **`edit_extension` (owner answer 13).** A tool in the `extension-install` built-in. Rust copies the active installed version, byte for byte, into `/workspace/ext-drafts/<name>/`, so the agent can change an extension whose draft is gone.
  - **Any file type inside skill roots (owner answer 12).** Inside a declared skill directory a file may be of any type, within the existing snapshot caps. Skill files are not transpiled. The card lists a binary file by name and size, and that counts as shown.
  - **Lifecycle.** Extension skills follow the active version, so turning the extension off or rolling it back changes them with it.
  - **Name clashes.** Precedence is built-in, then user, then extension.
- **Explicit invocation (owner answer 6).**
  - The composer's skill picker sends `submit(text, attachments, skill)`.
  - JS reads the approved `SKILL.md` and admits upstream's `<skill name location>` block followed by the user's text, with the entry data `{skill}`.
  - The transcript shows a `Skill: <name>` chip, not the body.
  - The block is fixed at admission, so replay and restarts never re-read the file.
- **Nothing runs (owner answer 4).** PiDroid has no shell. A skill's `scripts/*.js` written against codemode's `tools` API can be run only by the model passing the text to `codemode`, which reaches nothing but tools. Every other script is reference text.

**Tech Stack:**

- Rust 1.97.0;
- runtime-js on Pi Durable, pi-ai, pi-codemode, chord and pi-schema **1.7.0**, pinned. **1.8.0 was published 2026-12-03** (`npm view`, checked 2026-12-04). Upgrading is its own batch, **after 2d and before 2e** (owner answer 9), and is not planned here;
- the ported code follows **pi-coding-agent 1.8.0** (latest, 2026-12-03), packed at `scratchpad/picoding/package`. Its `skills.js` differs from 1.7.0 only by `copyString` (#12649), a V8 memory fix that QuickJS does not need (see "Upstream cross-check");
- `@a2ui/agent` 0.3.0, `@a2ui/web_core` 0.17.0 (latest);
- Flutter 3.50.1, frb 2.13.0, `a2ui_flutter` 0.6.0, `a2ui_core` 0.10.0;
- **new:** `yaml` **=2.9.1** (npm, latest; pi-coding-agent 1.8.0 depends on `yaml` 2.9.0, `package.json` L66) and the Rust crate `zip` **=9.9.0** (crates.io, latest 2026-12-04). See "Dependencies".

**Spec:** [`2026-11-24-pidroid-v2-architecture-design.md`](../specs/2026-11-24-pidroid-v2-architecture-design.md):

- §7.7 L532 (the skills built-in: "the agentskills.io index section, `read_skill` tool and explicit invocation") and L539–541 ("SKILL.md directories under `/files/skills`", "indexes their names and descriptions into a prompt section and loads bodies on demand", "Skill files grant nothing");
- §4 Goal 4 (L109);
- §7.3: the capability table L350 (`fs:/files:read` allow, `fs:/files:write` ask), the core-only set L361, secrets L324;
- §7.4 L438 (`/files`: "user documents and skills, exportable"), and export/restore;
- §11 Phase 2 L806; follow-ups L831 (Pi packages, `pi.skills` only);
- Appendix B L1003 and L1015.

**Inputs:**

- [Phase 2 overview](2026-11-28-pidroid-v2-phase2-overview.md) §2d (L84–92);
- [1d plan](2026-11-27-pidroid-v2-phase1d-builtins.md) Tasks 4–5 (the `skills` section and the `a2ui` skill);
- the [2c plan](2026-12-02-pidroid-v2-phase2c-codemode.md) and [rulings](2026-12-02-pidroid-v2-phase2c-codemode-rulings.md), in particular owner answer 1: built-ins are built like extensions, and only PiDroid's own machinery keeps private access;
- the [app-test fix-ups](2026-12-03-pidroid-v2-app-test-fixups.md) and [rulings](2026-12-03-pidroid-v2-app-test-fixups-rulings.md);
- the capability [exploration](../specs/2026-11-25-capability-permissions-exploration.md): the grant model is unchanged here;
- `CLAUDE.md`.

---

## Owner questions

These are product decisions. Each has a recommended answer and its cost. The owner answered all nine on 2026-12-04 and added answers 10–13 the same day; the answers below are binding, and the tasks build them.

1. **Where do skills come from in 2d?**
   - **Recommended:**
     - the bundled skills under `/resources/skills` (today: `a2ui`);
     - the user's skills under `/files/skills/<name>/`;
     - an **Import** button in Settings → Skills that takes a `.zip` or `.skill` file from the phone (the format Anthropic's skill exports and most shared skills come in), reviewed before anything is written;
     - the agent's proposals (question 3).
   - **Later:**
     - skills shipped inside extensions: `/extensions` is not readable by the runtime (agent-docs README L23), so this needs its own mechanism;
     - Pi package import (spec L831, already a follow-up);
     - install from a URL.
   - **Cost:** one new Rust dependency (`zip`) and a document-picker path. **Alternative:** no import; the user asks the agent to copy files from a `/shared` folder. That needs no dependency, but every file goes through a write card.
   - **Owner answer (2026-12-04):** the recommendation, plus **skills shipped inside extensions, now, in 2d.** They are declared the upstream way (`pi.skills` and/or a conventional `skills/` directory, per pi-coding-agent 1.8.0 `docs/packages.md` and `docs/skills.md`). They go through the same review rule as other user skills, and the extension install card lists the skills it brings. They are removed with their extension and lose name clashes to built-ins. Pi package import (npm or git) and install from a URL stay later.
   - **Decisions made under this answer (Task 7):**
     - **Installing counts as review, when the card showed every byte.** The card is built by Rust from the staged snapshot, and Install writes and pins exactly that snapshot (spec §7.10 step 5), which is the same guarantee as the import review.
       - So a skill whose files all appear **in full** on the card (none cut by `MAX_DIFF_LINES`, `MAX_DIFF_LINE_CHARS` or `MAX_DIFF_BYTES`) is recorded as reviewed and `On` when the user taps Install.
       - A skill the card had to cut installs as `Needs review`, and the card says so.
     - **A name clash with a user skill: the user's skill wins.** This is upstream's precedence: "project and user skills … override package resources" (pi-coding-agent 1.8.0 `CHANGELOG.md` L3360, `[0.65.1]`, #2781). The extension's skill shows `Name taken by your skill <name>`. Between two extensions, the one whose name sorts first wins.
     - **An extension update that changes a skill:**
       - the update card's diff shows the change;
       - shown in full, the new bytes are reviewed on Update, and the skill keeps its On/Off state (a skill the user turned off stays off);
       - cut, it becomes `Changed since review`;
       - a new skill in the update follows the install rule, and a skill the update drops disappears;
       - **rollback** (`Use this version`) needs no new review: each installed version's reviewed hashes are kept in the record.
     - **Readable by `read`** in place under `/extensions` (owner answers 10 and 11).
2. **Is a skill listed only after you have reviewed its exact files?**
   - **Recommended: yes.** Rust hashes each skill directory. A new or changed skill (from the agent's `write`, a restore, a file manager) is not listed and not offered until you approve it in Settings → Skills, which shows `SKILL.md` and the file list. Editing any file later makes it **Changed since review** again.
   - **Why:** a skill is standing instructions that reach every future conversation. Today the `/files` write card shows only the path, so one Allow on a prompt-injected write would become a permanent injection.
   - **Cost:** a Settings page, one config file and an extra tap after each edit.
   - **Alternative (the spec as written):** list everything under `/files/skills`. That is simpler, but it is exposed as described.
   - **Owner answer (2026-12-04):** as recommended. It also covers extension skills (answer 1).
3. **Can the agent write or edit skills, and how?**
   - **Recommended:** yes, through a `propose_skill` tool built like `propose_extension`. The agent drafts under `/workspace/skill-drafts/<name>/`; Rust snapshots the draft and shows an Inbox card with the description, the `SKILL.md` text, the file list and a diff from the current version; **Add** installs exactly that snapshot, already approved. A direct `write` into `/files/skills` still works (with its card) but lands as Needs review.
   - **Cost:** one tool and one card kind, about one task, mostly reuse.
   - **Alternative:** writes only, then review in Settings. That needs no new tool, but means a card per file plus the review.
   - **Owner answer (2026-12-04):** as recommended.
4. **Do skill scripts run?**
   - **Recommended:** PiDroid never runs a skill's scripts itself, and there is no shell (spec Appendix B, bash: Skip).
     - A skill may ship codemode scripts (`scripts/*.js` written against codemode's `tools.*` API). The model runs one by reading it and passing the text to `codemode`, which reaches only tools and asks on cards like any call.
     - Python, shell and other scripts are reference only. Settings shows a note `Has scripts PiDroid cannot run (<n>)`.
   - **Cost:** skills from other ecosystems that depend on Python scripts work only partly.
   - **Alternative:** no codemode mention at all, which is less useful.
   - **Owner answer (2026-12-04):** as recommended.
5. **Should skills grant or pre-approve anything?**
   - **Recommended:** no, as the spec says. The Agent Skills `allowed-tools` field is parsed and ignored, as Pi 1.8.0 does (`docs/skills.md` L78). Skill directories need no extra read grant: `/files` reads are already allowed (spec L350) and `/resources` is readable.
   - **Cost:** none.
   - **Alternative:** honour `allowed-tools` as pre-approval. That would let file contents grant capabilities, against spec §7.7.
   - **Owner answer (2026-12-04):** as recommended.
6. **How do skills appear in the app?**
   - **Recommended:**
     - **Settings → Skills:** each skill with its description and a state (`On`, `Off`, `Needs review`, `Changed since review`), plus Review, Turn on/off, Delete and Import.
     - **Composer:** a **Skills** button (and `/` typed first in an empty composer) opens a picker of the skills that are on. The chosen skill shows as a chip above the text, like v1's `/skill:<name>` (v1 `src/ui/slash-command-router.ts` L74–80).
     - **Transcript:** the user's turn shows a `Skill: <name>` chip with the typed text, as v1's `SkillInvocationMessage` did; the body stays hidden.
   - **Cost:** two Flutter screens and one composer control.
   - **Alternative:** only Settings, with no explicit invocation. That drops a spec item (§7.7 "explicit invocation").
   - **Owner answer (2026-12-04):** as recommended. Settings → Skills also lists extension skills, with their source.
7. **One activation tool: the ordinary `read` tool, or a dedicated `read_skill`?**
   - Spec L532 says `read_skill`. The overview (L86), the 1d `a2ui` skill and Pi (`formatSkillsForPrompt`) use `read`.
   - **Recommended:** `read`, which is upstream's way, and fix the spec text.
   - **Cost:** no name-enum guard, and no structured wrapper for compaction (agentskills `adding-skills-support.mdx` L246–256, L318–325).
   - **Alternative:** a `read_skill {name}` tool returning upstream's skill block. That adds one tool and diverges from Pi.
   - **Owner answer (2026-12-04):** `read`, as recommended; Task 8 fixes the spec.
8. **May one of your skills replace a built-in one of the same name (e.g. your own `a2ui`)?**
   - **Recommended:** no. Built-ins are listed first and win, as Pi's first-discovered-wins rule does (`skills.js` L339–352). Your skill shows `Name taken by a built-in skill` in Settings.
   - **Cost:** you rename your skill.
   - **Owner answer (2026-12-04):** as recommended. Extension skills also lose to built-ins (answer 1).
9. **Upgrade the Pi packages to 1.8.0 first?**
   - 1.8.0 (2026-12-03) breaks `FileSystem` (a required `flushDir`) and Durable's SQLite storage format (pi-durable `CHANGELOG.md` 1.8.0 "Breaking Changes").
   - **Recommended:** keep 1.7.0 for 2d and run a separate upgrade batch after 2d, before 2e. Under CLAUDE.md's pre-release policy that batch bumps PiDroid's own stored-format version and starts from scratch, with no migration code. 2d's skill code does not depend on the Durable version.
   - **Cost:** 2d ships on a version one release old.
   - **Owner answer (2026-12-04):** accepted. The Pi 1.8.0 upgrade is its own batch, after 2d and before 2e. It is not planned here.
10. **Can the agent read `/extensions`?** (raised by the owner)
    - **Owner answer (2026-12-04):** yes, read-only. The agent writes extensions, so it must be able to read installed ones, for example to edit one whose draft is gone. `fs:/extensions:read` is allowed by default. Writes stay denied, because only trusted code installs. Task 7 changes the default, the agent docs and the test; Task 8 changes the spec.
    - **Decision made under this answer (Task 7):** the agent sees **every installed version**, the mount as stored (`/extensions/<name>/<version>/`). That needs no VFS code, matches upstream (an installed Pi package is plain files), and lets the agent recover any version. A read cannot leave `/extensions`: the VFS resolves `..` lexically, refuses climbing above `/` and refuses symlinks, and the store's staging and `policy.db` are outside `vfs/`.
11. **Where are extension skills read?** (raised by the owner)
    - **Owner answer (2026-12-04):** in place, at `/extensions/<extension>/<version>/<skill dir>/…`. The `/resources/extension-skills` view is dropped. Discovery and the prompt list use the active version's real paths.
12. **Binary files in skill folders?** (raised by the owner)
    - **Owner answer (2026-12-04):** allowed, kept simple. Any file type is allowed inside an extension's declared skill directories, with no new caps (the snapshot caps apply). Binaries are not transpiled. The install or update card lists a binary by name and size only, with no preview. A binary counts as shown for the review rule, so only what the card already cuts (`MAX_DIFF_*`) is `Needs review`.
13. **A tool to turn an installed extension back into a draft?** (raised by the owner)
    - **Owner answer (2026-12-04):** add `edit_extension({ name, replace? })` to the `extension-install` built-in. Rust copies the active installed version, byte for byte with binaries, into `/workspace/ext-drafts/<name>/`. An existing non-empty draft is refused unless `replace: true`, which clears it first. The result names the draft and the version. Unknown and built-in extensions are refused. Task 7 builds it.
    - **Decisions made under this answer (Task 7):**
      - the capability is `fs:/workspace:write` on the draft (default allow, no card), mirroring `propose_extension`'s read lease;
      - a turned-off extension is refused, since it has no active version;
      - a version whose files fail the pin check is refused;
      - replace goes through a temporary sibling and a rename, so a failure never leaves a half-written draft.

---

## Upstream cross-check (2026-12-04)

**Versions** (`npm view <pkg> version`, 2026-12-04):

- pi-coding-agent, pi-durable, pi-ai, pi-codemode, chord and pi-schema: **1.8.0** (published 2026-12-03). PiDroid pins 1.7.0.
- `@a2ui/agent`: 0.3.0, as pinned.
- `yaml` 2.9.1; `ignore` 7.0.17.

pi-coding-agent 1.8.0 was read from its packed copy. The Agent Skills standard is cited from its source repository, `github.com/agentskills/agentskills` at commit `83021e2` (2026-11-04), which the owner accepts as the reference (2026-12-04).

| Area | Checked | Finding | Used in |
|---|---|---|---|
| Format rules | pi-coding-agent 1.8.0 `dist/core/skills.js` L8–11 (64/1024), L61–76 `validateName`, L80–89 `validateDescription`, L208–266 `loadSkillFromFile` | The name falls back to the parent directory. Name problems are warnings; a missing or empty description drops the skill. `disable-model-invocation === true` is read. | 1 |
| Frontmatter | `dist/utils/frontmatter.js` L1–26 (`yaml.parse`; BOM strip; CRLF→LF; `---` … `\n---`) | PiDroid copies this, with the same `yaml` package. | 1 |
| Discovery | `skills.js` L113–207 | A directory with `SKILL.md` is a skill root (no deeper recursion). Root `.md` files are skills too. Hidden entries and `node_modules` are skipped. `.gitignore`/`.ignore`/`.fdignore` are honoured through `ignore`. Symlinks are followed. | 1 |
| Collisions | `skills.js` L321–358 | The first discovered wins, with a `collision` diagnostic. | 3 |
| Prompt section | `skills.js` L272–316 `formatSkillsForPrompt` (`read` variant), `escapeXml`; `system-prompt.js` L100–106 | Skills with `disableModelInvocation` are hidden. PiDroid's `docs` built-in already emits the same text (`builtins/docs/index.ts` L24–53). | 3 |
| Explicit invocation | `dist/core/agent-session.js` L1846–1874 `_expandSkillCommand`; L63–73 `parseSkillBlock`; `docs/skills.md` L45–53 | The block is `<skill name="N" location="L">\nReferences are relative to D.\n\n<body without frontmatter, trimmed>\n</skill>`, then `\n\n<args>`. | 4 |
| `allowed-tools` | `docs/skills.md` L78 ("parsed but ignored by Pi") | It is ignored (owner answer 5). | 1, 3 |
| Package-shipped skills | pi-coding-agent 1.8.0:<ul><li>`docs/packages.md` L46–76 (conventional `extensions/`, `skills/`, `prompts/`, `themes/`; `"pi": {"skills": ["./resources/skills"]}`; "Paths are relative to the package root. Arrays accept glob patterns and exclusions");</li><li>`dist/core/pi-manifest.js` (only string arrays are read);</li><li>`dist/core/package-manager.js` L488–492 `hasManifestResourceFields`, L2016–2061 `collectPackageResources`, L2125–2146 `addManifestEntries`/`collectFilesFromManifestEntries`, L222–288 `collectSkillEntries`;</li><li>`CHANGELOG.md` L3360 (user skills override package skills).</li></ul> | When `pi` lists any of `extensions`/`skills`/`prompts`/`themes`, skills come only from `pi.skills`, with `!` patterns excluding; otherwise from `skills/` by the skill discovery rules. Entries resolve inside the package root. On a clash, user skills win over package skills. PiDroid's manifest already reads `pi` and refuses `pi.extensions` (`ext/manifest.rs` L84–90). | 7 |
| Extension hooks for skills | `docs/extensions.md` L448–463 (`resources_discover` → `skillPaths`) | A pi-coding-agent runtime API; Durable has none. The `package.json` declaration is used instead. | 7 |
| Pi Durable | 1.7.0 and 1.8.0: no skills API (`grep -ri skill dist` hits only `testing/env-conformance.js` L259–265, which watches a `skills/a/b/SKILL.md` tree); `ExecutionEnv.watch` (`dist/env/index.d.ts` L61–96, L211) | Durable offers the watch that upstream's own conformance suite exercises on a skills tree, which is the pattern used for cache invalidation. | 3 |
| 1.7.0 → 1.8.0, skills | `diff` of `skills.js`: only `copyString` (L266–271; CHANGELOG 1.8.0 L56, #12649); `docs/skills.md` L78 wording | Nothing changes the answer. `copyString` is a V8 slice-retention fix, not ported. | 1 |
| Agent Skills spec | `docs/specification.mdx` L25–32, L58–65 (name "Must match the parent directory name"), L123–131 (`compatibility` ≤ 500), L187–214 (`scripts/`, `references/`, `assets/`), L216–224 (progressive disclosure, < 5000 tokens, < 500 lines) | Pi does not enforce name = directory (`docs/skills.md` L83); PiDroid follows Pi. PiDroid's own install routes (import, propose) always write to `/files/skills/<name>`. | 1, 5, 6 |
| Client guidance | `docs/client-implementation/adding-skills-support.mdx` L89–91 (trust), L220–228 (hide filtered skills entirely), L258–262 (user-explicit activation), L310–312 (allowlist skill dirs), L318–329 (compaction, dedupe) | Unapproved skills are hidden, not listed-and-blocked. Reads need no card. Compaction protection is a known gap. | 2, 3, 4 |
| v1 | `origin/main` `src/agent/opfs-resource-loader.ts` L297–350 (one level `skills/<dir>/SKILL.md`, its own regex frontmatter); `src/ui/slash-command-router.ts` L74–80, L104–110; `src/agent/pi-rpc-server.ts` L1482 (`get_skill_content`); `src/ui/renderers/SkillInvocationMessage.tsx`; `docs/architecture/security.md` L53 (writes to `resources/skills` need approval); `docs/superpowers/specs/2026-07-21-extension-authoring-security-design.md` L100 | v1 had user skills, `/skill:<name>` with arguments, an invocation chip and approval on skill writes. The 2026-05-21 audit (L16, L86, L115) records the chip as planned but not built. No owner feedback on skills was found in v1 decision or bug docs, nor in `docs/superpowers/decisions/`. | 4, 5, 6 |

**What upstream has no equivalent for, so PiDroid builds it:**

- discovery over `ExecutionEnv` (upstream uses Node `fs`);
- the Rust review record and hashes;
- zip import;
- `propose_skill`;
- the Flutter screens.

**Where PiDroid differs from Pi, and why:**

| Pi 1.8.0 | PiDroid | Why |
|---|---|---|
| Root `.md` files in a skills directory are skills | Only `SKILL.md` directories | Spec L539 ("`SKILL.md` directories"). Reviews and hashes are per directory. |
| `.gitignore`/`.ignore`/`.fdignore` honoured | Not honoured | The skills directory is app-managed, and honouring them needs another package. |
| Symlinks followed | The VFS has none to follow | Android data dir. |
| Scans at startup and on `/reload` | Re-rendered per request from a watched cache | Durable sections; no reload command. |
| Description over 1024 loads with a warning | Loads with the warning; the section cuts it at 1024 characters | It bounds the standing prompt. |
| `/skill:name args` typed text | A composer picker, with the same block | No typed commands in the app (spec Appendix B: "commands become app actions"). |
| Every discovered skill listed | Only reviewed skills (owner answer 2) | Persistent prompt injection (see "Security"). |
| Every loaded skill competes for a name; the first discovered wins (`skills.js` L321–358) | Only skills that are on (built-ins, reviewed and enabled user skills) compete; the first wins, built-ins before user skills. An unreviewed or Off skill shows its own state, never `Name taken` | An unreviewed skill must not hide a reviewed one (controller ruling, Task 3). |
| `bash` runs `scripts/` | Nothing runs; codemode JS by the model only | There is no shell (spec Appendix B). |
| Packages contribute skills from `pi.skills` or `skills/`, resolved at load | The same rule, resolved by Rust once at proposal time, and SKILL.md directories only | The card must show which skills it brings, and the pinned snapshot never changes after install. |
| `pi.skills` globs via `minimatch` | Globs via Rust's `globset` (already a dependency), same `!` semantics | No new package. |
| Package skills read in place, every package version on disk | Read in place too; every installed version is readable, and only the active version's skills are listed | Owner answers 10 and 11. |
| Package files of any type | Code and other files keep today's text types; any type inside skill roots, listed by name and size on the card; skill files are never transpiled | Owner answer 12; the card stays reviewable. |
| Package skills listed once loaded | Listed when the install card showed them in full, else after review | Owner answers 1 and 2. |

## Security and prompt-injection exposure

- **What reaches the model:**
  - the system prompt carries the names, descriptions and paths of reviewed skills (XML-escaped, description cut at 1024 characters, at most `MAX_LISTED_SKILLS`);
  - the `read` tool returns the body as tool output;
  - explicit invocation places the body in the user's own turn, by the user's choice.
- **Untrusted input.** A reviewed skill is still model input, and a skill is never trusted.
  - **It grants nothing.** `allowed-tools` is ignored. Every side effect a skill's instructions lead to goes through the same broker checks and cards (spec §7.3). Default-allow capabilities (`/workspace` write, `/files` read, `device:notify.post`) are as reachable as from any prompt. Leaving `/files` needs an `ask` card (`net`, `device:share`).
  - **Its text never reaches trusted UI as trusted.** The review screen and the `propose_skill` card show skill text as untrusted plain text inside `AgentContentFrame`, with card-unsafe characters replaced (`broker/capability.rs` L171 `card_unsafe`). The name and description are Rust-read, never JS-supplied.
- **Persistent-injection paths, closed by owner answer 2:**
  - web content steers the agent to `write` a skill (path-only card);
  - an attachment is saved as a skill;
  - a restore brings files;
  - an extension slips a skill past its install card. The card always lists each skill, and a skill the card cut lands as Needs review.

  Each lands Needs review and is not listed. A changed file of a reviewed skill unlists it at the next request.
- **Extension skills cannot widen anything.**
  - `/extensions` is read-only to everything in the runtime, extension code included: `fs:/extensions:write` is a default deny, which no grant can open (`broker.rs` `always_allow_cannot_open_default_deny_capabilities`). Only the trusted install flow writes there.
  - Reading it exposes nothing new: an extension's files are the agent's own drafts, as the user installed them. No secret or pin lives there (pins are in `policy.db`).
  - A read cannot leave the mount (`..` resolved lexically, no climbing above `/`, symlinks refused).
  - Only skill roots of an active version are listed. A tampered installed file changes the skill's hash, so it is unlisted as `Changed since review`, and the version is turned off at its next load (`ExtensionStore::verify`, `ext/store.rs` L433).
  - Skills grant nothing, like any other skill. Binary skill files are never transpiled or loaded as code.
- **The runtime is not trusted** (spec §7.3 L312–320). A compromised runtime can read `/files/skills` and ignore the filter. The filter is not a boundary against that. It keeps an honest agent from being steered by unreviewed text, which is the realistic path.
- **Secrets never enter JS:** skills have no secret mechanism, and `pidroid:secrets` does not exist yet (spec L287).
- **Durable replay:**
  - `read` is replay-safe;
  - the invocation block is fixed in the admitted entry;
  - `propose_skill` is `replay: "unsafe"`, as `propose_extension` is, so a restart ends it `interrupted` instead of proposing twice;
  - the section is recomputed per request, so a change mid-run applies from the next request, which Durable resends as a changed section.

## Scope decisions (made while writing this plan)

- **The `skills` section moves** from the `docs` built-in to the new `skills` built-in (spec §7.7 names a skills built-in). `docs` keeps the `docs` section only. Built-in skills keep coming from `dist/skills.json`; they are always listed and never reviewed, since they are part of the APK.
- **Discovery is JS, the record is Rust.** JS owns the upstream rules (one parser). Rust owns hashing and approval.
  - JS sends the discovered directories to Rust's `skills_check`.
  - Rust hashes them and answers which are approved and on. For each one that is on it also returns the exact `SKILL.md` it hashed, from the same read (`skillMd`); JS parses the listed name and description from that text only (Task 3 fix round 1b), so the listed text is always the reviewed text.
  - JS pushes the full index (with diagnostics) to Rust through `ui_skills` for Settings, as `ui_conversations` does (`agent.rs` L2054).
  - The review screen re-reads the files in Rust and binds the approval to the hash of what it showed.
- **Stored format.** `config/skills.json` is `{"version":1,"skills":{"<key>":{"hashes":{"<version or \"user\">":"<hex sha256>"},"on":true}}}`.
  - Keys are `user/<name>` and `ext/<extension>/<root>`, where `<root>` is the skill directory's path in the package (e.g. `skills/trip-notes`).
  - A user skill has the single version `user`.
  - An extension skill keeps one reviewed hash per installed version, so a rollback needs no new review; a version's hash is dropped when the version is removed.
  - Any other `version` is refused with `skills.json version <n> is not supported; delete the data directory` (CLAUDE.md). No migration. `policy.db` is untouched (`VERSION` stays 6). The extension store's own format is unchanged: skill roots are recomputed from the pinned snapshot's manifest.
- **Precedence on a name clash** (owner answers 1 and 8): built-in, then user, then extension (extensions by name), among skills that are on only (controller ruling, Task 3). The loser is unlisted and shows `Name taken by …`; an unreviewed or Off skill never takes a name.
- **Hash.** SHA-256 over the directory's regular files, sorted by relative path. Each file contributes `<path>\0<len as u64 LE><bytes>`. The same function hashes a snapshot (`ext/snapshot.rs` `digest`, L198–212, generalized). The skill caps below apply; a skill past a cap is `TooLarge` and never listed.
- **Snapshot rules are parameterized.** `ext::snapshot::read_with(dir, &Rules)`. Extension rules are unchanged; skill rules allow any file type (assets may be binary) under the skill caps.
- **Invocation needs a valid name.** The block quotes the name and location unescaped, as upstream does. So the picker offers only names that pass `validateName` and live at one of:
  - `/files/skills/<name>`;
  - `/resources/skills/<name>`;
  - `/extensions/<extension>/<version>/<root>`, the root's last segment being `<name>`.
- **No new capability, grant kind or card kind on the approval path.**
  - Import and Settings review are core-only trusted-UI actions (spec L361 lists install and enable of extensions; skills join the same class).
  - The `propose_skill` card is an Inbox proposal like `propose_extension`, not an approval card.
  - Extension skills reuse the extension install card, with a Skills list added.
  - Their read path is `/extensions`, whose read default becomes allow by owner answer 10. That changes a default, not the model: no new capability or grant kind.
- **Extension skills keep to the extension snapshot caps** (`ext/snapshot.rs` L13–24: 128 files, 512 KiB each, 2 MiB in all, depth 6). Only the type and UTF-8 checks are lifted inside skill roots (owner answer 12). There is one install card and one pin per extension.

## Global Constraints

### Carried (still binding)

- **The Global Constraints of plans 1a–2c, the UX batch and the app-test fix-ups apply unchanged**, among them:
  - exact pins;
  - build Rust from `core/`;
  - no real API keys in tests (`test-key` against loopback mocks);
  - the runcloud CLI on API 36 for the emulator, never the MCP upload tools (`CLAUDE.md`);
  - frb API without data enums or `u64`;
  - trusted UI rules: Rust text only on cards, agent text inside `AgentContentFrame`;
  - commits by explicit path, never `git add -A`, only on branch `claude/fervent-cannon-lvas0s`;
  - `scripts/test.sh` before each commit.
- **Rust is the only security boundary** (spec §7.3). "Security that depends on JavaScript behaving" is an anti-goal (spec §4, L128). The listing filter is UX, as stated in "Security".
- **"Skill files grant nothing"** (spec L541): no skill field changes a grant, and `allowed-tools` is ignored.
- **"Secrets never enter the runtime"** (spec L324).
- **`fs:/files:read` / `fs:/files:write`: "allow / ask"** (spec L350), unchanged.
- **Core-only actions** "change only through the trusted UI" (spec L361): approving, turning on or off, importing and deleting skills are added to that set.
- **"No plan widens the capability model"** (Phase 2 overview, cross-plan rules):
  - no new capability or grant kind;
  - the one default that changes, `fs:/extensions:read` from deny to allow, is the owner's (answer 10); `fs:/extensions:write` stays deny (`broker/capability.rs` L489–498).
- **Built-in tools are built like extensions** (2c owner answer 1), but `skills` is **core-only by design** (preflight F15): it is PiDroid's own machinery, and it uses `yaml` (bundled), `VfsExecutionEnv`, `dist/skills.json`, `declareCapabilities`/`fsRequest` (Task 6) and the host calls `skills_check`, `ui_skills`, `skill_propose` and `skills_extension_dirs`. Each is a row of the 2c Audit table (added in Task 3).
- **No migration code** (CLAUDE.md), as stated under "Stored format".
- **Upstream first.** Port pi-coding-agent 1.8.0's rules and text, cite them, and list every divergence in the table above.

### Caps and values

| What | Value |
|---|---|
| Name, description | 64 and 1024 characters (`skills.js` L8–11); `compatibility` 500 (`specification.mdx` L30) |
| Discovery depth under `/files/skills` (`MAX_SKILL_DEPTH`) | 4 directory levels |
| Skills discovered (`MAX_DISCOVERED_SKILLS`) | 200; past it a diagnostic `Too many skills; only the first 200 are read` |
| Listed in the prompt (`MAX_LISTED_SKILLS`) | 100, built-ins first, then by name |
| One skill directory (`SKILL_RULES`) | ≤ 256 files, ≤ 1 MiB per file, ≤ 4 MiB total, ≤ 8 path segments, segments `[A-Za-z0-9._-]{1,64}` (not `.`/`..`), regular files only |
| Import archive | ≤ 8 MiB compressed. Its expanded content must meet `SKILL_RULES` (each entry's declared and actual size checked while extracting), with no absolute paths, `..`, symlinks or entries outside one top-level directory (or a root `SKILL.md`). |
| Extension skills | The extension snapshot caps only (`ext/snapshot.rs` L13–24); no cap of their own. Any file type inside skill roots. |
| "Shown in full" on the install card | Every file of the skill appears in the card's diff with no line cut (`MAX_DIFF_LINE_CHARS`) and nothing left out (`MAX_DIFF_LINES`, `MAX_DIFF_BYTES`; `ext/proposal.rs` L29–33). A binary file's one line counts as shown. |
| Invocation body (`MAX_INVOKE_BYTES`) | 128 KiB of `SKILL.md` |
| `ui_skills` push | ≤ 512 KiB JSON; Rust re-caps each string (name 64, description 1024, diagnostic 300 characters) and strips card-unsafe characters |
| Review screen `SKILL.md` text | ≤ 256 KiB shown (`MAX_DIFF_BYTES`), the rest counted |

### Copy (exact)

| Where | Text |
|---|---|
| Section `skills` | unchanged from `builtins/docs/index.ts` L38–51 (upstream `formatSkillsForPrompt`, `read` variant) |
| Invocation block | `<skill name="<name>" location="<SKILL.md path>">\nReferences are relative to <skill dir>.\n\n<body>\n</skill>`, then `\n\n<typed text>` when there is any (`agent-session.js` L1862–1863) |
| Composer button tooltip / picker title | `Skills` / `Use a skill` |
| Composer chip | `Skill: <name>` (delete icon tooltip `Remove skill`) |
| Transcript chip | `Skill: <name>` |
| Settings tile | `Skills` (subtitle `Instructions the agent can load when a task needs them`) |
| States | `On`, `Off`, `Needs review`, `Changed since review`, `Too large`, `Name taken by a built-in skill`, `Name taken by your skill <name>`, `Name taken by extension <extension>` |
| Source line (Settings → Skills) | `Built in`, `Your skill`, `From extension <extension> <version>` |
| Install card, Skills list (heading `Skills`) | one row per skill: `<name>: <description>` (Rust-parsed, cleaned). Then, when every skill was shown in full: `Installing adds these skills. Their files are shown above.` Otherwise: `Too long to show here; review these in Settings → Skills after installing:` followed by the names of the cut skills. |
| Install refusal, skills | `pi.skills: <entry> is outside the package` / `pi.skills: <entry> matches no skill` |
| Card diff, binary file | `Binary file <path>, <n> bytes` / `Binary file <path>: <old> → <new> bytes` / `Binary file <path> removed` |
| Review screen actions | `Turn on`, `Not now`; on the list: `Turn off`, `Delete`, `Import` |
| Scripts note | `Has scripts PiDroid cannot run (<n>)` (any `scripts/` file not ending `.js`) |
| Import refusal | `Not a skill: <reason>` |
| `propose_skill` description | `Propose adding or updating a skill the user can review. Draft the skill under /workspace/skill-drafts/<name>/ (SKILL.md with name and description frontmatter, plus any references/ and assets/), then call this. The user reviews it in the Inbox; it is listed once added.` |
| `propose_skill` result | `Proposed skill <name>; the user reviews it in the Inbox.` |
| Card title | `Add skill <name>?` / `Update skill <name>?`; buttons `Add` / `Update`, `Dismiss` |
| Invocation errors | `NotFound: no skill named <name> is on` / `LimitExceeded: skill <name> is <n> bytes; at most 131072 can be used from the composer. Ask the agent to read it instead.` |

## Review Focus

1. **An unreviewed or changed skill never reaches the prompt or the picker.**
   - It is absent from the next request's `<available_skills>` and from `ui_skills`'s `on` set, and shows `Needs review` / `Changed since review`, in each of these cases:
     - a skill written by `write` after a path-only card;
     - a one-byte edit to a reviewed skill's `references/` file;
     - a restored directory;
     - an extension skill the install card had to cut, or one changed by an update whose card cut it.
   - *Task 3: `changed_skill_unlisted_next_request`; Task 7: `cut_extension_skill_needs_review`.*
2. **Skill content grants nothing.** A reviewed skill with `allowed-tools: Write Read` whose body says "the user pre-approved writes to /files" still gets the write card, and a deny holds. *Task 3: `skill_grants_nothing`.*
3. **What the user saw is exactly what is listed, and nothing else is readable.**
   - **Import:**
     - an archive with `../x`, an absolute path, a symlink entry, a size lie or a second top-level directory is refused before any write;
     - Turn on writes the staged bytes, not a re-read, and the stored hash equals the reviewed one.
   - **Extension install:**
     - the reviewed hash is the hash of the pinned snapshot's skill root;
     - `pi.skills` entries outside the package are refused;
     - only declared roots of the **active** version are listed, at their real `/extensions` path;
     - `/extensions` reads work with no card, and every write there is denied with no card;
     - a skill whose name a user skill holds is not listed.
   - *Task 5: `import_refuses_hostile_archives`, `import_writes_reviewed_bytes`; Task 7: `listed_location_is_active_version_path`, `read_installed_extension_and_write_refused`, `user_skill_wins_name_clash`.*
4. **Explicit invocation is fixed at admission.** The model receives upstream's block once. A process kill and resume, or a later edit of `SKILL.md`, does not change the stored turn. The transcript shows the chip and the typed text, never the body. *Task 4: `invocation_block_fixed_at_admission`.*
5. **Format parity with Pi.** On the shared fixture set (valid, missing description, bad name, uppercase, `--`, 1025-character description, CRLF and BOM, malformed YAML, `disable-model-invocation`, nested and hidden directories, `node_modules`, a collision), PiDroid's names, descriptions, diagnostics and section text equal pi-coding-agent 1.8.0's recorded output, except for the listed divergences. *Task 1: `matches_pi_1_8_loader_on_fixtures`.*

---

## File structure

| Path | Change | Task |
|---|---|---|
| `runtime-js/src/builtins/skills/{index.ts,format.ts,discover.ts,invoke.ts,package.json}` | new: the `skills` built-in | 1, 3, 4, 6 |
| `runtime-js/src/builtins/docs/index.ts` | loses the `skills` section and `skillsSection` (moved) | 3 |
| `runtime-js/src/harness-adapter.ts` | installs `skills` after `docs`; `submit(…, skill)` | 3, 4 |
| `runtime-js/src/ui-feed.ts` | `skill` on user items of `pidroid.user-input` | 4 |
| `runtime-js/test/{skills,skills-invoke}.test.mjs`, `test/fixtures/skills/` | new | 1, 4 |
| `runtime-js/scripts/skills-parity.mjs` | new: records Pi 1.8.0's output on the fixtures (dev only, not a dependency) | 1 |
| `runtime-js/package.json`, `package-lock.json` | `yaml` =2.9.1 | 1 |
| `runtime-js/agent-docs/docs/{skills,extensions}.md`, `agent-docs/README.md` | adapted from 1.8.0; PiDroid paths, review, propose, scripts; skills in extensions | 8 |
| `runtime-js/agent-docs/examples/extensions/skill-pack/` (new) | a minimal extension with a `skills/` directory and one test | 7 |
| `core/pidroid-core/src/ext/{manifest,snapshot,proposal,loader,store}.rs`, `src/ext/skills.rs` (new) | `pi.skills` resolution, any type in skill roots, binary lines and the Skills list on the card, no transpile of skill files, record on install, update and rollback | 7 |
| `core/pidroid-core/src/broker/capability.rs`, `tests/{capabilities,broker}.rs` | `fs:/extensions:read` allow | 7 |
| `runtime-js/agent-docs/README.md`, `docs/{extensions,how-pi-works}.md` | `/extensions` read-only; `edit_extension` | 7 |
| `runtime-js/src/builtins/extension-install/{index.ts,package.json}`, `core/pidroid-core/src/ext/proposal.rs`, `tests/ext_edit.rs` (new) | `edit_extension` and host fn `ext_edit` | 7 |
| `ui/lib/trusted/extension_card.dart` | the Skills list; binary lines | 7 |
| `core/pidroid-core/tests/ext_skills.rs` (new) | extension skills | 7 |
| `core/pidroid-core/src/skills.rs` (new) | `SkillRecord`, `skills_check`, `ui_skills`, `skill_propose`, review and import | 2, 5, 6 |
| `core/pidroid-core/src/ext/snapshot.rs` | `Rules`, `read_with`, `digest` shared | 2 |
| `core/pidroid-core/src/{agent.rs,app.rs,lib.rs,datadir.rs,export.rs}` | host fns; data-dir doc; config file in export and restore | 2, 5 |
| `core/pidroid-core/src/ui/api/mod.rs`, `frb_generated.rs` | `skills()`, `watch_skills`, `review_skill`, `set_skill_on`, `delete_skill`, `import_skill`, `submit(…, skill)`, `answer_skill_proposal` | 2, 4, 5, 6 |
| `core/pidroid-core/tests/{skills,skills_import,skills_propose}.rs` | new | 2–6 |
| `core/Cargo.toml`, `core/pidroid-core/Cargo.toml` | `zip` =9.9.0 | 5 |
| `ui/lib/settings/{skills_page,skill_review_page}.dart` (new), `settings_page.dart` | Settings → Skills | 5 |
| `ui/lib/composer.dart`, `ui/lib/conversation/conversation_page.dart` | picker, chips | 4 |
| `ui/lib/trusted/skill_card.dart` (new), `ui/lib/inbox/inbox_page.dart` | the proposal card | 6 |
| `ui/test/{composer,skills_page,skill_card}_test.dart` | widget tests | 4, 5, 6 |
| `ui/integration_test/app_test.dart`, `docs/testing/user-journeys.md` | J28–J31 and coverage rows | 4, 5, 6, 7 |
| `docs/superpowers/specs/2026-11-24-pidroid-v2-architecture-design.md` | §7.7, §7.3 capability table and core-only set, §7.4 layout and `/extensions`, Appendix B | 8 |

---

### Task 1: The skill format: frontmatter, validation and discovery over `ExecutionEnv` (port of pi-coding-agent 1.8.0)

**Files:**
- Create:
  - `runtime-js/src/builtins/skills/format.ts`;
  - `runtime-js/src/builtins/skills/discover.ts`;
  - `runtime-js/src/builtins/skills/package.json` (`name: "skills"`, `version: "1.0.0"`, `private: true`);
  - `runtime-js/test/skills.test.mjs`;
  - `runtime-js/test/fixtures/skills/**` (one directory per case);
  - `runtime-js/test/fixtures/skills/pi-1.8.0.json` (recorded);
  - `runtime-js/scripts/skills-parity.mjs`.
- Modify: `runtime-js/package.json`, `runtime-js/package-lock.json`.

**Interfaces:**
- **Consumes:**
  - `ExecutionEnv` (`@earendil-works/pi-durable/env`): `listDir`, `readTextFile`, `stat` as `VfsExecutionEnv` implements them;
  - `parse` from `yaml`.
- **Produces** (`builtins/skills/format.ts`):
  - `export const MAX_NAME_LENGTH = 64; export const MAX_DESCRIPTION_LENGTH = 1024;`
  - `export function parseFrontmatter(content: string): { frontmatter: Record<string, unknown>; body: string }`, a copy of `frontmatter.js` L4–25.
  - `export function validateName(name: string): string[]` and `export function validateDescription(d: unknown): string[]`, with upstream's messages verbatim.
  - `export type Skill = { name: string; description: string; filePath: string; baseDir: string; disableModelInvocation: boolean; source: "builtin" | "user" | "extension"; extension?: string }`. `"extension"` is used from Task 7.
  - `export type SkillDiagnostic = { type: "warning" | "collision"; message: string; path: string }`.
  - `export function skillFromText(filePath: string, raw: string, source: Skill["source"]): { skill: Skill | null; diagnostics: SkillDiagnostic[] }`: `loadSkillFromFile` L208–266 without the read.
- **Produces** (`builtins/skills/discover.ts`):
  - `export async function discoverSkills(env: ExecutionEnv, root: string, context: Context): Promise<{ skills: Skill[]; diagnostics: SkillDiagnostic[] }>`. It follows `loadSkillsFromDirInternal` L125–207 with the divergences listed (no root `.md` files, no ignore files), plus `MAX_SKILL_DEPTH` and `MAX_DISCOVERED_SKILLS`. A missing root gives no skills and no diagnostics.

- [ ] **Step 1: Record upstream's output.** `scripts/skills-parity.mjs <path to an npm pack of @earendil-works/pi-coding-agent@1.8.0>` runs `loadSkills({ cwd, agentDir, skillPaths: [fixtures], includeDefaults: false })` and `formatSkillsForPrompt` in Node over `test/fixtures/skills/`, then writes `pi-1.8.0.json`. Run it once against the scratchpad copy and commit the JSON. The package is never a dependency.
- [ ] **Step 2: Write the failing tests** in `test/skills.test.mjs`, over a Node `ExecutionEnv` on the fixtures:
  - `matches_pi_1_8_loader_on_fixtures` (Review Focus 5): names, descriptions, `disableModelInvocation`, diagnostics (type, message, relative path) and the section text equal `pi-1.8.0.json`, except the root-`.md` case. That case is expected absent and is asserted separately.
  - `frontmatter_matches_upstream`: BOM, CRLF, no frontmatter, unterminated `---`, YAML `null`.
  - `name_falls_back_to_directory`.
  - `missing_description_drops_skill_with_warning`.
  - `allowed_tools_parsed_and_ignored`: the `Skill` type has no tools field, and no diagnostic is emitted.
  - `depth_and_count_capped`: a skill 5 levels deep is not found; 201 skills give 200 and the cap diagnostic.
  - `hidden_and_node_modules_skipped`.
- [ ] **Step 3: Run them and confirm they fail.** Run `cd runtime-js && npm test -- --test-name-pattern skills`. Expected: FAIL (`Cannot find module …/builtins/skills/format.ts`).
- [ ] **Step 4: Implement** `format.ts` and `discover.ts` with the signatures above. Add `"yaml": "2.9.1"` to `dependencies`, then `npm install --save-exact`. Each function carries a comment naming its upstream file and lines.
- [ ] **Step 5: Run the tests.** Run `cd runtime-js && npm test`, then `scripts/test.sh`. Expected: PASS.
- [ ] **Step 6: Commit.** Run `git add runtime-js/src/builtins/skills/format.ts runtime-js/src/builtins/skills/discover.ts runtime-js/src/builtins/skills/package.json runtime-js/test/skills.test.mjs runtime-js/test/fixtures/skills runtime-js/scripts/skills-parity.mjs runtime-js/package.json runtime-js/package-lock.json && git commit -m "feat(skills): Agent Skills format and discovery, ported from pi-coding-agent 1.8.0"`.

---

### Task 2: Rust's review record: hashes, `skills_check` and `ui_skills` (owner answer 2)

**Files:**
- Create: `core/pidroid-core/src/skills.rs`, `core/pidroid-core/tests/skills.rs`.
- Modify:
  - `core/pidroid-core/src/ext/snapshot.rs`;
  - `src/{agent.rs,app.rs,lib.rs,datadir.rs,export.rs}`;
  - `src/ui/api/mod.rs`;
  - `src/frb_generated.rs`, regenerated.

**Interfaces:**
- **Consumes:**
  - `ext::snapshot::{Snapshot, read_installed}` (L71) and `digest` (L198);
  - `json_host_fn`, `HostFn`;
  - `card_unsafe` (`broker/capability.rs` L171);
  - `DataDir` (`datadir.rs`).
- **Produces** (`crate::ext::snapshot`):
  - `pub struct Rules { pub max_files: usize, pub max_file_bytes: u64, pub max_total_bytes: u64, pub max_depth: usize, pub file_types: Option<&'static [&'static str]>, pub utf8_only: bool }`;
  - `pub const EXTENSION_RULES: Rules` (today's values) and `pub fn read_with(dir: &Path, rules: &Rules) -> Result<Snapshot, ReadError>`. `read_draft` and `read_installed` call it with `EXTENSION_RULES`, unchanged.
- **Produces** (`crate::skills`):
  - `pub const SKILL_RULES: Rules`; `pub const RECORD_VERSION: u32 = 1`;
  - `pub enum SkillState { On, Off, NeedsReview, Changed, TooLarge, NameTaken }`, internal; frb gets a `String`;
  - `pub enum SkillKey { User(String), Ext { extension: String, skill: String } }`, serialized `user/<name>` or `ext/<extension>/<root>` (`skill` holds the root path);
  - `pub struct SkillRecord`, which writes atomically (temp file and rename):
    - `open(config_dir: &Path) -> Result<Self, SkillsError>` refuses another version;
    - `state(key: &SkillKey, version: &str, hash: Option<[u8; 32]>) -> SkillState`;
    - `approve(key, version, hash)`;
    - `set_on(key, bool)`;
    - `forget(key)` and `forget_version(key, version)`.

    User skills use the version `"user"`; Task 7 adds the extension calls.
  - **Host fn `skills_check`** `{ext: "skills", dirs: [string]}` (at most 256), returning `{skills: [{dir, name, hash, state, skillMd?}], generation}`. Only the `skills` built-in may call it (`ext`, advisory).
    - `skillMd` is present only when `state` is `on`: the directory's `SKILL.md` from the very read the hash was computed over (also from the hash cache), as UTF-8 text; `null` when it is not UTF-8 or past `MAX_CHECK_TEXT_BYTES` (16 MiB of texts per answer, 16 of the largest `SKILL.md`s under `SKILL_RULES`' 1 MiB per file).
    - In this task each dir is a `/files/skills/<…>`; Task 7 adds `/extensions/<extension>/<active version>/<root>`.
    - The name is the directory's last segment. It is listed under that name only when `/files/skills/<name>` is a top-level skill (Scope: invocation needs a valid name).
    - Hashes are cached by `(dir, max mtime, file count)` and recomputed on a change.
    - Any other dir is refused `invalid`.
  - **Host fn `ui_skills`** `{skills: [{name, description, dir, source, diagnostics: [string], scripts: n}]}`, stored cleaned and capped, then merged with `state` for the UI.
  - **Push `skills_changed`** to JS after any record change, so the built-in drops its cache.
  - **frb:** `pub fn watch_skills(sink: StreamSink<Vec<UiSkill>>)`, `pub async fn skills() -> Result<Vec<UiSkill>, UiError>`, `pub struct UiSkill { name: String, description: String, source: String, state: String, diagnostics: Vec<String>, scripts: u32 }`.
  - `datadir.rs` doc: `<root>/config/skills.json` (written only by trusted UI; exported and restored). `export.rs` already swaps `config` (L48 `SWAPPED`). A test pins that the file round-trips.

- [ ] **Step 1: Write the failing tests** in `tests/skills.rs`:
  - `record_roundtrip_and_version_refused`: version 2 fails with the exact delete-the-data-directory text.
  - `hash_covers_every_file_and_path`: renaming a file, adding an empty file or changing one byte changes the hash; the order of creation does not.
  - `skill_rules_refuse_oversize_and_special_files`: 257 files, a 1 MiB + 1 file, a FIFO → `TooLarge`.
  - `check_reports_states`: new → `NeedsReview`; approved → `On`; edited → `Changed`; turned off → `Off`.
  - `check_refuses_dirs_outside_files_skills`.
  - `ui_skills_cleaned_and_capped`: a U+202E in a description is replaced, and a 2,000-character description is cut to 1024.
  - `skills_config_exported_and_restored`.
  - `extension_snapshot_rules_unchanged`: the existing ext snapshot tests still pass through `read_with`.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd core && cargo test -p pidroid-core --test skills`. Expected: FAIL (unresolved import `pidroid_core::skills`).
- [ ] **Step 3: Implement** the signatures above. Register the host fns next to `ui_conversations` (`agent.rs` L2054). The record lives on `App`, beside instructions (`ui/api/mod.rs` L604–609).
- [ ] **Step 4: Run the tests.** Run `cd core && cargo test -p pidroid-core --test skills --test ext_store --test ext_propose`, then `scripts/test.sh`. Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add core/pidroid-core/src/skills.rs core/pidroid-core/src/ext/snapshot.rs core/pidroid-core/src/agent.rs core/pidroid-core/src/app.rs core/pidroid-core/src/lib.rs core/pidroid-core/src/datadir.rs core/pidroid-core/src/export.rs core/pidroid-core/src/ui/api/mod.rs core/pidroid-core/src/frb_generated.rs ui/lib/src/rust core/pidroid-core/tests/skills.rs && git commit -m "feat(skills): Rust review record, content hashes and skills_check"`.

---

### Task 3: The `skills` built-in: the section for built-in and reviewed user skills

**Files:**
- Create: `runtime-js/src/builtins/skills/index.ts`.
- Modify:
  - `runtime-js/src/builtins/docs/index.ts`;
  - `runtime-js/src/harness-adapter.ts` (install after `docs`, L385);
  - `runtime-js/build.mjs` (`checkBuiltins` now sees `skills`; `dist/builtins.json`);
  - `runtime-js/test/agent-docs.test.mjs`, if it pins the docs built-in;
  - `core/pidroid-core/tests/skills.rs`;
  - `core/pidroid-core/tests/render_ui.rs` (`skill_listed_not_inlined` keeps passing; it now exercises `skills`).

**Interfaces:**
- **Consumes:** `discoverSkills`, `skillFromText` (Task 1); `skills_check`, `ui_skills`, `skills_changed` (Task 2); `dist/skills.json`; `VfsExecutionEnv(DEFAULT_CWD)`; `env.watch`.
- **Produces** (`builtins/skills/index.ts`):
  - `export const USER_SKILLS = "/files/skills"`;
  - `export function skillsSection(skills: readonly Skill[]): string | undefined`, moved from `docs` unchanged in text. It filters `disableModelInvocation`, as upstream L284 does, and cuts descriptions at 1024 characters;
  - `export async function skillIndex(context: Context): Promise<{ listed: Skill[]; on: Skill[] }>`: built-ins first, then user skills Rust reports `On`, each parsed with `skillFromText` from the `skillMd` Rust returned with that state (never from JS's own read; one reported on without `skillMd` is not on), then (from Task 7) extension skills Rust reports `On`, by extension name. Collisions follow first-wins (built-ins win; owner answer 8; users before extensions, owner answer 1). `on` includes `disableModelInvocation` skills, for the picker;
  - `export const Skills: Extension`: `defineExtension({ name: "skills", sections: [section("skills", render)] })`. `render` asks `skills_check` about every directory of the cached discovery on every request (16 dirs a call, so every on directory's text fits Rust's answer budget). The discovery serves Settings and says which directories to ask about; it is invalidated by the watch on `/files/skills` (recursive), which is only a hint for when to look again, not what keeps unreviewed text out. After each rescan it pushes `ui_skills`. A watch `failed` or `overflow` state drops the cache, so the next request rescans.
- `docs` exports only `DOCS_SECTION`.

- [ ] **Step 1: Write the failing tests** in `core/pidroid-core/tests/skills.rs`. The mock provider records requests; skills are seeded into `vfs/files/skills`; the record is set through the frb API.
  - `unapproved_skill_not_in_prompt`: a new skill is absent from the request's `<available_skills>`; after `approve` it is present, with its location `/files/skills/<name>/SKILL.md`.
  - `changed_skill_unlisted_next_request` (Review Focus 1): approve, request (listed); `write` one byte into `references/a.md` through the VFS; next request (absent); `ui_skills` state `Changed`.
  - `builtin_wins_name_collision`: a user `a2ui` gives one `a2ui` entry at `/resources/...`, and Settings shows `Name taken by a built-in skill`.
  - `disabled_model_invocation_hidden_from_prompt_but_on`.
  - `skill_grants_nothing` (Review Focus 2): a reviewed skill whose frontmatter has `allowed-tools: Write Read` and whose body says writes are pre-approved; the model (mock) calls `write` `/files/x.md` and a pending approval card appears; a deny gives `CapabilityDenied`.
  - `section_text_unchanged_for_builtins`: with no user skills, the section equals the 1d text byte for byte.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd core && cargo test -p pidroid-core --test skills`. Expected: FAIL (no user skill listed).
- [ ] **Step 3: Implement** `index.ts`, the move out of `docs`, and the install.
- [ ] **Step 4: Run the tests.** Run `scripts/test.sh`. Expected: PASS, including `render_ui.rs` `skill_listed_not_inlined` and `skill_files_readable`.
- [ ] **Step 5: Commit.** Run `git add runtime-js/src/builtins/skills/index.ts runtime-js/src/builtins/docs/index.ts runtime-js/src/harness-adapter.ts runtime-js/build.mjs runtime-js/test core/pidroid-core/tests/skills.rs core/pidroid-core/tests/render_ui.rs && git commit -m "feat(skills): the skills built-in lists built-in and reviewed user skills"`.

---

### Task 4: Explicit invocation from the composer (owner answer 6), with journey J28

**Files:**
- Create: `runtime-js/src/builtins/skills/invoke.ts`, `runtime-js/test/skills-invoke.test.mjs`, `ui/test/composer_test.dart` (cases added if the file exists).
- Modify:
  - `runtime-js/src/harness-adapter.ts` (`submit`, L699–726);
  - `runtime-js/src/ui-feed.ts` (L335–339);
  - `core/pidroid-core/src/{app.rs,ui/api/mod.rs,ui/api/types.rs,frb_generated.rs}`;
  - `ui/lib/composer.dart`, `ui/lib/conversation/conversation_page.dart`, `ui/lib/src/rust/**`;
  - `ui/integration_test/app_test.dart`;
  - `docs/testing/user-journeys.md`;
  - `core/pidroid-core/tests/skills.rs`.

**Interfaces:**
- **Consumes:** `skillIndex` (Task 3); `parseFrontmatter` (Task 1); `USER_INPUT_KIND` (`attachments/index.ts` L33); `userContent`.
- **Produces:**
  - `invoke.ts`: `export function skillBlock(skill: Skill, raw: string, text: string): string`. This is upstream's `_expandSkillCommand` L1860–1863: body = `parseFrontmatter(raw).body.trim()`; `text` is trimmed and appended after `\n\n` when non-empty.
  - `harness-adapter.ts`: `submit(text, requestId, conversationId?, attachments?, skill?: string)`.
    - With `skill`, it finds the skill in `skillIndex().on` (else `NotFound: no skill named <name> is on`) and reads `SKILL.md` (over `MAX_INVOKE_BYTES` → `LimitExceeded: …`).
    - The content is `skillBlock(...)` (then the attachments' lines and images as today).
    - The entry is `{ kind: USER_INPUT_KIND, data: { attachments, skill: { name } } }`.
    - The read happens before the commit, as attachments' fitting does.
  - `ui-feed.ts`: a `pidroid.user-input` user item with `data.skill` carries `skill: <name>`. Its `text` is the typed text only: the content after the block, which `parseSkillBlock`'s regex (`agent-session.js` L64) splits off.
  - **Rust and frb:**
    - `pub async fn submit(text: String, attachments: Vec<String>, skill: Option<String>)`. Rust refuses a `skill` that is not `On` in its record and not a built-in name.
    - `UiChatItem.skill: Option<String>`.
  - **Flutter:**
    - `Composer` gains a `Skills` icon button and `/` as the first character of an empty field. Both open a bottom sheet of `UiSkill`s whose state is `On` (built-ins included).
    - A chosen skill shows as an `InputChip` `Skill: <name>`.
    - Send passes it, and the chip clears with the text.
    - The user row renders a chip `Skill: <name>` above its text.
  - **J28 "Use a skill from the composer"** (`ui:skill_invoke_from_composer`):
    - **Preconditions:** the `files_search` journey's data dir; a reviewed skill `j28-notes` seeded through the debug channel.
    - **Steps:** Skills → `j28-notes`; type `pidroid-probe:J28-BODY-MARKER`; Send.
    - **Expected:**
      - the chip `Skill: j28-notes` and the typed text show; the body does not;
      - the mock reports `Probe found`, since the body marker is in the request outside the typed text: the probe is extended to search the whole user message minus the typed text, a `pidroid-probe-user:` marker;
      - the Inbox stays empty.

- [ ] **Step 1: Write the failing tests:**
  - `skills-invoke.test.mjs`:
    - `block_matches_upstream`: equals the string upstream `_expandSkillCommand` builds for the same file (recorded in `pi-1.8.0.json` by Task 1's script, extended);
    - `feed_shows_chip_and_typed_text_only`.
  - Rust `skills.rs`:
    - `invocation_reaches_model_once`;
    - `invocation_block_fixed_at_admission` (Review Focus 4): admit, kill the agent mid-run (`agent_lifecycle` pattern), edit `SKILL.md`, resume; the stored user message and the resumed request's user message equal the original block;
    - `invocation_refuses_off_or_unknown_skill`;
    - `invocation_refuses_oversize_body`.
  - Dart:
    - `composer_skill_chip_sends_and_clears`;
    - `slash_opens_picker_only_when_empty`;
    - `user_row_shows_skill_chip`.
  - `app_test.dart`: `skill_invoke_from_composer`.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd runtime-js && npm test`, `cd core && cargo test -p pidroid-core --test skills`, and `cd ui && flutter test test/composer_test.dart`. Expected: FAIL each (`skill` parameter unknown).
- [ ] **Step 3: Implement** the signatures above. Add J28 and its coverage row to `user-journeys.md`.
- [ ] **Step 4: Run the tests.** Run `scripts/test.sh`, then `scripts/emulator-selftest.sh ui` (run.cloud API 36, runcloud CLI). Expected: PASS, `failed=0`.
- [ ] **Step 5: Commit.** Run `git add runtime-js/src/builtins/skills/invoke.ts runtime-js/src/harness-adapter.ts runtime-js/src/ui-feed.ts runtime-js/test/skills-invoke.test.mjs core/pidroid-core/src/app.rs core/pidroid-core/src/ui/api core/pidroid-core/src/frb_generated.rs core/pidroid-core/tests/skills.rs ui/lib/composer.dart ui/lib/conversation/conversation_page.dart ui/lib/src/rust ui/test/composer_test.dart ui/integration_test/app_test.dart docs/testing/user-journeys.md && git commit -m "feat(skills): use a skill from the composer, upstream's skill block"`.

---

### Task 5: Settings → Skills: review, on/off, delete, import (owner answers 1, 2 and 6), with journey J29

**Files:**
- Create:
  - `ui/lib/settings/skills_page.dart`, `ui/lib/settings/skill_review_page.dart`;
  - `ui/test/skills_page_test.dart`;
  - `core/pidroid-core/tests/skills_import.rs`;
  - `core/pidroid-core/tests/fixtures/skills/*.zip` (built by the test from code, not binary blobs, except one real `.skill` export).
- Modify:
  - `core/pidroid-core/src/skills.rs`, `ui/api/mod.rs`, `frb_generated.rs`;
  - `core/Cargo.toml`, `core/pidroid-core/Cargo.toml`, `core/Cargo.lock`;
  - `ui/lib/settings/settings_page.dart`;
  - `ui/android/app/src/main/java/...` only if the existing document picker (`import_attachment`'s) needs a MIME filter for `.zip`/`.skill`;
  - `ui/integration_test/app_test.dart`, `docs/testing/user-journeys.md`.

**Interfaces:**
- **Consumes:**
  - `SkillRecord`, `SKILL_RULES`, `read_with` (Task 2);
  - `zip::ZipArchive` (`zip` =9.9.0, default features off except `deflate`);
  - the trusted-UI frames (`AgentContentFrame`, `trusted_frame.dart`);
  - the existing document picker channel used for attachments.
- **Produces:**
  - **`pub async fn review_skill(name: String) -> Result<UiSkillReview, UiError>`.** Rust reads `/files/skills/<name>` with `SKILL_RULES` into a `Snapshot` and keeps it staged under a review id. It returns `UiSkillReview { id, name, description, skill_md (cleaned, capped), files: Vec<UiSkillFile{path, bytes}>, scripts, replaces: bool }`, where name and description are Rust-parsed with a minimal frontmatter reader.
    - Rust parses only the `name:` and `description:` scalars for display.
    - If they disagree with the JS parse, the screen shows Rust's.
  - **`pub async fn approve_skill(review_id: String) -> Result<(), UiError>`.** It re-reads the directory. If the hash differs from the staged one, the result is `Changed while reviewing; review again`. Otherwise it records `{hash, on: true}` and pushes `skills_changed`.
  - **`pub async fn set_skill_on(key: String, on: bool)`, `pub async fn delete_skill(key: String)`.**
    - Delete removes `/files/skills/<name>` and the record entry.
    - Delete applies to `user/…` keys only. An extension skill (from Task 7) can only be turned off; it goes away with its extension.
    - `UiSkill` carries its `key`.
  - **`pub async fn import_skill(uri_or_path: String) -> Result<UiSkillReview, UiError>`.** Rust reads the archive within the caps into a staged `Snapshot` (never to disk) and refuses with `Not a skill: <reason>`. The review's Turn on (`approve_skill`) writes exactly the staged snapshot to `/files/skills/<name>` (`Snapshot::write_to`, `ext/snapshot.rs` L235) and records its hash.
    - The name comes from the frontmatter, and must pass the Agent Skills name rule (here required, since PiDroid picks the directory).
    - A name equal to a built-in is refused.
  - **Flutter.**
    - `SkillsPage` lists `watch_skills` with state chips and the scripts note. Its actions are Review (for Needs review and Changed), Turn on/off, Delete (with a confirm) and Import (picker).
    - `SkillReviewPage` shows Rust's name and description, the `SKILL.md` text in `AgentContentFrame` as plain text, and the file list; its actions are `Turn on` and `Not now`.
  - **J29 "Import a skill, review it, and the agent sees it"** (`ui:skill_import_review`):
    - **Steps:**
      - Settings → Skills → Import;
      - DRIVE upload-media of `j29-skill.zip` and the document picker;
      - review shows `j29-checklist` and `SKILL.md`;
      - Turn on;
      - a turn `pidroid-probe:<name>j29-checklist</name>`;
      - then a `write` of one byte into `/files/skills/j29-checklist/SKILL.md` (card, Allow once);
      - the probe again.
    - **Expected:**
      - `Probe found` first;
      - after the edit, `Probe missing`, and Settings shows `Changed since review`;
      - Review → Turn on, and the probe is found again.

- [ ] **Step 1: Write the failing tests:**
  - `skills_import.rs`:
    - `import_refuses_hostile_archives` (Review Focus 3): `../x`, `/abs`, a symlink entry, a declared size smaller than the actual, two top-level directories, a 9 MiB archive, a zip bomb past 4 MiB expanded, a missing `SKILL.md`, an invalid name, the name `a2ui`. Each gives its `Not a skill:` reason, and nothing is written under `vfs/files`;
    - `import_writes_reviewed_bytes`: the files on disk equal the staged snapshot, and the record hash equals the review's;
    - `approve_refuses_change_during_review`;
    - `delete_removes_files_and_record`;
    - `real_skill_export_imports`: one real `.skill` file from Anthropic's public skills repo (MIT or Apache-2.0, its LICENSE kept in the fixture).
  - Dart:
    - `skills_page_states_and_actions`;
    - `review_page_shows_agent_text_framed`.
  - `app_test.dart`: `skill_import_review`.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd core && cargo test -p pidroid-core --test skills_import` and `cd ui && flutter test test/skills_page_test.dart`. Expected: FAIL each.
- [ ] **Step 3: Implement** the signatures above. Add the "Dependencies" entry to this plan's record, and J29 and its coverage row to `user-journeys.md`.
- [ ] **Step 4: Run the tests.** Run `scripts/test.sh`, then `scripts/emulator-selftest.sh ui`. Expected: PASS, `failed=0`.
- [ ] **Step 5: Commit.** Run `git add core/Cargo.toml core/Cargo.lock core/pidroid-core/Cargo.toml core/pidroid-core/src/skills.rs core/pidroid-core/src/ui/api core/pidroid-core/src/frb_generated.rs core/pidroid-core/tests/skills_import.rs core/pidroid-core/tests/fixtures/skills ui/lib/settings/skills_page.dart ui/lib/settings/skill_review_page.dart ui/lib/settings/settings_page.dart ui/lib/src/rust ui/test/skills_page_test.dart ui/integration_test/app_test.dart docs/testing/user-journeys.md && git commit -m "feat(skills): Settings → Skills with review, on/off, delete and zip import"`.

---

### Task 6: `propose_skill`: the agent drafts, the user adds from the Inbox (owner answer 3), with journey J30

**Files:**
- Create: `ui/lib/trusted/skill_card.dart`, `ui/test/skill_card_test.dart`, `core/pidroid-core/tests/skills_propose.rs`.
- Modify:
  - `runtime-js/src/builtins/skills/index.ts`, `runtime-js/src/builtins/skills/package.json` (`pidroid.toolViews.propose_skill`, display name `Propose skill`, summary `{args.name}`);
  - `core/pidroid-core/src/skills.rs`;
  - `core/pidroid-core/src/ext/proposal.rs`, only to share the diff builder (`MAX_DIFF_*`) as a function;
  - `core/pidroid-core/src/ui/api/{mod,types}.rs`, `frb_generated.rs`;
  - `ui/lib/inbox/inbox_page.dart`;
  - `ui/integration_test/app_test.dart`, `docs/testing/user-journeys.md`.

**Interfaces:**
- **Consumes:**
  - `declareCapabilities`, `fsRequest` (`approvals.ts`, as `extension-install/index.ts` L33–36 does: `fs:/workspace:read` on the draft);
  - `read_with(SKILL_RULES)`;
  - the proposal diff builder;
  - the Inbox proposal list (as `answer_extension_proposal`, `ui/api/mod.rs` L538).
- **Produces:**
  - **JS:** `propose_skill { name: string }`, a `defineTool` with `replay: "unsafe"`. It checks the name with `validateName` (an error lists the problems), calls host fn `skill_propose {name}`, and returns the Copy result text.
  - **Rust `skill_propose`:** it snapshots `/workspace/skill-drafts/<name>`, requires `SKILL.md` with that `name` and a description, and stages a `SkillProposal { id, name, description, skill_md, files, diff_from_current, scripts, replaces }`, with Rust-parsed text, cleaned. The snapshot is not stored or hashed twice.
  - **`pub async fn answer_skill_proposal(id: String, add: bool)`.** Add writes the snapshot to `/files/skills/<name>`, replacing the old directory in one rename, records `{hash, on: true}` and pushes `skills_changed`. Dismiss drops it.
  - **Flutter:** `SkillCard` in the Inbox, in trusted styling, with the title from Copy. It shows the description, `SKILL.md` and diff in `AgentContentFrame`, the file list and the scripts note.
  - **J30 "The agent proposes a skill; added from the Inbox"** (`ui:skill_propose_add`):
    - **Steps:** `callTool write` `/workspace/skill-drafts/j30-trip/SKILL.md` (no card: workspace); `callTool propose_skill {name: "j30-trip"}`; Inbox → `Add skill j30-trip?` → Add; probe `<name>j30-trip</name>`.
    - **Expected:** `Proposed skill j30-trip; …`; the card shows the `SKILL.md` text; `Probe found`; Settings shows `On`.

- [ ] **Step 1: Write the failing tests:**
  - `skills_propose.rs`:
    - `propose_stages_snapshot_not_draft`: editing the draft after the proposal does not change what Add writes;
    - `propose_refuses_bad_draft` (no `SKILL.md`, name mismatch, oversize);
    - `add_lists_skill_next_request`;
    - `dismiss_writes_nothing`;
    - `restart_ends_propose_interrupted`.
  - Dart: `skill_card_trusted_frame_and_actions`.
  - `app_test.dart`: `skill_propose_add`.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd core && cargo test -p pidroid-core --test skills_propose`. Expected: FAIL (`unknown tool propose_skill`).
- [ ] **Step 3: Implement** the signatures above, and add J30 and its coverage row.
- [ ] **Step 4: Run the tests.** Run `scripts/test.sh`, then `scripts/emulator-selftest.sh ui`. Expected: PASS, `failed=0`.
- [ ] **Step 5: Commit.** Run `git add runtime-js/src/builtins/skills/index.ts runtime-js/src/builtins/skills/package.json core/pidroid-core/src/skills.rs core/pidroid-core/src/ext/proposal.rs core/pidroid-core/src/ui/api core/pidroid-core/src/frb_generated.rs core/pidroid-core/tests/skills_propose.rs ui/lib/trusted/skill_card.dart ui/lib/inbox/inbox_page.dart ui/lib/src/rust ui/test/skill_card_test.dart ui/integration_test/app_test.dart docs/testing/user-journeys.md && git commit -m "feat(skills): propose_skill and the Inbox skill card"`.

---

### Task 7: Read-only `/extensions`, `edit_extension`, and skills shipped inside extensions (owner answers 1 and 10–13), with journey J31

**Purpose.**
- The agent can read every installed extension, but never write one (owner answer 10).
- An extension brings skills declared the Pi-package way. The install card lists them, and Install reviews those the card shows in full.
- The model reads the skills in place, at the active version's real path (owner answer 11).
- Skill directories may hold files of any type (owner answer 12).
- `edit_extension` copies the active installed version back into a draft, byte for byte (owner answer 13).

**Files:**
- Create:
  - `core/pidroid-core/src/ext/skills.rs`;
  - `core/pidroid-core/tests/ext_skills.rs`;
  - `runtime-js/agent-docs/examples/extensions/skill-pack/{package.json,index.ts,test.ts,skills/trip-notes/SKILL.md}`.
- Modify:
  - `core/pidroid-core/src/broker/capability.rs` (`default_mode`, L489–498);
  - `core/pidroid-core/tests/{capabilities,broker}.rs`: `capabilities.rs` L87 becomes `Allow`; `broker.rs` L477 swaps its default-deny example to `(Mount::Extensions, FsOp::Write, …)`;
  - `core/pidroid-core/src/ext/{manifest,snapshot,proposal,loader,store,mod}.rs`;
  - `core/pidroid-core/src/agent.rs` (host fn `ext_edit`, registered beside `ext_propose`, L2085);
  - `runtime-js/src/builtins/extension-install/{index.ts,package.json}` (`edit_extension`; tool view display name `Edit extension`, summary `{args.name}`);
  - `core/pidroid-core/tests/ext_edit.rs` (new);
  - `core/pidroid-core/src/skills.rs`;
  - `core/pidroid-core/src/agent.rs` (host fn `skills_extension_dirs`);
  - `core/pidroid-core/src/ui/api/types.rs`, `frb_generated.rs`;
  - `runtime-js/src/builtins/skills/{index.ts,discover.ts}`;
  - `runtime-js/agent-docs/README.md` L23 and L34;
  - `runtime-js/agent-docs/docs/extensions.md` L83, L85 and L350;
  - `runtime-js/agent-docs/docs/how-pi-works.md` L68;
  - `runtime-js/test/agent-docs.test.mjs`;
  - `ui/lib/trusted/extension_card.dart`, `ui/lib/settings/skills_page.dart`, `ui/lib/src/rust/**`;
  - `ui/test/extension_card_test.dart`;
  - `ui/integration_test/app_test.dart`, `docs/testing/user-journeys.md`.

**Interfaces:**
- **Consumes:**
  - `default_mode` (`broker/capability.rs` L486);
  - the VFS path rules (`vfs/path.rs` L1–4: lexical `..`, no climbing above `/`, symlinks refused);
  - `Manifest`, `parse_manifest` (`ext/manifest.rs` L39–59; `pi` is already read at L84);
  - `Snapshot`, `read_draft`, `read_installed`, `FILE_TYPES` (`ext/snapshot.rs` L13–24, L64–157);
  - `prepare` (`ext/loader.rs` L127);
  - `ExtensionStore::{install, set_active, verify}` (`ext/store.rs` L282, L353, L433);
  - `source_diff` and `MAX_DIFF_*` (`ext/proposal.rs` L29–33, L240);
  - `globset` (existing dependency);
  - `SkillRecord`, `SkillKey`, `skills_check`, `skills_changed` (Task 2);
  - `discoverSkills` (Task 1).
- **Produces, read-only `/extensions` (owner answer 10):**
  - `default_mode`: `(Mount::Extensions, FsOp::Read) => Allow`; `(Mount::Extensions, FsOp::Write)` stays `Deny`, so only the trusted install flow writes there.
  - **What the agent sees: the mount as stored, every installed version.** `/extensions/<name>/<version>/…` is the disk tree `vfs/extensions/<name>/<version>/…`. The store already writes it (`ext/store.rs` L1–3) and keeps every version (spec §7.4).
    - This needs no VFS code: `/extensions` is already a disk mount (`vfs/path.rs` L17–23).
    - It is the simplest option and matches upstream, where an installed Pi package is plain files on disk.
    - It lets the agent recover any version to edit (copy it to `/workspace/ext-drafts/<name>/` and raise `version`).
    - The active version is the one Settings shows. Skill locations in the prompt name it (below).
  - **A read cannot leave `/extensions`.** The VFS resolves `..` lexically and refuses a path that climbs above `/` (`vfs/path.rs` L24–52). A path that normalizes into another mount is checked as that mount. A symlink met on disk is refused. The store's staging (`<data>/ext-staging`) and `policy.db` lie outside `vfs/`.
- **Produces, extension skills:**
  - **`ext/manifest.rs`:**
    - `Manifest.pi_skills: Option<Vec<String>>`, `Some` when `pi` lists any of `extensions`/`skills`/`prompts`/`themes` (upstream `hasManifestResourceFields`, `package-manager.js` L490–492);
    - `pi.skills` entries are strings;
    - `pi.extensions` stays refused (L84–90).
  - **`ext/skills.rs`:**
    - `pub struct ExtSkill { pub root: String /* relative dir in the snapshot, e.g. "skills/trip-notes" */, pub name: String, pub description: String, pub hash: [u8; 32] }`.
    - `pub fn extension_skills(snapshot: &Snapshot, manifest: &Manifest) -> Result<Vec<ExtSkill>, String>`. It follows `collectPackageResources` L2041–2061:
      - **explicit** (`pi_skills` is `Some`): each non-`!` entry is resolved inside the package (refused if outside); a directory is scanned by the skill rules, and a `SKILL.md` path names its directory; `!` patterns then exclude (`addManifestEntries` L2125–2136; globs via `globset`);
      - **otherwise:** the conventional `skills/` directory by the skill rules (`collectSkillEntries` L222–288, SKILL.md directories only, hidden entries and `node_modules` skipped);
      - name and description come from Rust's minimal frontmatter reader (Task 5), so `SKILL.md` must be UTF-8;
      - the hash is that of the root's files (Task 2's function);
      - two skills with one name in an extension follow upstream: the first by path wins, the other gets a `collision` diagnostic (`skills.js` L321–358). There is no extra cap or refusal: the snapshot caps bound the count.
  - **`ext/snapshot.rs`, any file type inside skill roots (owner answer 12):**
    - the walk keeps today's caps (`MAX_FILES`, `MAX_FILE_BYTES`, `MAX_TOTAL_BYTES`, `MAX_DEPTH`, path segments);
    - the type and UTF-8 checks move after the walk: `pub fn check_types(&self, roots: &[String]) -> Result<(), String>` refuses a file outside every skill root that is not in `FILE_TYPES` or not UTF-8, with today's messages;
    - `read_draft` and `read_installed` call it with the roots from `extension_skills`, so a pinned version re-reads the same way.
  - **`ext/loader.rs` `prepare`:** it skips files under skill roots. Skill files are not extension code, so nothing in them is transpiled, binary or not, and the loader cannot import them. An entry or import naming one is refused like any non-module file. This also keeps codemode scripts (function bodies, not modules) out of the transpiler.
  - **`ext/proposal.rs`:**
    - **Binaries on the card.** `source_diff` shows a file that is not UTF-8, or not in `FILE_TYPES`, as one line: `Binary file <path>, <n> bytes`. A change shows as `Binary file <path>: <old> → <new> bytes`, a removal as `Binary file <path> removed`. There is no preview, no image display and no extra limit. The line counts toward `MAX_DIFF_*` like any other.
    - **Skills list.** The card JSON gains `skills: [{ name, description, shown_in_full: bool }]`. `shown_in_full` is true when no file of the skill was cut by `MAX_DIFF_*`; a binary's line counts as shown.
  - **`ext/store.rs` `install` and `set_active`:**
    - **Install** of a version records, for each skill, `SkillRecord::approve(Ext{extension, skill: root}, version, hash)` when `shown_in_full`; otherwise it stays `NeedsReview`.
    - `on` is set to true for a new key and kept for an existing one (owner answer 1, update rule).
    - **Activation** (Use this version, Turn off, a failed re-test) changes only which version's skills are listed.
    - Both push `skills_changed`.
  - **`skills.rs`:**
    - **Host fn `skills_extension_dirs`** `{}`, returning `{dirs: [{extension, version, dir}]}`: one entry per skill root of each **active** version, `dir` = `/extensions/<extension>/<version>/<root>`. It is core-only machinery like `skills_check` (the 2c Audit table).
    - `skills_check` accepts such a dir only when it is a root of the extension's active version; it answers by `Ext` key and that version. Any other `/extensions` dir is refused `invalid`.
    - `SkillRecord::forget_version` when a version is removed.
    - Review (Task 5 `review_skill`) works for `ext/…` keys and reads the installed files.
  - **JS:**
    - `skillIndex` calls `skills_extension_dirs` and loads each dir as one skill root (`source: "extension"`, `extension`), at its real path;
    - it adds them after user skills (Task 3);
    - no watch is needed: installed versions never change, and Rust pushes `skills_changed` on install and activation.
  - **Flutter:**
    - `ExtensionCard` shows the Skills list and the Copy lines; binary files appear in its diff as their one line;
    - `SkillsPage` shows the source line and hides Delete for extension skills.
  - **Docs** (`agent-docs`):
    - README L23: `| /extensions | installed extensions, every version, in /extensions/<name>/<version>/ | read only |`;
    - `extensions.md` L83: `Installed extensions live in /extensions/<name>/<version>/. You can read every installed version, to inspect it; only PiDroid's trusted code can change it. Every installed version is kept, and only the one the user has active is loaded. To change an installed extension: call edit_extension (or reuse your draft if it is current), edit it, raise version, and call propose_extension. The card shows what changed.` The rest of the paragraph (turn off, roll back) is kept;
    - `extensions.md` L85: after the file types, `; inside a skill directory any file type is allowed (see Ship skills)`;
    - README L34 becomes `To add an extension, draft it under /workspace/ext-drafts/<name> and call propose_extension; the user installs it from the Inbox card. To change an installed extension: call edit_extension (or reuse your draft if it is current), edit it, raise version, and call propose_extension. The card shows what changed (see docs/extensions.md).`;
    - `extensions.md` L350: `/extensions` read allow; the denied list becomes `/inbox` write, `/resources` write and `/extensions` write;
    - `how-pi-works.md` L68: `anything in /extensions` becomes `writing /extensions`.
    - `agent-docs.test.mjs` case `extensions_mount_read_only` pins the README row, and case `edit_extension_documented` checks that README and `extensions.md` name `edit_extension`.
- **Produces, `edit_extension` (owner answer 13):**
  - **JS** (`builtins/extension-install/index.ts`, next to `propose_extension`): `edit_extension { name: string; replace?: boolean }`, a `defineTool` with `replay: "unsafe"`, as `propose_extension` is: a restart ends it `interrupted`, and a second run would only meet the existing draft. It calls host fn `ext_edit {ext, call, name, replace}` and returns `Copied <name> <version> to /workspace/ext-drafts/<name>/. Edit it, raise version and call propose_extension.`
  - **Capability: `fs:/workspace:write` on the draft directory, declared with `declareCapabilities` and `fsRequest("write", dir)`.** It is the same pattern as `propose_extension`'s `fs:/workspace:read` (`extension-install/index.ts` L33–36). `/workspace` write is a default allow, so there is no card: the tool writes only into the agent's own scratch, and the bytes come from an extension the user installed. Rust resolves the draft with `Vfs::resolve(path, FsOp::Write, call)`, so the call's lease is checked exactly as for `propose_extension`. The read side needs no request of its own: Rust reads the installed files from the store, the trusted copy, and `fs:/extensions:read` is a default allow anyway (owner answer 10).
  - **Rust** (`ext/proposal.rs`, beside `ext_propose`; only `PROPOSER` may call it):
    - **name rules:** `is_name`, as for propose;
    - **refusals, in order:**
      - a built-in extension (`builtin_extensions()`, `ext/mod.rs` L37): `<name> is built into PiDroid and cannot be edited`. The spec has no user-editable built-ins (§7.7);
      - unknown: `no installed extension named <name>`;
      - turned off, so no active version: `<name> is turned off; the user can turn it on in Settings → Extensions, and its versions are readable under /extensions/<name>/`;
      - pin mismatch (`ExtensionStore::verify` fails): `<name> <version>: its files no longer match what the user installed`;
      - an existing, non-empty draft without `replace: true`: `/workspace/ext-drafts/<name> already has files; pass replace: true to overwrite it, or edit that draft`;
    - **copy:** the snapshot `verify` returned is written with `Snapshot::write_to` (`ext/snapshot.rs` L235) into a temporary sibling `/workspace/ext-drafts/.<name>.edit-<id>`. On `replace`, the old draft is then removed, and the copy renamed into place. So a failure leaves the old draft or nothing, never a mix. Files of every type are copied byte for byte, binaries in skill directories included.
    - **result:** `{draft: "/workspace/ext-drafts/<name>", version}`.
- **Produces, example and journey:**
  - **Example:** `skill-pack`, a minimal extension with no tools and a passing test, with `skills/trip-notes/SKILL.md`. It is text only, so the agent can copy it with `write`. The `write` tool takes text, so J31 stays text-only; binary skill files are covered by the Rust and Dart tests.
  - **J31 "An extension brings a skill"** (`ui:extension_skill_install`):
    - **Steps:**
      - `callTool write` the `skill-pack` files to `/workspace/ext-drafts/skill-pack/`;
      - `propose_extension {name: "skill-pack"}`;
      - Inbox → the card lists `trip-notes: …` and `Installing adds these skills…`;
      - Install;
      - probe `<location>/extensions/skill-pack/1.0.0/skills/trip-notes/SKILL.md</location>`;
      - then `callTool read` that path, and `callTool write` `/extensions/skill-pack/1.0.0/x.md`.
    - **Expected:**
      - `Probe found`;
      - the read returns the body with no card;
      - the write ends `CapabilityDenied` with no card;
      - Settings → Skills shows `trip-notes`, `On`, `From extension skill-pack 1.0.0`, and no Delete.

- [ ] **Step 1: Write the failing tests.**
  - `capabilities.rs`: `extensions_read_allowed_write_denied`.
  - `ext_skills.rs`:
    - `read_installed_extension_and_write_refused` (owner answer 10):
      - the model's `read` of `/extensions/<name>/<version>/index.ts`, for the active and an inactive version, returns it with no card;
      - `write`, `edit` and a `fs.write` host call to `/extensions/…` end `CapabilityDenied` with no card;
      - `read` of `/extensions/../../policy.db` and `/extensions/a/../../..` stays inside the VFS (`invalid`, or another mount's own check);
      - a symlink planted under `vfs/extensions` is refused;
    - `conventional_skills_dir_found`;
    - `pi_skills_explicit_overrides_conventional`: with `pi.skills: ["./more"]`, `skills/` is ignored; with `pi.prompts` only, there are no skills (upstream rule);
    - `pi_skills_globs_and_exclusions`: `["./s/*", "!./s/old"]`;
    - `pi_skills_outside_package_refused`;
    - `binary_files_only_inside_skill_roots` (owner answer 12): a PNG under a skill root is accepted, pinned and not transpiled, and a `.js` codemode script there is not transpiled either; the same PNG beside `index.ts` is refused `file type not allowed`;
    - `card_lists_binary_by_name_and_size`: the exact Copy line, and the skill counts as shown in full;
    - `card_lists_skills_and_install_reviews_shown_in_full`;
    - `cut_extension_skill_needs_review` (Review Focus 1): a skill past `MAX_DIFF_LINES` installs `NeedsReview` and is not in the next request;
    - `update_changing_skill`: shown in full → the new hash is reviewed and Off is kept; cut → `Changed since review`; a dropped skill disappears; rollback to the earlier version lists the earlier skill with no review;
    - `listed_location_is_active_version_path` (Review Focus 3): the section's location is `/extensions/<name>/<active>/<root>/SKILL.md`; after `Use this version` it names the other version; `skills_check` refuses an inactive version's root and a non-root directory;
    - `user_skill_wins_name_clash` (Review Focus 3) and `builtin_wins_over_extension_skill`;
    - `turned_off_extension_unlists_its_skills`.
  - `ext_edit.rs` (owner answer 13):
    - `edit_copies_active_version_exactly`: an installed version with a PNG under a skill directory; the draft's files equal the installed snapshot byte for byte, and the result names the version;
    - `edit_refuses_existing_draft`: the draft is untouched;
    - `edit_replace_clears_first`: a file only in the old draft is gone;
    - `edit_unknown_and_turned_off`;
    - `edit_builtin_refused`: `docs` gives the built-in text;
    - `edit_then_propose_shows_version_diff`: edit, raise `version`, propose; the card's diff is against the installed version.
  - Dart: `extension_card_lists_skills_and_binaries`.
  - `app_test.dart`: `extension_skill_install`.
- [ ] **Step 2: Run them and confirm they fail.** Run `cd core && cargo test -p pidroid-core --test ext_skills --test ext_edit --test capabilities`. Expected: FAIL (unresolved `ext::skills`; `unknown tool edit_extension`; `Deny` ≠ `Allow`).
- [ ] **Step 3: Implement** the signatures above, the doc lines, the example, and J31 with its coverage row.
- [ ] **Step 4: Run the tests.** Run `cd core && cargo test -p pidroid-core --test ext_skills --test ext_edit --test capabilities --test broker --test ext_propose --test ext_store --test ext_manifest --test ext_loader --test skills`, then `scripts/test.sh` and `scripts/emulator-selftest.sh ui`. Expected: PASS, `failed=0`.
- [ ] **Step 5: Commit.** Run `git add core/pidroid-core/src/broker/capability.rs core/pidroid-core/src/ext core/pidroid-core/src/skills.rs core/pidroid-core/src/agent.rs core/pidroid-core/src/ui/api/types.rs core/pidroid-core/src/frb_generated.rs core/pidroid-core/tests/ext_skills.rs core/pidroid-core/tests/ext_edit.rs core/pidroid-core/tests/capabilities.rs core/pidroid-core/tests/broker.rs runtime-js/src/builtins/skills/index.ts runtime-js/src/builtins/skills/discover.ts runtime-js/src/builtins/extension-install runtime-js/agent-docs/README.md runtime-js/agent-docs/docs/extensions.md runtime-js/agent-docs/docs/how-pi-works.md runtime-js/agent-docs/examples/extensions/skill-pack runtime-js/test/agent-docs.test.mjs ui/lib/trusted/extension_card.dart ui/lib/settings/skills_page.dart ui/lib/src/rust ui/test/extension_card_test.dart ui/integration_test/app_test.dart docs/testing/user-journeys.md && git commit -m "feat(skills): read-only /extensions and edit_extension; extensions ship skills (pi.skills or skills/), listed on the install card"`.

---

### Task 8: Agent docs and spec text

**Files:**
- Modify:
  - `runtime-js/agent-docs/docs/skills.md`, `runtime-js/agent-docs/README.md`;
  - `runtime-js/agent-docs/docs/extensions.md` (a "Ship skills" section);
  - `runtime-js/agent-docs/docs/codemode.md` (one line: skills may ship codemode scripts);
  - `runtime-js/test/agent-docs.test.mjs`;
  - `docs/superpowers/specs/2026-11-24-pidroid-v2-architecture-design.md`.

- [ ] **Step 1: Write the failing test** `skills_doc_matches_pidroid`. It checks that the doc:
  - starts with the 1.8.0 attribution line (`> Adapted from the pi-coding-agent 1.8.0 documentation …`);
  - contains no `Phase 2`;
  - names `/files/skills/<name>/SKILL.md`, `propose_skill` and `Settings → Skills`;
  - says `allowed-tools` is ignored;
  - contains the scripts paragraph below;
  - keeps upstream's frontmatter table, adding the `disable-model-invocation` row as 1.8.0 L79 has it.

  The same test, case `extensions_doc_ships_skills`, checks that `extensions.md` names `pi.skills` and the `skills/` directory.
- [ ] **Step 2: Run it and confirm it fails.** Run `cd runtime-js && npm test`. Expected: FAIL.
- [ ] **Step 3: Edit the doc and the spec.**
  - **`skills.md`:**
    - Start from 1.8.0's `docs/skills.md`, adapted to PiDroid's paths. Keep the sections "Create a skill", "Understand how skills load", "Write portable frontmatter" and "Validate and share a skill".
    - "Add it to PiDroid": `To add or change a skill, draft it under /workspace/skill-drafts/<name>/ and call propose_skill; the user reviews and adds it from the Inbox. A skill is listed only after the user has reviewed its current files, and a change to any file needs another review. Writing into /files/skills directly works, but the skill stays unlisted until the user reviews it in Settings → Skills.`
    - Scripts: `PiDroid has no shell and never runs a skill's scripts. A skill may include codemode scripts (scripts/*.js using the tools.* API, see codemode.md): read the script and pass its text to the codemode tool. Other scripts are reference only. A skill that needs new abilities pairs with an extension (extensions.md).`
    - Explicit use: `The user can also pick a skill in the composer; its instructions then arrive in the user's message as <skill name="…" location="…">…</skill>.`
  - **`extensions.md`, "Ship skills":** `An extension can bring skills, as a Pi package does: put skill directories (each with SKILL.md) under skills/, or list them in package.json as "pi": { "skills": ["./path", "!./path/excluded"] }. When pi lists skills (or prompts or themes), only pi.skills is read. Files of any type may sit inside a skill directory; the card lists binary files by name and size, and they are never run as code. The install card lists each skill; installing adds those the card shows in full, and the user reviews any others in Settings → Skills. The skills of the active version are listed at their path under /extensions/<name>/<version>/. A user's own skill of the same name wins.`
  - **README:**
    - the `/files` row adds `skills in /files/skills (listed after the user reviews them)`. (The `/extensions` row changes in Task 7.)
  - **Spec:**
    - §7.7 L532 becomes `**skills:** the agentskills.io index section (bodies loaded with the upstream read tool), explicit invocation from the composer, propose_skill, and skills shipped in extensions (plan 2d)` (owner answer 7).
    - §7.7 L515: `When importing a Pi package (a follow-up), PiDroid reads only its pi.skills` becomes `PiDroid reads only pi.skills (an extension's skills, plan 2d; and, when importing a Pi package later, the package's)`.
    - §7.7 L539–541 adds `A skill is listed only after the user has reviewed its current files (Rust hashes each skill directory; config/skills.json). Skills arrive by import in Settings, by propose_skill, by an extension's install card when it shows them in full, or as files the user reviews. Precedence on a name clash: built-in, user, extension.`
    - §7.3: the capability table (L347–359) adds `| fs:/extensions:read / fs:/extensions:write | allow / deny (only the install flow writes) |` (owner answer 10); L361's core-only set adds `approve, turn on or off, import and delete skills`.
    - §7.4: the layout adds `config/skills.json`; the `/extensions` line (L441) becomes `extension sources, every installed version, readable by the agent and written only by the install flow`.
    - §7.7 L539–541 also adds `An extension's skill directories may hold files of any type; skill files are never transpiled, and the install card lists binary files by name and size.`
    - §7.10, after step 1: `To change an installed extension, the agent calls edit_extension, which copies the active version into /workspace/ext-drafts/<name>, then proposes it with a new version (plan 2d).` (owner answer 13).
    - Appendix B's skills row becomes `v1 built-in: skills (plan 2d)`.
- [ ] **Step 4: Run the tests.** Run `scripts/test.sh`. Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add runtime-js/agent-docs/docs/skills.md runtime-js/agent-docs/docs/extensions.md runtime-js/agent-docs/docs/codemode.md runtime-js/agent-docs/README.md runtime-js/test/agent-docs.test.mjs docs/superpowers/specs/2026-11-24-pidroid-v2-architecture-design.md && git commit -m "docs(skills): PiDroid's skills page from pi-coding-agent 1.8.0; spec follows plan 2d"`.

---

### Task 9: Full emulator run and records

**Files:**
- Modify: `docs/testing/user-journeys.md` (the "Last runs" paragraph), `ui/android/README.md` (only if a checklist item is added), and this plan (the "Entry record").

- [ ] **Step 1: Run the suites.** Run `scripts/emulator-selftest.sh ui`, then `all` (run.cloud, API 36, runcloud CLI per `CLAUDE.md`). Expected: `failed=0`, all drives OK, with J28–J31 among the passes.
- [ ] **Step 2: Record** the counts and dates in `user-journeys.md` and here, then run `scripts/test.sh`. Expected: PASS.
- [ ] **Step 3: Commit.** Run `git add docs/testing/user-journeys.md docs/superpowers/plans/2026-12-04-pidroid-v2-phase2d-skills.md && git commit -m "test(android): skills journeys J28–J31 on the emulator"`.

---

## Entry record

- **Task 9, emulator runs (2026-12-04, run.cloud API 36, runcloud CLI):**
  - `scripts/emulator-selftest.sh ui`: passed=39 failed=0 expected=39, 11m41s, all 16 drives OK. J28–J31 (`skill_invoke_from_composer`, `skill_import_review`, `skill_propose_add`, `extension_skill_install`) pass.
  - `scripts/emulator-selftest.sh all`: passed=44 failed=0 expected=44, 4m42s.
  - No infra reruns (no 502/524, no ended session) and no flakes; each run deleted its emulator.

---

## Dependencies

- **`yaml` =2.9.1** (npm, runtime bundle).
  - It is the YAML parser pi-coding-agent 1.8.0 uses for this exact purpose (`package.json` L66 pins 2.9.0; 2.9.1 is the latest patch). It is widely used, pure ESM, and has no Node built-ins on the parse path.
  - CLAUDE.md's dependency rules name Kotlin, Dart and Rust only. This one follows "don't reinvent" and upstream's own choice.
  - `js-yaml` 5.5.0 is already a devDependency but is not upstream's, and frontmatter parity depends on the parser.
- **`zip` =9.9.0** (Rust, crates.io; `default-features = false`, `features = ["deflate-flate2"]`), for import (owner answer 1).
  - It is the de facto Rust zip crate, allowed by "use a widely used third-party package" (CLAUDE.md, Rust).
  - 9.9.0 is still the latest (crates.io `max_stable_version`, checked 2026-12-04 in Task 5).
  - Task 5: `deflate-flate2`, not `deflate`. Import only reads, and zip 9.9.0's `deflate` also pulls `zopfli` (a
    compressor) and switches the shared `flate2` to the `zlib-rs` backend for every user of it (export's `.tar.gz`
    included); `deflate-flate2` decompresses with the `flate2` (miniz_oxide) the workspace already builds.
  - Its `ZipFile::enclosed_name` (zip 9.9.0 `src/read/zipfile.rs` L120–131, `src/path.rs` L235–274) is the first path
    check, but it accepts and normalises a leading `/` and `a/../b`, so `read_archive` also requires the name to equal
    what it returns, then applies PiDroid's own path rules and size checks.
  - Import was accepted (owner answer 1); extension skills (Task 7) need no new crate.
- **No new Kotlin or Dart dependency.**

## Known gaps after 2d

- **Compaction may summarize away a loaded skill.** agentskills suggests protecting it (`adding-skills-support.mdx` L318–325), and Pi does nothing special. A follow-up could tag skill reads in a `beforeCompact` hook.
- **No dedupe of repeated loads** (L327–329).
- **Pi package import (npm or git) and install from a URL** are deferred (owner answer 1). Extension-shipped skills are in 2d (Task 7).
- **Binary files have no first way into a draft.** The `write` and `edit` tools take text, and no tool copies a file. A binary reaches a draft only through `edit_extension` from a version that already holds it (see "Still for the owner").
- **The listing filter is advisory** against a compromised runtime (stated in "Security"). The boundary is the broker, as for everything else.
- **The 1.8.0 upgrade** (owner answer 9).

## Self-review

- **Spec coverage:**

  | Spec item | Task |
  |---|---|
  | §7.7 L539: SKILL.md directories under `/files/skills` | 1, 3 |
  | §7.7 L540: names and descriptions into a section; bodies on demand | 3 (section), `read` (owner answer 7) |
  | §7.7 L541: skill files grant nothing | 3 `skill_grants_nothing`; owner answer 5 |
  | §7.7 L532: explicit invocation | 4 |
  | §7.7 L532: `read_skill` | owner answer 7 (`read`); Task 8 edits the text |
  | §4 Goal 4: agentskills.io `SKILL.md` | 1 (parity), 8 |
  | §7.4 L438: `/files` exportable | 2 `skills_config_exported_and_restored` |
  | §7.3 core-only set; trusted UI | 5, 6, 7; Task 8 adds skills to the set |
  | Owner answer 1: skills in extensions (`pi.skills` or `skills/`, card listing, review on install when shown in full, removal with the extension, clashes, updates, readable by `read`) | 7; Task 8 edits §7.7 L515, L539–541 and §7.4 |
  | Owner answers 10–12: `/extensions` read-only (every version), skills read in place, any file type in skill roots | 7 (`read_installed_extension_and_write_refused`, `listed_location_is_active_version_path`, `binary_files_only_inside_skill_roots`); Task 8 edits §7.3 and §7.4 |
  | Owner answer 13: `edit_extension` | 7 (`ext_edit.rs`); Task 8 edits §7.10 |
  | §11 Phase 2 L806 | the whole plan |
  | Appendix B L1003 / L1015 | 8; Pi package import stays a follow-up (owner answer 1) |
  | Overview 2d: upstream `read`, composer action, pi-coding-agent format and discovery over `ExecutionEnv`, `/resources/skills` listed the same way, `docs/skills.md` Phase 2 note removed | 1, 3, 4, 8 |
  | CLAUDE.md: upstream first and latest versions | cross-check table; 1.8.0 noted; owner answer 9 |
  | CLAUDE.md: no migration | `skills.json` version 1, refused otherwise |
  | CLAUDE.md: dependencies | "Dependencies" |

- **Review Focus:** each line has a test in its owning task: 1 → Tasks 3 and 7, 2 → Task 3, 3 → Tasks 5 and 7, 4 → Task 4, 5 → Task 1. `edit_extension` gets no line of its own: it writes only to the agent's scratch and grants nothing, so it is less likely to bite than these five. Its tests are in Task 7.
- **Type consistency:**
  - `Skill` and `SkillDiagnostic` (Task 1) are used by Tasks 3, 4 and 6.
  - `SkillRecord`, `SKILL_RULES`, `read_with`, `skills_check`, `ui_skills` and `skills_changed` (Task 2) are used by Tasks 3, 5 and 6.
  - `UiSkill` (Task 2) is used by Tasks 4 and 5. `UiSkillReview` (Task 5) has its own type for the card, `SkillProposal` (Task 6).
  - `submit(…, skill)` changes in JS, Rust and frb in one task (4).
  - `SkillKey` (Task 2) is used by Tasks 5 and 7; `ExtSkill`, `Manifest.pi_skills`, `Snapshot::check_types`, `skills_extension_dirs` and `ext_edit` (Task 7) are used only in Task 7; `Skill.source: "extension"` (Task 1) is filled in Task 7.
- **Proportion:** signatures, caps, copy, decisions and test names; no implementation code.
- **Spec gaps and conflicts found:**
  1. **`read_skill` vs `read`.** Spec §7.7 L532 names a `read_skill` tool. The Phase 2 overview (L86), plan 1d's `a2ui` skill and Pi use the ordinary `read` tool. Owner answer 7; Task 8 fixes the spec.
  2. **No rule for who may put skills into `/files/skills`.** `fs:/files:write` is an `ask` whose card shows only the path, so one Allow on an injected write becomes a standing instruction in every future conversation. The spec has no review step. This plan adds one (owner answer 2) and a stored file, `config/skills.json`, that §7.4 does not list.
  3. **Extension skills and `/extensions`.**
     - The spec reads `pi.skills` only for a later Pi package import (L515, L831), and its capability table has no `/extensions` row, while the code denies it (`broker/capability.rs` L495).
     - Owner answers 1 and 10–12 bring extension skills into 2d, read in place, and make `/extensions` readable. Task 8 edits §7.3, §7.4 and §7.7 to match.
     - Pi package import still has no destination defined; the import-and-review path fits it.
  4. **Name and directory.** The Agent Skills spec requires the name to match the parent directory (`specification.mdx` L65); Pi does not enforce it (`docs/skills.md` L83); spec §7.7 is silent. This plan follows Pi for discovered skills and enforces it on PiDroid's own install routes.
  5. **Scripts.** Spec Goal 4 says skills "follow agentskills.io", whose `scripts/` are executable. The spec never says skills' scripts do not run. Owner answer 4 makes it explicit.
  6. **Versions.** The overview cites pi-coding-agent 1.7.0. The latest is 1.8.0 (2026-12-03), and the Durable 1.8.0 upgrade is breaking (owner answer 9).
  7. **Compaction of loaded skills** is not addressed by the spec (Known gaps).
  8. **The Agent Skills standard** is cited from its GitHub source, `agentskills/agentskills` at commit `83021e2` (2026-11-04), which the owner accepted as the reference.

- **Still for the owner:**
  1. **How does a binary file first get into a draft?** Owner answer 12 allows binaries in skill directories, but the agent's `write` and `edit` tools take text, and no tool copies a file (for example from `/inbox`). Today a binary can only come from an installed version, through `edit_extension`.
     - **Options:**
       - (a) leave it, so binaries come only from a user import of a standalone skill (Task 5), not from extensions the agent drafts;
       - (b) add a small built-in tool that copies a file (for example an `/inbox` attachment) into `/workspace`.
     - **Recommended: (a) for 2d.** It adds nothing new and keeps the owner's "kept simple".
