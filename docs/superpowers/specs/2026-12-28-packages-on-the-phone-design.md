# npm packages on the phone: one system for PiDroid and its extensions (pid-8far)

Software architect, 2026-12-28. Design only; nothing is built from this. It replaces the design of 2026-12-27, which
covered only PiDroid's own packages. Based on main a13b8b09, `docs/architecture.md`, and the upstream check of
2026-12-27 (section 9). The author read code and upstream sources and ran nothing.

Status: agreed. The independent review (`2026-12-28-packages-on-the-phone-review.md`: "change this first, then build")
is applied, with the changes marked **[R1]** to **[R7]** and summarised in section 13. The owner answered the one open
question on 2026-12-28 (section 8). Product requirements: the note of 2026-12-28 on pid-8far (G1: PiDroid's own
packages; G2: extensions' packages; requirement numbers below are that note's).

## 1. Goals

Owner, 2026-11-30: "Update any JS without reinstalling the APK, including moving to a new Pi Durable version by
prompting the agent and reloading the JS bundle."

Owner, 2026-12-28: "another major goal is the ability to build extensions with their own package.json dependencies
that can pull stuff from npm. That would also allow more of the currently built-in extensions to be packaged as
standalone extensions."

So one system has three users:
1. PiDroid's own source, when it moves to other versions of its packages.
2. An installed extension that declares npm dependencies.
3. A built-in extension, which should be packaged like an installed one and ship in the APK.

## 2. What exists

- PiDroid's own source is built on the phone by Rolldown in the isolated converter process, from the shipped source
  plus edits. The APK ships only the npm files that build read.
- An installed extension is not bundled. Each file is stripped of TypeScript and loaded as a module. It may import
  only its own files, the `pidroid:*` modules, and a fixed list of shared packages that resolve to the harness's own
  copies (`virtualSpecs` in `runtime-js/build-config.json`: Pi Durable, pi-schema, chord's context, pi-ai,
  `@a2ui/agent`). It cannot use any other npm package.
- A built-in is compiled into PiDroid's own bundle, so it can use any package PiDroid ships. That is the main thing a
  built-in can do that an installed extension cannot. Three do: git (isomorphic-git), tinfoil (`tinfoil`) and tickets
  (`yaml`).
- An installed version records an "API stamp" (the shared packages' versions and the import map's hash). When the
  stamp changes, the version is tested again before it loads.
- A user job lets work the user started on a trusted screen use the network with no card (`broker/job.rs`).

## 3. The design in one page

**One package store.** A folder owned by Rust holds unpacked packages, each under its integrity hash. Nothing in it is
tied to who asked for it. It has two layers: packages shipped in the APK (read-only) and packages downloaded on the
phone.

**One lock per consumer.** A consumer is PiDroid's source or one version of one extension. Its lock lists every
package it uses: name, version, integrity hash, download address, and its own dependencies. A lock only points into
the store.

**One build.** Each consumer is bundled by Rolldown in the converter from its own files plus the packages its lock
names. PiDroid's source already works this way. An extension with dependencies becomes one bundle per version. An
extension without dependencies loads as it does today.

**One fetch.** Rust downloads from `registry.npmjs.org` and checks each compressed file against the lock's hash; the
converter unpacks it (section 5.2) **[R6]**; the store gains it whole. A package already in the store is never downloaded again. Install scripts
never run.

**One review.** A package change is not a new kind of proposal. It is a change to a `package.json` inside a change the
user already reviews: an extension proposal (G2) or a source proposal (G1). The core reads the packages from that diff
and adds a Packages section to the same card. There is no separate "propose packages" tool. When the reviewed-change
primitive (pid-btix) exists, this is one more section of it.

**One resolver, behind the lock.** When a consumer has a `package.json` and no lock, `deno_npm` resolves it into a
lock (section 9). The lock is the interface: the installer takes a lock from anywhere (the resolver, a repository) and
never knows how it was made. The resolver is one converter operation, `package.json` and registry documents in, a
lock or the names it still lacks out, so it can be replaced without touching the installer.

Everything else is what each consumer already has: the proposal card, the tests, the version switch, the fallback.

## 4. The coordinator's four questions

### 4.1 Where dependencies are stored, and different versions of one package

In the store, by integrity hash. Two extensions may use different versions of the same package: each has its own lock
and its own bundle, so they never meet. Two extensions that use the same version share one copy on disk. In memory
each bundle carries its own copy, which is what keeps them independent.

A package stays while any kept version of any extension, or any kept PiDroid version, names it, so turning a version
back on and rolling back need no network (requirement 7). Deleting an extension frees what nothing else uses.
Settings shows the space each extension's packages take, counting a shared package once and saying it is shared
(requirement 10).

### 4.2 Packages that must be shared with PiDroid

