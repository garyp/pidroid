# Agent memory

What agents working on PiDroid learned on their own. `AGENTS.md` holds the owner's guidance and wins over anything
here; see "Agent memory" there for how to keep this directory. This index is loaded into every session: one line per
memory. Read a memory's file (in `docs/agent-memory/`) when its topic comes up.

- [Cloud session disk space](cloud-disk.md): what to delete when the disk fills, and resuming test.sh with --from
- [Cloud session toolchain gaps](cloud-toolchain.md): Android SDK missing: `mise run setup-android`; nextest, deny may be missing; add the Maven mirror init script before any Android build
- [run.cloud emulator cleanup](runcloud-emulators.md): confirm no emulator is left running; the debug package is app.pidroid.debug; installing launches the app (UI test APK: open ui-go); paste composer text; rerun after a stuck state save; relaunch after an "isn't responding" freeze; open the dev variant from the app drawer; airplane mode; the cooldown notice hides notification actions; installing an asset a second time installs nothing
- [GitHub access](github-access.md): only `gh api` REST works; tag pushes, branch deletes and release publishing are blocked
- [GitHub Actions](github-actions.md): read runs and logs with gh api; test workflows with a temporary branch push trigger
- [Timing tests and load](test-timing.md): warm lazy globals before a clock; wait for events with gate.rs, not sleeps; nextest CPU budgets
- [Feature-gated tests](feature-gated-tests.md): default runs skip them; a new host fn breaks a pinned fixture; a schema bump needs a 2.0.0 migration
- [Bundle-leak check false positives](bundle-leak-check.md): look at the matched bytes before assuming a leak
- [Commits and generated code](commits-and-generated-code.md): commit by path; never format generated code
- [Parallel subagents](parallel-subagents.md): disjoint files; no git stash; don't commit their work mid-edit
- [Signing keys](signing-keys.md): throwaway keys on emulators only; the release key is on the owner's machine and in GitHub Actions
- [Anytype](anytype.md): nothing from the owner's fork is committed
- [Journey models](journey-models.md): device journeys default to a text-only model; desktop tests use Anthropic
- [Adding an npm dependency](npm-deps-notices.md): the APK build generates the notices; test.sh holds the audit ignore list
- [Journey subsets](journey-subsets.md): a change to text, layout or approval cards runs the journeys that look for it; UI_ONLY needs dependencies
- [Android refuses hard links](android-hard-links.md): link(2) is EACCES on device; fall back to rename_no_replace; KEEP_LOGCAT for core logs
- [rustfmt and frb_hidden modules](rustfmt-hidden-modules.md): cargo fmt skips them; format with scripts/format.sh
- [Long commands and check agents](long-commands.md): background, poll for PR_CHECKS_EXIT= under 5 minutes; check and merge agents in the background on Sonnet
- [Checking the Skills used list](skills-used-check.md): before merging, compare it with the session's Skill calls
- [Prefilled base cache after a dist rebuild](prefilled-base-cache.md): npm run build makes base-cache stale; run pidroid-prefill before Rust tests that count base builds
- [A refused frb watch is an unhandled Dart error](frb-stream-errors.md): a `watch_*` that returns Err reaches Dart as an unhandled error, not onError; never call one with input it refuses
- [Threads under RLIMIT_AS](rlimit-as-threads.md): malloc arenas eat an address-space cap and later thread spawns fail with EAGAIN; start threads first
- [Testing real network traffic](real-network-apk.md): the debug APK talks to a mock; use the dev variant and a dummy key
- [Typing into a run.cloud emulator](runcloud-typing.md): type_text drops text at a colon; set the clipboard and paste with Control+V instead
- [An arm64 APK crashes at startup on run.cloud](arm64-on-runcloud.md): a translation artifact (JNI jboolean upper bits), not an app bug; test x86_64
- [Getting a model reply in the debug app by hand](emulator-chat-reply.md): save the key `test-key` and use `pidroid-call:` to script the mock's reply on a run.cloud emulator
- [Tunnel to a run.cloud emulator](runcloud-tunnel.md): tunnel.mjs and mock-github.mjs: GitHub checks without an account; needs *.run.cloud
- [Lightest design first](lightest-design.md): a plan adding hand-kept data or a recurring chore names the lightest alternative and what it gives up, and the architect checks it before building
- [Product acceptance requests](acceptance-requests.md): the first request holds a screenshot of every changed card or screen in each variant, and the implementer's own choices
- [Patched isomorphic-git](dependency-patches.md): updating isomorphic-git or pako: object reads, index loops and applyDelta are patched, pako is aliased to a size cap; Node tests need `agent: true` to see patches
- [Probing the runtime's JavaScript on an emulator](probing-runtime-js.md): no console in logcat; append the value to the sent text in admitSend; new emulator per build
- [Screen reads turn semantics on in the app](device-semantics.md): each run.cloud accessibility read holds a SemanticsHandle for about 50 ms
