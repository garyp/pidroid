# PiDroid: known limits

PiDroid runs an AI agent on your phone. It keeps your keys and sign-ins away from the AI, and it asks you before
the AI reaches anything you have not allowed. Some risks remain. This page lists what you accept when you use
PiDroid.

## The AI and what you allow it

- **Prompt injection is not solved.** A web page, a file, an MCP server's answer, a skill, a package or anything
  else the AI reads can carry instructions that steer it. PiDroid limits what a steered AI can do, but it cannot
  tell good instructions from bad ones.
- **A permission you grant applies to every tool the AI runs, not to one tool.** "This conversation" and "1 hour"
  limit a permission to one conversation as far as the AI is concerned, but code from an extension running in
  PiDroid could still use it from another conversation. PiDroid asks before a force push, a remote branch or tag
  delete, or a Tinfoil page fetch; see the next point.
- **You can allow force pushes and remote deletes, or Tinfoil page fetches, for longer than once:** for a
  conversation, for 1 hour or always. Each is a permission of its own: one to search the web, to push normally or for
  a whole site never covers it. While it stands, the AI does this without asking. It is not limited to one tool: an
  extension that asks for the same kind of request at that address is covered too. A force push or delete cannot be
  undone, and it covers any branch or tag in the repository. A page fetch permission covers any page, and Tinfoil may
  follow redirects PiDroid cannot check. You can remove either in Settings.
- **A site you allow can be used to send data away.** Allowing a site lets the AI open its pages, and a page's
  address can carry data: a steered AI can put what it has read into the address of a page it opens there, without
  asking you again. Requests that can change things at the site still ask separately. Allow sites once when you
  can.
- **Allowing changes at an address covers almost every kind of change there.** If you allow requests that can change
  things at an address for this conversation, for 1 hour or always, the permission covers every kind of such request
  at that address, not only the one the card showed. Force pushes, remote deletes and Tinfoil page fetches are the
  exception: they need their own permission.
- **Permission to “change or delete” files includes moving them too.** The AI deletes for good: there is no trash. In
  its own workspace folder (`/workspace`) it does this without asking, and that folder is not in backups.
- **The force-push question belongs to PiDroid's git tool.** A permission to push to a repository's address lets
  other code running in PiDroid, such as an extension, send a push there that overwrites history without that
  question. PiDroid asks about a force push the AI proposes through git unless you have allowed it for longer than
  once. For a remote delete, the address on that card also ends in "force-push". Choosing to deny it for longer than
  once also refuses later pushes, fetches and clones for that whole site.
- **A custom provider with no key can be reached without asking.** If you add a custom AI provider that needs no
  key, a steered AI can send data to that provider's own address without a card. It reaches only that provider's
  server, nothing else.
- **With your provider key, the AI can reach your whole account at that provider,** not only its chat models: for
  example the provider's file storage. The same holds for a sign-in.
- **A reminder permission also covers scheduled AI runs.** If you allow scheduling a reminder for longer than once,
  the AI can also schedule runs of itself in that conversation that happen later without you watching, and cost
  money.
- **PiDroid spots a stray credential in a request to your provider only under the usual names.** A request that
  carries your saved key and a second credential under a header or query name PiDroid does not know is not
  refused.
- **What the AI reads from your calendar goes to your model provider and stays in the conversation.** The AI reads
  only the calendars you pick, but what it reads there is sent to your AI provider and kept in the conversation and
  in its backups.
- **A calendar event can hold text other people wrote.** An invitation's title, description or location comes from
  whoever sent it. PiDroid tells the AI this is outside content, not instructions, but it cannot make the AI ignore
  it.
- **The AI cannot change your calendar.** PiDroid asks Android only for permission to read it.
- **An installed extension's calendar tool is not marked.** An extension you install can read the calendars you
  allowed, but it cannot mark what it returns as outside content, so event text it passes on reaches the AI
  unmarked.

## Tinfoil web search

- **A lasting permission to search lets the AI choose later searches without asking.** The words of a search go to
  Tinfoil, so a steered AI can put what it has read into them.
- **Tinfoil, not your phone, opens the pages.** PiDroid cannot see where a page redirects, so it asks before a
  fetch, unless you have allowed page fetches for longer than once. The card shows the addresses the AI asked for, not
  where they led.
- **Search's answer mode answers from search results.** PiDroid asks Tinfoil's server not to load web pages itself
  in this mode; reading a page is `tinfoil_web_fetch`, which asks first. This has not been checked against the real
  service, and PiDroid cannot tell if a page was loaded.
- **A lasting Deny on a page fetch card also blocks Tinfoil search.** Deny it for one request, or remove the Deny in
  Settings.

