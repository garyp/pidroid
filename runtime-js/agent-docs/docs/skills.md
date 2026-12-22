> Adapted from the pi-coding-agent 1.11.0 documentation by Mario Zechner (MIT; see /resources/LICENSE-pi-coding-agent.md).

# Skills

Skills give PiDroid specialized instructions and supporting files for a particular kind of work. PiDroid advertises each available skill by name and description, then loads its full instructions only when the task calls for them.

Use a skill when a workflow needs more context than a prompt but does not need a new executable integration point. Skills can bundle references and assets alongside their instructions.

PiDroid follows the [Agent Skills specification](https://agentskills.io/specification).

## Create a skill

A skill is a directory containing `SKILL.md`:

```text
pdf-tools/
├── SKILL.md
├── scripts/
│   └── extract.js
├── references/
│   └── formats.md
└── assets/
    └── template.json
```

Start `SKILL.md` with frontmatter followed by direct instructions:

```markdown
---
name: pdf-tools
description: Extract text and tables from PDF files. Use when reading, converting, or inspecting PDFs.
---

# PDF tools

Read `references/formats.md` before converting a document. Read `scripts/extract.js` and pass its text to the codemode tool.
```

The description determines when the model considers loading the skill. State both what the skill does and when it applies. Avoid descriptions such as “Helps with PDFs,” which do not provide enough routing information.

Use relative paths from the skill directory when referring to bundled files. PiDroid tells the model where the skill lives so it can resolve those paths.

PiDroid has no shell and never runs a skill's scripts. A skill may include codemode scripts (scripts/*.js using the tools.* API, see codemode.md): read the script and pass its text to the codemode tool. Other scripts are reference only. A skill that needs new abilities pairs with an extension (extensions.md).

## Understand how skills load

PiDroid adds each skill’s name, description, and path to the system prompt, in the `skills` section. It does not add the full instructions.

When a task matches, the model reads `SKILL.md` with the `read` tool and follows its instructions. This keeps detailed guidance out of context until it is needed. Resolve the skill's relative paths against its directory (the parent of `SKILL.md`), and use absolute paths in tool calls. A model might fail to load a relevant skill; the user can force one.

The user can also pick a skill in the composer; its instructions then arrive in the user's message as <skill name="…" location="…">…</skill>.

Set `disable-model-invocation: true` in frontmatter when a skill should be left out of the system prompt and used only when the user picks it in the composer.

<a id="choose-where-it-loads"></a>

## Add it to PiDroid

Built-in skills are generated when the app is built and live under `/resources/skills/<name>/`, which is read-only.

User skills live under `/files/skills/<name>/SKILL.md`, one level deep. To add or change a skill, draft it under /workspace/skill-drafts/<name>/ and call propose_skill; the user reviews and adds it from the Inbox. A skill is listed only after the user has reviewed its current files, and a change to any file needs another review. Writing into /files/skills directly works, but the skill stays unlisted until the user reviews it in Settings → Skills. An [extension](extensions.md#ship-skills) can also bring skills. When two skills share a name, a built-in skill wins over the user's, and the user's over an extension's.

Skill files grant nothing: a skill that tells the model to write a file or fetch a URL still goes through the same capability checks and approvals as any other call. Review unfamiliar skills and their supporting files before adding them.

## Write portable frontmatter

The Agent Skills specification defines these fields:

| Field | Purpose |
|---|---|
| `name` | Command and display name |
| `description` | Routing description shown to the model |
| `license` | License name or bundled license file |
| `compatibility` | Environment requirements |
| `metadata` | Additional key-value metadata |
| `allowed-tools` | Experimental pre-approved tool list (parsed but ignored by PiDroid) |
| `disable-model-invocation` | Hide the skill from automatic model selection |

Names use lowercase letters, numbers, and hyphens, with no leading, trailing, or consecutive hyphens. They can contain at most 64 characters; descriptions can contain at most 1024.

Matching the declared name to the parent directory is the portable choice, since other Agent Skills implementations may require it. `propose_skill` requires it: it refuses a draft whose `name` differs from its folder under /workspace/skill-drafts/.

## Validate and share a skill

Read the skill's `SKILL.md` and follow its relative paths, as the model would, to check that every file it names exists and says what the instructions expect. Then call `propose_skill`; a skill the user has not reviewed is not listed, so the user's review in the Inbox (or Settings → Skills) is what puts it to use.

For examples, see the [Anthropic skills collection](https://github.com/anthropics/skills) and [Pi skills collection](https://github.com/badlogic/pi-skills).
