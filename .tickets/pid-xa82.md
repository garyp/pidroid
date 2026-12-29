---
id: pid-xa82
status: closed
deps: []
links: [pid-oto7, pid-tv97, pid-8ln2]
created: 2026-12-28T12:57:06Z
type: bug
priority: 2
parent: pid-brni
tags: [core, security, release-2-5]
---
# Name the installed extension behind an ask_user question asked through executeTool or a rewritten call

A question's header names the extension that owns the tool call (header_asker, core/pidroid-core/src/ui_runs.rs). That misses an installed extension acting through the built-in's tool: (1) its tool can call ask_user through executeTool, and the question reads 'Assistant asks' without naming the extension (confirmed by a probe run); (2) its beforeTool hook or prepareArguments can rewrite the question the model asked with ask_user (see pid-tv97 for the same rewrite against approval cards). The gap predates pid-oto7. Suggested fix: pass the parent task id through broker_check, keep it on LiveCall (core/pidroid-core/src/broker/mod.rs), and have header_asker name the nearest installed extension up the chain. That fix covers (1); (2) needs the rewriting extension to be attributed or the rewrite refused. Source: review of pid-oto7 (2026-12-28).

## Acceptance Criteria

A question an installed extension caused or rewrote names that extension in its header and notification.


## Notes

**2026-12-29T03:31:01Z**

Fixed both routes. The runtime tracks the installed extensions behind each tool call (runtime-js/src/asked-by.ts): the caller chain of executeTool, a wrapper's own executeTool, beforeTool rewrites (returned or in place) and a wrap's prepareArguments; ask() reports them to ui_custom_show (new optional argument 'by') and the header names each. An extension that only gets the model to ask (prompt section, tool description) is not named. A nested call gated after a restart before its caller has run again would miss the caller's names.

Known gaps: (1) an extension that only gets the model to ask; (2) a nested call gated after a restart before its caller has run again (pid-94r6); (3) a tool call changed by an afterResponse hook, which is left as Pi Durable defines it (pid-8ln2).
