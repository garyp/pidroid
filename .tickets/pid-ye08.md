---
id: pid-ye08
status: in_progress
deps: [pid-9r3c, pid-rypn, pid-sfgm]
links: [pid-9r3c, pid-c1au, pid-bbz3]
created: 2026-12-29T13:23:05Z
type: feature
priority: 3
tags: [ui, core, ux, design, owner-observations, release-2-7]
---
# Create a pull request for a change to PiDroid's own code from Settings

Owner, 2026-12-29: "In addition, there's no obvious way to create a pull request. I'm sure I can tell the agent to create a pull request out of this change that it just proposed, but it seems like it would be helpful to not automatically, but to give the user like a button to create a pull request either from the approval card, or maybe what makes more sense is in the settings screen. So once you're running a certain change, there's also the option to create a pull request for that change so that it's easy to get it into the upstream source code."

Product requirements (product manager, 2026-12-29):
1. The button sits on the details screen of a change or version in Settings, PiDroid's own code (linked ticket), not on the approval card: the card is for deciding whether to run a change, and a change is offered upstream once it runs. Never automatic.
2. Tapping it opens a form the app draws. It shows the repository the pull request goes to, the branch name, the title and the description (filled in from the change's summary, all editable), the changes included, and the full diff one tap away. One plain line says that this is sent to GitHub and, for a public repository, that anyone can read it.
3. Nothing leaves the phone until the user taps Create pull request on that form. The user started it on a trusted screen, so that tap is the approval; no second card.
4. After it is created, the change's row shows the pull request's link and, when online, whether it is open, merged or closed. Failures show without a tap, with the reason and Retry.
5. Without a GitHub sign-in the button is still there. Tapping it says what is needed and opens the place to add it. Self-modification itself never needs it (owner decision 34): the same screen offers 'Share as a patch file' through Android's share sheet, which needs no account.
6. Asking the assistant to open a pull request keeps working as today.
7. For the architect: GitHub code stays in the github extension, and the core gains no GitHub-specific code (owner decision 35). How a core Settings screen starts this through the extension's official API, perhaps the same app-drawn form path as pid-oe8z, is the design's main question.

## Acceptance Criteria

On an emulator against the mock GitHub server: the form shows what will be sent and can be edited, nothing is sent before the tap, the pull request is created and its link shows on the change; without a sign-in the button explains and the patch file can be shared. One quick check against real GitHub. Design checked by the architect first.


## Notes

**2026-12-29T13:30:07Z**

Design: docs/superpowers/specs/2026-12-29-own-code-changes-and-pull-requests-design.md. No pull request state on the screen in 2.6.0 (the link opens it in the browser). Step 4 depends on pid-h045 step 1 and on isomorphic-git being an official dependency for extensions; it shares one job runner with pid-oe8z.

**2026-12-29T17:35:09Z**

Step 3 (patch file) built: Share as a patch file on the version screen. No maintained crate writes format-patch mboxes (gix and diffy do not; sley-mail is little known), so jsbuild/history/patch.rs does, with similar's hunks. Files with CRLF endings need git am --keep-cr, as with git's own patches. Not tried on a device.

**2026-12-31T16:55:57Z**

Corrects the earlier note: isomorphic-git need not become an official dependency for extensions; the github built-in imports the npm package directly, as the git built-in does. pid-h045 is needed only for calling the publisher's handlers. Open/merged/closed state (requirement 4) is left out of 2.7.0 (pid-bbz3). Design section 5; groundwork plan docs/superpowers/plans/2026-12-31-pull-request-groundwork.md.
