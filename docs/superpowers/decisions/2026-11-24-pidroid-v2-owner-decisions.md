# PiDroid v2: Project Owner Decisions

- **Date:** 2026-11-24
- **Source:** design conversation between the project owner and the design author (Claude Code session `session_01UCJ3BEvm8CKanFQsWqijrP`), including the interactive resolution of the Elephant-Goldfish review of the architecture design.
- **Related:** [architecture design](../specs/2026-11-24-pidroid-v2-architecture-design.md).

This record lists decisions the project owner made and the reasons the owner gave. The design document gives the technical rationale for each.

| # | Decision | Owner's stated reason |
|---|---|---|
| 1 | Rebuild PiDroid from scratch on a new, empty branch rather than evolve the current app. | The current UI is "pretty terrible", being based on Pi Coding Agent's TUI. The current architecture "doesn't seem like the right choice", though the existing code has good ideas, hard-won lessons and useful parts. |
| 2 | Use **Pi Durable** as the internal agent harness, purely as an engine. Not pi-coding-agent. | The owner is "a big fan of Pi" and its philosophy and code quality. A survey of non-Pi harnesses was requested before finalizing, and found nothing clearly better. |
| 3 | Decouple the UI from the agent through **A2UI**. | A2UI has improved a lot, including small-model support (Express). A survey of other agent-UI protocols was requested, with a bias toward A2UI unless something was clearly better. Nothing was. |
| 4 | Use a **Flutter** UI shell, with a Rust core and thin Kotlin adapters (approach A). | Flutter's strengths and its integration with the other layers outweigh the cost of a fourth language. The owner noted that the number of languages "feels like a lot" and accepted it. |
| 5 | Target **Android first**: Pixel 10 Pro and newer, on the latest Android only. iOS and Linux desktop later. | No interest in supporting old devices or OS versions. |
| 6 | The product is an **assistant first**. Coding is mainly for extending PiDroid itself. Example areas (knowledge management, tasks, finances, on-device capabilities) are examples only, not planned features. | "I just want a solid, well functioning agent that can be easily extended with custom abilities. The actual custom abilities can come later." |
| 7 | **Self-extension:** on-device TypeScript extensions as much as possible, and repository changes for low-level work. | Both kinds of extension are wanted. |
| 8 | **Don't over-engineer.** | Stated directly. |
| 9 | **Distribution:** Obtainium for now. The owner is the main user; there will be a later public release for power users. | — |
| 10 | **Replace** the current app under the same package id, with no data migration and no side-by-side install. | The current app is only used for testing. |
| 11 | **v1 is cloud-model only.** On-device models are a "very fast follow" and the last phase in the spec. v1 includes all the plumbing needed to add them. | Get the core architecture working first. |
| 12 | **On-device engine:** LiteRT-LM and llama.cpp are both candidates. A bake-off decides; ship whatever passes. | llama.cpp was originally pursued for reliable tool calling and GGUF model availability (the earlier branch work and Ente's Ensu were references). LiteRT-LM is the route to the Tensor NPU. |
| 13 | **Security boundary:** the Rust core is the only hard boundary. All JavaScript, meaning Pi Durable and every extension, is treated as untrusted. | Per-extension isolation "goes fundamentally against Pi Durable's architecture … let's not try to fit a square peg into a round hole." |
| 14 | A **multi-layered permission model** is future work. The JS harness could enforce advisory, per-extension permissions to catch *buggy* extensions. Rust stays the boundary against *malicious* code. How extensions are loaded should keep this possible. | Protect against inadvertent damage, such as deleting data, as well as malice. |
| 15 | **Privacy labels are deferred** until after on-device models, and will get their own investigation and design. | More requirements are expected that need separate design. |
| 16 | **Release-readiness hardening** (process split, adversarial suite) comes **after** on-device models. | Owner preference on ordering. |
| 17 | **Manual export/backup** is in v1. Automatic pre-upgrade snapshots are rejected; a schema-version-triggered backup is "Later". | Android apps are not normally aware of being upgraded. |
| 18 | **Measurable targets are guidelines**, not hard requirements, and are revisable during implementation. | — |
| 19 | **Strict layer separation with clean interfaces** (agent harness, UI shell/renderer, storage, and so on), so implementations can be swapped for experiments and components reused across platforms, with platform-specific replacements plugged in. | Ease of experimentation and cross-platform reuse. |
| 20 | **The JavaScript engine** starts with QuickJS. V8, built from source in our own CI, is the fallback. | Accepted after reviewing the QuickJS vs V8 trade-offs and the availability of prebuilt V8. |
| 21 | **Extensions are standard Pi Durable extensions.** PiDroid provides per-extension `pidroid:*` host modules and a manifest. There is no wrapper SDK around `defineExtension`. | Avoid our own extension API. The agent can use Pi's docs and examples, and extensions stay portable to other Pi Durable hosts. |
| 22 | **If both on-device engines pass the bake-off, ship both,** selectable per model. | So the owner can test and compare runtimes and models on device for their own use cases. |
| 23 | **Extension metadata lives in a standard `package.json`**, using Pi's `"pi"` key plus a `"pidroid"` key, not in a separate `pidroid.extension.json`. | Standard tooling, and alignment with Pi's package convention. |
| 24 | **A2UI is a built-in Pi Durable extension.** Its system prompt is generated by the A2UI SDK from the catalog. | No special host path; one source of truth for what the model may render. |
| 25 | **One generic credential mechanism serves all pi-ai providers.** No Rust code is written per provider. | Simplicity; add providers by configuration. |
| 26 | **Low-level repository changes are ordinary app development** of the GitHub repository, not an app feature. Clarifies OD-7. | It's just standard development of an app whose source is on GitHub. |
| 27 | **A chat transcript or terminal-like UI is not an anti-goal.** | A chat transcript is such a common agent interface that some version of it is likely. |
| 28 | **Common functionality (MCP and others) comes as built-in extensions,** chosen from a catalog of the pi-coding-agent features lost in the move to Pi Durable. Some come in v1, the rest in a follow-up. | Parity with useful Pi features without a custom host API. |
| 29 | **The product is PiDroid v2,** not a new product name. | — |
| 30 | **v1 uses an API key** for its cloud provider. Subscription OAuth comes later. | Avoids the open question about provider terms for subscription tokens in a third-party client. |
| 31 | **Conversation UI renders from the transcript.** Per tool call the transcript stores args, output and Pi Durable's `details`. Extensions declare an A2UI template per tool, stored once per version. `surfaces.db` is only the cache for Home. | Per-call stored surfaces were fragile and duplicated the transcript. This follows pi-coding-agent's pattern and avoids the old PiDroid reconstruction pitfalls. |
| 32 | **Spike 0.1 is narrowed.** Durable's env conformance, and the full `ExecutionEnv`, move to Phase 1. | The spike only has to show that Pi Durable runs on QuickJS inside Rust; the file-system layer is foundation work. |
| 33 | **Model-generated UI goes through a `render_ui` tool.** The model's Express is the tool argument, and the compiled A2UI wire messages are stored in the call's `details`. | One mechanism for model UI and tool UI, and the UI never needs the JS compiler to render. |
| 34 | **Self-modification works fully offline** (2026-12-16). From install, the user can change PiDroid to fit their needs with no network, account or token. Pushing changes to an upstream repository and tracking tickets are optional extensions to that workflow, never requirements; self-modification is core app functionality. Applied in `docs/superpowers/specs/2026-12-16-pidroid-v2-git-source-editing-design.md`. | "When you install the app you should be able to immediately start modifying it to fit your needs. The abilities to push back to an upstream repo and to track tickets should both be optional extensions to the workflow." |
