//! What the kernel and the trusted side say to each other (`docs/superpowers/specs/2026-12-28-trusted-side-design.md`,
//! section 4). The two end up in separate processes, so everything that crosses is plain data.

mod message;

pub use message::*;
