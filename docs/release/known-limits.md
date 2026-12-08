# PiDroid: known limits

PiDroid runs an AI agent on your phone. It keeps your keys and sign-ins away from the AI, and it asks you before
the AI reaches anything you have not allowed. Some risks remain. This page lists what you accept when you use
PiDroid 2.0.

## The AI and what you allow it

- **Prompt injection is not solved.** A web page, a file, an MCP server's answer, a skill, a package or anything
  else the AI reads can carry instructions that steer it. PiDroid limits what a steered AI can do, but it cannot
  tell good instructions from bad ones.
- **A permission you grant applies to the whole AI, not to one conversation or one tool.** Anything the AI runs
  can use it.
- **A site you allow "always" can be used to send data away.** If you always allow a site, a steered AI can send
  what it has read there without asking you again. Allow sites once when you can.
- **A custom provider with no key can be reached without asking.** If you add a custom AI provider that needs no
  key, a steered AI can send data to that provider's own address without a card. It reaches only that provider's
  server, nothing else.
- **With your provider key, the AI can reach your whole account at that provider,** not only its chat models: for
  example the provider's file storage. The same holds for a sign-in.
- **PiDroid spots a stray credential in a request to your provider only under the usual names.** A request that
  carries your saved key and a second credential under a header or query name PiDroid does not know is not
  refused.

## Spending

- **The daily budget covers AI providers only.** Calls to MCP servers and to sites you allowed are not counted.
  An MCP server that fronts a paid service, or passes your requests on to an AI model, can spend money that the
  budget does not see.

## MCP servers

- **Some Python MCP servers need a site permission to connect, and their read-only tools always ask.** A server
  that answers its `/mcp` address by redirecting to `/mcp/` connects only after you allow its site, and
  "Allow read-only tools without asking" cannot be turned on for it.

## Extensions and skills

- **The lines an install card leaves out cannot be read in the app.** When an extension or skill is too long to
  show in full, the card says "Install without seeing N lines". Install it only if you trust where it came from.

## Sign-in

- **Your OpenRouter key stays on your OpenRouter account after you sign out.** Delete it on OpenRouter's site.
- **A sign-in you cancel at the last moment can still leave a key or grant at the provider.** PiDroid drops the
  result, but OpenRouter may already have made a key on your account that you never see.
- **A sign-in can time out while PiDroid is in the background.** Android stops PiDroid's sign-in helper after about
  three minutes. If that happens, nothing is saved; start the sign-in again.

## Your phone

- **PiDroid has no app lock.** Anyone who has your phone unlocked can use PiDroid and see your conversations.
  Answering an approval from a notification needs the phone unlocked.
- **PiDroid asks for keys and passwords only in Settings.** Never type a key or a password into something the AI
  shows you in a conversation.
- **A power cut or crash at the wrong moment can repeat an action.** If the phone loses power just after the AI did
  something (wrote a file, called a server) and before PiDroid saved that it did, the AI may do it again.

## The AI runtime

- **The AI runs in a separate, isolated process.** It cannot see your keys, sign-ins or PiDroid's files; every
  request it makes goes through PiDroid's checks first. If that process crashes or Android stops it, PiDroid starts
  a new one and picks the work up again (at most once a minute on its own; otherwise at your next action).
- **A taken-over AI process can keep a reply running.** If code in the AI process were taken over, the stop button
  in a conversation would not end the reply it is working on. Stopping PiDroid from Android (Force stop in its app
  info, or Stop in the list of running apps) ends it.
