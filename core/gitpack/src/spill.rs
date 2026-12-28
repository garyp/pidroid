//! The contents of objects while deltas are resolved: in memory within one budget, in one file above it.

use std::cell::{Cell, OnceCell};
use std::fs::File;
use std::io::Write;
use std::os::unix::fs::FileExt;

use rustix::fs::FallocateFlags;

use crate::files::Job;
use crate::hash::Hash;
use crate::{Error, Oid, Result, CHUNK};

/// What one object in memory costs besides its bytes: tiny ones are many.
const OVERHEAD: usize = 64;
/// How much of a base in the file is read for a small copy, which others nearby often follow.
const WINDOW: usize = 4096;

/// Must be given back to the [`Heap`] it came from.
pub(crate) enum Content {
    Memory(Vec<u8>),
    File { at: u64, len: u64 },
}

impl Content {
    pub fn len(&self) -> u64 {
        match self {
            Content::Memory(v) => v.len() as u64,
            Content::File { len, .. } => *len,
        }
    }
}

pub(crate) struct Heap<'a> {
    pub job: &'a Job<'a>,
    /// Bytes in memory, with the overhead.
    held: Cell<usize>,
    /// Contents are appended, and the ranges of the ones given back become holes.
    file: OnceCell<File>,
    end: Cell<u64>,
    in_file: Cell<u64>,
}

impl<'a> Heap<'a> {
    pub fn new(job: &'a Job<'a>) -> Self {
        Heap {
            job,
            held: Cell::new(0),
            file: OnceCell::new(),
            end: Cell::new(0),
            in_file: Cell::new(0),
        }
    }

    fn file(&self) -> Result<&File> {
        if self.file.get().is_none() {
            let _ = self.file.set(self.job.scratch()?);
        }
        Ok(self.file.get().expect("just set"))
    }

    /// Where an object of a declared `size` goes. The size reserves budget, never memory.
    fn place<'o>(&self, size: u64) -> Place<'o> {
        let limits = &self.job.limits;
        if size <= limits.in_memory as u64
            && self.held.get() + size as usize + OVERHEAD <= limits.held
        {
            self.held.set(self.held.get() + size as usize + OVERHEAD);
            Place::Memory(Vec::new())
        } else {
            self.in_file.set(self.in_file.get() + 1);
            Place::File {
                at: self.end.get(),
                buffer: Vec::with_capacity(CHUNK),
            }
        }
    }

    pub fn free(&self, content: Content) -> Result<()> {
        match content {
            Content::Memory(v) => self.held.set(self.held.get() - v.len() - OVERHEAD),
            Content::File { at, len } => {
                self.in_file.set(self.in_file.get() - 1);
                let file = self.file()?;
                if self.in_file.get() == 0 {
                    file.set_len(0)?;
                    self.end.set(0);
                } else if len > 0 {
                    // Not every file system can do this. One that cannot only uses more storage, which is checked.
                    let hole = FallocateFlags::PUNCH_HOLE | FallocateFlags::KEEP_SIZE;
                    let _ = rustix::fs::fallocate(file, hole, at, len);
                }
            }
        }
        Ok(())
    }
}

/// What becomes of an object's bytes as they are made.
pub(crate) enum Target<'o> {
    Keep,
    Drop,
    Write(&'o mut dyn Write),
}

enum Place<'o> {
    Memory(Vec<u8>),
    File { at: u64, buffer: Vec<u8> },
    Drop,
    Write(&'o mut dyn Write),
}

/// Takes the bytes of one object.
pub(crate) struct Sink<'h, 'o> {
    heap: &'h Heap<'h>,
    place: Place<'o>,
    hash: Option<Hash>,
    left: u64,
    /// Bytes since the job was last checked. A few bytes of a delta can make gigabytes.
    unchecked: usize,
}

const SIZE: Error = Error::Bad("an object in the pack does not have the size it declares");

impl<'h, 'o> Sink<'h, 'o> {
    pub fn new(heap: &'h Heap<'h>, size: u64, target: Target<'o>, hash: Option<Hash>) -> Self {
        let place = match target {
            Target::Keep => heap.place(size),
            Target::Drop => Place::Drop,
            Target::Write(w) => Place::Write(w),
        };
        Sink {
            heap,
            place,
            hash,
            left: size,
            unchecked: 0,
        }
    }

    pub fn put(&mut self, b: &[u8]) -> Result<()> {
        self.left = self.left.checked_sub(b.len() as u64).ok_or(SIZE)?;
        self.unchecked += b.len();
        if self.unchecked >= CHUNK {
            self.unchecked = 0;
            self.heap.job.check()?;
        }
        if let Some(h) = &mut self.hash {
            h.update(b);
        }
        match &mut self.place {
            Place::Memory(v) => v.extend_from_slice(b),
            Place::File { buffer, .. } => {
                buffer.extend_from_slice(b);
                if buffer.len() >= CHUNK {
                    append(self.heap, buffer)?;
                }
            }
            Place::Drop => {}
            Place::Write(w) => w.write_all(b)?,
        }
        Ok(())
    }

    /// The object, if it was kept, and its name, if it was hashed.
    pub fn done(self) -> Result<(Option<Content>, Option<Oid>)> {
        if self.left != 0 {
            return Err(SIZE);
        }
        let content = match self.place {
            Place::Memory(mut v) => {
                v.shrink_to_fit();
                Some(Content::Memory(v))
            }
            Place::File { at, mut buffer } => {
                append(self.heap, &mut buffer)?;
                Some(Content::File {
                    at,
                    len: self.heap.end.get() - at,
                })
            }
            Place::Drop | Place::Write(_) => None,
        };
        Ok((content, self.hash.map(Hash::done).transpose()?))
    }
}

fn append(heap: &Heap, buffer: &mut Vec<u8>) -> Result<()> {
    heap.job.writing(buffer.len())?;
    heap.file()?.write_all_at(buffer, heap.end.get())?;
    heap.end.set(heap.end.get() + buffer.len() as u64);
    buffer.clear();
    Ok(())
}

/// Copies parts of a base.
pub(crate) struct Copier {
    buffer: Vec<u8>,
    /// The range of the file in `buffer`.
    from: u64,
    to: u64,
}

impl Copier {
    pub fn new() -> Self {
        Copier {
            buffer: vec![0; CHUNK],
            from: 0,
            to: 0,
        }
    }

    /// Forgets what was read, for another base.
    pub fn reset(&mut self) {
        (self.from, self.to) = (0, 0);
    }

    pub fn copy(&mut self, base: &Content, off: u64, len: u64, sink: &mut Sink) -> Result<()> {
        let end = off + len;
        if end > base.len() {
            return Err(Error::Bad(
                "a delta in the pack copies from past the end of its base",
            ));
        }
        let at = match base {
            Content::Memory(v) => return sink.put(&v[off as usize..end as usize]),
            Content::File { at, .. } => *at,
        };
        let (mut from, to, last) = (at + off, at + end, at + base.len());
        let file = sink.heap.file()?;
        while from < to {
            if from < self.from || from >= self.to {
                let n = (to - from)
                    .max(WINDOW as u64)
                    .min(CHUNK as u64)
                    .min(last - from) as usize;
                (self.from, self.to) = (0, 0);
                file.read_exact_at(&mut self.buffer[..n], from)?;
                (self.from, self.to) = (from, from + n as u64);
            }
            let n = (to.min(self.to) - from) as usize;
            let start = (from - self.from) as usize;
            sink.put(&self.buffer[start..start + n])?;
            from += n as u64;
        }
        Ok(())
    }
}
