---
id: pid-btix
status: closed
deps: []
links: []
created: 2026-12-28T10:34:21Z
type: task
priority: 2
tags: [core, design, security, release-2-6]
---
# Design one reviewed-change primitive for skills, extensions and source changes

The core has three separate flows where the assistant proposes files and the user reviews them on a trusted screen: skill_propose, ext_propose and source_propose. Design one primitive they share, as part of the thin-kernel work (pid-32cv). It is what skills need from the core to become an ordinary extension (owner, 2026-12-28: "what's preventing all skill functionality (install, discovery, etc) from being implemented as a normal PiDroid extension?"). Source: the owner's questions on the 2.4.0 changelog (2026-12-28) and the software architect's answers, project files architecture/2.4.0-owner-questions-answers.md, section 6.

## Acceptance Criteria

A spec the architect and the owner accept, with build tickets.


## Notes

**2026-12-28T12:55:55Z**

Product requirements for the reviewed-change primitive (product manager, 2026-12-28, asked for by the architect before the design). Check against owner decisions 13, 34, 35, 36 and 37.

1. What every review card shows, in this order:
 a. Who is asking and what for, in one headline: the app's own voice for the core ('PiDroid asks'), and the thing being changed by name and version ('Install plan-notes 1.1.0?', 'Add the skill internal-comms?', 'Change PiDroid's own code?').
 b. What it says about itself, marked as its own words and never as the app's ('The extension says').
 c. What it will be able to do after the change: capabilities and permissions, and for an update what is added or removed. 'None' is said plainly.
 d. Checks the app ran and their result (built, tests passed), one line when they pass, the reason in plain words when they do not. A change that failed its checks cannot be installed and says why.
 e. Packages, when there are any (pid-8far).
 f. The content: for something new the text or files, for a change a real diff against what is installed. Long content is folded with its size shown and opens on a tap; nothing is hidden for good (decision 37).
 g. The answers.
 The order and the trusted drawing are the same for every kind. What may differ by kind: the headline wording, which of c, d and e apply, and one kind-specific line (a skill: 'the assistant follows these instructions'; own code: 'PiDroid restarts on this version and goes back if it does not start').
2. Where it shows: in the Inbox always, with a notification when the app is not in front; and in the conversation that proposed it, as a row that says it is waiting for the user and opens the card. A review started by the user from Settings (Add from git, file import) shows on that screen and needs no Inbox item or notification while the user is there. The notification names the kind and the thing ('Review: install plan-notes 1.1.0') and nothing from its content.
3. Answers: Install (or Add, or Apply) and Dismiss. Nothing else in the first version: no 'install and turn on later'; turning off after install is already in Settings. The card can be left unanswered and come back to. Dismiss tells the assistant it was declined, with no reason required.
4. Life of a waiting review:
 - A newer proposal for the same thing replaces the waiting one, and the card says it was replaced. Only one review per thing waits at a time.
 - An app update keeps waiting reviews when they still apply. One whose base changed (the installed version it was a diff against is gone or different) is withdrawn with a notice saying so, never shown with a stale diff.
 - A review does not expire by time. It stays until answered, replaced or withdrawn, and the Inbox shows how old it is.
 - The user can answer when offline; a review that needs the network to finish says so (packages).
5. A review asked for by an extension and not by the core: the card is still drawn by the app from trusted data, and the headline names the extension that asks ('The skills extension asks to add ...'), so an extension can never speak as PiDroid. It says where the thing came from (a repository address and commit, a file, the assistant's own writing). An extension can propose changes only inside what it owns: its own store or folder, never another extension's or PiDroid's own code.
6. Kept on purpose from today's cards: own-code changes keep their build and start-up check, the watchdog and the automatic fallback, and the 'set aside' handling of pid-prjd; an extension written for an older PiDroid is turned off and rewritten through this card (pid-w3eh); a skill from git shows its source address, folder and commit; the tints on added and removed lines (pid-hhpk); the lasting principle that nothing is fetched or installed before the user allows it.
7. Acceptance for the build that follows: the three existing kinds look and behave the same to the user except where this note changes them, and stored waiting proposals from the last release are carried over or withdrawn with a notice, never lost silently.

**2026-12-28T12:58:16Z**

From the packages design (pid-8far), section 5.1 step 4: a change with packages can only be built and tested after Allow, because nothing is downloaded before it. Its card cannot show a test result (requirement 1d), and a failed test installs nothing.

**2026-12-28T12:59:30Z**

Product, 2026-12-28, on requirement 1d: a change with packages can only be built and tested after the user allows the download. For those the card says so in one line ('Checked after download'), the checks run before anything is installed, and a failure installs nothing, leaves the running version untouched and tells the user which check failed and why. A change without packages still shows its result on the card.

**2026-12-28T13:05:10Z**

2026-12-28: the design is docs/superpowers/specs/2026-12-28-reviewed-change-design.md, revised after an independent review and passed by it; product check done. Build tickets in its order: pid-qabj (step 1, P1, the one packages wait for), pid-1m5w (step 2), pid-c5au (step 3), then pid-a55s. Nothing in it needs the owner's decision (section 12); he is told, and may still object. Building starts after 2.5.0.
