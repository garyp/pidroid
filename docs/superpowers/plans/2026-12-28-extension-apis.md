# Plan: official extension APIs A1 to A5 (pid-fics)

Architect (Opus), 2026-12-28. Upstream checked: @earendil-works/pi-durable 1.12.0 (latest and pinned).

## Findings
- `permissions` refuses device requests (`checked()` in computed-permissions.ts; `is_declared_kind` in ext/manifest.rs). So pid-omnu waits for this.
- No new host function, so INTERFACE_VERSION stays 11. No stored format change.
- agent-docs/docs/extensions.md errors to fix: `declares: []` is refused by manifest.rs; the calendar paragraph says installed tools can't mark external content (`untrustedContent` does).
- fs-tools and fs-search stay non-standalone afterwards (moveFile, names declared in approvals.ts, vfs-env types): file a follow-up.

## APIs (each a `bind(ext)` module in runtime-js/src/pidroid/, exporting `ext`)
- **A1/A2 `pidroid:files`**: `resolvePath(path, cwd)` (= toolPath, pure; upstream `FileSystem.absolutePath` needs an env, which permission functions lack) and `envFs(env, context): { promises: NodeFsPromises }` (type alias of IsoGitFsPromises; reads take turns per extension, apart from the core's, so hung reads starve nobody else). Errors carry POSIX `code`. Document limits (promise API only, no symlinks/modes, reads up to 32 MiB). Do NOT export VfsExecutionEnv, vfsEnv, DEFAULT_CWD.
- **A3 `pidroid:device`** adds `DeviceError(code, data)`, `toolResult(run, {details?, listPointer?})`, `errorResult(data)`; move device-tool.ts and the class into pidroid/device-result.ts. New manifest item `device:<source>` valid only if the source is in `decl::sources()` at `/device/<source>`. `checked()` accepts `/device/<name>`, verb read|call, args object with string `op`, rebuilt with deviceRequest; `listed()` needs the matching item. Rust still validates the op. Install card line from the source's distinct `card.line`s (proposal.rs). Accept an empty `declares`.
- **A4 `pidroid:time`**: `now(): LocalTime & {date, weekday}`, `local(ms)`, `resolve(local, zone?)`; LocalTime = {ms, local: 'YYYY-MM-DDTHH:MM', zone, offset}. Over existing time_* host calls; host error text passes through. core/schedule keeps host calls.
- **A5 `pidroid:images`**: `MAX_IMAGE_BYTES`, `imageProcessor` (upstream's ImageProcessor), a frozen object per binding.

## Wiring per module
build-config.json `pidroidModules`; pidroid/modules.d.ts; the pidroidBind registry; pidroidMock in ext-test.ts (files real; time spies on fixed 2027-01-04T09:00 UTC; images.prepare spy; DeviceError/toolResult/errorResult real); test/derived.test.mjs map; test/pidroid-modules.test.mjs device list; extensions.md (Available Imports row, example with signature and errors, sandbox list).

## Split
pid-fics replaces imports of tool-paths, iso-fs, device-tool, vfs-env, host, image-processor. It does not touch declareCapabilities/declareToolTraits (pid-omnu: permissions objects, definePiDroidExtension, pidroid.declares, untrustedContent). Leave git behaviour and iso-fs.ts internals to the git thread. past-conversations/fs-search imports are pid-i732.

## Tasks, one PR each, in order
1. (Sonnet) pidroid:files. git, tickets (toolPath only), device (toolPath). git edits: two imports become one, toolPath( -> resolvePath(, one type import and header in git/fs.ts. Extend the test `the_converted_built_ins_import_nothing_from_the_approvals_module` (computed-permissions.test.mjs) into a guard: no file in builtins/ imports (types included) from outside its folder except a listed set. Tests: tool-paths parity and git-fs through the public module; an fs call under a tool's context carries that call's lease; git and tickets requests unchanged.
2. (Sonnet) pidroid:time and pidroid:images; calendar section uses now() with same fallback; fs-tools uses images. Tests: exact host args, errors, skipped time, undefined vs throw, mocks, unchanged section text and limits.
3. (Opus) device results and device:<source>; device and calendar use toolResult/errorResult; device `share` uses api.env.cwd (error result if no env). Tests: declared/undeclared/missing op/wrong verb/extra keys; Rust ext_manifest known/unknown/duplicate/empty; install card lines; integration: installed extension's computed share raises the same card as the template and Deny stops it; results byte-identical.
4. (Opus, fresh) security and API review: no raw hostCall, lease-less env or shared mutable core object exported. File the fs-tools/fs-search follow-up; note new modules for release notes.

Checks: npm test, typecheck, bundle build, focused cargo nextest (ext_manifest, proposal, loader, derived, interface_pin, time_fns, images), scripts/pr-checks.sh. After a dist rebuild run pidroid-prefill before tests counting base builds.

Owner decisions needed: none. Report as decided at phase end: extensions can read the phone's time zone without a permission; installed extensions can compute device requests they could already declare as templates.
