# PiDroid

PiDroid is a personal AI assistant for power users that runs on your own device, built on
[Pi Durable](https://github.com/earendil-works/pi). It draws its own screens with
[A2UI](https://github.com/a2ui-project/a2ui), keeps working when the app is closed, and can extend and rewrite
itself, asking you before anything that matters.

It runs on Android today; Flutter and Rust were chosen so that iOS and desktop can follow. It is also an
experiment in building an app entirely with AI coding agents, so judge it by how it works rather than by how tidy
its internals are. Read the [known limits](docs/release/known-limits.md) before you rely on it.

## Highlights

- **Security.** The assistant and everything it runs are sandboxed and never see the keys and sign-ins you
  save in Settings.
- **Approval.** Reaching a site, changing your files or pushing code asks first, on a card the assistant cannot
  draw or answer. Allow once, for a conversation, for an hour or always.
- **Privacy.** Conversations and files are stored on your device. Models served through a verified secure enclave
  (Tinfoil) are supported today, and on-device models are planned.
- **Screens made by the assistant.** Forms, lists and charts drawn natively with A2UI, in a conversation or pinned
  to Home.
- **Durable.** Conversations survive restarts; reminders and scheduled runs fire while the app is closed.
- **Self-extending.** The assistant writes extensions and skills, and can change PiDroid's own code on the
  device, offline, once you approve.
- **Tools.** Files, git, web, calendar, MCP servers, and code mode.

## Install on Android

PiDroid needs Android 16 or later on an arm64 phone. Get the signed APK from
[Releases](https://github.com/garyp/pidroid/releases), or add this repository to
[Obtainium](https://github.com/ImranR98/Obtainium). The signing certificate's SHA-256 is:

```
e515cb20c5f944820f74895f14f4dc4b006611c0709014ce7729e6bdb7ef2d62
```

Then add a model provider and start a conversation. Each version's changes are in the
[changelog](docs/CHANGELOG.md).

## How it is built

```text
+------------------------------- Android app (app.pidroid) --------------------------------+
|  Flutter UI (Dart)                           Kotlin adapters                             |
|  Home, Inbox, Conversations, Settings        foreground service, alarms, Keystore,       |
|  A2UI renderer, trusted approval card        calendar, folders, notifications            |
|        |  flutter_rust_bridge                      ^  JNI                                |
|        v                                           |                                     |
|  +----------------------------- Rust core (trusted) ---------------------------------+  |
|  |  permissions + audit   secrets   SQLite storage   files   network egress          |  |
|  |  model gateway + budgets   MCP + sign-in   extension pins   on-device JS build    |  |
|  +-----------------------------------------------------------------------------------+  |
+------------------------------------------------------------------------------------------+
   | messages only                       | pipes                    | pipes
   v                                     v                          v
+-- agent runtime (isolated) ---+  +-- code mode (isolated) --+  +-- converter (isolated) --+
| QuickJS: Pi Durable, pi-ai,   |  | QuickJS, one process     |  | HTML to text, images,    |
| A2UI agent SDK, extensions;   |  | per script               |  | TypeScript, Rolldown     |
| extension tests run in copies |  |                          |  |                          |
+-------------------------------+  +--------------------------+  +--------------------------+
```

A trusted Rust core owns storage, network, secrets and permissions. The assistant (Pi Durable in QuickJS, in
isolated processes) reaches the world only through messages the core checks. Each box below the core is a
kind of process, and Android starts a fresh one for each script, each extension test and each new version of the
assistant's code. The full design is in the
[architecture spec](docs/superpowers/specs/2026-11-24-pidroid-v2-architecture-design.md).

## Build from source

```bash
mise install && mise run setup-android && mise run setup-flutter
mise exec -- scripts/test.sh      # the whole suite
```

What you need first, how the tests are organised and where things are in the repository is in
[docs/DEVELOPING.md](docs/DEVELOPING.md). Building an APK you can install is in
[ui/android/README.md](ui/android/README.md).

## Project

This is a single-user project without a support promise. Bug reports and ideas are welcome as issues. The rules
the coding agents follow are in [AGENTS.md](AGENTS.md), and open work is in `.tickets/`.

## License

PiDroid is licensed under the [Apache License 2.0](LICENSE). The built APK also includes Anytype's API bridge client,
which is under its own license, the Any Source Available License 1.0. Vendored third-party files keep the licenses
that come with them.
