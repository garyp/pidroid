# Architecture commitments

What the owner has decided about PiDroid's shape. Design and review against this page. Each line names its source;
where this page and a source differ, the source wins. OD-n is a row of the
[owner decisions](superpowers/decisions/2026-11-24-pidroid-v2-owner-decisions.md).

## Trust

- The Rust core is the only hard security boundary. All JavaScript, Pi Durable and every extension included, is
  untrusted. (OD-13)
- This will change, by the owner's decision of 2026-12-28 (OD-38): the Rust core is to shrink to a kernel, and the
  policy code (permission decisions, approval and review cards) is to move into signed JavaScript in a process of
  its own. The Rust split into kernel and policy is a milestone, not the end. From the release that ships the first
  trusted JavaScript, the rule reads: the kernel is the hard boundary for secrets, the addresses the app may reach,
  the user's taps, spending limits and process confinement; the signed policy part is trusted because the release
  key or the user signed it; all other JavaScript stays untrusted. Until then the first bullet holds. Design the
  core's interfaces for the move. (`docs/superpowers/specs/2026-12-28-trusted-side-design.md`)
- The user is trusted: a choice made with the information to decide is as trusted as the app's default. This does not
  extend to model output or JavaScript. (OD-36)

## Permissions

The source for this section is the
[Phase 6 permissions design](superpowers/specs/2026-12-10-pidroid-v2-phase6-permissions-and-device-sources-design.md),
"Decided with the owner" items 3 to 5 and "Verbs".

- Every resource a permission covers is a path, after Plan 9: `/fs/…`, `/net/…`, `/device/…`, `/mcp/…`, `/model/…`.
- The verbs are `read`, `write` and `call`. The set is closed, and no verb implies another.
- A grant is a verb plus a path prefix or an exact path.

## Core and extensions

- An extension, built-in or installed, uses only the official extension APIs. Neither the core nor another extension
  has special knowledge of it. (OD-35)
- The core stays lean: a small set of primitives, with the rest built on them as self-contained units. Code that needs
  private functions is core, not an extension. (OD-35)
- One example of what is expected of a new feature, said of asking the user questions: "I was expecting this
  functionality to mostly require only a new extension and build on what already exists in the core." (Owner,
  2026-12-28)
- A PiDroid extension is a separate object, made by a define function and registered explicitly by the harness, not by
  top-level calls with side effects. (Owner, 2026-12-26, pid-jlvo. This is later than OD-21's "no wrapper SDK around
  `defineExtension`" and wins on that point.)
- Extensions should handle their own permissions, and the core holds no extension-specific code. (Owner, 2026-12-27,
  pid-2qwm; OD-35)

## Shape

- Layers are strictly separated behind clean interfaces, so that implementations can be swapped and components reused
  on other platforms. (OD-19)
- Pi Durable is the agent harness, used as an engine. (OD-2) The UI is decoupled from the agent through A2UI. (OD-3)
- Use upstream's capability before building one. (`CLAUDE.md`, "Check upstream before building")
- Don't over-engineer. (OD-8)

## Promises to the user

- Self-modification works fully offline from install: no network, account or token. (OD-34)
- An update from one release to a later one keeps the user's data. (`CLAUDE.md`, "Data compatibility")
- Show what the situation needs; keep what the agent did easy to reach. (OD-37)
