//! `Op::Resolve`: an npm lock for a `package.json`, made from the documents the core gives.

use std::io::{self, Read, Write};

use pidroid_convert_wire::{encode_resolved, read_resolve_record, ResolveRecord, Resolved};

/// Reads records up to [`ResolveRecord::End`] and writes the answer.
pub fn resolve(mut input: impl Read, out: &mut impl Write) -> io::Result<()> {
    while read_resolve_record(&mut input)? != ResolveRecord::End {}
    out.write_all(&encode_resolved(&Resolved::Refused(
        "not implemented".into(),
    )))?;
    out.flush()
}
