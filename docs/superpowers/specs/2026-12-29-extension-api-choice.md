# Choosing an extension API: web first, then Node, then our own, and consistent within an area

Software architect, 2026-12-29. For the Product manager to copy into the repository; I commit nothing. Design and
ticket text only. Nothing here changes 2.5.0. I read the code on main (8aef375e) and ran nothing.

## 1. Owner decision 39 (text for `docs/superpowers/decisions/2026-11-24-pidroid-v2-owner-decisions.md`)

| 39 | **Prefer web APIs for extensions, then Node, then our own, and keep each area consistent** (2026-12-29). "I think we should prefer web APIs, especially those that are standardized for server runtimes also. But even ones that haven't been standardized yet for server runtimes should still be prioritized. But we should do so only to the extent that it makes sense for what we're building. If there isn't a good fit with a web API, but there is a good Node API, then I think it's fine to use that. And if neither fits, then of course it's also always okay to have a custom API. Especially if we have requirements such as streaming that the upstream APIs do not support. Consistency is also important. So, for example, if we have compression or hashing APIs where some of them are supported by web, but others we have to build custom, then that feels inconsistent. In a situation like that, I'd rather just provide our own custom API that has a consistent surface for all compression or all hashing, rather than split functionality across a mishmash of web, node, and custom APIs." How the architect applies it (not the owner's words): the unit of consistency is an area (hashing, compression, time, paths, files), not a module or a single function. A design that adds an extension API names the web API and the Node API it considered for the whole area. |

## 2. Text for `docs/architecture.md`, under "Core and extensions"

- An API given to extensions follows a web standard where one fits what we are building, with those also
  standardized for server runtimes first. Where none fits and a Node API does, it follows that. Where neither fits,
  it is our own. Within one area (all hashing, all compression) there is one consistent surface: if part of an area
  needs a custom API, the whole area gets it, not a mix of web, Node and custom calls. (OD-39)

And in CLAUDE.md, a short section "Extension APIs follow standards (owner, 2026-12-29)" with the same sentence and
"Owner decision 39 records it; check designs against it."

## 3. What the rule gives for each area

| Area | Web fit | Node fit | Result under the rule |
|---|---|---|---|
| Hashing | `crypto.subtle.digest`: whole input only, asynchronous. Not enough: git hashes in pieces. | `createHash`: fits. | Part of the area needs more than the web has, so the area gets **one custom surface**, in `pidroid:bytes`. (Node's `createHash` would also be allowed by the rule; we already have the custom one, and it shares one style with compression. See section 4.) |
| Compression | `CompressionStream`, `DecompressionStream`: no count of input taken, no stopping at an output limit. Not enough. | `node:zlib`: one-shot calls fit; piece by piece needs Node streams. Not a good fit. | **One custom surface**, in `pidroid:bytes`, for inflating and deflating. |
| Checksums (CRC-32) | None. | `zlib.crc32`. | Stays with hashing in `pidroid:bytes`, for consistency with it. |
| Time and time zone | `Date`, `Intl`, `Temporal`: a full fit, standardized for server runtimes too. | | **Web.** Make them right in the engine. `pidroid:time` then goes, or shrinks to what they lack. |
| Paths | `URL`: not a fit (it percent-encodes, and cuts at `?` and `#`). | `node:path`: fits. | **Node's `path`**, when extensions get it. `resolvePath` then goes. Until then it stays. |
| Files | File System API (directory handles): fits how a tool is handed its files, but is not standardized for server runtimes and few libraries take a handle. | `fs.promises` as an object: what `envFs` already returns. | **Keep `envFs`** (Node shape). Look at handles when upstream Pi Durable's file environment is next discussed; no ticket now. |
| Images | Canvas and codecs: far larger than what we build. | None. | Keep upstream Pi Durable's `ImageProcessor`. "Only to the extent that it makes sense for what we're building." |
| Device errors | `DOMException`: fits partly; our errors carry fields. | | Keep our error. Drop the exported class and test `e.name`, as web code does. |

## 4. `pidroid:bytes` as the one surface for hashing and compression

### Does its shape need to change before 2.5.0 makes it public? No.

What 2.5.0 has can grow into the full surface by additions only:

- `Hasher` takes the web's algorithm names (`"SHA-1"`, `"SHA-256"`), so more algorithms are new values.
- `Inflater` takes the web's format names (`"deflate"`, `"deflate-raw"`), so `"gzip"` is a new value.
- A `Deflater` is a new class beside `Inflater`.
- `crc32` stays as it is.

One thing to know, not to change: in 2.5.0 the git extension itself is the mix the owner describes. It inflates with
`Inflater` and deflates with the web's `CompressionStream` (`builtins/git/entries.ts`). That is tidied by the 2.6.0
ticket below, with no break to anything public.

### The surface for 2.6.0 (a proposal; it needs a fresh reviewer before building, since I wrote it)

Hashing:

- `new Hasher(algorithm)`, `update(data)`, `finish()`: as now, with `"SHA-384"` and `"SHA-512"` added, so it covers
  every digest `crypto.subtle.digest` has here.
- `hash(algorithm, data)`: the digest of a whole input in one call. Synchronous, like the rest.
- `crc32(data, start?, end?, seed?)`: as now.

Compression:

- `new Inflater(format)`: as now, with `"gzip"` added.
- `new Deflater(format, { level? })`: `push(input, start?, end?, max?)` and `finish(max?)`, the mirror of
  `Inflater`, with the same limits on output per call and on how many are open.
- `inflate(format, data, { max })` and `deflate(format, data, { level? })`: a whole input in one call, with a
  required limit on inflated size.

Not in it: HMAC, signatures and keys. Those are cryptography, not hashing, and `crypto.subtle` covers them fully.

### How it relates to `crypto.subtle` and the compression streams already in the runtime

- They stay. They are web globals that fetched code, the harness's own libraries and future npm packages expect, and
  removing a standard global breaks more than it tidies.
- The extension guide names `pidroid:bytes` as the way to hash and compress, and says the web globals are there for
  code written for the web.
- Both run on the same native code (they already share the Rust codec and digest), so there is one implementation
  and two faces, and results cannot differ.

## 5. Tickets for 2.6.0 (text; to be filed by whoever commits, and prioritized with the packages work)

1. **`pidroid:bytes` covers all hashing and compression (OD-39).** Add `hash`, SHA-384 and SHA-512, `Deflater`,
   `"gzip"`, `inflate` and `deflate`, as section 4. Move the git extension's deflating from `CompressionStream` to
   `Deflater`. Update the extension guide. New public surface: the design goes to a fresh reviewer first, and the PR
   lists it under "New surface".
2. **`Date`, `Intl` and `Temporal` know the phone's time zone (OD-39).** Give the engine the phone's zone and its
   rules, and update them when the zone changes. Start with `Date`'s local methods and
   `Intl.DateTimeFormat().resolvedOptions().timeZone`, which date libraries from npm rely on; then decide on
   `Temporal` (check first whether the bundled QuickJS has it, and the size of a polyfill). Then remove
   `pidroid:time` or cut it to what the standards lack, with a migration note for extensions. Largest of the four;
   needs a design. Check that a replayed run still sees the same time (`api.now()` is the rule for durable code).
3. **`node:path` for extensions; remove `resolvePath` (OD-39).** Belongs to the packages design (pid-8far): it
   decides which Node modules an extension can import and what a missing one says. `path` is pure string code. Keep
   a test that `path.posix.resolve(cwd, path)` equals what PiDroid's tools resolve.
4. **Drop the `DeviceError` export from `pidroid:device`.** Extensions test `e.name === "DeviceError"` and `e.code`.
   Small. A break for an installed extension that imports the class, so it goes with the other 2.6.0 changes and
   into the release notes.

For 2.5.0, unchanged from my earlier note: ship as is. The "may be replaced" mark now applies only to
`pidroid:time`, `resolvePath` and the `DeviceError` export. `pidroid:bytes` is no longer a candidate for
replacement, so it needs no mark.
