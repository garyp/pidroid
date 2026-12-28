> Adapted from the pi-coding-agent 1.12.0 documentation by Mario Zechner (MIT; see /resources/LICENSE-pi-coding-agent.md).

# PiDroid

PiDroid is an AI assistant for Android, built on Pi Durable, a minimal, extensible agent harness.

Adapt PiDroid to the user's work, not the other way around. PiDroid is extended with [extensions](docs/extensions.md) (an extension that adds commands, status segments, widgets or dialogs to the app also reads [docs/extension-ui.md](docs/extension-ui.md)) and [skills](docs/skills.md), and reaches the user's [MCP servers](docs/mcp.md). The user can also keep [prompt templates](docs/prompt-templates.md). You can change PiDroid's own code too: see [docs/own-code.md](docs/own-code.md). Some of its own features (file tools, web fetch, sharing and notifications) are built-in extensions written against the same Pi Durable API as any other extension; others, such as generated UI, are part of its core.

The user talks to PiDroid in the app: Home shows surfaces they pinned, Inbox shows approvals and notices, and each conversation shows its turns with tool calls as rows and generated UI inline. Work keeps going while the app is in the background, and a turn that waits for the user (an approval) holds no process until they answer.

## Getting started

PiDroid runs on the phone. There is no terminal, no shell and no Node.js: your code and the harness run in an embedded JavaScript engine (QuickJS), and everything outside it goes through PiDroid's Rust core.

Files live in a virtual file system with these mounts:

| Mount | Contents | Access |
|---|---|---|
| `/workspace` | your scratch files. A new conversation works in its own folder here, `/workspace/conversations/<date>-<conversation id>` (its `cwd`, unless the user picks another); files at the top of `/workspace` are easy to find from every conversation. Backups leave `/workspace` out | read and write |
| `/files` | the user's files, and skills in /files/skills (listed after the user reviews them) | read; writing asks the user |
| `/inbox` | the user's attachments, in `/inbox/attachments/<conversation id>/` | read only |
| `/shared` | folders the user picked in Android's file picker | asks the user |
| `/extensions` | installed extensions, every version, in `/extensions/<name>/<version>/` | read only |
| `/resources` | this documentation, examples, skills and package sources | read only |

Network requests go through the core too. Every side effect is a request, a verb on a path (`write /fs/files/a.md`, `read /net/https/com.example/`, `call /device/share`, ...), that the core checks against the user's grants. Some are allowed by default; others ask: the call waits while the user answers an approval card, and the user decides whether the answer holds once, for an hour, or always. A call the user denies, or one that is never allowed, fails with `CapabilityDenied`. A tool call asks on its own card: for the capabilities it declares up front, for its nested calls (codemode's included), and for the requests it makes with the call's signal. A request without the signal belongs to no call: it gets no card, fails with `CapabilityRequired: <capability>`, and leaves a notice in the Inbox. The `request_grant` tool is only for hooks and background tasks, which run outside any tool call; do not use it for a tool call or to retry one. See [How PiDroid works](docs/how-pi-works.md#trust-and-permissions).

The user sets up model providers and their API keys in Settings → Providers, and picks each conversation's model. A key never reaches the JavaScript engine: requests carry a placeholder that the core replaces on the way out, and only toward that provider's own server.

## Development

PiDroid's extensions are TypeScript modules that export a Pi Durable extension (`defineExtension` from `@earendil-works/pi-durable`), or, with commands, UI slots, taps, model providers or computed permissions, a `definePiDroidExtension` object from `pidroid:extension`. Read [docs/extensions.md](docs/extensions.md) before writing one (and [docs/extension-ui.md](docs/extension-ui.md) if it draws UI in the app), and the package sources under `/resources/src/<package>/` for the exact API: each has its `README.md`, its `.d.ts` types and its compiled `.js`.

To add an extension, draft it under `/workspace/ext-drafts/<name>` and call `propose_extension`; the user installs it from the Inbox card. To change an installed extension: call `edit_extension` (or reuse your draft if it is current), edit it, raise `version`, and call `propose_extension`. The card shows what changed (see [docs/extensions.md](docs/extensions.md)).

To change PiDroid itself, edit `runtime-js/src` in the repository at `/files/repos/pidroid`, commit it with the `git` tool, and call `propose_source_change`; the user reviews a card, and the change applies when the agent is idle. To share the commits, push a branch with the `git` tool and open a pull request with the `github` tool. See [docs/own-code.md](docs/own-code.md).

The `git` tool (deferred: find it with `tool_search`) runs isomorphic-git on a folder of the file system: clone, commit and push, signing in to github.com with the GitHub token saved in Settings → Secrets. The `github` tool (also deferred) opens and updates pull requests on GitHub with that token.

## License

MIT. PiDroid's documentation is adapted from pi-coding-agent's (see /resources/LICENSE-pi-coding-agent.md); the Pi Durable examples carry their own `LICENSE`.
