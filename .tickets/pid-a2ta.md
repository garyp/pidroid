---
id: pid-a2ta
status: closed
deps: []
links: [pid-l81i, pid-jcr9]
created: 2026-12-21T15:20:00Z
type: task
priority: 2
tags: [runtime-js, core, design, release-2-5]
---
# Sort the built-ins into standalone extensions and core

Owner decision 35 (AGENTS.md, "Extensions stand alone; the core stays lean"): an extension uses only the official PiDroid extension APIs, and neither the core nor another extension has special knowledge of it; code that needs runtime internals or private host functions, or that the core names, is core. A survey on 2026-12-21 of runtime-js/src/builtins/: almost every built-in imports runtime modules (../../*.ts), and seven call private host functions (approvals, conversation-meta, extension-install, mcp-http, skills, source-edit, and ext-run, which pid-l81i handles). Only status-line, web-fetch, docs and stamp import nothing internal. For each built-in decide: a true extension (rewrite onto official APIs, add the missing official API, or accept it) or core (move into the runtime, off the built-in list). Also say which official APIs are missing. For what stays core, separate the few core primitives from the features built on them, and make each such feature a self-contained module in the spirit of an extension (own module, narrow interface, little special knowledge of it elsewhere); the owner calls this a gray line, decided case by case. Source: owner, 2026-12-21.

## Acceptance Criteria

A short design doc lists every built-in with its verdict (extension, core primitive, or core module built on the primitives), the internals it uses, and the official APIs to add; follow-up tickets are filed for the moves and API additions.


## Notes

**2026-12-27T02:27:06Z**

2026-12-27 (architect): extend the survey to the Rust core, not only the JavaScript side. Feature-specific code found there: tinfoil (pages, opens_pages, two grant kinds, card and Settings text); schedule (its own permission root /schedules in the broker, argument checks, the reminder and AI-run split, card text; decide whether scheduling is a core primitive); git and github (the push check in egress/push.rs, push request and card text in broker, the GitHub token preset); mcp-http (egress/mcp.rs reads MCP bodies, mcp/ holds its sign-in; partly deliberate, owner decisions 3 and 11); Anytype (a gate in egress and its own module). device and calendar use a declarative source table (device::decl), which is the pattern to copy. Related: pid-jcr9, pid-nwc3, pid-ntoq, pid-1at8.

**2026-12-27T04:10:00Z**

The github built-in still imports declareToolTraits from runtime internals (approvals.ts), as do others: public traits declaration needed for them to stand alone.

**2026-12-27T15:18:01Z**

Product, 2026-12-27: moved to 2.5.0 when 2.4.0 was closed off. Not needed for the 2.4.0 release.

**2026-12-27T19:45:38Z**

2026-12-27: the survey is written (docs/superpowers/specs/2026-12-27-builtins-extensions-and-core-survey.md). Verdict: of 28 built-ins, 5 are standalone extensions today, 8 need a small change and 15 are core. Follow-ups filed: pid-10x0, pid-fics, pid-omnu, pid-i732. Status-line is decided in pid-jlvo and Anytype in pid-32cv.
