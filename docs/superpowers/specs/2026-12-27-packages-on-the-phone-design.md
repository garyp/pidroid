# Upgrading npm packages on the phone: design and upstream check (pid-8far)

Software architect, 2026-12-27. Design only; the build is planned for 2.6.0. This is a draft to start the owner's
brainstorm from. Based on main f83a801f and the Phase 7 design
(`docs/superpowers/specs/2026-12-12-pidroid-v2-phase7-editable-js-design.md`). I read code and the upstream crates'
sources from crates.io and ran nothing.

## 1. Goal

Owner's note (2026-11-30): "Update any JS without reinstalling the APK, including moving to a new Pi Durable version by
prompting the agent and reloading the JS bundle." Phase 7 made PiDroid's own source editable. This phase lets the
assistant move the npm packages it is built on (Pi Durable, pi-ai and the rest) to other versions.

## 2. What exists

- The APK ships the TypeScript source and only the npm files the base build read (1,270 files, 2.17 MB), recorded in a
  manifest (Phase 7 decision R2). An edit that imports a file outside them fails to build.
- The phone builds with Rolldown in the isolated converter process, which has no file or network access; the tree
  travels as an in-memory tar (R4). A candidate is built, smoke-tested, shown on a card, and becomes a new version with
  a watchdog and a fallback.
- A "user job" lease lets Rust-approved work fetch from the network without a model (`broker/job.rs`, built for skills
  from git).
- `package-lock.json` in the repository is what pins versions, and edits go back to git as a pull request.

## 3. Upstream check (2026-12-27)

| Crate | Latest | What it is | Fit |
|---|---|---|---|
| `deno_npm` | 0.74.0, 2026-12-22, MIT | The resolver from the Deno CLI. It has no network code: we implement its `NpmRegistryApi` trait (`registry.rs`), one method that returns a package's registry document. Supports a minimum release age for versions (`NewestDependencyDateOptions`) and reads registry trust evidence. Pure Rust dependencies. | Good fit for resolution. Our egress stays the only network path. |
| `deno_npm_cache` | 0.81.0, 2026-12-22, MIT | Downloads, verifies and unpacks tarballs through file-system and HTTP traits. | Partial. It copies folders with hard links (`fs_util.rs`), which Android refuses, and pulls in Deno's cache-directory and `.npmrc` crates. We need only the integrity check and the unpack, which are small. |
| `deno_npm_installer` | 0.57.0, 2026-12-22 | The full installer, with lifecycle scripts and bin links. | No. We must never run install scripts. |
| `nassun`, `node-maintainer` (Orogene) | 0.3.34, 2023-10-09 | Another resolver and fetcher. | No: no release in three years. |
| `rolldown` | 1.6.0, 2026-12-23 | The bundler. We pin 1.5.1. | Unchanged by this design. |

Notes on `deno_npm`:
- The Deno crates release about weekly and pin each other exactly (`deno_semver = "=0.10.2"`). Expect to move them as a
  set.
- It resolves into Deno's own lock model, not npm's `package-lock.json`. See section 5, question 2.
- It is the owner's lean and is widely used (1.3 million downloads), so it meets the dependency rule. It is still a
  new third-party crate in the core: the owner confirms it in the brainstorm.

## 4. Design

### 4.1 Two steps, the lighter one first

**Step A: install from a lock.** Given a `package.json` and `package-lock.json`, Rust fetches the tarballs the lock
names, checks each against the lock's integrity hash, unpacks them, and builds. No resolver on the phone. The lock
comes from a newer PiDroid commit (the source folder can already fetch one) or from a pull request branch.

**Step B: resolve on the phone.** The assistant changes a version in `package.json`; Rust resolves it with `deno_npm`
and writes the lock; then step A runs. This is what "moving to a new Pi Durable version by prompting the agent" needs
when nobody has bumped it upstream.

Step A is needed by step B in any case, and it is the lightest design that delivers something: it gives up upgrades
that upstream PiDroid has not made yet. I recommend building A, releasing it, then B.

### 4.2 Flow

1. The assistant proposes a package change through a core tool beside `propose_source_change`. The proposal is the new
   `package.json` (step B) or both files (step A).
