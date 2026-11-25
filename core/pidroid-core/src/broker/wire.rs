//! Wire types generated from `core/schema/capabilities.schema.json` (spec §6.3).
//!
//! Deserialize untrusted requests into these, then convert with
//! [`TryFrom`](super::CapabilityRequest) into the validated domain types.

typify::import_types!(schema = "../schema/capabilities.schema.json");
