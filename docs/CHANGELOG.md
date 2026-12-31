## 2.6.0

### For you

**Before you update**

- A change to PiDroid's own code that is still waiting for your answer is withdrawn, with a notice. Ask the assistant
  to propose it again. Waiting extension installs and updates are kept and tested again. (pid-c5au, pid-qabj, #379,
  #453)
- 2.5.0 could fail a git step ("incorrect header check" or "The repository's data is damaged") when two ran at once,
  and could leave a branch half switched or pulled. This is fixed. If a step failed for you, don't commit yet: ask the
  assistant what differs from the last commit and to restore the files you didn't change yourself. Two fetches at
  once could also damage the
  history of a shallow clone. (pid-0xor, #445)

**Extensions with npm packages**

- Extensions can use npm packages, and the assistant can add them: no lock file is needed from you. (pid-u2z3,
  pid-1l8y, pid-vdfw, pid-o3g1, #435, #466, #478, #493)
- You are asked twice at most. The first card asks to look packages up on npm and names them; nothing goes to npm
  before you allow it. If you allow it for the conversation or always, later look-ups do not ask. The install card then
  lists the packages and the download size, and notes ones published in the last 7 days, ones left out and ones with
  install scripts (which never run).
- Nothing is downloaded to install until you allow it. Then you see progress and Stop. A failed or stopped download
  offers "Try again". Packages come only from the npm registry and are checked against the lock.
- Packages already on the phone need no connection. Versions change only when the assistant asks npm for newer ones.
  Backups include packages.
- Limits: an extension, lock file included, is at most 2 MB. A large set needs a lot of memory, and PiDroid says so
  when there is too little. Packages that need native add-ons do not work.
- Packages downloaded for an extension stay on the phone after you delete it. A later release will remove them.

**Reviewing changes**

- Extension, skill and PiDroid-code changes are reviewed on the same kind of card. Diffs are no longer cut: the card
  shows the start, "Show all" opens the rest, and changed words are highlighted. A skill's full text opens the same way.
  (pid-qabj, pid-c5au, pid-vzsn, pid-vx0r, pid-3s58, pid-jcjc, pid-t5uu, #379, #412, #416, #438, #441, #447, #452,
  #453, #470)
- A waiting review now sends a phone notification. Installing or dismissing one leaves a line in the chat. If an update
  fails to start, the old version stays on and the card says why. A review blocked by an app update says what to do.
  (pid-fixt, pid-qabj, pid-eiwy, pid-met4, pid-p0mt, #379, #419, #425, #458)
- Settings → PiDroid's own code shows what each version changes, says after an app update whether each change carried
  over unchanged, and can share the changes as a patch file. (pid-9r3c, #398, #414)
- An approval card with long details offers "Show all". (pid-c4ex, #460)

**Conversations**

- You can archive conversations. Sending a message in one brings it back. (pid-5ncb, #455)
- A question the assistant or an extension asked, and your answer, now stay visible in the chat, and can be searched
  and exported. (pid-jrvy, #446, #450)
- All your history stays reachable: scroll back through older messages, open a long message in full, and find every
  matching message in search. The 500-conversation limit is gone, and conversations it had dropped reappear.
  (pid-9yue, pid-zqbb, pid-qeor, #429, #449, #472)

**Files and git**

- Files of any size can be read and written, and you can attach as many and as large as storage allows. A file that
  cannot be attached is listed with the reason. (pid-ruzu, pid-7l5s, #427, #448)
- Git works on much larger repositories: status, switching branches, pull and merge work with more than 10,000 files,
  large pushes work, and the whole history can be cloned, however long. (pid-neg4, pid-pqqz, pid-nz33, pid-859d, #448,
  #471)
- When the phone's storage is full, PiDroid says so plainly, and a file it failed to write keeps its old content.
  PiDroid keeps 128 MB free for its own data. Stopping a checkout or pull says what was already changed. (pid-awkn,
  pid-rc6y, pid-ijob, #448, #469, #474, #480)
- Applying a stash made outside PiDroid that it cannot restore in full is now refused and the stash kept. Before, part or all of it
  could be lost. (pid-m0sq, #479)
- Applying a git stash or switching branches no longer overwrites or drops uncommitted or staged changes, except in
  repositories set to rewrite line endings. (pid-rgqp,
  pid-h54s, #489)
- A git merge now says which files it did not merge line by line. (pid-9wnb, #488)

**Also**

- Where a list or a long text is cut, PiDroid now says so or lets you page through it: Activity, links in
  notifications, skills from git, long file names and charts. (pid-c4ex, #460)
- Fixed: a card pinned on Home could show "This surface can't be shown." after an update. The Inbox count on the menu
  button was cut off. A git step's progress in a script was cut short. (pid-38ta, pid-vyms, pid-vugn, #413, #473, #475)
- Fixed: a git result over 50 KB could reach the assistant empty (also in 2.5.0). It now gets the start, with a note
  that the result was cut and how to narrow the request. (pid-fe05, #498)

### For the agent

- Dates and `Intl` now agree: `Intl` uses the phone's time zone and takes any zone, as npm date libraries expect.
  (pid-g4yv, #442)
- Extensions can import `node:path`, open files in pieces with `pidroid:files`, and send a large request body as a
  stream. `resolvePath` is deprecated. A full disk is `ENOSPC` from `envFs`. (pid-ruzu, pid-neg4, pid-1l8y, pid-awkn,
  #448, #466, #474)
- `grep` and `find` search whole files and lines and say what they left out. The caps on the number of MCP tools,
  models, listed skills and extension commands are gone, and other cut results say what is missing. (pid-96gc,
  pid-mmam, pid-c4ex, #428, #451)
- The assistant adds npm packages by listing them in `package.json`; `propose_extension` writes the lock, and
  `latestPackages: true` updates them. (pid-vdfw, #493)
- The git tool can clone the whole history (`depth: 0`), lists only changed files in pages, and `merge` and
  `cherryPick` now update the files too. (pid-pqqz, pid-859d, #448, #471)
- Better guidance for updating a chat card or pinned card, and for what a change to PiDroid's own code must come with.
  (pid-43wq, pid-c1au, #386, #417)
- Search and reading of past conversations include answered questions and mark archived conversations. (pid-jrvy,
  pid-5ncb, #450, #455)

### Internal

- Approvals, questions and reviews are one record of what waits for you, with one notifier. (pid-fixt, #415, #437,
  #440)
- Groundwork for moving trusted code into its own process. It runs only in debug and dev builds. (pid-ln4k, #432, #436)
- Release builds are checked to ship exactly the tagged source. (pid-rypn, #405)
- html2text 0.17.5, which fixes a security advisory in the converter for web pages. (pid-iz8c, #487)
- A guard against a file comparison that gets the app killed for memory at every start. (pid-dnwu, #459)
- Test speed and reliability, and checks run before a merge. (pid-3zgj, pid-pvfa, pid-018t, pid-xx73, pid-a3mv,
  pid-vjg8, #411, #418, #424, #434, #454, #464, #468)
- Dependencies since 2.5.0. New in the app: the npm resolver (Rust `deno_npm` 0.74.0 and its supporting crates, such
  as `deno_lockfile`, `deno_package_json` and `chrono`, plus `httpdate`), `path-browserify` 1.0.1 (for `node:path`) and
  Dart `diff_match_patch` 0.4.1 (changed-word highlighting). `ws` 8.23.4 in
  the lock file for a security advisory; its code is not in the app. (pid-u2z3, pid-kvss, #493, #496)

## 2.5.0

### For you

**Before you update**

- Extensions written for an older PiDroid are turned off, and you are told. Ask the assistant to update them; their
  files are kept. This affects extensions with their own commands, taps, always-shown status items, model providers or
  permissions. An extension that only adds tools usually keeps working. A script or extension that reads another tool's
  result as text may need updating too (see "For the agent"). (pid-w3eh, pid-50fs, pid-hep8, #330, #355, #357)
- Much of PiDroid's own code moved in this release. If you approved a change to it that added files or built on code
  that moved, the change may not carry over. PiDroid then starts without your code changes and the Inbox names the one
  that did not fit. Nothing is lost; ask the assistant to redo it. (pid-10x0, pid-s3qe, #332)

**New**

- The steps between two replies fold into one line, which opens to the calls and their details. Approvals, questions
  and failures stay in view. (pid-wqqs, #324)
- You can send messages while a reply runs. Each shows as Waiting, with Take back, and is delivered in order. Stop puts
  waiting messages back in the composer. (pid-97de, #328)
- Search in Chats also finds what was said in a conversation, and opens it at that message. (pid-xc34, pid-jly5, #326,
  #337)
- The git tool can clone repositories far larger than before, shows progress, and can commit and push a few changed
  files in them. With more than 10,000 files, or 3,000 in one folder, it cannot check what changed, switch branches,
  pull or merge. It also cannot check out or merge a file over 32 MB, or push more than 32 MB at once. A full phone or
  a server that stops sending ends with a plain message. (pid-5sk5, pid-tuoh, #366)
- A scheduled AI task that is due while the phone is offline waits up to 24 hours for a connection, instead of failing.
  It can start up to 30 minutes after the connection returns, or later if Android or PiDroid has paused background work.
  After 24 hours it is skipped, with a notification and Retry. (pid-i1eq, #371, #377)
- PiDroid starts without a model provider and offers to add one. Skills can be added from git without one.
  (pid-82bs, #321)
- Settings → PiDroid's own code can try a set-aside version again. (pid-prjd, #322)
- A message an extension sent is labelled with its name, and the cards for installing extensions, adding skills and
  changing PiDroid's code colour added and removed lines. (pid-h08p, pid-hhpk, #329)

**Permissions that changed**

- A card for reading past conversations or for a force push offers "Allow this one" or "Allow all …" for a lasting
  answer. "This conversation" reads "In this chat" on an extension's own cards. Your lasting choices carry over. A card
  still waiting at the update, or an Allow once not yet used, is asked again. (pid-50fs, #355, #370)
- Restoring only one of Conversations and Permissions from a backup removes some extension permissions, so you are
  asked again. (pid-50fs, #355, #370)
- Extensions can read your phone's time zone without asking. An installed extension can now work out at each call what
  to ask for on your calendar and other phone features; its install card says so. (pid-fics, #336, #373)
- A question's heading says who asks: the assistant, the assistant using a named extension, or the extension itself.
  It also names an installed extension that had the assistant's question tool run, or that changed the question before
  you saw it. One that only prompts the assistant to ask, or that changes the model's reply before PiDroid acts on it,
  is not named. (pid-oto7, pid-xa82, #353, #380)

**Fixed**

- Scheduled and resumed runs no longer fail saying the model is not available, and the model picker is no longer
  sometimes empty, when a provider's model list had not arrived yet. (pid-dkf3, #351)
- A scheduled run with no model provider set up now sends a notification and an Inbox card. (pid-5ehv, #337)
- The composer no longer keeps a sent message while its reply hangs, and an interrupted send no longer says the turn
  failed. (pid-jfkc, #328, #337)
- An answer given to an extension's question right after an update, before the extension had loaded, is no longer
  lost as a failed call. (pid-lnpt, #329)
- Anytype no longer stays disconnected after a reconnect that happened at the wrong moment. (pid-bj3d, #323)
- A long script that discards a lot of memory no longer ends with "out of memory". (pid-h213, #319)
- A crafted git download could restart PiDroid. It is now handled in pieces or refused; see the known limits for large
  repositories. (pid-6w2b, pid-5sk5, #319, #366)
- Script rows are easier to read, long scripts say how many calls are not listed, command labels stay current, and an
  opened tool call shows its result first. (pid-k9ex, pid-ymrd, pid-pw8o, pid-gmjl, #327, #337)

### For the agent

- Extensions are now objects: `definePiDroidExtension` from `pidroid:extension` holds commands, taps, slots, providers
  and permissions. `registerCommand`, `onAction`, a top-level `setSlot` and exporting a `Provider` or `permissions` by
  name are gone. The extension guide says how to update an old one, offline. (pid-w3eh, #330)
- An extension's own permissions are paths under `/ext/<extension>/`, asked with `extRequest`, which replaces
  `namedRequest`. `redactSecrets(text, { cut: true })` replaces `redactTitle`. (pid-50fs, #355, #370)
- New extension APIs: `pidroid:files`, `pidroid:bytes`, `pidroid:time`, `pidroid:images`; `toolResult`, `errorResult`
  and `DeviceError` in `pidroid:device`; `said` and `search` in `pidroid:conversations`. Installed extensions can
  declare `read /device/…` permissions, and a tool that marks its results as external content can now use a phone
  feature. (pid-fics, pid-xc34, pid-wqqs, pid-5sk5, #324, #326, #335, #336, #366, #373)
- `pidroid:time`, `resolvePath` in `pidroid:files` and the `DeviceError` export may be replaced or removed in a later
  release (test `e.name` and `e.code` instead of `DeviceError`), and `pidroid:bytes` will only gain additions.
  Extensions that use the first three may need updating then.
- Scripts get objects, not text, from `search_conversations`, `read_conversation`, `grep`, `find`, `ls`,
  `schedule_list`, `web_search`, `tinfoil_web_fetch`, `web_fetch`, `git`, `github`, `ticket_list` and `ticket_show`.
  Direct calls read text as before, apart from cut output. (pid-hep8, #357, #363, #367, #376)
- The git `log` command returns the newest 1,000 commits unless `depth` asks for more, up to 10,000. (pid-5sk5, #366)
- `CompressionStream` has no total output limit, and a write that finds storage full says so in its error.
  (pid-5sk5, #366)
- Past-conversation search and reading show a skill by its name and what was typed, and leave out messages extensions
  sent. (pid-xjep, #317)
- The agent is told to fetch the remote's head before a first push from PiDroid's source folder. (pid-koxy, #317)

### Internal

- Bundled versions changed since 2.4.0: isomorphic-git 1.46.0. (pid-7n1o, #354)
- Core modules moved to `runtime-js/src/core`; built-in extensions use only their own folder and public `pidroid:*`
  modules, except `tickets`' YAML package. (pid-10x0, pid-i732, pid-omnu, #332, #372, #374)
- Buffers cross into the core as bytes and event listeners take constant time. (pid-6o70, #354)
- The architecture commitments are on one page, CI runs on pushes to `main`, a release is published by a workflow, and
  flaky tests are fixed. (pid-tavn, pid-5omj, pid-hsia, #323, #340, #341, #343)

## 2.4.0

### For you

**New**

- The assistant can ask you a question and wait for your answer, with buttons to choose from or your own words. A
  question waits in the Inbox, survives a restart, and sends a notification when the app is in the background.
  (pid-qyw0, #285)
- The assistant can search and read your past conversations. It asks first, and the card says that what it reads is sent
  to the model the current conversation uses. Saved keys are blanked out; other secrets in a conversation are not.
  (pid-n7fh, #302)
- Settings → Skills can add a skill from a git URL, show where it came from, and check it for updates. Nothing is added
  or changed until you have reviewed it. Private repositories work on github.com with your saved token. It needs a model
  provider to be set up. (pid-vl6x, #284)
- Each new conversation works in its own folder under /workspace/conversations, so conversations no longer share one
  space. Earlier conversations stay in /workspace, and you can still choose another folder. The folders only keep things
  tidy: the assistant can still reach every conversation's files. (pid-xr3w, pid-9nrj, #299, #303)
- Tool calls made inside a script are slim lines like other tool calls, and a finished script folds to one line.
  (pid-dtdj, #307)

**Permissions that changed**

- PiDroid no longer checks every git push itself, which 2.3.0 added. The git tool still asks before it deletes or
  overwrites a branch or tag, as before. Other code that pushes, such as an extension making its own requests, needs
  only a permission to push. (pid-2qwm, #282)
- An extension can define its own permissions and say what it will ask for. The card shows the extension's words as its
  own, the install card lists what it may touch, and a request outside that is refused. Lasting choices you made in
  2.3.0 for force pushes and for Tinfoil reading and opening web pages still hold. A card for one of these still waiting
  at the update, or an Allow once not yet used, is asked again. (pid-jcr9, pid-nwc3, #288, #297)
- A lasting Deny on such a card now blocks only that permission, not every other request to the same site. A lasting
  Deny you gave in 2.3.0 keeps its wider reach until you remove it in Settings → Permissions. (pid-nwc3, #297)
- Notifications for these cards offer Deny only; open the card to allow. (pid-nwc3, #297)
- An extension can ask you for a secret of its own in Settings → Secrets. The card says where the secret is sent, and a
  saved value is never sent anywhere new until you enter it again. Your GitHub token is kept. (pid-ntoq, #283)
- An installed extension named `ask-user` or `past-conversations`, or with its own `ask_user`, `search_conversations` or
  `read_conversation` tool, is turned off after the update, and you are told; its files are kept. An installed extension
  that already exports something else called `permissions` is turned off too. (pid-0ax0, pid-n7fh, pid-jcr9, #285, #302,
  #288)

**Fixed**

- When a change to PiDroid's own code leaves out an earlier change, the assistant is now told as well as you, so it can
  rebuild on it. (pid-4dxw, #281)
- A command run that failed on its own now reads as Failed, and extension commands are listed in the / sheet right after
  a restart. (pid-liy3, pid-dzvp, #298)
- A script no longer says "Waiting for you" when it is only waiting on its own calls. (pid-c1uu, #307)
- Fixed a cause of out-of-memory errors: memory left over from heavy work, such as a large git clone, was not freed in
  time, so a later action, such as opening a conversation, could fail. A very large clone can still run out of memory by
  itself. (pid-jm8t, #309)
- Bug reports now record what was running when the assistant ran out of memory or time: counts and built-in tool names,
  never content. (pid-141c, #311)

### For the agent

- `ask_user` asks the user one question. `search_conversations` and `read_conversation` read past conversations.
  (pid-qyw0, pid-n7fh, #285, #302)
- Extension guide: `permissions` with `requests(args, ...)`, the `pidroid:permissions`, `pidroid:conversations` and
  `pidroid:secrets` modules, `ask` from `pidroid:ui`, and `pidroid.declares` and `pidroid.secrets` in `package.json`.
  (pid-jcr9, pid-nwc3, pid-ntoq, pid-n7fh, pid-qyw0, #288, #297, #283, #302, #285)
- `propose_source_change` reports a left-out change and how to rebuild on it. (pid-4dxw, #281)
- The working-folder line names the conversation's own folder and where to keep shared files. (pid-xr3w, #299)
- A tool can list its nested calls in `details.calls`. (pid-dtdj, #307)

### Internal

- Bundled versions changed since 2.3.0: @a2ui/web_core 0.19.1 and @a2ui/agent 0.4.1. (pid-4ny3, #286)
- A thread merges its own PR once local checks pass; a release draft can be rebuilt from a chosen commit while main
  moves on; two journey harness faults that forced reruns are fixed. (pid-napj, pid-e5z7, pid-j4o5, pid-er1p, #292,
  #300, #301)

## 2.3.0

### For you

**Permissions that changed**

- PiDroid now checks every git push itself. One that would delete or overwrite a branch or tag is sent only if you
  allowed that, whichever tool or extension makes it. The card names the branch or tag, and says what a lasting Deny
  blocks. (pid-tdtg, pid-mdii, #265)
- Reminders and scheduled AI runs, which can cost money, are now allowed separately. An Allow you gave in 2.2.0
  covers reminders only, so the next AI run asks; a lasting Deny from 2.2.0 still blocks both. (pid-b9p5, #255)
- Tinfoil's answer-mode web search can now open web pages when the assistant asks for that. The card says so, a
  permission for plain searches does not cover it, and the result lists the pages Tinfoil reports. This has not been
  tried against the real service. (pid-0pui, pid-7tsu, #265)
- An extension can again run its own code around another tool, for example to time or retry it. The tool still gets
  only what you approved, and anything else the extension does there needs a lasting permission you have already given.
  Settings → Extensions names the tools it wraps. (pid-mbyo, #228)
- Pull requests are now made by a separate GitHub tool. Your saved permissions still apply, and opening one asks with
  one card after the push. (pid-gbuu, pid-2jgo, #261)

**Chat**

- Tool calls and thinking are now one slim line each; tap one to see the details. (pid-7zpp, #246)
- Prompts and replies show when they were sent; tap for the exact time. (pid-0okq, #249)
- A new full-screen list shows all your conversations, with title search. (pid-0ec5, #251)
- A failed or stopped extension command now says so instead of "Done". (pid-j75v, #256)
- PiDroid tells you when you attach an image on a model that cannot see images. (pid-pu1y, #260)

**Other**

- A long conversation at high or max thinking could get stuck: summarizing older messages failed, and then every
  later message failed too. This is fixed. (pid-c65p, #266)
- Some models are gone from the provider lists (several free and small ones on Hugging Face, OpenRouter, OpenCode and
  Vercel AI Gateway); a conversation that used one asks you to pick another. (pid-c65p, #266)
- The `delete_file` and `move_file` tools are now `delete` and `move`. Extensions and scripts that use the old names
  need the new ones. An installed extension with its own `delete`, `move` or `github` tool is turned off, and you are
  told; its files are kept. (pid-8ljx, pid-adkm, #253, #261)
- The approval card warns you when a change to PiDroid's own code leaves out an earlier change of yours. The "source
  folder is behind" Inbox item now clears itself. (pid-xeuj, pid-d25a, pid-rbvd, #257)
- Long approval and install cards no longer repeat their summary next to the buttons. (pid-js91, #255)
- PiDroid can now finish a shallow clone of a larger repository, including its own. (pid-b99w, #252)
- PiDroid is now licensed under Apache-2.0, and the third-party notices in About are complete. (pid-lkix, pid-qd06,
  pid-khyn, #244, #247, #262)

### For the agent

- A `github` tool opens, updates and finds pull requests. The `git` tool no longer does. (pid-gbuu, #261)
- `delete_file` and `move_file` are renamed `delete` and `move`. (pid-8ljx, #253)
- `web_search` has an `open_pages` option (answer mode, off by default), and tool texts no longer say the user is
  always asked. (pid-0pui, pid-7tsu, #265)
- Extension guide: `wrapTool` can wrap `execute` on other tools again, within limits. A push that deletes or
  overwrites needs its own approval, and compressed or signed pushes are refused. (pid-mbyo, pid-tdtg, #228, #265)

### Internal

- Bundled versions changed since 2.2.0: chord, pi-ai, pi-codemode, Pi Durable, pi-mcp and pi-schema 1.12.0.
  (pid-c65p, #266)
- The PR checks run locally with `scripts/pr-checks.sh`, and the release build compiles its host tools faster. Only
  the owner publishes a release. (pid-iqld, pid-1z0z, pid-cgf3, #245, #250)
- Debug builds on an emulator can use a mock GitHub, with a journey that shares a change to PiDroid's own code.
  (pid-kvo8, pid-jbtb, #229, #264)

## 2.2.0

### For you

**Permissions that changed**

- PiDroid now asks before it reads web pages through Tinfoil's web search, and shows each address. A permission you
  gave for web search or for a whole site does not cover it. You can allow page fetches once, for a conversation,
  for an hour or always; the card says what a lasting choice covers, and you can remove it in Settings.
  (pid-0g0f, pid-ntj9, #207, #226)
- If you chose "Always" for a git repository's folder, that choice covered only the folder itself, not the files in
  it. PiDroid now asks once for the folder and everything in it the next time it uses git there. (pid-kdt0, #198)
- An installed extension can no longer take over how PiDroid's tools, or another extension's tools, work; you are
  told if one tries. It can still change what you are asked to approve before you see it. If that changes after you
  approve, PiDroid refuses it. (pid-tv97, #222)
- PiDroid now asks before a force push, or before deleting a branch or tag on a server. A permission to push or for
  a whole site does not cover it. You can allow these once, for a conversation, for an hour or always, and remove a
  lasting choice in Settings. A lasting choice covers any branch or tag in the repository, and these changes cannot
  be undone. (pid-yh90, pid-ntj9, #184, #226)
- PiDroid now has built-in tools `delete_file` and `move_file`, next to the ones that read and write files. They
  work on files and folders, and also rename them. There is no trash. If you already allowed the assistant to change
  a file, or the files in a folder, it can now delete and move them without asking again, and in its own workspace it
  never asks. If an extension you installed has a tool with one of those two names, PiDroid's tool takes the name:
  the whole extension is turned off at the next start. Its files are kept, and a notice tells you to have its tool
  renamed and install it again. (pid-fuhk, pid-omu6, #187)
- Cloning a git repository asks once for the folder instead of once for every file. (pid-kdt0, #198)

**Chat and Inbox**

- Send, Stop and your unsent message now belong to each conversation, so a busy conversation no longer blocks the
  others. Unsent messages are kept when the app closes, and a refused `/` command keeps what you typed. (pid-wweb,
  pid-pviu, pid-lk8i, pid-ogbf, #185, #197)
- Links in messages now open when you tap them. PiDroid asks first unless you have already allowed that link or
  site. (pid-tshl, #186)
- Tap the chat's title to rename the conversation. (pid-mx7t, #194)
- The chat's status line is now one compact line, and no longer flashes "Choose model" when you return to a
  conversation. (pid-lxgo, pid-bdd1, #210)
- The Inbox shows when each entry arrived (tap it for the exact date), and its badge counts proposals as well as
  approvals. (pid-w41x, pid-78vj, #194, #208)
- Waiting proposals are no longer lost when PiDroid restarts, and a proposed code change now reliably shows up.
  (pid-prqv, pid-m6u3, #188)
- A proposed extension also shows in the conversation that asked for it, and very tall cards no longer keep their
  buttons greyed out once you reach the end. (pid-cq8t, pid-bip3, pid-sg92, #190, #191)
- PiDroid tells you when an extension's command or button did not run. (pid-hmlh, #195)
- Extensions that only wrap tools or only add background tasks now load. (pid-tv97, #222)

**Updates, storage and reliability**

- Your changes to PiDroid's own code are now carried over by updates that used to set them aside, as long as they
  still work. Changes an earlier update set aside stay off; ask the assistant to propose them again. (pid-88od, #202)
- After an app update, an untouched copy of PiDroid's source on your phone moves to the new version. If it holds
  work of your own, it is left alone and PiDroid tells you. (pid-rl03, #214)
- If a check of your code changes cannot run after an update, PiDroid shows it is waiting and gives up after three
  tries with a notice. (pid-gykd, #189)
- PiDroid still starts when your phone's storage is full, or tells you it is full and lets you retry. A full disk no
  longer sets your code changes aside. (pid-prs1, pid-wsio, #199, #205)
- Screens pinned to Home update again when a schedule or script changes them. (pid-8wnd, #206)
- Exported bug reports now catch more copies of your saved keys. (pid-cogk, #196)

### For the agent

- New tools `delete_file` and `move_file`, also usable from scripts. A folder needs `recursive: true` to be deleted,
  including an empty shared one. Moves never overwrite and do not work in shared folders. (pid-fuhk, pid-omu6, #187)
- The git tool can update an existing pull request (`updatePullRequest`). A force push or remote delete needs
  `args.url` and the full `args.remoteRef`. (pid-qwqr, pid-yh90, #184)
- Extension guide: `beforeTool` runs before the user is asked, so its rewrites show on the card and must be the same
  on every run. `wrapTool` on another extension's or a built-in tool can change only its description, parameters,
  `prepareArguments` and `subject`. (pid-tv97, #222)
- A prompt note says when the on-device source folder is older than the app. (pid-rl03, #214)
- `tinfoil_web_fetch` is not run again after a restart. `web_search` answer mode answers from search results and
  asks Tinfoil's server not to load web pages itself; reading a page is `tinfoil_web_fetch`, which asks first.
  (pid-0g0f, #207)

### Internal

- Bundled versions changed since 2.1.0: the Dart `markdown` package is now 7.4.0. (#186)
- The JS interface is version 8 (`vfs_move`, `ui_run_refused`). Data written by 2.1.0 is migrated on update.
  (pid-fuhk, pid-hmlh, pid-m6u3, pid-lk8i, #187, #188, #195, #197)
- A shorter release process, with a fixed update rehearsal script and steadier device journeys. (pid-puys, #192,
  #200, #215)
- Research and plans for running models on the phone. (pid-8w56, #211, #212, #213, #216)

## 2.1.0

### For you

- Extensions can now put things in the chat screen: commands in the `/` menu, status items and widgets around the
  message box, and questions of their own. (pid-3q46, #148)
- A new "What's new" page (Settings → About) opens after each update. (pid-nrz8, #178)
- Delete extensions, or old versions of them, in Settings → Extensions. (pid-uwg2, #173)
- Backups can include your API keys and sign-ins (off by default), and a restore lets you pick which parts to bring
  back. Backups made with 2.0.0 still restore. (pid-f44e, pid-zjx0, #175, #176)
- The restore screen matches the rest of the app, and the keyboard no longer covers the passphrase field.
  (pid-q3tw, #158, #165)
- Approving for "1 hour" now covers only that conversation, and scheduling can be allowed for one conversation.
  (pid-pgh1, pid-c49k, #163)
- Approval cards in the Inbox name their conversation and open it. (pid-j5rv, #170)
- A script's result shows what each of its calls acted on. (pid-dnd6, #172)
- Tinfoil: web answers cite their sources, and the status check verifies the web search enclave. (pid-tfxo, #159)
- Settings → Budgets lists spend by tool as well as by model, and counts what a Tinfoil web answer costs.
  (pid-mnef, #181)
- Security: an updated JavaScript engine fixes a memory safety flaw in 2.0.0, and network connections now offer
  post-quantum key exchange. (pid-4ekq, #164, #180)
- Some older models are gone from the list (including OpenAI's gpt-5 and o3); a conversation that used one asks you
  to pick another. (pid-bafg, #164)

### For the agent

- A new `pidroid:ui` module for extensions, with its own guide and a plan-notes example. (pid-3q46, #148)
- Extension tools can say what a call acts on (`subject`). (pid-dnd6, #172)
- In scripts, `api()` shows tools and their signatures, replacing `searchTools` and `describeTool`. (pid-bafg, #164)
- A script that is only waiting for approvals frees its slot and resumes later. (pid-bafg, #164)
- Running out of memory usually ends a script, even inside `try`/`catch`. (pid-bafg, #164)
- File, git and ticket tools take paths exactly as written, including a leading `@`. (pid-bafg, #164)
- MCP tools whose input schemas model providers reject are left out. (pid-bafg, #164)

### Internal

- pi-ai, Pi Durable, pi-mcp and pi-codemode 1.11.0; A2UI agent 0.4.0, web core 0.18.0 and Flutter renderer 0.8.0;
  webpki-roots 1.0.12; Flutter 3.50.4; rquickjs 0.15. (pid-bafg, pid-nopw, #164)
- TLS and WebCrypto moved from ring to aws-lc-rs. (pid-4ekq, #180)
- Data from 2.0.0 is migrated on update. (pid-t28a, #155) A script still running during the update cannot resume.
  (pid-bafg, #164)
- Third-party notices and known limits are generated by the build. (pid-xnk9, #179)
- Faster, split test runs in CI. (pid-y6nd, pid-voph, #155, #168)

## 2.0.0

### For you

- The first release of PiDroid.
