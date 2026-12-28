//! The headers of a pack's entries (gitformat-pack(5)).

use std::fs::File;
use std::os::unix::fs::FileExt;

use crate::zlib::CUT;
use crate::{Error, Kind, Result};

/// The bytes of a pack before its first entry.
pub(crate) const PACK_HEADER: u64 = 12;

pub(crate) enum Form {
    Whole(Kind),
    /// A delta against the entry at this offset.
    AtOffset(u64),
    /// A delta against the object with this name.
    Named([u8; 20]),
}

pub(crate) struct Entry {
    pub form: Form,
    /// The declared size of the inflated data: the object, or the delta.
    pub size: u64,
}

impl Entry {
    /// Parses the header of the entry at `off`, taking its bytes from `next`.
    pub fn parse(off: u64, mut next: impl FnMut() -> Result<u8>) -> Result<Entry> {
        let first = next()?;
        let mut size = u64::from(first & 15);
        let mut more = first & 128 != 0;
        let mut shift = 4;
        while more {
            let c = next()?;
            more = c & 128 != 0;
            size |= shifted(c & 127, shift).ok_or(BAD_SIZE)?;
            shift += 7;
        }
        let form = match first >> 4 & 7 {
            6 => {
                let mut c = next()?;
                let mut back = u64::from(c & 127);
                while c & 128 != 0 {
                    c = next()?;
                    back = back
                        .checked_add(1)
                        .and_then(|b| b.checked_mul(128))
                        .ok_or(BAD_BASE)?
                        | u64::from(c & 127);
                }
                // Always an earlier entry, so following bases ends.
                let base = off
                    .checked_sub(back)
                    .filter(|&b| b >= PACK_HEADER && b < off);
                Form::AtOffset(base.ok_or(BAD_BASE)?)
            }
            7 => {
                let mut name = [0; 20];
                for b in &mut name {
                    *b = next()?;
                }
                Form::Named(name)
            }
            n => Form::Whole(
                Kind::from_pack(n)
                    .ok_or(Error::Bad("the pack holds an entry of an unknown type"))?,
            ),
        };
        Ok(Entry { form, size })
    }

    /// Reads the header at `off`, with the offset of the data after it.
    pub fn read(pack: &File, off: u64) -> Result<(Entry, u64)> {
        // A size and an offset take at most 10 bytes each and a name takes 20.
        let mut head = [0; 40];
        let mut have = 0;
        while have < head.len() {
            match pack.read_at(&mut head[have..], off + have as u64)? {
                0 => break,
                n => have += n,
            }
        }
        let mut used = 0;
        let entry = Entry::parse(off, || {
            used += 1;
            head[..have].get(used - 1).copied().ok_or(CUT)
        })?;
        Ok((entry, off + used as u64))
    }
}

pub(crate) const BAD_BASE: Error =
    Error::Bad("a delta in the pack has a base that is not an earlier object");
const BAD_SIZE: Error = Error::Bad("the pack holds a size that is out of range");

/// `bits << shift`, unless that loses any.
pub(crate) fn shifted(bits: u8, shift: u32) -> Option<u64> {
    let v = u64::from(bits).checked_shl(shift)?;
    (v >> shift == u64::from(bits)).then_some(v)
}
