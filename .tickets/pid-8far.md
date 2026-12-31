---
id: pid-8far
status: open
deps: [pid-3q46, pid-2jly]
links: [pid-uvgv]
created: 2026-12-12T00:00:00Z
type: epic
priority: 2
tags: [phase-9, release-2-5, owner-observations, release-2-6, release-2-7]
---
# Phase 9: npm packages on the phone: upgrade PiDroid's own, and extensions with their own dependencies

Upgrade Pi Durable, pi-ai and the other npm packages from the phone, with npm resolution on the phone; the owner leans to Deno's `deno_npm`.

- Origin: the owner's app note (2026-11-30) "Update any JS without reinstalling the APK, including moving to a new Pi Durable version by prompting the agent and reloading the JS bundle". That note was first Phase 7's second half, then split off when the editable-JS phase was cut in two (owner, 2026-12-12, "third pass"): Phase 7 edits PiDroid's own JS (built); this phase upgrades the packages it depends on.
- Needs its own brainstorm and an upstream check of `deno_npm` and the alternatives. Phase 7's design (docs/superpowers/specs/2026-12-12-pidroid-v2-phase7-editable-js-design.md) and decisions (docs/superpowers/decisions/2026-12-12-phase7-decisions.md) are the base.

## Notes

**2026-12-27T01:50:30Z**

Owner (2026-12-27): planned for the release after 2.3.0 (epic pid-tg2e, tag release-2-4). Starts with its own brainstorm and design ticket, as the phase rules say.

**2026-12-27T02:38:15Z**

Owner (2026-12-27): moved to 2.5.0 (epic pid-brni); 2.4.0 holds work that needs no owner input upfront.

**2026-12-27T19:49:38Z**

2026-12-27: the architect's design and upstream check is docs/superpowers/specs/2026-12-27-packages-on-the-phone-design.md. deno_npm 0.74.0 fits as the resolver; deno_npm_cache and the installer do not. Settled between product and architect: build step A (install from a lock) first, then step B (resolve on the phone), both planned for 2.6.0; on fallback after a storage upgrade, restore a copy (never refuse the fallback, never lose data); start with a named list of packages (Pi Durable, pi-ai, pi-codemode, pi-mcp, pi-schema, chord) and widen later; the lock question is settled by the spike. deno_npm is the owner's own lean and widely used, so it meets the dependency rule; the owner is told, not asked. The six proposed tickets are filed when 2.6.0 is planned.

**2026-12-28T12:35:31Z**

Owner, 2026-12-28: "One important thing for the design of package dependencies. It should support not only updating core dependencies like Pi Durable, but another major goal is the ability to build extensions with their own package.json dependencies that can pull stuff from npm. That would also allow more of the currently built-in extensions to be packaged as standalone extensions."

So the epic has two goals of equal weight on one package mechanism (fetch, verify, store, build): (G1) moving PiDroid's own packages to other versions; (G2) extensions with their own npm dependencies. The design of 2026-12-27 covers G1 only and is redone from these requirements. Design only until the owner confirms it; build in 2.6.0.

