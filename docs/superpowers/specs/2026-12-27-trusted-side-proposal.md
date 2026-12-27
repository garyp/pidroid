# The signed trusted side: a proposal (pid-32cv)

Software architect, 2026-12-27, for the owner to read. This is a proposal to start the brainstorm from, not the spec:
the ticket asks for a brainstorm with the owner first. Based on main f83a801f, the epic pid-sov5, the architecture spec
§7.3 and the built-ins survey (`pid-a2ta-builtins-survey.md`, section 4 is the Rust table). I read code and upstream
packages and ran nothing.

## 1. What it is for

Owner's goal (pid-sov5): change the app from the phone without a Rust build or a new APK. Priorities: agent behaviour
and tools, then screens, then security rules.

Where that stands today:

| Priority | Possible from the phone today? |
|---|---|
| Agent behaviour and tools | Yes: editable source (Phase 7) and extensions. |
| Screens | Partly: A2UI surfaces and extension slots. Flutter screens need an APK, and this design does not change that. |
| Security rules | No. Grants, approvals, cards and review logic are Rust. |

So the trusted side buys the third priority only. That shapes how much it is worth paying for it.

## 2. What it costs

- Today all JavaScript is untrusted and Rust is the only security boundary (owner decision 13). A trusted JavaScript
  process changes that decision. The old Phase 4 adversarial review has to be rerun.
- The policy code that would move is large. Rust lines today: broker 9,100, extension review 6,800, MCP 5,200, egress
  6,400, source building and proposals 17,900, trusted UI data 13,800. Not all of it moves, but the first three mostly do.
- The JavaScript engine becomes part of what we trust for policy. A memory bug in it would then matter for decisions,
  so the trusted process needs the same isolation as the untrusted one, and the kernel must hold a floor that does not
  depend on it (section 3).

## 3. The shape I propose

Three actors, as the epic says, with one rule added: **the kernel holds a floor that a bad trusted side cannot lower.**

**Rust kernel (in the APK, changes only with an APK).**
- Secrets and their injection at egress. No JavaScript, trusted or not, ever holds a secret.
- The list of hosts the app may reach and which secret goes to which host. A change to this list is confirmed on a
  screen the kernel draws, not one the trusted side describes.
- File mounts, process isolation, and the checking of every frame from either JavaScript process as hostile.
- The channel that carries the user's taps. Neither JavaScript process can forge an approval.
- Storage of the policy database, as a store. Backup, restore, and switching versions with a watchdog.
- Signature checks of the trusted bundle.
- Android access (device, calendar, notifications) and the Anytype pairing link, because it carries a credential.

**Trusted JavaScript (signed, a process of its own, no network, no secrets, no files).**
- The broker's decisions: matching a request to grants, paths, named permissions, what a card says.
- Review of extensions, skills and source proposals: what the diff shows and what the install card lists.
- MCP server policy, schedule argument checks, Inbox notices.
- It answers the kernel's questions and returns data. It never calls the untrusted side.

**Untrusted JavaScript.** As today: Pi Durable, extensions, model output. Script runs stay in their own child.

The untrusted side never talks to the trusted side directly. It asks the kernel, as now; the kernel asks the trusted
side for a decision and then enforces it. Pi Durable's seams do not change, which is what the epic wanted.

The floor means: with a deliberately hostile trusted bundle installed, the app still cannot leak a secret or reach a
host the user did not confirm on a kernel screen. That sentence becomes a test.

## 4. The open questions in the epic

**The interface between the processes.** Message only, over the frames the runtime child uses today, with the kernel in
the middle. A small fixed set of questions (check this request, build this card, review this proposal, migrate these
grants), each with bounded sizes.

**Chord's workers and links on QuickJS.** Read from `@earendil-works/chord` 1.12.0 (latest): links (`dist/link`) are
plain JavaScript over a small port interface and import nothing from Node, so they could run on QuickJS over our
frames. Chord's worker runner (`chord/workers`) is Node only; Rust would start the processes instead. My lean: do not
put Chord in the trusted process. The interface is a handful of questions, and less code in the trusted side is worth
more than a general object system. A short spike can confirm either way.

**Signing and approval.** Two keys.
- The release key signs the bundle shipped in the APK. The kernel pins its public key.
- A device key in the Android Keystore, unlocked by fingerprint, signs a change made on the phone. The assistant can
  propose a change, as it proposes source changes today. The user sees the diff on a kernel-drawn screen and confirms
  with a fingerprint. The assistant can never install one.
- The kernel checks the signature at every load, refuses an older version than the one last accepted, and falls back
  to the shipped bundle if the changed one does not start. If no trusted side runs, every request is denied.
- All of this works offline (owner decision 34).

**What stays in the kernel.** The list in section 3. The test for each item: would a mistake in it leak a secret, reach
an unconfirmed host, or forge the user's answer? If yes, kernel.

**Data.** The policy database keeps its format, and the kernel still owns the file. A trusted bundle that needs a new
format ships a migration from the last release, as now.

## 5. How I would stage it

1. **Make the Rust core a kernel in shape, still all Rust.** Split it into a kernel part and a policy part with the
   interface of section 4 between them as a Rust module boundary. Finish the built-ins sort (pid-a2ta). No change to
   the security boundary, nothing to re-review, and useful even if we stop here.
2. **Decide again.** With the interface real, we know its size and what the hop costs.
3. **Move the policy part to signed trusted JavaScript**, a slice at a time: card text first, then review, then the
   broker's decisions. Rerun the adversarial review before the release that ships the first slice.

I recommend this over building the full split at once. Step 1 is most of the design risk and none of the security risk.

## 6. The adversarial review

Rerun the Phase 4 classes, plus four new ones:
- a hostile trusted bundle against the kernel floor (section 3);
- hostile request fields from the untrusted side aimed at the trusted side's parsing and card text;
- forged, replayed or downgraded trusted bundles;
- an engine memory bug in the trusted process.

## 7. Checked against the owner's decisions

- 13 (Rust is the only boundary): changed by step 3, and only then. The kernel floor keeps its two strongest promises.
- 34 (offline): signing, review and fallback need no network.
- 35 (lean core): the trusted side is core, kept as small modules; no extension needs special knowledge of it.
- 36 (trust the user): a user who confirms a change to security code is trusted. The screen must say plainly that this
  code decides what the assistant may do.

## 8. Questions for the owner

1. Is changing security rules from the phone worth a second trusted language and a new review, or is step 1 alone
   (a thin kernel, all Rust) enough for now?
2. If we go to step 3: is a fingerprint-confirmed device key acceptable for changes made on the phone, or should every
   trusted change carry the release key?
3. Should the list of reachable hosts stay under kernel-drawn confirmation, as proposed, or may the trusted side own it?
   The second is more flexible and loses the floor.
4. Anytype is the one named product left in Rust. Keep its link in the kernel, or plan to make it an ordinary MCP
   server?

## 9. Build tickets under pid-sov5 (proposed)

1. Spec, after the brainstorm.
2. Split the Rust core into kernel and policy modules behind the interface (step 1).
3. Measure the cost of the extra hop on an emulator.
4. Spike: a trusted QuickJS process answering one question (card text), with and without Chord links.
5. Signing: release key, device key, the confirm screen, downgrade refusal and fallback.
6. Move slices: card text, review, broker decisions.
7. Adversarial review rerun.
