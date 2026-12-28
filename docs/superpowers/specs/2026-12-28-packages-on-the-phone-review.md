# Independent review: npm packages on the phone (pid-8far, design v2)

2026-12-28. Reviewed: `2026-12-28-packages-on-the-phone-design.md` (its first draft), against the ticket's requirements, `docs/architecture.md` and
`main`. No repository file was changed.

## Verdict: change this first, then build

The shape is right and I would keep it: one store, one lock per consumer, one build in the converter, a Packages
section on the existing card, and extensions before PiDroid's own packages. Rolldown and `deno_npm` can both do the
job. But two statements the design rests on are not true as written (sections 1 and 2), the look-up needs a different
request (3), and one rule would refuse most existing Pi Durable packages (4). All are changes to the text, not a new
design. The spike (ticket 1) can start now if it includes sections 1 and 2. No second full review is needed; I would
like to see the changed paragraphs.

## What I ran (desktop)

| Question | Result |
|---|---|
| Does `deno_npm` 0.74.0 work without its own network? | Yes. An in-memory registry resolved `yaml`, `isomorphic-git`, `tinfoil`, `react-dom`, `pi-mcp` and `@modelcontextprotocol/sdk` from real registry documents |
| Does it fit the converter? | Yes. At most 28 ms and 22 MB of memory per resolve. My test program is 2.7 MB in all |
| Does it compile for Android? | `cargo check` for `aarch64-linux-android` passes with the repo's Rust 1.98. Not linked or run on a phone |
| How many trips between converter and core? | It names what it lacks, the core fetches, it runs again. `yaml` 2 runs, `isomorphic-git` 7, `tinfoil` 9, the MCP SDK 23 (92 documents, 5.6 MB) |
| Does Rolldown treat `peerDependencies` as external? | **No.** With today's build code a package that peer-depends on `@earendil-works/pi-schema` got its own copy |
| Does marking the shared names external fix it? | Only for `import`. A CommonJS package that calls `require()` on a shared package **throws when loaded** |
| Does another way work? | Yes. A small plugin that resolves each shared name to a virtual module re-exporting the external one. ES and CommonJS packages then both got the host's copy |
| Do the built-ins' packages bundle with today's shims? | `yaml` 189 KB, `isomorphic-git` 682 KB, `tinfoil` 1.05 MB. Built, not run in QuickJS |

The resolver test program is not committed; the spike (pid-98fe) writes its own.

## Must change

### 1. Shared packages: say how, and test CommonJS (section 4.2)

"The bundler never puts them in an extension's bundle" needs our own Rolldown plugin. Declaring `peerDependencies`
does nothing in Rolldown, and its plain `external` option breaks CommonJS packages. Use the virtual module above. It
must key on the exact names in `virtualSpecs`, and any other subpath of a shared package must be refused by name, not
bundled. Otherwise `pi-ai/some-other-file` brings in a second copy.

### 2. `deno_npm` does not enforce the shared rule (section 4.2)

Three cases I tried, with the running version offered as the only one that exists:

- A dependency has a **peer** range that does not match: it resolves "successfully" and silently leaves the peer out.
  There is no error and no diagnostic.
- The shared package is also given as a root requirement: the mismatch is reported.
- A dependency lists a shared package under ordinary **`dependencies`** with a version we don't run: the whole
  resolve fails with "Could not find npm package … matching".

So: give the resolver every shared package as a root requirement at the running version, treat its unmet-peer
diagnostics as the check, turn the third case into our own message, and drop the shared packages from the lock and
from the download.

### 3. The look-up card is not "an ordinary request" for one path (sections 5.1, 11)

A look-up is many requests whose paths are unknown at the start: 92 for the MCP SDK. "Allow once" on one path would
ask again for the next document. The broker already has what is needed: an answer for the whole origin, given once, as
a lease on that tool call (`broker/approvals.rs`). The look-up should ask for `read` on the registry by prefix from the
start, and the card should say that the names of the packages, and of the packages they need, go to npm.

