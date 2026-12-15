---
id: pid-2i8x
status: open
deps: []
links: []
created: 2026-12-15T01:38:29Z
type: task
priority: 2
tags: [ext-providers, core]
---
# Shims: capture natives in the closure and remove globalThis.__native

Found reviewing the WebCrypto subset: globalThis.__native is reachable from extension code, so it can call natives directly (bypassing shim checks), and define() makes every global writable. Capture the natives in the shim closure, delete the global, and consider making security-relevant globals non-writable. Affects every shim, not only crypto.

