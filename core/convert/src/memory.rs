//! The converter's limit on its own memory. A build's memory grows with its input, and left to
//! Android's low-memory killer a large one takes other processes with it
//! (`docs/superpowers/spikes/2026-12-29-bundle-memory.md`), so a build states how much it may
//! take and fails alone beyond that.

use rustix::process::{setrlimit, Resource, Rlimit};

use crate::Op;

/// What an unpack may take beyond what its process holds at the start. It streams, but keeps the
/// archive's extension headers and `package.json` whole; this is far more than a real one needs.
const UNPACK_HEADROOM_BYTES: u64 = 256 << 20;

/// What a limit counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Counted {
    /// `RLIMIT_DATA`: private writable memory. Linux has counted mappings in it since 4.7,
    /// which every Android version PiDroid runs on has.
    Data,
    /// `RLIMIT_AS`: all address space, what threads and allocators only reserve included.
    AddressSpace,
}

/// Lowers this process's limit to what it holds now plus `headroom` bytes. Returns the limit
/// set, or why none was.
pub fn limit(counted: Counted, headroom: u64) -> Result<u64, String> {
    let (field, resource) = match counted {
        Counted::Data => ("VmData:", Resource::Data),
        Counted::AddressSpace => ("VmSize:", Resource::As),
    };
    let held = std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find_map(|l| l.strip_prefix(field))
                .and_then(|v| v.split_whitespace().next()?.parse::<u64>().ok())
        });
    let Some(held_kb) = held else {
        return Err(format!("{field} cannot be read"));
    };
    let cap = held_kb.saturating_mul(1024).saturating_add(headroom);
    let limit = Rlimit {
        current: Some(cap),
        maximum: Some(cap),
    };
    setrlimit(resource, limit)
        .map(|()| cap)
        .map_err(|e| format!("cannot limit {field} to {cap}: {e}"))
}

/// Applies `op`'s memory limit, if it has one: a bundle's is what it states, an unpack's is
/// fixed. It is on data, or where that cannot be set, on address space. This process then does
/// this op and no other.
pub fn limit_op(op: Op) -> Result<(), String> {
    let headroom = match op {
        Op::Bundle { memory, .. } if memory > 0 => memory,
        Op::Unpack => UNPACK_HEADROOM_BYTES,
        _ => return Ok(()),
    };
    limit(Counted::Data, headroom)
        .or_else(|_| limit(Counted::AddressSpace, headroom))
        .map(drop)
}
