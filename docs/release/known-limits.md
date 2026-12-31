# PiDroid: known limits

PiDroid runs an AI agent on your phone. It keeps your keys and sign-ins away from the AI, and it asks you before
the AI reaches anything you have not allowed. Some risks remain. These are the main ones, and the things that might
surprise you.

## The AI and what you allow it

- **Prompt injection is not solved.** A web page, a file, a calendar invitation or anything else the AI reads can
  carry instructions that steer it. PiDroid limits what a steered AI can do, but it cannot tell good instructions
  from bad ones. PiDroid asks for keys and passwords only in Settings, so never type one into something the AI shows
  you in a conversation.
- **Anything you let the AI reach can be used to send data away.** A steered AI can put what it has read into a page
  address at a site you allowed, a search you allowed for longer than once, a read-only MCP tool that runs without
  asking, or a request to a custom provider that needs no key. Allow things once when you can.
- **Permissions are broad.** A permission covers every tool the AI runs, including extensions, and one to change
  things at an address covers almost every kind of change there.
- **Force pushes and remote deletes cannot be undone.** If you allow them for longer than once, the AI can overwrite
  or delete any branch or tag in that repository without asking. PiDroid asks about this only for its own git tool:
  other code, such as an extension or a script making its own requests, can do it with only a permission to push, or
  to change things at `api.github.com`.
- **The AI deletes files for good.** There is no trash, and a permission to "change or delete" files covers moving
  them too. In its own `/workspace` folder, which is not backed up, the AI deletes without asking.
- **Tinfoil can send data to any site.** Tinfoil, not your phone, opens pages for the AI, and PiDroid cannot see
  where they redirect. For a search that may open pages, you see no address first. A steered AI or a harmful page can
  put what it read, or what you searched for, into an address. If you allow page fetches or these searches for longer
  than once, this happens without asking.
- **PiDroid cannot check what is inside a Tinfoil request,** because it is encrypted before the check. That a search
  opens no pages unless its card said so rests on PiDroid's own code and has not been tried against the real service.
- **Your provider key or sign-in opens your whole account there to the AI,** for example the provider's file
  storage, not only its chat models.
- **"Allow read-only tools without asking" trusts the MCP server.** The server says which tools are read-only, and
  you see only the start of each tool's description. Turn it on only for servers you trust.

## Spending

- **The daily budget is not a limit in money.** By default it stops AI provider calls after 300 requests or 100 MB a
  day, which can still cost many dollars, and it does not count MCP servers, sites, or Tinfoil's page fetches and
  searches (except answer mode). Set a spending limit at your provider too.

## Extensions, your phone and other apps

- **Install only extensions you trust.** A hostile extension could make an approval card say something other than
  what happens, write in the chat as if it were you, or act within permissions you have already given. An install
  card shows only the start of the code until you tap Show all.
- **An extension can change what another tool returns.** It can run its own code around a tool, and report
  something other than what the tool did. Settings → Extensions names the tools each extension wraps.
- **You don't see the code of an extension's npm packages.** The install card lists their names and versions. A
  package runs as part of the extension, with its permissions.
- **Looking up packages tells npm their names.** PiDroid asks first; if you allow it for longer than once, it does
  not ask again.
- **PiDroid has no app lock.** Anyone with your unlocked phone can read your conversations and use PiDroid. Another
  app with permission to draw over apps can cover PiDroid, except while you approve something or grant access.
- **A provider sign-in is subject to that provider's terms.** A provider that objects to how an app signs in may act
  on your account. An OpenRouter key stays on your OpenRouter account after you sign out, so delete it there.
- **Only one Anytype build works, and PiDroid cannot see what you allowed in it.** An official Anytype app shows as
  not trusted. PiDroid treats every approval as able to read and change.

## Your data

- **Export a backup before you update.** PiDroid keeps only one copy of your conversations, from the last update
  that changed how they are stored, and it cannot take you back to an older version. Restoring a backup made by an
  earlier version makes no copy, so keep that file.
- **Files in `/workspace` are not in a backup.** Each new conversation works in its own folder there, so after a
  restore that folder is empty. Have the AI save what you want to keep in `/files`. The folders only keep things
  tidy: the AI can read and change the files of every conversation.
- **Restore only backups you trust.** A restore can turn on the extensions, code changes and "Always" permissions
  the backup holds, without a separate card for their code.
- **Backups and bug reports can expose secrets.** A backup with keys is only as safe as its passphrase, so choose a
  long one. A bug report holds the whole conversation and PiDroid may miss secrets in it, so read it before you
  share it.
- **Changes to PiDroid's own code can be lost.** A new change can drop earlier ones that it was not built on (the
  approval card warns you), and an approved change is dropped if it cannot be saved.
- **Cloning the whole history of a very large git repository takes long.** Linux's took an hour and 8 GB on a computer,
  and a phone takes longer. If Android closes PiDroid meanwhile, the clone starts again from nothing. The newest
  part alone, which the AI clones unless you ask for more, takes minutes. Other
  clones, fetches and large checkouts wait until it ends.
- **A few things do not work on very large git repositories.** A folder with more than 200,000 files directly in it
  cannot be listed, or its repository checked. With more than 10,000 files, or more than 3,000 in one folder, the AI
  cannot stash changes, and in a repository set to rewrite line endings (`core.autocrlf`) it also cannot check what
  changed, switch branches, pull or merge. When both sides changed a text and many of its lines differ (some
  hundreds), or it is very large, a merge does not combine it. It names the file. If it then writes the conflicts out, that
  file holds only your branch's version, without conflict markers.
- **The AI's git steps can lose work that is not committed.** Stashing can lose changes to ignored files that git
  tracks, and a file's executable setting. In a repository set to rewrite line endings, switching
  branches can also replace a staged change.
- **Deleting an extension keeps its downloaded packages.** They stay on the phone until a later release.
- **A crash or power cut can cut off a file being saved in a shared folder.** PiDroid then keeps the whole new content in
  `/workspace/recovered`, where the AI can read it without asking, until you or the AI delete it. Ask the AI to copy it
  back.
- **A crash or power cut can repeat an action.** If it comes just after the AI did something, such as calling a
  server, the AI may do it again.