Some packages only work as one copy, because objects made by one copy are not recognised by another: an extension's
tool must be registered with the harness's Pi Durable. The shared set is today's `virtualSpecs` list. For these:

- **Never a private copy.** A shared package is never in an extension's bundle and never in its lock or download.
- **How, in the bundler [R1].** Rolldown ignores `peerDependencies`, and its `external` option makes a CommonJS
  package that `require()`s a shared package throw at load (both tested by the reviewer). So PiDroid's own Rolldown
  plugin resolves each exact name in `virtualSpecs` to a small virtual module that re-exports the harness's copy;
  that worked for ES and CommonJS packages. Any other subpath of a shared package is refused by name, never bundled,
  or it would bring in a second copy.
- **How, in the resolver [R2].** `deno_npm` silently drops a peer whose range does not match. So the resolver is given
  every shared package as a root requirement at the running version, and its unmet-peer diagnostics are the check. A
  dependency that lists a shared package under ordinary `dependencies` at a version PiDroid does not run would make
  the resolve fail, so the resolver is also given npm `overrides` (`NpmVersionResolver.overrides`) that pin each
  shared package to the running version. The resolve then succeeds and a peer mismatch is still reported (tested by
  the reviewer). The `dependencies` case gives no diagnostic under the override, so PiDroid compares those ranges
  itself to produce the warning.
- **A mismatch warns; it does not refuse [R4].** Of 11 published packages that use Pi Durable, 5 pin an exact older
  version and 2 list a shared package under `dependencies`; refusing would turn most of them away and turn extensions
  off at each Pi Durable upgrade. The card says "made for Pi Durable 1.10.0, PiDroid has 1.12.0", the user decides
  (OD-36, requirement 4), and the extension's tests run against PiDroid's copy as they do now. A third-party package
  that lists a shared package under `dependencies` gets PiDroid's copy with the same warning. An extension the
  assistant writes is told to use `peerDependencies`.
- After PiDroid's own packages change, installed extensions are tested again (the API stamp already does this) and
  only one that fails is turned off. The upgrade card names the extensions whose stated ranges no longer fit.

The spike (`docs/superpowers/spikes/2026-12-28-npm-packages.md`) adds:
- The resolver gets documents for shared packages that the core makes: the running version only, with no dependencies.
- PiDroid compares every declared range on a shared package itself, the extension's own `package.json` included:
  `deno_npm` reports nothing for it.
- PiDroid checks every package's declared ranges: `deno_npm` drops a registry package's `file:` dependency silently.

### 4.3 Lock files, and the build order

An extension's lock is made and kept by PiDroid, next to the installed version. It makes a restore, a second phone and
a re-test use exactly the same packages.

Where the lock comes from:
- An extension the assistant writes on the phone has no lock, and nothing on the phone can make one without a
  resolver. This is the main case.
- An extension that arrives with a lock (from a repository, later) uses it as it is, after checking it is consistent
  with its `package.json`.

**This changes the order I proposed.** In the first draft "install from a lock" could ship alone, because PiDroid's
own lock comes from its repository. For extensions it cannot: without the resolver, the main case does not work. So:

1. Store, fetch, integrity check, capped unpack, and bundling an extension with dependencies from a given lock. This
   is still the first thing built and tested, because everything else stands on it.
2. The resolver. Not shipped separately from step 1 for extensions.
3. PiDroid's own package upgrades, which reuse 1 and 2 and add the harder parts (stored data after a fallback, section
   6).

Extensions come before PiDroid's own packages. They are the lower risk: a broken extension is turned off, while a
broken harness has to fall back.

### 4.4 What each built-in needs to become a standalone extension

"Standalone" here means: its own folder with a `package.json`, built and loaded exactly as an installed extension,
shipped in the APK already installed, with its packages in the store's shipped layer so it works offline from the
first start (OD-34).

