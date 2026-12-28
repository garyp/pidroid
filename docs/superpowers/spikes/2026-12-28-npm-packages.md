# Spike: npm packages on the phone (pid-98fe)

2026-12-28. Checks `docs/superpowers/specs/2026-12-28-packages-on-the-phone-design.md` and its review. The code is
throwaway and is not on `main`; it is kept as a patch in the project's shared files
(`spikes/pid-98fe-spike-code.patch`). The paths below are in that patch.

## Verdict

| # | Question | Answer | Where it ran |
|---|---|---|---|
| 1 | An extension with a dependency (`yaml`), bundled from a lock, runs in QuickJS | Yes | Desktop and emulator |
| 2 | Shared packages kept out by a Rolldown plugin, ES and CommonJS; other subpaths refused | Yes | Desktop and emulator |
| 3 | `deno_npm` in the converter from an in-memory registry: unmet peers, overrides, our range comparison | Yes, with the changes below | Desktop and emulator |
| 4 | Hostile tarballs and registry documents refused | Yes, after two checks the design did not have | Desktop and emulator |
| 5 | npm accepts a lock written from a `deno_npm` resolution | Yes, with a layout step of our own | Desktop only (no npm on the phone) |

Upstream on 2026-12-28: `deno_npm` 0.74.0 is the latest and is what the spike uses. Rolldown's latest is 1.6.0; the
spike used the pinned 1.5.1, so 1.6.0 is unchecked.

## What was built

- Converter (`core/convert/src/spike.rs`, `core/bundle`): a capped unpacker, a `deno_npm` resolve with an in-memory
  registry, `build_extension` and the `SharedPackages` plugin. They ride on the bundle op (a tar holding
  `spike.json`), so the Kotlin side is unchanged.
- Core (`core/pidroid-core/src/spike.rs`): the look-up rounds, the lock entry and hash checks, and a self-test of the
  hostile cases. `ext::prepare` bundles the entries of an extension that has `dependencies`.
- No network and no store: registry documents and tarballs are compiled in (`core/pidroid-core/spike-fixtures`,
  made by `scripts/spike-npm/make-fixtures.py`). `yaml` 2.9.1 is the real package; the others are made up.
- Tests: `core/pidroid-core/tests/spike_npm.rs`. Point 5: `scripts/spike-npm/npm-lock.py`.

## The emulator run

A debug APK (x86_64) on a run.cloud Android emulator. Through the app: the assistant's tools wrote the extension
`npm-probe` (`dependencies`: `yaml`, a CommonJS package and an ES package over shared packages), `propose_extension`
ran its test in the sandbox (1 passed, 0.7 s), Install was tapped, and the tool `npm_probe` returned

    {"yaml":{"a":[1,"two"]},"cjsSchema":true,"cjsDurable":true,"esmSchema":true}

The three `true`s are identity with the harness's own `obj` and `defineTool`. Resolve and bundle ran in the isolated
`ConvertService` process: resolve 2 rounds in 3 ms, the whole resolve and bundle 30 ms (193,081 bytes of JS from
686,855 unpacked bytes), converter peak `VmHWM` 218 MB (it had run other ops first). The same process gave the
refusals of points 2 to 4 (logcat tag `pidroid::spike`). The emulator was stopped and the uploaded asset deleted.

## Point 3: what the resolver reports

With the shared packages as root requirements and overrides:

- A dependency's peer range that does not match is reported as an unmet peer.
- A dependency's `dependencies` range on a shared package is silent (the override satisfies it). Our comparison
  catches it.
- **The extension's own ranges are not reported** (its peer `pi-schema@^2.0.0` and dependency `pi-ai@1.10.0` gave no
  diagnostic). Our comparison must cover the extension's `package.json` too.

## Point 4: refused

Tarballs: absolute path, `..`, `.` segment, backslash, symlink, hardlink, FIFO, character device, duplicate, file and
directory of one name (both orders), a second top directory, over 10,000 entries, gzip bomb, many-file bomb, gzip
stream bomb, a header claiming 8 GiB, truncation, not gzip, no `package.json`, a tarball that is another package than
the lock names.

Hash and address: one flipped bit; another host, plain http, userinfo, host suffix, port, another package's file,
`..` in the address, a query.

Registry documents: sha1 only, no `dist`, short sha512, a document for another name, a dependency name with a path,
dependencies on a URL, git or a file, wrong JSON types, deeply nested JSON. The same specifiers in the extension's
own `package.json`.