Product requirements for G2 (product manager, 2026-12-28):
1. An extension's package.json may list npm dependencies. Installing or updating the extension fetches them, checks them and builds them into that extension. The assistant can add a dependency when it writes or edits an extension, and the bundled agent docs say how.
2. The install card gains a Packages section, read as part of the same review as the source: the packages the extension asks for by name and version, how many more those bring in, the total download size, and that they come from npm. The full list opens on a tap (owner decision 37). One plain line says this code runs as part of the extension, with the extension's permissions and no more.
3. The user sees the full list and size before any package code becomes part of an installed version. If looking packages up needs the network before that, it is asked for plainly; the whole install takes at most two answers from the user. The architect chooses the split.
4. The card names what the user should know to decide, and adds no limit the user cannot lift (owner decision 36): a package published in the last few days (with the choice to go ahead), and anything left out or refused (native add-ons, git or URL dependencies) with the reason. Install scripts never run, and the card need not explain that unless a package depends on one.
5. An update card shows what changed in the packages: added, removed, and old version to new, beside the source changes.
6. Packages never widen permissions. A dependency runs inside the extension's sandbox under the permissions the extension declared, and a new host a package talks to goes through the normal approval (owner decision 13).
7. Exact versions are recorded per installed extension version, and the packages are kept whole on the phone, so it rebuilds, turns back on and rolls back with no network. A package already on the phone (from PiDroid itself or another extension) is not downloaded again.
8. Offline (owner decision 34): everything installed keeps working. Writing or changing an extension that uses only packages already on the phone works offline, and the assistant can find out which those are. A package that is not on the phone needs a connection: the proposal says so in plain words, is kept, and can be tried again later. Nothing is half installed.
9. When an install fails (no connection, a package missing or failing its check, a refused package, a size limit, a build failure): the installed version keeps running untouched, the user is told which package and why in plain words, and can try again. A limit names its number.
10. Settings shows how much space an extension's packages take, and deleting the extension frees what no other one uses.
11. No automatic updates. The user asks the assistant to update an extension's packages, and reviews the card.
12. Built-ins that become standalone: a built-in that leaves the core must still be there and working offline on a fresh install if the app ships it, with its packages already in the APK; after that it can be updated without a new APK. Whether some become optional downloads is the owner's later choice.

Which built-ins gain most (from the survey, docs/superpowers/specs/2026-12-27-builtins-extensions-and-core-survey.md): git first (it carries isomorphic-git, the largest dependency, and its fixes such as pid-7n1o could then arrive without an APK); Tinfoil and other model providers that bring an SDK (pid-kimz says Tinfoil is ready to be an installed extension); then github, tickets and web-fetch, which need no packages but would follow the same packaging. MCP, a2ui, codemode, schedule and skills stay as they are for other reasons.

Open questions for the design: how a standalone extension is delivered (a Pi package file, git, npm itself); whether G1 and G2 share one card through the reviewed-change primitive (pid-btix); the storage copy on fallback (settled 2026-12-27 for G1) applied to extensions.

Order within 2.6.0: pid-btix (reviewed-change primitive, design) first, since a package change is one more reviewed change; then this epic, G2 no later than G1; then pid-h045 (settings pages by extensions) and pid-a55s (skills as an extension). pid-fixt is independent.

**2026-12-28T12:54:29Z**