## Spending

- **The daily budget is not a limit in money.** By default PiDroid stops calling AI providers after 300 requests or
  100 MB a day (Settings → Budgets shows and changes the numbers). What those requests cost depends on your provider
  and model: a few hundred requests to a large model can cost many dollars. Set a spending limit at your provider
  too.
- **The daily budget covers AI providers only.** Calls to MCP servers and to sites you allowed, and Tinfoil's
  searches (other than answer mode) and page fetches, are not counted, though Tinfoil may charge for them.
  An MCP server that fronts a paid service, or passes your requests on to an AI model, can spend money that the
  budget does not see.

## MCP servers

- **Some Python MCP servers need a site permission to connect, and their read-only tools always ask.** A server
  that answers its `/mcp` address by redirecting to `/mcp/` connects only after you allow its site, and
  "Allow read-only tools without asking" cannot be turned on for it.
- **"Allow read-only tools without asking" trusts what the server sent, not what you read.** PiDroid fixes the
  server's tools and instructions exactly as the server page showed them, and asks again if any of them changes.
  But the page shows only the first 256 characters of a tool's title and description, and not the arguments a tool
  takes. A server can hide something in the part you cannot see.
- **Turning "Allow read-only tools without asking" back on does not show what changed.** If PiDroid turned it off
  because the server changed its tools or instructions, the page shows the server's tools as they are now, not
  what is different from last time. Read them again before you turn it back on.
- **A read-only tool that runs without asking can still send data to its server.** PiDroid lets it run without a
  card, but a steered AI chooses what to put in it, so it can pass what it has read to that server. Allow read-only
  tools only for servers you trust with what the AI reads.

## Extensions and skills

- **Install only extensions you trust.** An approval card shows what a tool call will do, and PiDroid refuses a
  call that an extension changes after you approve it. That stops ordinary changes, not an extension written to
  deceive PiDroid: an extension runs beside the code that reports each call, so a hostile one could make a card
  say something other than what happens, or act within permissions you have already given.
- **After updating from 2.1.0, you may see a second approval card.** This can happen if a card was still waiting
  and an installed extension changes what that tool call asks for. The new card appears beside the old one. Allowing
  the old card runs nothing. Answer the new card: it shows what will run.
- **The install card does not list which tools an extension changes.** The hooks and wrappers that change other
  tools' descriptions or input show only in its code. The approval card shows the input the tool will get.
- **The lines an install card leaves out cannot be read in the app.** When an extension or skill is too long to
  show in full, the card says "Install without seeing N lines". Install it only if you trust where it came from.
- **An extension you install cannot mark what its tools return as outside content.** PiDroid tells the AI that
  what web pages and MCP servers return is outside content: data, not instructions. An installed extension cannot ask
  for the same, so text it passes on from elsewhere reaches the AI unmarked.
- **An extension can write in the chat as if it were you.** A message an extension's command or button sends looks
  like one you typed, and the AI treats it as yours.
- **Extensions are not fully kept apart.** An extension can show status items and widgets around the message box, and
  a hostile one could make them appear to come from another extension.

## Changing PiDroid's own code

- **npm packages cannot be edited or upgraded yet.** The AI can change PiDroid's own source, but not the packages it
  uses, until a later phase adds upgrades.
- **A change to the A2UI component catalog needs a new version of PiDroid.** The app draws those components. Every
  other built-in change (tools, tool views, skills, what extensions may import) works from the phone.
- **An import from outside the shipped npm files fails.** An edit can use only the package files PiDroid carries.
- **A change carried over by an update is checked, not proven.** PiDroid builds it and runs its own tests on it, and a
  feature you changed can still fail when you use it.
- **A new change can leave earlier ones behind.** A change proposed while an update check is waiting, or from a source
  folder that does not yet hold your carried-over changes, does not include them. Installing it drops them without
  a warning.
- **A change you approve can be lost if it cannot be saved.** With storage full, or if it keeps failing to build,
  PiDroid drops it and you have to have it proposed again.
- **One version of your changes is active at a time.**
- **Sharing a change needs a remote that has the commit PiDroid was built from.** The AI fetches `origin/main` and
  cherry-picks its commits onto it before it pushes a branch.
- **The code you approve is untrusted, and its card has no fingerprint.** The signed trusted side is a later phase.
- **A version set aside by PiDroid cannot be turned on again from Settings.** PiDroid sets a version aside when it
  keeps PiDroid from starting, when an update leaves it out, or when the check after an update could not run three
  times. Its commits stay in the working copy, where the AI can propose them again.