2. The user sees a card: each package with its old and new version, the download size, and a plain line that this code
   runs with the assistant's permissions. Owner decision 36: an informed choice, no extra limits. Nothing is fetched
   before the user allows it.
3. Rust fetches under a user-job lease, from `registry.npmjs.org` only. Step B fetches registry documents first.
4. Each tarball is checked against its integrity hash and unpacked with caps on count, size and unpacked size. Install
   scripts never run; there is no Node on the phone to run them. Native add-ons and `git:`, `file:` and URL
   dependencies are refused with a plain message.
5. The packages are stored in the data directory, owned by Rust, keyed by integrity hash. The effective tree becomes
   base plus package overlay plus source overlay.
6. Build, smoke test and install are the existing candidate pipeline. A failure parks the candidate and says why.
7. The change goes back to git as a pull request with both files, as source edits do.

### 4.3 Where the code runs

- Network: the Rust core's egress, as for everything else (rule 1).
- Parsing registry documents, resolving and unpacking tarballs: all of it handles hostile input. Proposal: run it in
  the isolated converter process, with the core answering its fetches over the existing frames, so a bug there has no
  files, keys or network. To confirm in the plan: that `deno_npm`'s trait can be served this way.
- The package store, the lock and the version switch: the core's `jsbuild` module. This is core, not an extension
  (owner decision 35), as one self-contained unit.

### 4.4 Rules that keep the phone safe to update

- **Offline (owner decision 34).** Only the fetch needs the network. The shipped base always builds and runs with no
  network, and an installed package set is stored whole, so it rebuilds offline.
- **Interface version and catalogs.** A package set whose build changes the interface version or an A2UI catalog is
  refused, as a source edit is today: those need an APK.
- **APK updates.** The package overlay is reconciled like a source edit. If the new APK ships the same or newer
  versions, the overlay is dropped. Otherwise it is set aside and the assistant can propose it again.
- **Stored data (the main risk).** A newer Pi Durable may upgrade its storage on first start. If that version is then
  set aside, the older code meets newer data. The design must settle this before the build: either copy the storage
  before the first start of a version with changed packages and restore the copy on fallback, or refuse to fall back
  across a storage upgrade and say so on the card. I lean to the copy.
- **New hosts.** A new pi-ai may talk to hosts the old one did not. Those go through the existing provider and
  approval paths; nothing is allowed by the upgrade itself.
- **Fresh versions.** Offer a minimum release age (for example three days), which `deno_npm` supports, with the user
  able to override it on the card.

## 5. Questions for the owner

1. Build step A (install from a lock) first and ship it, then step B (resolve on the phone)? Or go straight to B?
2. The lock. The repository uses npm's `package-lock.json`; `deno_npm` produces its own model. Options: write
   `package-lock.json` from the resolution ourselves (keeps one lock, needs a spike to prove npm accepts it), or keep a
   phone-side lock and let the pull request's CI regenerate npm's (simpler, but the tested and merged versions can
   differ). I lean to the first, if the spike passes.
3. Confirm `deno_npm` as a new dependency of the Rust core.
4. On fallback after a storage upgrade: restore a copy (my lean), or refuse the fallback?
5. Which packages may change: any in `package.json`, or only a named list at first (Pi Durable, pi-ai, pi-codemode,
   pi-mcp, pi-schema, chord)? A list is a smaller first step and easier to test.

## 6. Risks

- Size. The base ships only the files it read. An upgraded package arrives whole; the full production tree is 494 MB.
  Caps and a clear message are needed, and the store should keep only the changed packages.
- Resolution differences between `deno_npm` and npm (peer dependencies, hoisting) could give a tree that builds on the
  phone and not in CI, or the reverse. The spike in question 2 covers it.
- The Deno crates' release pace adds upkeep.
- Android refuses hard links; any code taken from `deno_npm_cache` must not rely on them.

## 7. Proposed tickets for 2.6.0

1. Spike: resolve PiDroid's own `package.json` with `deno_npm` on the desktop and compare with `package-lock.json`;
   write a lock npm accepts.
2. Package store, integrity check and capped unpack (step A).
3. The proposal tool, the card and the user-job fetch.
4. Reconcile on APK update, and the storage copy for fallback.
5. Resolver on the phone (step B).
6. Emulator check against the real registry, and a mock registry for tests.
