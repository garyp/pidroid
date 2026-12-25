---
id: pid-a2ta
status: open
deps: []
links: [pid-l81i, pid-jcr9]
created: 2026-12-21T15:20:00Z
type: task
priority: 2
tags: [runtime-js, design]
---
# Sort the built-ins into standalone extensions and core

Owner decision 35 (AGENTS.md, "Extensions stand alone; the core stays lean"): an extension uses only the official PiDroid extension APIs, and neither the core nor another extension has special knowledge of it; code that needs runtime internals or private host functions, or that the core names, is core. A survey on 2026-12-21 of runtime-js/src/builtins/: almost every built-in imports runtime modules (../../*.ts), and seven call private host functions (approvals, conversation-meta, extension-install, mcp-http, skills, source-edit, and ext-run, which pid-l81i handles). Only status-line, web-fetch, docs and stamp import nothing internal. For each built-in decide: a true extension (rewrite onto official APIs, add the missing official API, or accept it) or core (move into the runtime, off the built-in list). Also say which official APIs are missing. For what stays core, separate the few core primitives from the features built on them, and make each such feature a self-contained module in the spirit of an extension (own module, narrow interface, little special knowledge of it elsewhere); the owner calls this a gray line, decided case by case. Source: owner, 2026-12-21.

## Acceptance Criteria

A short design doc lists every built-in with its verdict (extension, core primitive, or core module built on the primitives), the internals it uses, and the official APIs to add; follow-up tickets are filed for the moves and API additions.

