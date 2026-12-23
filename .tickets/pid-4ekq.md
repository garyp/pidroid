---
id: pid-4ekq
status: in_progress
deps: []
links: []
created: 2026-12-22T16:45:42Z
type: chore
priority: 3
tags: [core, security]
---
# Move rustls from the deprecated ring provider to a post-quantum capable one

rustls 0.23.48 deprecates crypto::ring::default_provider() (no post-quantum support); the call sites carry #[allow(deprecated)] (core/pidroid-core/src/egress). Evaluate aws-lc-rs, including its Android cross-build.

