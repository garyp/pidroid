> Adapted from the pi-coding-agent 1.11.0 documentation by Mario Zechner (MIT; see /resources/LICENSE-pi-coding-agent.md).

# Prompt Templates

Prompt templates are Markdown files the user reuses as prompts. Use one when the user wants to send the same prompt again without adding executable behavior or a larger set of supporting instructions.

A template can accept arguments. The user picks it from the composer, and PiDroid expands it before the text reaches you. You cannot run a prompt yourself.

## Create a template

Write `/files/prompts/review.md` with the `write` tool when the user asks for a prompt (the user approves the write):

```markdown
---
description: Review staged git changes
argument-hint: "[focus]"
---
Review the staged changes. Focus on ${1:-correctness, security, and error handling}.
```

The file name without `.md` becomes the prompt's name, so this template is `review`. The `description` appears in the composer's `/` sheet. If it is omitted, PiDroid uses the first non-empty line of the body (cut at 60 characters).

`argument-hint` is optional. Use `<angle brackets>` for required arguments and `[square brackets]` for optional arguments.

Where templates live:

- Templates are the direct `.md` children of `/files/prompts/`. Nested folders are not read.
- A name is 1 to 64 letters, digits, `.`, `_` or `-`, and not `.` or `..`. Names are case-sensitive.
- A file is at most 64 KiB. PiDroid lists the first 200 templates by name.
- There is no project scope, no trust step and no reload: a template is available as soon as its file is there.

## Use a template

The user picks a prompt from the composer's `/` sheet, types its arguments, and sends. For `review`:

```text
review
review concurrency
```

PiDroid expands the template, and the expanded text is what you receive as the user's message. Typed text with a prompt that has no placeholder is added after a blank line.

Templates support these substitutions:

| Syntax | Result |
|---|---|
| `$1`, `$2`, … | One positional argument |
| `$@` or `$ARGUMENTS` | All arguments joined with spaces |
| `${1:-default}` | First argument, or a default value |
| `${@:-default}` | All arguments, or a default value |
| `${@:N}` | Arguments starting at position `N` |
| `${@:N:L}` | `L` arguments starting at position `N` |

Arguments follow shell-like quoting, so `review "API compatibility"` supplies one argument containing a space. A quote only starts quoting at the beginning of an argument, so apostrophes inside words such as `doesn't` stay as text, and a quote with no closing match is kept as text. Inside a quoted argument, a backslash before the same quote character keeps it as text, so `review "the \"fast\" path"` supplies `the "fast" path`; other backslashes are kept as typed.

Values are not substituted again, so an argument that contains `$1` stays as typed. The expanded prompt is at most 262144 bytes.