A **lasting** answer lets any JavaScript in that scope read any address on the registry without a card. The
user may choose that (OD-36), but it is a wider choice than "let PiDroid look up packages", so the card should say it.

For the download, a user job's scope is a list of exact addresses, not a host. That is better than the design's
"scoped to that host": give it exactly the lock's tarball addresses, and nothing changes in `job.rs`.

After Allow, install exactly the lock the card showed. Never resolve again between the card and the install.

### 4. Let the user go past a version mismatch (section 4.2, question 2)

I looked at 11 published packages that use Pi Durable. Against today's 1.12.0:

- 4 have a peer range that fits.
- 5 pin an exact older version as a peer (1.6.0, 1.8.0, 1.10.0).
- 2 list a shared package under `dependencies`.

The design refuses 7 of the 11, and each Pi Durable upgrade would turn off every extension with an exact pin.
Requirement 4 says no limit the user cannot lift, and OD-36 says to inform. So keep "never a private copy", but make a
mismatch a warning on the card: "made for Pi Durable 1.10.0, PiDroid has 1.12.0". The extension's tests then run
against PiDroid's copy as they do now. After an upgrade, re-test and turn off only what fails, which is what the API
stamp already does. An assistant-written extension that puts a shared package under `dependencies` can still be told to
move it. A third-party package that does so should get PiDroid's copy with the same warning.

### 5. Two facts the card promises are not in the small registry document (section 5.1)

- **Publish date.** Only the full document has it. For my 133 test documents full is 76 MB and small is 23 MB; `vite`
  alone is 39 MB against 2.4 MB.
- **Download size.** Neither has it. The registry gives an unpacked size, not for old packages, and `deno_npm` drops
  it.

A request for one byte of each chosen tarball (`Range: bytes=0-0`) returned the exact download size for all 36 packages
I tried (`HEAD` returned no size from here). `Last-Modified` was within seconds of the publish date for four of the six
versions I compared. The other two are old versions that show a later date, so there the error made an old package look
newer. That header is the server's, not a documented promise. I recommend that over full documents. `deno_npm`'s own minimum-age option needs
full documents, so leave it out of the first version.

### 6. Where hostile data is parsed (sections 3 and 5.2 disagree)

Section 3 says Rust unpacks. Section 5.2 says the converter does. Section 5.2 is right, and this should be the one
statement:

1. The core downloads bytes with a size cap and checks the hash over the **compressed** file. It parses nothing.
2. The converter gunzips, untars, reads `package.json`, resolves and bundles.
3. The core treats what comes back as hostile too: relative paths only, no duplicates, no links, size caps while
   reading. `Tree::from_tar` in `core/bundle` already has these checks and can be reused.
4. The core checks each lock entry before it is used: the address is on `registry.npmjs.org`, and a sha512 is present.
   All 20,865 versions in my test documents passed both.

The converter takes 64 MiB of input for one bundle. Unpacked, the MCP SDK, the S3 client, `date-fns` and TypeScript
together are 61 MB. So send the bundler only files it can use (no source maps, type files or docs), and name the
number when it is still too big. This limit cannot be lifted by the user, so the requirement needs that exception
written down.

### 7. The APK's package layer cannot be today's files (sections 3, 4.4)

The APK ships only the files PiDroid's own build read. A partial package is not what its integrity hash names, and an
extension that imports another file of the same package would fail offline. Either the shipped layer holds whole
packages for the standalone extensions, or it is not part of this store. I recommend whole packages, only for what
shipped extensions name. `isomorphic-git`, `tinfoil` and `yaml` with everything they need are 13.5 MB unpacked.

## Should fix while building

- **"No migration" is not quite right (5.6).** `dependencies` is allowed and ignored in an extension's `package.json`
  today (`agent-docs/docs/extensions.md`). An installed version may list packages it never used. Keep loading such a
  version as it is, and apply the new rules only to a new version.
