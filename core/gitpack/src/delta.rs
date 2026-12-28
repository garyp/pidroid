//! Deltas, applied while they are inflated.

use std::fs::File;

use crate::entry::shifted;
use crate::hash::Hash;
use crate::spill::{Content, Copier, Heap, Sink, Target};
use crate::zlib::Inflater;
use crate::{Error, Kind, Oid, Result};

const BAD: Error = Error::Bad("a delta in the pack is damaged");

enum Op<'a> {
    /// The sizes of the base and the result. Comes first, once.
    Sizes(u64, u64),
    Copy {
        off: u64,
        len: u64,
    },
    Insert(&'a [u8]),
}

/// Reads a delta that arrives in pieces cut anywhere.
#[derive(Default)]
struct Parser {
    sizes: [u64; 2],
    /// How many of `sizes` are complete.
    known: usize,
    shift: u32,
    /// The bytes so far of a copy instruction, which takes at most 8.
    copy: [u8; 8],
    have: usize,
    /// Bytes still to insert.
    insert: usize,
}

impl Parser {
    /// Hands each instruction to `take`, until that answers false. Every one of them makes at least one byte, so a
    /// result that has its declared size bounds the work.
    fn feed(&mut self, mut b: &[u8], mut take: impl FnMut(Op) -> Result<bool>) -> Result<bool> {
        while let Some(&c) = b.first() {
            if self.insert > 0 {
                let (now, rest) = b.split_at(self.insert.min(b.len()));
                self.insert -= now.len();
                b = rest;
                if !take(Op::Insert(now))? {
                    return Ok(false);
                }
                continue;
            }
            b = &b[1..];
            if self.known < 2 {
                self.sizes[self.known] |= shifted(c & 127, self.shift).ok_or(BAD)?;
                self.shift += 7;
                if c & 128 == 0 {
                    self.known += 1;
                    self.shift = 0;
                    if self.known == 2 && !take(Op::Sizes(self.sizes[0], self.sizes[1]))? {
                        return Ok(false);
                    }
                }
                continue;
            }
            if self.have == 0 && c & 128 == 0 {
                if c == 0 {
                    return Err(BAD);
                }
                self.insert = c.into();
                continue;
            }
            self.copy[self.have] = c;
            self.have += 1;
            let first = self.copy[0];
            if self.have == 1 + (first & 127).count_ones() as usize {
                self.have = 0;
                let mut bytes = self.copy[1..].iter();
                // Each bit says whether that byte of the number follows; the rest are zero.
                let mut number = |bits: std::ops::Range<u32>| {
                    let start = bits.start;
                    bits.filter(|b| first >> b & 1 != 0)
                        .map(|b| u64::from(*bytes.next().unwrap_or(&0)) << (8 * (b - start)))
                        .sum::<u64>()
                };
                let off = number(0..4);
                let len = match number(4..7) {
                    0 => 0x10000,
                    n => n,
                };
                if !take(Op::Copy { off, len })? {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }

    fn done(&self) -> Result<()> {
        if self.known < 2 || self.have > 0 || self.insert > 0 {
            return Err(BAD);
        }
        Ok(())
    }
}

/// The buffers to make objects with, kept from one to the next.
pub(crate) struct Maker<'h> {
    pub heap: &'h Heap<'h>,
    pub inflater: Inflater,
    copier: Copier,
}

/// An object, if it was kept, and its name, if that was asked for.
type Made = (Option<Content>, Option<Oid>);

impl<'h> Maker<'h> {
    pub fn new(heap: &'h Heap<'h>) -> Self {
        Maker {
            heap,
            inflater: Inflater::new(),
            copier: Copier::new(),
        }
    }

    /// Inflates the whole object of `size` bytes whose data is at `data`.
    pub fn whole(
        &mut self,
        pack: &File,
        data: u64,
        kind: Kind,
        size: u64,
        to: Target,
        name: bool,
    ) -> Result<Made> {
        let mut sink = Sink::new(self.heap, size, to, name.then(|| Hash::object(kind, size)));
        self.inflater
            .read(pack, data, self.heap.job, |b| sink.put(b).map(|()| true))?;
        sink.done()
    }

    /// Applies the delta whose data is at `data` to `base`.
    pub fn delta(
        &mut self,
        pack: &File,
        data: u64,
        base: &Content,
        kind: Kind,
        to: Target,
        name: bool,
    ) -> Result<Made> {
        let Maker {
            heap,
            inflater,
            copier,
        } = self;
        copier.reset();
        let mut parser = Parser::default();
        let mut to = Some(to);
        let mut sink = None;
        inflater.read(pack, data, heap.job, |b| {
            parser.feed(b, |op| {
                match (op, &mut sink) {
                    (Op::Sizes(from, size), None) => {
                        if from != base.len() {
                            return Err(Error::Bad(
                                "a delta in the pack is for a base of another size",
                            ));
                        }
                        let hash = name.then(|| Hash::object(kind, size));
                        sink = to.take().map(|to| Sink::new(heap, size, to, hash));
                    }
                    (Op::Insert(b), Some(sink)) => sink.put(b)?,
                    (Op::Copy { off, len }, Some(sink)) => copier.copy(base, off, len, sink)?,
                    _ => return Err(BAD),
                }
                Ok(true)
            })
        })?;
        parser.done()?;
        sink.ok_or(BAD)?.done()
    }

    /// The size of the object the delta at `data` makes.
    pub fn result_size(&mut self, pack: &File, data: u64) -> Result<u64> {
        let mut size = None;
        let mut parser = Parser::default();
        self.inflater.read(pack, data, self.heap.job, |b| {
            parser.feed(b, |op| {
                if let Op::Sizes(_, n) = op {
                    size = Some(n);
                }
                Ok(false)
            })
        })?;
        size.ok_or(BAD)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ops(pieces: &[&[u8]]) -> Result<String> {
        let mut p = Parser::default();
        let mut out = String::new();
        for piece in pieces {
            p.feed(piece, |op| {
                match op {
                    Op::Sizes(a, b) => out += &format!("sizes {a} {b};"),
                    Op::Copy { off, len } => out += &format!("copy {off} {len};"),
                    Op::Insert(b) => b.iter().for_each(|b| out += &format!("insert {b};")),
                }
                Ok(true)
            })?;
        }
        p.done().map(|()| out)
    }

    #[test]
    fn a_delta_cut_anywhere_reads_the_same() {
        let delta = [
            0x80, 0x01, 5, 0x80, 0xff, 1, 2, 3, 4, 5, 6, 7, 0x92, 9, 8, 3, 7, 7, 7, 0x81, 1,
        ];
        let whole = ops(&[&delta]).unwrap();
        assert_eq!(
            whole,
            "sizes 128 5;copy 0 65536;copy 67305985 460293;copy 2304 8;insert 7;insert 7;insert 7;copy 1 65536;"
        );
        for cut in 0..=delta.len() {
            assert_eq!(ops(&[&delta[..cut], &delta[cut..]]).unwrap(), whole);
        }
        let bytes: Vec<&[u8]> = delta.chunks(1).collect();
        assert_eq!(ops(&bytes).unwrap(), whole);
    }

    #[test]
    fn damaged_deltas_are_refused() {
        let long: &[u8] = &[0xff; 11];
        for bad in [
            &[][..],
            &[5],
            &[5, 0x80],
            &[5, 5, 0],
            &[5, 5, 0x91, 1],
            &[5, 5, 3, 1],
            long,
        ] {
            assert!(matches!(ops(&[bad]), Err(Error::Bad(_))), "{bad:?}");
        }
    }
}
