//! Whole npm packages, stored by the integrity hash of their compressed file
//! (`docs/superpowers/specs/2026-12-28-packages-on-the-phone-design.md`). The registry and
//! everything it sends are untrusted.

mod fetch;
mod lock;
mod store;

pub use fetch::{download, Reason, STALL};
pub use lock::{name_ok, tarball_url, CheckedEntry, Integrity, LockEntry, LockError, REGISTRY};
pub use store::{PackageStore, StoredPackage, STORE_FORMAT};