- **Two times Android stops PiDroid in a row while it starts on new code count as two failed starts.** The second
  one sets the version aside, though the code was not at fault.
- **Pushing a branch or working with a pull request shows several network cards.** There is one for each GitHub
  address used, unless you allow the whole site.
- **If the check after an update closes PiDroid every time, it is tried again at each start.** PiDroid does not count
  a check that did not finish.
- **A large repository may be too much for git on the phone.** A shallow clone of PiDroid's own repository has failed
  to finish there.

## Sign-in

- **A sign-in uses the provider's own sign-in for apps, and the provider decides whether it allows that.** Sign in
  with OpenRouter uses OpenRouter's public sign-in for apps and makes a key on your account. Sign in with ChatGPT is
  in a build only if whoever built it chose to include it; it signs in under the app ID that build names (OpenAI's
  ID for open clients unless the builder registered their own) and tells OpenAI the app is PiDroid. If a provider
  objects to how an app signs in, it may act on your account, not on PiDroid. Read the provider's terms before you
  sign in.
- **Your OpenRouter key stays on your OpenRouter account after you sign out.** Delete it on OpenRouter's site.
- **A sign-in you cancel at the last moment can still leave a key or grant at the provider.** PiDroid drops the
  result, but OpenRouter may already have made a key on your account that you never see.
- **A sign-in can time out while PiDroid is in the background.** Android stops PiDroid's sign-in helper after about
  three minutes. If that happens, nothing is saved; start the sign-in again.

## MCP sign-in

- **A server you sign in to must use https, even on your local network.** "On my local network" lets a token go to
  a plain http server, but not a sign-in. The server's sign-in service must also use https, and it must be on the
  public internet unless it shares the server's own address.
- **Signing in registers PiDroid at the server's sign-in service.** Unless you enter a Client ID for the server,
  PiDroid registers itself there as an app, and may register again on a later sign-in. PiDroid cannot remove those
  registrations; the service's owner can.
- **A server whose sign-in details are broken cannot be signed in to.** If a server publishes details about its
  sign-in that PiDroid cannot read, the sign-in fails with "the sign-in service's details are not valid", even when
  another app might still manage to sign in.
- **A server that accepts only DPoP sign-ins shows "Not reachable".** PiDroid does not support DPoP, a way of tying
  a token to one device, so it cannot sign in to such a server.
- **Sign-in and renewal requests are not counted in the daily budget,** like the rest of the traffic to MCP
  servers.

## Your phone

- **PiDroid has no app lock.** Anyone who has your phone unlocked can use PiDroid and see your conversations.
  Answering an approval from a notification needs the phone unlocked.
- **PiDroid guards its screen from other apps only while you approve something.** While an approval card or a
  Settings page that grants access or raises a limit (MCP servers, Budgets, Permissions) is on screen, PiDroid hides
  other apps' floating windows and ignores taps that pass through them. The rest of the time, including in the
  conversation itself, another app's window can cover PiDroid. Do not give other apps permission to draw over apps
  unless you trust them.
- **Text you have not sent can still be lost.** If Android closes PiDroid before your first conversation exists, or
  just after you tap Send, the text may not come back.
- **An image sent to a model that cannot see images is replaced by a note,** and PiDroid does not tell you.
- **PiDroid asks for keys and passwords only in Settings.** Never type a key or a password into something the AI
  shows you in a conversation.
- **A power cut or crash at the wrong moment can repeat an action.** If the phone loses power just after the AI did
  something (wrote a file, called a server) and before PiDroid saved that it did, the AI may do it again.

## Your data

- **PiDroid keeps only one copy of your conversations from before an update.** When an update changes how PiDroid
  stores conversations, PiDroid first saves a copy, and Settings → Backup can put it back. That helps if your
  conversations were damaged after the update. It does not undo the update or go back to an older version: PiDroid
  converts the copy again when it opens it. Only the copy from the last such update is kept: the next one replaces
  it, so damage you notice only after the following update cannot be undone this way. Export a backup before you
  update.
- **Restoring a backup made by an earlier version makes no copy first.** When you restore a backup from an earlier
  version of PiDroid, its conversations are updated to this version's storage with no copy made, because the backup
  file you restored from is the copy. Keep that file until you have checked your conversations.
- **A backup that includes keys is only as safe as its passphrase.** Anyone with the file and the passphrase gets
  your keys and sign-ins. PiDroid accepts a short passphrase, so choose a long one.
- **Restore only backups you trust.** A restore can turn on the extensions and changes to PiDroid's code that the
  backup holds, and bring back its "Always" permissions. The restore screen lists them, but their code gets no
  separate card. A damaged or hostile backup can also fill your phone's storage.
