---
id: pid-9r3c
status: in_progress
deps: []
links: [pid-ye08, pid-c5au]
created: 2026-12-29T13:23:05Z
type: feature
priority: 2
tags: [ui, core, ux, security, design, owner-observations, release-2-6]
---
# See what a version of PiDroid's own code contains: its changes and their diffs

Owner, 2026-12-29: "When I go into the app's settings for the own code to see this change that I approved, it shows it in the list, but it just shows the agent provided summary without any way to really see what's different in the version I'm running compared to base. A few ideas here. One is it'd be nice to be able to see, probably in the details screen, the list of commits that a certain version includes, and then also see the diff maybe for the whole version, maybe per commit, whatever makes more sense. Especially as changes get rebased onto newer versions, it would be helpful to be able to see that the rebase change still makes sense. Right now, there's no way to see what a change actually includes. All I get is the one-line summary."

Product requirements (product manager, 2026-12-29), for Settings, PiDroid's own code:
1. A version's details screen shows: which release it is built on, its state (running, waiting, set aside), and the list of changes (commits) it holds, newest first. Each row has the summary, marked as the assistant's words, the date, the number of files, and its state after the last app update.
2. Tapping a change opens its diff, drawn by the app from the stored commit, never from the assistant's description. It is the same diff view as the review card (every character readable, word highlighting; pid-vx0r).
3. 'All changes compared with (release)' shows the whole version against its base: the list of files first, each opening to its diff (owner decision 37).
4. After an app update moved a change onto a newer release, the row says whether it carried over unchanged or was changed in the move. A changed one shows the diff as approved beside the diff as it is now, so the user can check it still makes sense. A change that was set aside says why and opens its review.
5. Everything here works offline (owner decision 34): it reads only what is on the phone.
6. The screen is the place for actions on a change: what exists today, and Create pull request (linked ticket).
7. A long version stays usable: lists first, diffs on a tap; a very large diff says its size before opening.

## Acceptance Criteria

On an emulator: a version with two changes shows both, each diff, and the whole-version diff; after an update that changes one in the move, the row says so and both diffs can be read; all with no network. Design checked by the architect first.


## Notes

**2026-12-29T13:30:07Z**

Design: docs/superpowers/specs/2026-12-29-own-code-changes-and-pull-requests-design.md (architect: yes with changes, made; product check passed). Recording each change at install and carry (design section 3) must be in 2.6.0 whatever else slips. Product addition: after an update, if any carried change reads 'Changed in the update', the Inbox notice says how many and opens the version screen at them; otherwise it says nothing extra.
