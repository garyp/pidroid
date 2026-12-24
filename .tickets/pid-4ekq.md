---
id: pid-4ekq
status: closed
deps: []
links: []
created: 2026-12-22T16:45:42Z
type: chore
priority: 3
tags: [core, security]
---
# Move rustls from the deprecated ring provider to a post-quantum capable one

rustls 0.23.48 deprecates crypto::ring::default_provider() (no post-quantum support); the call sites carry #[allow(deprecated)] (core/pidroid-core/src/egress). Evaluate aws-lc-rs, including its Android cross-build.


## Notes

**2026-12-24T00:33:33Z**

2026-12-24: TLS and WebCrypto moved to aws-lc-rs (the owner's choice: drop ring). One behaviour change: Ed25519 refuses some non-canonical low-order public keys that ring accepted.
