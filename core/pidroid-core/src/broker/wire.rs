//! Wire types generated from `core/schema/capabilities.schema.json` (spec §6.3) by
//! `build.rs` with typify.
//!
//! Deserialize untrusted requests into these, then convert with
//! [`TryFrom`](super::capability::CapabilityRequest) into the validated domain types.

include!(concat!(env!("OUT_DIR"), "/wire.rs"));
