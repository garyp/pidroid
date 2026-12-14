---
id: pid-j3z4
status: closed
deps: []
links: []
created: 2026-12-14T12:32:26Z
type: task
priority: 1
parent: pid-ba05
tags: [phase-7b, core]
---
# Native SHA-1 and compression streams in the runtime

Fast follow to Phase 7b (owner, 2026-12-14): SHA-1 in crypto.subtle.digest and native CompressionStream/DecompressionStream (deflate, deflate-raw, gzip) in core/runtime/src/shims/globals.js and its Rust side, so isomorphic-git stops using its JS SHA-1 and pako. Measure a clone before and after. Design: docs/superpowers/specs/2026-12-14-pidroid-v2-git-and-tickets-design.md, 'Rust'.