`Tree::from_tar` on the same tarballs (gunzipped) refuses the bad paths, duplicates, the 8 GiB claim and truncation.
**It accepts** symlinks, hardlinks, FIFOs and devices (it skips them silently), file and directory of one name, a
second top directory, 10,002 entries and the 40 MiB bombs, and it reads no gzip, so nothing caps the stream. Its caps
(64 MiB a file, 512 MiB in all) are too loose for this. The package unpacker has to be its own function.

## Point 5: npm and the lock

- PiDroid's own `runtime-js/package.json` (160 packages, 163 places, 54 rounds): `npm ci` accepts the lock, `npm ls
  --all` is clean, and `npm install --package-lock-only` changes no version or place (only `funding` and one `bin`
  spelling). `--omit=dev` installs and leaves `typescript` out. Removing one entry makes `npm ci` fail, so it checks.
- A harder set (React, esbuild's platform packages, an `npm:` alias, `overrides`, an optional `fsevents`, the MCP
  SDK, ESLint; 227 packages, 254 places): `npm ci` accepts it and `npm ls` exits 0. `npm install
  --package-lock-only` changes only flags (`peer`, `dev`) and `funding`/`bin`.
- That run warned `ERESOLVE` about one peer: the spike's simple layout put a second `express` under
  `express-rate-limit`. Peers have to be placed from the dependent's parent, as npm does. The layout is ours to
  write; `deno_npm` gives a graph, not a tree.
- Against the committed lock: a fresh resolve takes the newest versions, so 34 transitive versions moved. Abbreviated
  documents have no `license`, which the committed lock has on 160 entries.

## What must change in the design

1. **4.2 and the converter: check every package's declared ranges.** `deno_npm` accepts a registry package's
   dependency on `file:` and leaves it out of the graph without a word. URL and git fail on their own.
2. **5.2: the core checks each name before fetching its document.** A hostile document made the resolver ask for
   `../../x`, which would have become part of an address.
3. **5.2 point 4: require the canonical address**, `https://registry.npmjs.org/<name>/-/<base>-<version>.tgz`, not
   only the host. All 354 names in the two point-5 locks use it.
4. **5.2 point 3: `Tree::from_tar` is not the check for packages** (above). A new unpacker with its own caps; the
   spike's are 32 MiB a package, 64 MiB in all, 10,000 entries, and links refused rather than skipped.
5. **4.2: shared packages need documents made by the core**: the running version only, no dependencies. The spike
   never gave the resolver the real documents of `pi-ai` or `pi-durable`.
6. **4.2: our comparison covers the extension's own ranges** (point 3).
7. **5.1: the resolver operation must translate `npm:` aliases** (a root `npm:` range fails as a missing package
   otherwise), pass root `optionalDependencies`, and treat a 404 as "not in the registry".
8. **Look-up input size.** Every round re-sends all documents. The abbreviated documents of the two point-5 sets are
   about 30 MB each, against the converter's 64 MiB input cap, over 54 to 63 rounds. A larger set would not fit.
   Trim documents before they are re-sent, or keep them in the converter between rounds. Not timed on a phone.
9. **The bundle is a stored artifact.** The spike bundles again at every load, and puts the output past the
   transpiler, whose cap (512 KiB a source file) a bundle can exceed (the review measured `isomorphic-git` at
   682 KB). Store the bundle at install, give it its own size cap, and list it in 5.6 and 12.
10. **Test files are bundled too.** The spike bundles only the entries; a `test.ts` that imports a package would be
    refused by the loader's import rules (read in the code, not run).
11. **Section 6: a `deno_npm` upgrade needs the current lock as its starting snapshot**, a peer-aware layout, and a
    decision about `license`.
12. **Open, not tested:** a tarball carrying its own `node_modules` (`bundleDependencies`) is accepted and its code
    would not be on the card's list.

## Converter library size

`libpidroid_convert.so`, release, `origin/main` against this branch (the spike's own code included):

| ABI | before | after | growth | gzip -9 before / after |
|---|---|---|---|---|
| arm64-v8a | 33,496,376 | 35,588,800 | +2,092,424 (6.2%) | 10.6 MB / 11.3 MB |
| x86_64 | 33,497,768 | 35,673,520 | +2,175,752 (6.5%) | 10.9 MB / 11.6 MB |

## Not checked

`isomorphic-git` and `tinfoil` in QuickJS (the spike's build has no Node shims or browser builds); an arm64 device;
two versions of one package inside one bundle; a real download, the store, the cards and backups.