**The shipped layer holds whole packages [R7].** The files the APK ships today for PiDroid's own build are only the
ones that build read. A partial package is not what its integrity hash names, so those files stay outside this store.
The shipped layer holds whole packages, and only the ones shipped extensions name: `isomorphic-git`, `tinfoil` and
`yaml` with all they need are 13.5 MB unpacked (reviewer's measurement).

**Moving a built-in out keeps its name.** Its documents, grants and secrets hang on that name, and built-in names are
reserved (`ext/mod.rs`). Each move needs an upgrade test from the last release for its data and grants. When the user
has installed a newer version over a shipped one and an app update ships a newer one still, the user's stays active
and the shipped one is offered as an update. If the user's version fails its tests after the app update, PiDroid
falls back to the shipped version with a notice instead of turning the extension off, so an app update cannot leave
someone without git or Tinfoil while a working copy sits in the APK.

**Turning off, upgrading and replacing (owner, 2026-12-28).** Every built-in extension, which is everything in
`runtime-js/src/builtins/`, can be turned off, upgraded and replaced like an installed one. The core modules in
`runtime-js/src/core/` are not extensions and are not covered.

- Turned off stays off across app updates. Its documents, grants and secrets are kept, and turning it on again brings
  them back.
- The APK's copy cannot be deleted, so Settings can always go back to it.
- A user's version stays active when an app update brings a newer shipped one. The app says so once, quietly, and
  Settings offers the shipped one (product decision, 2026-12-28).
- If the user's version fails its tests after an app update, the shipped version runs, a notice names the extension and
  the reason, and the user's version is kept, turned off, for the assistant to update.

| Built-in | npm packages | What it still needs |
|---|---|---|
| docs, web-fetch, github, past-conversations | none | Nothing but the packaging. (past-conversations: its type import, pid-i732.) |
| ask-user | none | `askerName` removed (owner's question 1 on 2.4.0). |
| tickets | `yaml` | This design. |
| tinfoil | `tinfoil` and its dependencies, and three pi-ai lazy API modules that are already shared | This design. Its build uses the package's browser build (`browserBuilds`), so the bundler must honour that for an extension too. |
| git | `isomorphic-git` | This design, and a decision: PiDroid patches isomorphic-git for size caps (`build-config.json` `patches`, `docs/agent-memory/dependency-patches.md`). A standalone git extension gets the unpatched package unless patches can be declared per consumer (section 5.3). |
| device, calendar | none | Nothing beyond the `pidroid:*` modules they now use. |
| fs-tools, fs-search | none | Nothing beyond `pidroid:images` and exported types. |
| status-line | none | Nothing but the packaging: it stays an extension (`2026-12-27-extension-objects-design.md`, section 4.3). |

The rest (`runtime-js/src/core/`) is core and stays in PiDroid's bundle.

One more thing packaging needs: a way for the APK to ship extensions as installed. Today a built-in is registered in
`harness-adapter.ts` by name. A shipped extension would instead sit in a read-only layer of the extension store, the
same idea as the package store's shipped layer. The harness then names no extension at all, which is what OD-35 asks
for.

## 5. Details

### 5.1 The flow for an extension

1. The assistant proposes the extension as today. Its `package.json` may now have `dependencies` and
   `peerDependencies`.
2. **Look-up, when needed [R3].** A proposal with no lock is first resolved from the packages already in the store, with
   no network: the resolver gets their own `package.json` files as its registry documents. Only if that lacks a package,
   or the proposal's lock names one that is not stored, does PiDroid have to ask the registry before it can list
   anything. A look-up is many requests whose paths are not known at the
   start (92 documents for one large package), so the proposing tool call asks once for `read` on the registry by
   prefix, which the broker already grants as one answer for that call. The card names the extension and the
   packages it asks for, says that their names and the names of the packages they need go to npm, and installs
   nothing. A lasting answer is the user's to give (OD-36), and the card says what it means: anything in that scope
   may then read the registry without asking. The look-up shows progress and Stop ends it.
3. **The install card** is the normal one with a Packages section: the packages asked for by name and version, how
   many more they bring in, the total download size, that they come from npm, and the full list on a tap (OD-37). The small registry document has neither a download size
   nor a publish date **[R5]**: a one-byte range request per chosen tarball gives the exact size and, from
   `Last-Modified`, roughly the date (in the reviewer's six samples it was right for four and made two old versions look
   newer; it is the server's header, not a documented promise). One
   plain line: this code runs as part of the extension, with the extension's permissions and no more. It also names
   what the user should know: a package published in the last few days, and anything refused with its reason. These
   inform; the user decides (requirement 4).
4. On Allow: install exactly the lock the card showed, never resolving again in between. Fetch what is missing,
   check, unpack, bundle, run the existing tests. A change with packages can only be built and tested after Allow,
   because nothing is downloaded before it: its card cannot show a test result, and a failed test installs nothing. The download is part of the install the user just allowed on a
   trusted card, so it runs as a user job whose scope is the lock's exact tarball addresses; `job.rs` needs no change.
   The lock is stored with the version.
5. A failure at any step leaves the installed version running untouched, names the package and the reason in plain
   words, keeps the proposal, and offers to try again (requirements 8 and 9). A limit names its number. Nothing is
   half installed: the store only gains whole, checked packages, and the version is written last.

So an install takes at most two answers. With a lock and every package on the phone it is one card and no network.

**Updates.** The card of a new version shows packages added, removed, and changed from one version to another, beside
the source changes (requirement 5). Nothing updates by itself (requirement 11).

**Writing offline.** The assistant can list the packages in the store, with versions, through a read-only tool
beside `edit_extension`, and the agent docs say how to declare a dependency (requirements 1 and 8). An extension that
uses only those installs with no network. One that needs a download says so in plain words and waits.

### 5.2 Where the code runs

- Network: the core's egress, on `/net/https/org.npmjs.registry/…` with the verb `read`. No new permission concept
  (`docs/architecture.md`, Permissions): the look-up is a request by prefix with an ordinary card and grant, and the
  download is a user job over exact addresses.
- Hostile data, in one statement **[R6]**:
  1. The core checks each package name before asking for its document. It downloads bytes under a size cap and checks the hash over the compressed file. It parses nothing.
  2. The converter, which has no files, keys or network, gunzips, untars, reads `package.json`, resolves and bundles.
     Its unpacker for packages refuses (not skips) bad paths, duplicates, links and special files, a file and folder of
     one name and a second top folder, and caps the gzip stream, each package, the total and the number of entries.
     `Tree::from_tar` is not enough for this.
  3. The core treats what comes back as hostile too: relative paths only, no duplicates, no links, size caps while
     reading.
  4. The core checks each lock entry before use: the address is the canonical one for that name and version
     (`https://registry.npmjs.org/<name>/-/<base>-<version>.tgz`) and a sha512 is present.
- The converter takes 64 MiB of input for one bundle. The bundler is sent only files it can use (no source maps, type
  files or docs), and a set still too big is refused with the number named. This limit, like the size caps
  on a download and on unpacked output above, protects the app and the user cannot lift it. These caps are the exception
  to requirement 4.
- A look-up takes many rounds, and re-sending every document each round would outgrow the converter's input (about
  30 MB in the spike's sets of 160 and 227 packages). The converter trims what it needs no more, or documents are kept in the converter between rounds.
- The resolver operation translates `npm:` aliases, passes root `optionalDependencies`, and treats a 404 as not in the
  registry.
- The bundle is built at install and stored with the version, under its own size cap (the 512 KiB cap on a source file
  is too small). Test files are bundled too.
- The store, the locks and the cards: the core's `jsbuild` module, as one self-contained unit used by both the source
  pipeline and the extension loader. This is core (OD-35): it is a primitive every extension can use, and it knows no
  extension.

### 5.3 What a package may be

- From the npm registry only. `git:`, `file:` and URL dependencies are refused.
- A tarball that carries its own `node_modules` is refused with the reason: that code would not be on the card.
- Plain JavaScript. Native add-ons are refused. Install scripts never run.
- Node's built-in modules resolve to PiDroid's shims where one exists (`runtime-js/src/node-shims`), and the build
  fails with a plain message where none does. A package that needs real files, sockets or processes will not work.
- A very large set (many packages, a large download) is pointed out on the card, and the user decides. The only limits
  the user cannot lift are the size caps of section 5.2.
- A package published in the last few days is named on the card, with the choice to go ahead (requirement 4), from
  the date in section 5.1. `deno_npm`'s own minimum-age option needs the full registry documents, three times the
  size, so it is left out of the first version **[R5]**.
- Patches. PiDroid's own build patches one package today. Recommendation: keep patches a PiDroid-only tool, not an
  extension feature, and give a standalone git extension the size cap another way (a size cap in `pidroid:files`'s
  inflate, or a fix upstream). To decide in the plan.

### 5.4 Security

Nothing about the boundary changes. A package is untrusted JavaScript in the same runtime as every extension, with the
same grants and the same cards (OD-13). What is new is supply-chain exposure, which the card, the integrity check, the
release-age rule and "no install scripts" address. The permissions an extension declares still come from its own
manifest, which Rust reads before any code runs; a dependency cannot add one.

### 5.5 Offline (OD-34)

Only a download needs the network. An extension with no dependencies, or whose packages are all in the store, installs
with none. Every shipped extension works from the first start with none, because the APK ships its packages. Editing
PiDroid's own source never needs a download.

### 5.6 Stored data

New in the release that ships this: the package store, a lock and the built bundle beside each extension version, and a lock for PiDroid's
own package overlay. `dependencies` is allowed and ignored in an extension's `package.json` today, so an installed
version may list packages it never used: such a version keeps loading as it is, and the new rules apply only to a new
version. **A backup carries the downloaded packages** with the locks, as the compressed files npm served, so each can be
checked against its hash again on restore. A restore then works offline, and a user does not lose an extension
because the phone is offline or a package was withdrawn from npm. There is no "off until downloaded" state. The cost
is small: all 36 packages behind git, tinfoil and yaml are 4.6 MB compressed (reviewer's measurement). The store
therefore keeps each package's original compressed file. Shipped packages are not in a backup; the APK has them.

**No storage copy for extensions.** A library that writes its own format can change it in an update, exactly as the
extension's own code can, so packages add no new kind of risk here. A copy per extension would be a lot of machinery,
and restoring one would throw away newer user data. Instead: the agent docs tell the assistant to keep new code able
to read old documents, and the card says one line when the user turns an older version back on.

### 5.7 How a standalone extension is delivered

Three ways, all ending in the same store, card and tests:
1. Written or edited on the phone by the assistant. Exists today.
2. Shipped in the APK, in a read-only layer of the extension store with its packages in the shipped layer of the
   package store (section 4.4, requirement 12). It works offline from the first start, and a newer version installed
   on the phone takes its place like any update.
3. From a git address the user types, reusing the fetch built for skills from git. Not built yet for extensions;
   proposed as a follow-up, not part of this epic.

Not npm itself: publishing extensions to the registry would make the registry decide what an extension is, and adds
nothing over git. Not the Pi package file for now: the importer (`core/pidroid-core/src/pi_package.rs`) reads skills
and prompts and deliberately ignores `pi.extensions`. It can be widened later to hand an extension to the same
install card; nothing in this design blocks that.

## 6. PiDroid's own packages

As in the first draft, on the same store, fetch and resolver:

- The assistant proposes a change to `package.json` as part of a source proposal; the source card gains the same
  Packages section, with old and new versions.
- A package set that changes the interface version or an A2UI catalog is refused: those need an APK.
- On an APK update the overlay is reconciled like a source edit.
- The main risk is unchanged: a newer Pi Durable may upgrade stored data, and a fallback then meets newer data.
  Settled with the product manager on 2026-12-27: copy the storage before the first start and restore the copy on
  fallback.
- New here: before the user allows the upgrade, PiDroid checks every installed extension's stated ranges against the
  new versions and the card lists the ones whose range no longer fits. After the upgrade they are tested again, and
  only one that fails its tests is turned off (section 4.2).
- The repository's `package-lock.json` stays the source of truth for PiDroid itself, so the pull request can carry it.
  The spike showed that npm accepts a lock written from a `deno_npm` resolution.
- From the spike: the resolve starts from the current lock (a fresh one moved 34 transitive versions), the
  `node_modules` layout is ours to write and places peers as npm does, and `license` has to come from somewhere other
  than the short registry documents.

## 7. Lighter alternatives, and what they give up

- **Vendoring.** The assistant copies a library's files into the extension and imports them by relative path. No core
  work. Gives up: packages with dependencies, CommonJS packages, integrity checks, and updates. Works today for a
  single-file library and should stay allowed.
- **Pre-bundled files from a CDN** (one file per package from a service that bundles npm packages). No resolver and no
  bundler on the phone. Gives up: the registry's integrity hashes, since the file is built by a third party, and
  reproducible builds. I do not recommend it: it moves trust to a build service nobody here controls.
- **Only a fixed, larger set of shared packages shipped in the APK.** No downloads at all. Gives up the goal: the
  assistant could not use a package nobody shipped.

## 8. Decisions

**Owner, 2026-12-28:** "Yes I should be able to turn off and upgrade/replace built-in extensions". So built-in
extensions that can stand alone ship as installed extensions in a read-only layer (section 4.4).

Decided, and told to the owner rather than asked:
- Extensions first, then PiDroid's own packages (section 4.3).
- A shared package is never given a private copy, and a version mismatch is a warning the user can go past
  (section 4.2).
- Backups carry the downloaded packages (section 5.6).
- `deno_npm` is the resolver. It is the owner's lean and widely used.

## 9. Upstream check (2026-12-27)

The spike (pid-98fe) has since run on an emulator; its findings are in sections 4.2, 5.2, 5.3 and 6.

`deno_npm` 0.74.0 (MIT): the Deno CLI's resolver. No network code; we implement its one-method registry trait, so
egress stays the only network path. Supports a minimum release age. `deno_npm_cache` 0.81.0: not used whole, because it
copies with hard links, which Android refuses; we need only the integrity check and unpack. `deno_npm_installer`: no,
it runs install scripts. Orogene's crates: no release since 2023. Rolldown 1.6.0 is current; we pin 1.5.1. The Deno
crates release about weekly and pin each other exactly, so they move as a set. Checked by the reviewer on the desktop (`2026-12-28-packages-on-the-phone-review.md`): `deno_npm` resolves from
an in-memory registry with no network of its own, in at most 28 ms and 22 MB, and `cargo check` passes for Android;
a look-up takes several rounds between converter and core (2 for `yaml`, 23 for the MCP SDK); Rolldown needs the
plugin of section 4.2; `yaml`, `isomorphic-git` and `tinfoil` bundle with today's shims. The reviewer did not check anything on a
phone or in QuickJS, or hostile tarballs; the spike did.

## 10. Confirmed with the product manager (2026-12-28)

- An extension's dependencies are chosen by the assistant and approved by the user on the install card; there is no
  separate package manager screen.
- Updating an extension's dependencies is a new version of the extension, through the same card.
- No private registries and no scoped registry settings.
- At most two answers per install; the look-up is an ordinary network permission.
- A built-in that leaves the core still ships in the app and works offline from install.

Which built-ins gain most, from the code: git (isomorphic-git, the largest package, and the patch question in
section 5.3), tinfoil (the only provider that brings an SDK today; the other providers are pi-ai's own and stay
shared), and tickets (`yaml`). github, web-fetch, docs and past-conversations need no packages and follow the same
packaging.

## 11. Checked against `docs/architecture.md`

- Trust: Rust stays the only boundary; all packages are untrusted (OD-13). The user's informed choice on the card is
  trusted (OD-36).
- Permissions: the look-up is `read` on a `/net/…` path, asked by the proposing tool call like any request; the
  download is the same path under a user job. No new verb or subject.
- Core and extensions: the package store is a core primitive that names no extension. Shipping built-ins as installed
  extensions removes the harness's knowledge of them (OD-35).
- Shape: Rolldown and `deno_npm` are upstream's tools, used as they are. One store, one fetch, one build, with no
  second path for extensions (OD-8).
- Promises: offline self-modification holds (section 5.5). Released data needs no migration (section 5.6).

## 12. New surface

- Manifest: `dependencies` and `peerDependencies` in an extension's `package.json` take effect.
- Stored formats: the package store (compressed and unpacked, downloaded and shipped layers), a lock beside each
  extension version and the bundle built from it, a lock for PiDroid's own overlay, a shipped layer of the extension store with the off and replaced
  state, and packages in backups.
- Assistant tool: a read-only list of the packages in the store.
- Trusted screens: a Packages section on the extension and source cards, the look-up card, package space in Settings,
  and turning off, replacing and going back for a shipped extension.
- Core: the package store module in `jsbuild`, the resolver operation in the converter, the shared-package Rolldown
  plugin. No new permission verb or subject, and no new `pidroid:*` export.
- Dependency: `deno_npm` (Rust).

## 13. Changed after the independent review

Review: `2026-12-28-packages-on-the-phone-review.md`. Verdict: the shape stays; change these, then build.

| Mark | What changed | Where |
|---|---|---|
| R1 | Shared packages are kept out of a bundle by PiDroid's own Rolldown plugin (a virtual re-export module per exact shared name; other subpaths refused). `peerDependencies` and `external` alone do not work. | 4.2 |
| R2 | The resolver gets the shared packages as root requirements and its unmet-peer diagnostics are the check; they are dropped from the lock and the download. | 4.2 |
| R3 | The look-up asks once for `read` on the registry by prefix; the card says package names go to npm and what a lasting answer means. The download's user job lists the lock's exact addresses. The lock shown is the lock installed. | 5.1, 5.2 |
| R4 | A shared-version mismatch warns and the user may go on. Never a private copy. | 4.2 |
| R5 | Size and date come from a one-byte range request per tarball. No minimum-age option in the first version. | 5.1, 5.3 |
| R6 | One statement of where hostile data is parsed: core hashes compressed bytes, converter unpacks, core validates the result. The size caps are named as limits the user cannot lift. | 3, 5.2 |
| R7 | The shipped layer holds whole packages, only those shipped extensions name. | 4.4 |

Also taken: old versions that list unused `dependencies` keep loading (5.6); a corrected reason for no storage copy
(5.6); an upgrade test for each built-in that moves out, keeping its name (4.4); the resolver stays in the core with
the lock as the interface (3).

Also taken from the review's answers to the open questions: backups carry the downloaded packages (5.6).

## Amendment, 2026-12-29: limits follow owner decision 40

Owner decision 40: limits come from the environment, and features scale to it. This section replaces the limits in
5.2, and 5.3 and row R6 of the review table read with it; it wins where they differ. Today's numbers are from the
limits audit (`docs/superpowers/references/2026-12-29-limits-audit.md`). Revised after a fresh reviewer's check of
the first version of this section; what changed is listed at the end.

### What streams to storage (step 1 of the build)

1. **Registry documents and package files.** Both are streamed to the store's staging folder; neither is held
   whole. A registry document has no size limit of its own either. A package file is hashed as it arrives, and the
   lock's sha512 is what stops a file that is not the expected one. The limits are:
   - **Free storage, keeping a reserve.** The plan's number is 128 MiB, unmeasured. State what it protects (the
     app's own databases and the system must still be able to write) and where the number comes from, and check
     free storage again while writing, not only at the start, since other writers share the disk.
   - **Time without progress.** The plan's number is 60 s, unmeasured. It replaces any fixed deadline for the whole
     download. Say what counts as progress (bytes received).
   - **Stop.** A download or unpack ends promptly on Stop and leaves nothing half-written in the store.
   The size the registry states is used to tell the user on the card and to refuse at once when storage is short.
2. **Unpack.** No cap on total bytes or on the number of entries as such. Files go to storage as they are produced,
   under the same reserve, no-progress time and Stop. What stays, each with its reason:
   - Relative paths only, no links: what the data may be, not how big.
   - **Duplicates are refused by creating each file exclusively,** not by a list of names held in memory.
   - **A bound on the length of a path:** the file system's own limit, named as that.
   - **A charge per entry against the reserve,** so that a great many empty files, which use inodes and directory
     space but few bytes, are counted. Measure what an entry costs on the phone's file system and state it.

### What stays capped until it streams (measure first)

3. **The converter's limits are kept for now: 64 MiB of input (`BUNDLE_MAX_INPUT`, the tar and the tree file),
   the 512 MiB tree, and 32 MiB for a finished bundle (`BUNDLE_MAX_OUTPUT_BYTES`).** I was wrong to remove them
   on the phone in the first version. They protect two processes, not one:
   - **The converter's memory.** The code's measurement: a 10.9 MB input peaks at about 228 MB resident, fails
     under a 768 MiB address limit and just passes at 1 GiB (`core/convert/src/bundle.rs`). On the phone the
     converter is an isolated process with no address limit, bounded by Android's low-memory killer.
   - **The app process's memory.** The core holds the converter's input and output whole: the tar is built in
     memory (`jsbuild/pipeline.rs`, `tree.to_tar()`), and the bridge and the client read whole arrays (the JNI
     bridge, `ConvertClient.read`, `ConvertService.kt:122`). Without the caps, a large set could take down the app,
     not only the converter.
   So the order is:
   a. **Measure first:** whether Android can limit the child's memory; that a set too large kills only the
      converter; memory per input byte in the converter and in the app process; how large a set an ordinary phone
      bundles.
   b. **Stream both ways** between the core and the converter (input from the store's files, output to a file), so
      the app process holds neither whole.
   c. **Only then** rebase the caps onto memory: the converter's limit becomes its process's memory, and a failure
      reads "these packages need more memory than this phone has free", with the size of the set. If (a) shows the
      app can still be taken down, an input size stays as the stand-in, derived from the measurement and the
      phone's memory.
   Until (c), a set over the caps is refused with the number named, as section 5.2 first said, and the audit
   records these as "measure first", not as removed. They are no longer described as a limit that can never be
   lifted.
   **Measured, 2026-12-29** (x86_64 emulator with 2.4 GiB of memory, not a phone;
   `docs/superpowers/spikes/2026-12-29-bundle-memory.md`): Android can limit the converter's memory (`RLIMIT_AS` or
   `RLIMIT_DATA`), and a set too large then aborts only the converter. The converter uses about 48 bytes for each
   input byte. About 28 MiB of added code bundled and 32 MiB was killed. The 32 MiB output limit is met first, at
   16 to 20 MiB of added code. Left to the low-memory killer, a large run killed other apps' cached processes, and
   in one run with the app in the background and no foreground service, PiDroid's own runtime process too.

   **Decision from that: the converter's memory is limited by a number, not left to the low-memory killer.**
   - The limit is set for each bundle from the memory the phone has free at that moment (Android's available
     memory, less the level at which it starts killing), so a set that does not fit fails in the converter alone
     and takes nothing else with it. It is a limit on the resource itself, sized from the environment (owner
     decision 40); the input size cap can then go, as (c) says.
   - Prefer `RLIMIT_DATA` where the phone's kernel has it: it counts memory in use, where an address-space limit
     also counts what threads and allocators only reserve (`docs/agent-memory/rlimit-as-threads.md`). Say which
     Android versions get which.
   - Before starting, estimate the need from the set's size (about 48 bytes for each input byte, to be confirmed on
     a phone) (measured since on real packages: the estimate is 28 bytes for each input byte, `docs/superpowers/spikes/2026-12-29-bundle-memory.md`, "Real packages") and compare it with the limit. If it cannot fit, say so at once with both numbers, which is the
     product manager's condition, and do not start.
   - A bundle that starts from a user's Install runs under the foreground service, so that leaving the app does not
     expose the runtime to being killed with it.
   - The output limit is the one met first, so writing the output to a file (b) is what raises the size of set a
     phone can take. Do it before the input side.
   - These numbers are from an emulator. The phone check for this goes with pid-alfp's visit to the owner's phone,
     not a separate request.

4. **The 32 MiB limit on a finished bundle** is named here because it is the one a large set of packages is most
   likely to meet first. It goes with step (b), when output is written to a file.
5. **The 30 second deadline.** Measure first. Bundling gives no progress to watch, so a time limit is reasonable; its
   number should come from the slowest supported phone on the largest set we expect, and the message should say it
   ran out of time, with Try again.
6. **The per-file source cap of 512 KiB** belongs to transpiling TypeScript (parser stack and time on hostile
   input). It must not apply to a package's JavaScript files, many of which are larger. The plan says which path a
   package file takes.

### Which builds the memory limit guards (architect, 2026-12-29)

The converter's memory limit, and the refusal before a start, guard only a build whose input size is not bounded. A
build whose whole input is under a size cap, which is PiDroid's own source without packages, runs without the limit
and without the refusal, as in 2.5.0. The rule is keyed on the input (its size, and whether any of it is a set of
packages), not on whose code it is: own code with packages is limited like any other build. The exemption goes when
own code's size caps are removed (pid-8jj4).

### Converter memory: what else is bounded

| What | Bound | Resource | Reason |
|---|---|---|---|
| Header data before an archive entry (pax records, GNU long name and long link); never file contents | 1 MiB | converter memory | each is held whole, and a path and a link target are at most 4096 bytes |
| The whole unpack process | 256 MiB over what it holds at its start | converter memory | `package.json` is held whole |

An archive over the header bound is refused, naming the package: "its archive has an oversized header".

### Not converter limits (corrections)

- **256 modules (`MAX_COMPILE_MODULES`)** counts the entry and the output chunks sent to the runtime to compile, not
  source modules. The base has about 40. Packages are bundled into the extension's chunks, so they do not multiply
  it. It is not changed here. The first version of this section was wrong to remove it.
- **The 16 and 24 MiB frames** belong to the runtime's protocol (`core/runtime/src/wire.rs`), not to the converter.
  They are piece sizes for that exchange and are not changed here.

### For the card (product manager's conditions)

The size of the set is stated as a number before the user decides. A refusal for storage or memory says how much
was needed against how much is free.

### What changed from the first version of this section

Registry documents added to what streams; the unpack's guards spelled out (exclusive create, path length, a charge
per entry, no-progress and Stop); the reserve and the no-progress time named as numbers to be justified and the
reserve rechecked while writing; the converter's caps kept until both directions stream and the measurements are
in, because the app process holds the data whole today; the 256-module point withdrawn; the frames attributed to
the runtime protocol; the 32 MiB bundle limit named.

## Amendment, 2026-12-30: where the design does not hold

From the plan for building an extension from its lock (`docs/superpowers/plans/2026-12-30-npm-loader.md`) and the
architect's review of it. It wins over the sections it names.

1. **4.2 and 5.1, built and tested after Allow.** Today's review refuses a failing suite before there is a card. With
   packages that is only possible when every package is already stored, and then the tests run at proposal time.
   Otherwise they run after Allow, before anything is placed, and the card says so.
2. **5.1, sizes before Allow.** A size needs the network and the permission that only the look-up asks for. Until the
   look-up exists the card gives exact sizes for stored packages and says the rest is not known, so requirement 3 is
   not met and building from a lock does not ship without the look-up.
3. **5.1, install as an ordinary apply.** Applying a review holds the agent's slot and has no progress and no Stop. An
   install that downloads needs both: it prepares outside the slot, and Stop is a call of its own, not an answer.
4. **Foreground service.** Nothing gives core work the foreground service, since the wake plan follows the agent only.
   The core gains holds that work the user started may take.
5. **A built file has a ceiling** of one runtime frame (16 MiB) and the engine's heap. The limits amendment removes the
   32 MiB output cap without naming either. The frame ceiling is temporary: pid-08ul loads a built file in pieces.
6. **5.6, old versions keep loading.** A lock among a version's files does not say the version was built with it, so
   whether a version is bundled is stored.
7. **5.6, no storage migration.** That stored flag is a column in `policy.db`, migrated from 2.5.0.
8. **Owner decision 39.** Extensions import `node:path`; `resolvePath` stays as a deprecated alias until the app can
   tell the user which installed extensions import it (pid-b9l1).

## Amendment: resolving on the phone, as planned

Plan: `docs/superpowers/plans/2026-12-30-npm-resolver.md`. Where it differs from the text above, this holds.

- **Requirement 8, offline:** with no connection and a package that is not stored, there is no lock and so no card to
  keep. The draft is kept, the assistant is told which packages are missing, and it proposes again when there is a
  connection. This is how "the proposal is kept" is met.
- **The look-up's permission (5.1):** the card asks for `read` on the registry's origin path. A lasting Allow lets
  later look-ups run unasked and lets nothing else read a package's document. The look-up fetches under user jobs
  over exactly the addresses it asks for.
- **Updating (requirement 11):** `propose_extension` takes `latestPackages: true`. Without it the draft's lock and the
  stored packages choose the versions.
- **The lock:** `package-lock.json` is free of the 512 KiB cap on one file and stays under the 2 MiB of an extension.
- **Progress:** one static line before the look-up; Stop ends it.