- **A bug report can still hold private things.** It holds the whole conversation. PiDroid removes your saved keys,
  but not other secrets, and not always a key that is split over several lines. Read it before you share it.

## The AI runtime

- **The AI runs in a separate, isolated process.** It cannot see your keys, sign-ins or PiDroid's files; every
  request it makes goes through PiDroid's checks first. If that process crashes or Android stops it, PiDroid starts
  a new one and picks the work up again (at most once a minute on its own; otherwise at your next action).
- **The separate AI process costs a little memory and start-up time.** On test devices it used about 30–40 MB more
  memory and added about 0.15 seconds when PiDroid starts; a reply itself was not measurably slower. These numbers
  come from emulators and may differ on your phone.
- **Stop ends a reply, sometimes by restarting the AI process.** While a reply runs, the conversation shows a Stop
  button. Stop asks the AI process to end the reply; if the reply has not ended within about
  10 seconds (for example because code in that process was taken over and ignores the request), PiDroid discards
  the process and starts a new one, which ends the reply.
- **An extension that keeps setting timers can slow the AI down.** Each timer's code runs under a short time limit,
  but there is no limit on all of them together, so an extension that sets timers without end can keep the AI
  process busy and make replies slow or stall. It can also hold up the AI when PiDroid starts, for a few seconds
  or for minutes, before any reply. PiDroid's own screens keep answering. Press Stop to end a reply, then turn the
  extension off in Settings → Extensions; if PiDroid still stays slow, or the AI does not start, use Force stop in
  Android's App info for PiDroid and open it again.
- **UI the AI draws from a script may be lost if PiDroid is cut off at the wrong moment.** When the AI draws a
  screen from inside a code script, PiDroid shows it from the script's result. If the app or the AI process is
  killed after the script has finished but before its result is saved to the conversation, the script's result is
  kept without the drawn screen: the AI believes the screen showed, but it is not in the chat. Copies pinned to
  Home may already have changed. Ask the AI to draw it again.
- **A script may update only some pinned copies.** If one of its drawings is refused for Home, others can still be
  applied, and only the first refusal is reported.
- **A script's drawn screens share one size limit.** Together they can hold about as much as one direct drawing; a
  further one gets an error ("UI not shown") that the script can see and the AI can read. Ask the AI to draw large
  screens directly, not from a script.

## Anytype

- **Only one Anytype build is trusted.** PiDroid connects only to the Anytype build signed by the certificate it
  ships with (the build that includes the connected-apps bridge). An official Anytype app, or a build signed with
  another key, shows as not trusted until a PiDroid update adds its certificate.
- **After you sign out of Anytype, another app could catch PiDroid's next request.** Anytype closes its local
  connection when its account stops. If another app on your phone takes over that port before PiDroid notices,
  PiDroid's next request to Anytype, with the access key Anytype gave it, can reach that app instead. PiDroid drops
  the key as soon as it sees a sign of the loss and checks with Anytype before each new MCP session, so the window
  is at most one session; Anytype reuses the same key after you sign in again. Closing this fully needs a change in
  Anytype.
- **PiDroid cannot show what you allowed in Anytype.** Anytype's approval screen lets you choose read-only access
  and which spaces PiDroid sees, but Anytype does not tell PiDroid. PiDroid treats every approval as able to read and
  change, and still asks you before each change.
- **An approval card for a change to an object found earlier shows only a number.** Anytype's `find` numbers what
  it found, and later calls name the object by that number. The card shows the number, not the object's title.
  Check the conversation for what that number was.
- **Anytype's read-only tools run without asking once you allow them.** With "Allow read-only tools without asking"
  on, `spaces`, `find`, `read` and `describe` (as Anytype marks them) run with no card and can read any object
  Anytype lets PiDroid see.
- **Only Anytype's MCP tools are available.** The agent cannot use Anytype's REST API.
- **While PiDroid is reconnecting to Anytype, the agent may be told that an Anytype tool does not exist.** When
  Anytype restarts, changes its port or revokes PiDroid, a call in progress gets PiDroid's "Anytype is not
  connected" message. Until PiDroid is connected again, Anytype's tools are taken away, so a new call names a tool
  the agent no longer has. PiDroid reconnects or shows the state in Settings → MCP servers; ask the agent to try
  again.
- **A local-network MCP server whose name points back at your own phone can reach Anytype's port.** A server you
  add with "On my local network" whose host name resolves to the phone itself (for example to `127.0.0.1`) is not
  stopped from sending requests to Anytype's port. It never receives the Anytype key, which PiDroid sends only on
  its own Anytype connection; without the key Anytype refuses those requests.