- **Moving a built-in out keeps its name.** Built-in names are reserved (`ext/mod.rs`), and its documents, grants and
  secrets hang on that name. The move needs an upgrade test from the last release. The design also has to say which
  wins when an app update ships a newer version than the one the user installed over it.
- **Extension storage: no copy is the right choice, but the reason given is wrong.** "An extension's packages cannot
  do that" is not true. A library that writes its own format can change it in an update, exactly as the extension's own
  code can. It is right because packages add no new kind of risk, a copy per extension is a lot of machinery, and
  restoring one would throw away newer user data. Say that, tell the assistant in the docs to keep new code able to
  read old documents, and put one line on the card when the user turns an older version back on.

## Core or extension?

- **Store, checked fetch, unpack and bundle: core.** They are general, name no extension, and need the hash check and
  the converter.
- **The resolver: a judgment call, and I would keep it in the core.** An extension could write a lock, since a lock is
  only a list the user reviews. But the assistant's own extensions and PiDroid's source both need one, and I know of no
  small JavaScript resolver that would run in QuickJS. Upstream's is Rust. I did not search widely for one.
- To keep it small, make the **lock** the interface. The installer accepts a lock from anywhere (the resolver, a
  repository, another extension) and never knows how it was made. The resolver is one converter operation:
  `package.json` and documents in, a lock or the missing names out. It can then be replaced without touching the
  installer.

## The two-card flow

Two answers is right, and one when nothing is missing. Asking only at the end would send package names to npm without
permission; asking only at the start would hide the full list. Fix the request (section 3) and the facts (section 5).
A 23-round look-up on a slow connection takes a while, so show progress and let Stop end it.

## The five questions

| # | Needs Gary? | My recommendation |
|---|---|---|
| 1. Extensions first | No. His message of 12:34 makes extensions a major goal, and it is build order | Yes. Tell him |
| 2. Mismatch refused | No, if changed as in section 4: OD-36 already answers it | PiDroid's copy always, warn, let the user go on |
| 3. Backups | No. Tell him | Carry the downloaded packages, compressed. All 36 packages behind git, tinfoil and yaml are 4.6 MB compressed. It also removes the "off until downloaded" state. A user should not lose an extension because a phone is offline or a package was withdrawn |
| 4. Built-ins as installed extensions | **Only the second half.** He already asked for standalone built-ins | Yes, the user can turn off or replace a shipped one, with a way back to the shipped version |
| 5. `deno_npm` | No. The ticket already says he is told, not asked | Use it. It works |

## What I did not check

- Nothing ran on a phone or emulator, and no bundle ran in QuickJS.
- Resolving and bundling were not joined into one flow, and I built no hostile tarballs or registry documents.
- I did not measure how much the converter library grows with `deno_npm`.
- I read section 6 (PiDroid's own packages) but did not test whether npm accepts a lock made by `deno_npm`.

## Second look at the revised design (2026-12-28)

**Go ahead**, once three sentences are corrected. The seven points are in.

1. **4.2 contradicts itself, following my section 2.** It says a shared package under a third party's `dependencies`
   makes the resolve fail with a message, and also that it gets PiDroid's copy with a warning. The second is right.
   Tested: npm `overrides`, which `deno_npm` supports, set to the running version for each shared package makes that
   resolve succeed (`pi-mcp` 1.12.0 with `pi-schema` 1.11.0). A peer mismatch is still reported with the override in
   place. The `dependencies` case then gives no diagnostic, so compare those ranges ourselves for the warning.
2. **5.3's caps** are refusals the user cannot lift, while 5.2 calls 64 MiB the only such limit. Make the others
   warnings, or drop them.
3. **6 still says** the upgrade card lists the extensions that "would be turned off". By 4.2 it lists those whose range
   no longer fits; only one that fails its tests is turned off.

Smaller: 5.1's "never the reverse" on dates is more than six samples show. Say "in the cases tried".

A user's version staying active over a newer shipped one is right. Add one rule: if that version fails its tests after
the app update, use the shipped version, with a notice, rather than turning the extension off.
