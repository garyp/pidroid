//! The frames between the core and the trusted process ([`crate::wire`]'s framing). The process
//! sends [`TrustedChild::Ready`] once its bundle is loaded, then answers each
//! [`TrustedCore::Ping`] with one [`TrustedChild::Pong`].

use serde::{Deserialize, Serialize};

/// The version of these frames: a core and a bundle that differ refuse each other.
pub const TRUSTED_VERSION: u32 = 1;

/// Core to child.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum TrustedCore {
    /// Carries one buffer: the payload, UTF-8, which the bundle's `ping` is called with.
    Ping { id: u64 },
}

/// Child to core. Its memory figures are the child's own report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum TrustedChild {
    /// The bundle is loaded.
    Ready { version: u32, pid: u32 },
    /// Carries one buffer: what `ping` returned. `pss_kb`, `private_kb` and `swap_pss_kb` are
    /// the process's memory from `/proc/self/smaps_rollup`, or `None` where it cannot be read.
    Pong {
        id: u64,
        pss_kb: Option<u64>,
        private_kb: Option<u64>,
        swap_pss_kb: Option<u64>,
    },
}