Product decisions, 2026-12-28 (points left by the design's independent reviewer; both apply only if the owner agrees that a shipped extension can be replaced): (1) The user's own version of a shipped extension stays active when an app update brings a newer shipped one. Replacing it was the user's choice (owner decision 36), and an update must not undo it. The app says once, quietly, that a newer shipped version exists, and Settings offers to go back to the shipped one. (2) If the user's version fails its tests after the update, PiDroid falls back to the shipped version and says so in a notice that names the extension and the reason; the user's version is kept, turned off, so the assistant can update it. The app is never left without that extension.

**2026-12-28T12:56:21Z**

Owner, 2026-12-28: "Yes I should be able to turn off and upgrade/replace built-in extensions". The design is docs/superpowers/specs/2026-12-28-packages-on-the-phone-design.md (independent review beside it); it replaces the 2026-12-27 design named in the note above. Build tickets: pid-u2z3 store, pid-1l8y loader and card, pid-vdfw resolver, pid-g9js list and Settings, pid-0q79 shipped extensions, pid-2rqs git, pid-m75h PiDroid's own packages, pid-o3g1 real registry check. The spike is pid-98fe.

**2026-12-28T12:59:30Z**

Product ranking of the build tickets for 2.6.0, 2026-12-28: pid-98fe (spike, P1, may start before 2.5.0 ships since it changes no shipped code); then pid-u2z3, pid-1l8y, pid-vdfw in that order; pid-o3g1 with the resolver; then pid-0q79 and pid-2rqs (the owner's second goal: built-ins as standalone extensions, git first); then pid-g9js; pid-m75h (PiDroid's own packages) last of these, since extensions come first (design section 4.3, for the owner to confirm); pid-uvgv after 2.6.0 unless there is room. The dependencies already hold this order, so priorities stay as filed.

**2026-12-29T12:36:42Z**

2026-12-29, owner decision 39 (extension APIs follow web standards, then Node, then our own, consistent within an area). Four 2.6.0 tickets from it, ranked with the packages work: pid-g4yv (time zone in Date and Intl) and pid-u9h8 (node:path) sit beside the loader (pid-1l8y), since npm libraries expect both; pid-g4yv's design can start now. pid-qe48 (pidroid:bytes) after its design passes a fresh reviewer, in parallel, as it touches only bytes and git. pid-g0fy (DeviceError export, P3) with the other 2.6.0 breaks.

**2026-12-29T13:49:26Z**

2026-12-29, owner decision 40 (limits come from the environment). docs/superpowers/specs/2026-12-29-limits-from-the-environment.md section 4 finds that this design does not meet it in places, and the architect changes the design text before the steps that build them, once the limits audit brings today's numbers: the converter's 64 MiB input limit becomes a limit on the converter process's memory, measured; download and unpack stream to storage, limited by free storage with a reserve, with no fixed cap. Applies to pid-u2z3 and pid-1l8y: do not build those caps as first written.

**2026-12-29T13:55:12Z**

2026-12-29: the design has an amendment for owner decision 40 (its last section), which replaces the limits in 5.2: downloads and unpacking stream to storage with no size cap; the converter's 64 MiB input becomes a limit on its memory, measured; the 256 module count goes. The architect wrote it, so it needs a fresh reviewer before it is built. Product: 'this set of packages is very large' is said on the card and the user decides (owner decision 36); the only refusals left are the phone's storage and memory.

**2026-12-29T14:06:05Z**

Owner, 2026-12-29: "Keep the split as you're proposing but move npm packages into 2.6.0". The split (product manager's proposal, with that change): 2.6.0 holds the review diff fixes (pid-vx0r, pid-vzsn, pid-3s58); the wrong or silent results (pid-96gc, pid-7l5s, pid-9yue, then pid-c4ex); seeing what a version contains (pid-9r3c) with shared review step 1 (pid-qabj); git and files scaling to storage as one lane (pid-ruzu, pid-neg4, pid-pqqz with pid-nz33, pid-859d); archiving (pid-5ncb); one waiting mechanism with answers as entries (pid-fixt, pid-jrvy); and all of the npm packages work (pid-u2z3, pid-1l8y, pid-vdfw, pid-o3g1, pid-7zx0, then pid-g9js and pid-m75h last, with pid-c5au which pid-m75h needs). Product manager's additions to 2.6.0: node:path (pid-u9h8), which the loader's design decides, and the time zone in Date and Intl (pid-g4yv), because date libraries from npm would otherwise silently use UTC; removing pidroid:time may follow in 2.7.0. 2.7.0 holds settings pages, skills as an extension and reviewed change step 2 (pid-h045, pid-a55s, pid-oe8z, pid-1m5w), built-ins as installed extensions (pid-0q79, pid-2rqs), pidroid:bytes and the DeviceError export (pid-qe48, pid-g0fy), the pull request button (pid-ye08), and the remaining limits (pid-i2gg, pid-rflm, pid-ddfq, pid-01r0, then the P3 ones). The trusted side's preparation (pid-ln4k, pid-alfp) stays tagged 2.6.0 until the architect says where its Rust split falls. Tag for the later release: release-2-7.

**2026-12-29T14:14:23Z**

2026-12-29, correction to the two notes above: a fresh reviewer found the first amendment wrong in two places and the architect agreed. The converter's size caps cannot go yet, because the app process also holds the converter's input and output whole; they stay until both directions stream and a phone measurement is in ('measure first', not removed). The 256-module count is not a limit on packages and is not touched. The design's last section now has the revised text.
