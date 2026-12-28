> Adapted from the pi-coding-agent 1.12.0 documentation by Mario Zechner (MIT; see /resources/LICENSE-pi-coding-agent.md).

# How PiDroid Works

PiDroid coordinates model requests, tool execution, context assembly, and conversation storage through Pi Durable. A conversation is Durable's record of one chat: its entries (messages, tool calls and results, model changes, compactions) and its documents, committed to a SQLite database in the app's data directory.

Every piece of work is a durable task. A model request, a tool call or a hook's task commits its intent before it runs, so when Android stops the app, the next start resumes where the work was.

## Agent loop

A submitted message is added to the conversation. Durable builds a model request from the system prompt, the conversation's history, the available tools, and the model settings, then sends it through the configured provider.

The provider streams an assistant response, which can contain text and tool calls. Durable records the response, runs each tool call as its own task, and records the results. That completes one turn. If tool results or queued messages require another model request, Durable starts another turn. Otherwise, the run ends.

Messages the user sends while a run is busy wait in the conversation's inbox. Steering messages enter after the current turn; follow-up messages enter after the run has finished its pending work. Stopping aborts the current run.

A tool call can park: it waits for a signal or a time without holding a process. Approvals work this way: the call parks before it runs, and the core wakes it once the user has answered.

## Context

The conversation's history supplies the messages. Durable turns its entries into model-compatible user, assistant, and tool-result messages; compaction replaces older ones with a summary when the context grows too large.

The system prompt is built from the sections of the installed extensions, rendered before each request, followed by the user's own instructions. Only what changed is sent again, which keeps the provider's prompt cache warm. The request also carries the tool definitions and the list of available skills.

Full skill instructions are loaded on demand: you read a skill's `SKILL.md` when a task matches its description. Extensions can add instructions or transform context.

Attachments the user adds in the composer are copied to `/inbox/attachments/<conversation id>/`: each belongs to the conversation it was added in. Images become image content; other files are named by their path.

## Sessions

All conversations of the app live in one Durable session, stored in SQLite. Each entry has an ID and belongs to one conversation. A fork starts a new conversation that shares its parent's history up to an entry and continues on its own.

The model context is rebuilt from the conversation's entries. Compaction inserts a summary entry that replaces older messages in later model requests. The original entries stay in storage, so the app still shows them.

## Interfaces

The Android app shows the conversations. Their entries are streamed from Durable to the UI: messages render as Markdown, tool calls as rows (an extension can declare a tool view for its tools), generated UI inline, and approvals as a trusted card the agent cannot draw. Home shows surfaces the user pinned from a conversation; Inbox shows approvals, failures and other notices.

Notifications reach the user when the app is in the background; an approval can be answered from its notification after unlocking the device.

## Extensions and resources

Extensions are TypeScript modules that run inside the harness. Each one may bring tools, prompt sections, hooks, wraps and tasks, as `defineExtension` describes, and PiDroid's own parts (commands, UI slots, a tap handler, model providers, computed permissions) through `definePiDroidExtension` from `pidroid:extension`. PiDroid's own features are built-in extensions. An extension you write is installed in four steps: you draft it under `/workspace/ext-drafts/<name>`, call `propose_extension`, PiDroid snapshots the draft, runs its tests in a sandbox (a failing test means no card: fix the draft and propose again) and shows the user an install card in the Inbox, and only the user's approval installs that snapshot (loaded without a restart, under `/extensions/<name>/<version>`, with every version kept). The user can turn it off or roll back in Settings → Extensions. 

Skills provide on-demand instructions and supporting files. The bundled resources (this documentation, examples, generated skills and the sources of the packages extensions import) are mounted read-only at `/resources`.

## Trust and permissions

The Rust core is the security boundary. The JavaScript engine, Pi Durable, the extensions and your code run inside it with no direct access to the device: files, network, device actions and model requests are host calls that the core checks against the user's grants. Each check is a request: a verb (`read`, `write` or `call`) on a path, with its concrete parameters, such as `write /fs/files/notes/a.md` for a file or `read /net/https/com.example/page` for a URL.

Defaults:

| Request | Default |
|---|---|
| `read /fs/workspace/…`, `write /fs/workspace/…` | allow |
| `read /fs/files/…` / `write /fs/files/…` | allow / ask |
| `read /fs/inbox/…` | allow |
| `read /fs/resources/…` | allow |
| `read /fs/shared/…`, `write /fs/shared/…` | ask |
| `read /net/…` (GET, HEAD), `call /net/…` (other methods) | ask, then the user chooses the scope |
| `write /ui/surfaces` | allow |
| `call /device/share`, `call /device/open` | ask |
| `call /device/notify` | allow |
| `call /model/<provider>` | allow for the configured provider; other providers denied |
| `call /mcp/<server>/<tool>` | ask, unless the server annotates the tool read-only (then allow); the card shows the arguments; Once covers those arguments, a lasting answer any. Tool names starting `mcp__` are reserved. |

File access not listed (writing `/inbox` or `/resources`, writing `/extensions`) is denied, and a denial by default is final: no card can grant it. A tool declares the requests a call makes; before the call runs, a gate asks the core, and a call that needs the user parks on an approval card showing exactly those parameters. The user's answer creates a grant that holds once, for an hour, or always. The core then checks every host call against the grants, whatever the gate decided.

A tool call asks the user on its own card in the chat, and waits for the answer: before it runs for the capabilities it declares, and while it runs for its nested calls (codemode's included) and for each request it makes with the call's signal, one card per redirect. A request without the signal belongs to no call: it gets no card, fails with `CapabilityRequired: <capability>`, and leaves a notice in the Inbox. The `request_grant` tool, which shows the user a card with your reason, is only for hooks and background tasks, which run outside any tool call and so fail with `CapabilityRequired` when a capability is missing; do not use it for a tool call or to retry one. API keys never enter the engine; requests carry placeholders that the core fills in on the way to the key's own origins.
