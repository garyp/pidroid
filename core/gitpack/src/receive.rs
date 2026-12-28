//! Receiving a pack: written, hashed and indexed as it arrives, then its deltas are resolved.

use std::fs::{self, File};
use std::io::{BufWriter, Read, Write};
use std::path::Path;

use flate2::Crc;

use crate::delta::Maker;
use crate::entry::{Entry, Form, BAD_BASE, PACK_HEADER};
use crate::files::Job;
use crate::hash::Hash;
use crate::index;
use crate::spill::{Content, Heap, Target};
use crate::stream::PackStream;
use crate::table::{field, ByName, Object, Objects, Rows, NONE};
use crate::zlib::{Inflater, CUT};
use crate::{Error, Kind, Limits, Oid, Phase, Result, Watch, CHUNK};

#[derive(Debug)]
pub struct Received {
    /// The packets before the pack, byte for byte: the shallow and ACK lines.
    pub preamble: Vec<u8>,
    /// The pack's checksum, which its files are named by. `None` when the pack held no objects; it is not kept then.
    pub pack: Option<Oid>,
    pub objects: u32,
}

/// Receives the answer to a `git-upload-pack` request and adds its pack to the repository.
///
/// The pack appears, complete and indexed, only when this succeeds. On an error the repository is as it was.
pub fn receive(body: impl Read, git_dir: &Path, l: &Limits, w: &dyn Watch) -> Result<Received> {
    let dir = git_dir.join("objects/pack");
    fs::create_dir_all(&dir)?;
    let job = Job::new(&dir, l.clone(), w);
    job.finish(run(body, &job))
}

fn run(body: impl Read, job: &Job) -> Result<Received> {
    job.sweep()?;
    job.check_space()?;
    let temp = job.temp("pack")?;
    let mut input = Input::new(PackStream::new(body, job.watch), &temp.file, job);
    let mut incoming = Incoming::read(&mut input)?;
    let Input { stream, .. } = input;
    let count = incoming.objects.rows.len() as u32;
    let received = |pack| Received {
        preamble: stream.preamble,
        pack,
        objects: count,
    };
    if count == 0 {
        return Ok(received(None));
    }
    incoming.resolve(&temp.file, job)?;

    let Incoming {
        objects: Objects { mut rows, .. },
        sum,
        ..
    } = incoming;
    job.check_space()?;
    job.watch.progress(Phase::Indexing, 0, Some(count.into()));
    rows.sort(job)?;
    let idx = job.temp("idx")?;
    index::write(&rows, &sum, &idx.file, job)?;
    job.watch
        .progress(Phase::Indexing, count.into(), Some(count.into()));
    temp.file.sync_all()?;
    idx.file.sync_all()?;
    job.check()?;
    // Readers look for indexes, so the pack comes first. One of the same name has the same contents.
    let name = job.dir().join(format!("pack-{sum}.pack"));
    let had = name.exists();
    temp.keep(&name)?;
    if let Err(e) = idx.keep(&name.with_extension("idx")) {
        if !had {
            let _ = fs::remove_file(&name);
        }
        return Err(e);
    }
    File::open(job.dir())?.sync_all()?;
    Ok(received(Some(sum)))
}

/// The pack as it arrives. Every byte that is used goes into the file, the pack's checksum and the entry's.
struct Input<'a, R> {
    stream: PackStream<'a, R>,
    job: &'a Job<'a>,
    buffer: Vec<u8>,
    /// `buffer[at..have]` is still to be used, and `buffer[settled..at]` to be written.
    settled: usize,
    at: usize,
    have: usize,
    out: BufWriter<&'a File>,
    hash: Hash,
    crc: Crc,
    /// The offset in the pack of `buffer[at]`.
    pos: u64,
}

impl<'a, R: Read> Input<'a, R> {
    fn new(stream: PackStream<'a, R>, file: &'a File, job: &'a Job<'a>) -> Self {
        Input {
            stream,
            job,
            buffer: vec![0; CHUNK],
            settled: 0,
            at: 0,
            have: 0,
            out: BufWriter::with_capacity(CHUNK, file),
            hash: Hash::new(),
            crc: Crc::new(),
            pos: 0,
        }
    }

    fn settle(&mut self) -> Result<()> {
        let b = &self.buffer[self.settled..self.at];
        self.job.writing(b.len())?;
        self.hash.update(b);
        self.crc.update(b);
        self.out.write_all(b)?;
        self.settled = self.at;
        Ok(())
    }

    /// Makes sure there is something to use.
    fn fill(&mut self) -> Result<()> {
        if self.at == self.have {
            self.settle()?;
            self.have = self.stream.read(&mut self.buffer)?;
            (self.settled, self.at) = (0, 0);
            if self.have == 0 {
                return Err(if self.pos == 0 {
                    Error::Bad("the server sent no pack")
                } else {
                    CUT
                });
            }
            self.job
                .watch
                .progress(Phase::Receiving, self.pos + self.have as u64, None);
        }
        Ok(())
    }

    fn byte(&mut self) -> Result<u8> {
        self.fill()?;
        self.at += 1;
        self.pos += 1;
        Ok(self.buffer[self.at - 1])
    }

    fn bytes<const N: usize>(&mut self) -> Result<[u8; N]> {
        let mut a = [0; N];
        for b in &mut a {
            *b = self.byte()?;
        }
        Ok(a)
    }

    /// Checks the entry's compressed data, and hashes the object if it is a whole one.
    fn data(
        &mut self,
        size: u64,
        mut hash: Option<Hash>,
        inflater: &mut Inflater,
    ) -> Result<Option<Hash>> {
        inflater.reset();
        let mut left = size;
        loop {
            self.job.check()?;
            self.fill()?;
            let s = inflater.step(&self.buffer[self.at..self.have])?;
            self.at += s.used;
            self.pos += s.used as u64;
            left = left.checked_sub(s.out.len() as u64).ok_or(SIZE)?;
            if let Some(h) = &mut hash {
                h.update(s.out);
            }
            if s.end {
                return if left == 0 { Ok(hash) } else { Err(SIZE) };
            }
        }
    }
}

const SIZE: Error = Error::Bad("an object in the pack does not have the size it declares");

/// The objects of a pack that is on disk.
struct Incoming {
    objects: Objects,
    by_name: ByName,
    deltas: u64,
    sum: Oid,
}

impl Incoming {
    fn read(input: &mut Input<impl Read>) -> Result<Self> {
        let job = input.job;
        if input.bytes()? != *b"PACK\0\0\0\x02" {
            return Err(Error::Bad("the data is not a pack of version 2"));
        }
        let count = u32::from_be_bytes(input.bytes()?);
        debug_assert_eq!(input.pos, PACK_HEADER);
        if count == NONE {
            return Err(Error::Bad("the pack holds too many objects"));
        }
        // Names take up to 24 bytes each besides the object's 40.
        let mut objects = Objects::new(job.limits.table);
        let mut by_name = ByName::new(job.limits.table / 2);
        let mut deltas = 0;
        let mut inflater = Inflater::new();
        for i in 0..count {
            input.settle()?;
            input.crc.reset();
            let off = input.pos;
            let entry = Entry::parse(off, || input.byte())?;
            let mut base = None;
            let mut hash = None;
            match entry.form {
                Form::Whole(kind) => hash = Some(Hash::object(kind, entry.size)),
                Form::AtOffset(at) => base = Some(objects.at_offset(at)?.ok_or(BAD_BASE)?),
                Form::Named(name) => by_name.push(&name, i, job)?,
            }
            let unresolved = hash.is_none();
            deltas += u64::from(unresolved);
            let hash = input.data(entry.size, hash, &mut inflater)?;
            input.settle()?;
            let oid = hash
                .map(Hash::done)
                .transpose()?
                .map_or([0; 20], |o| field(o.as_slice()));
            let crc = input.crc.sum();
            objects.push(
                Object {
                    oid,
                    off,
                    unresolved,
                    crc,
                    child: NONE,
                    sibling: NONE,
                },
                job,
            )?;
            if let Some(base) = base {
                objects.link(base, i)?;
            }
        }
        input.settle()?;
        let sum = std::mem::replace(&mut input.hash, Hash::new()).done()?;
        if input.bytes()? != field::<20>(sum.as_slice()) {
            return Err(Error::Bad(
                "the pack's checksum does not match its contents",
            ));
        }
        input.settle()?;
        input.out.flush()?;
        if input.at != input.have {
            return Err(Error::Bad("there is data after the end of the pack"));
        }
        input.stream.finish()?;
        Ok(Incoming {
            objects,
            by_name,
            deltas,
            sum,
        })
    }

    /// Names every delta. Goes depth first from each whole object, and lets a base go when its last delta starts.
    fn resolve(&mut self, pack: &File, job: &Job) -> Result<()> {
        if self.deltas == 0 {
            return Ok(());
        }
        job.check_space()?;
        self.by_name.sort(job)?;
        let heap = Heap::new(job);
        let mut maker = Maker::new(&heap);
        let mut bases = Bases {
            frames: Rows::new(1 << 16),
            contents: Vec::new(),
        };
        let mut done = 0;
        for i in 0..self.objects.rows.len() as u32 {
            if done == self.deltas {
                break;
            }
            // Looking for the bases of a million objects takes seconds even when none has a delta.
            job.check()?;
            let object = self.objects.get(i)?;
            if object.unresolved {
                continue;
            }
            let child = self.take_children(i, &object, job)?;
            if child == NONE {
                continue;
            }
            let (entry, data) = Entry::read(pack, object.off)?;
            // An object with children that was a delta has had them taken, so this one is whole.
            let Form::Whole(kind) = entry.form else {
                return Err(BAD_BASE);
            };
            let (content, _) = maker.whole(pack, data, kind, entry.size, Target::Keep, false)?;
            bases.push(content, child, &heap)?;
            while let Some((base, i)) = bases.pop()? {
                job.check()?;
                self.resolve_one(i, base, kind, pack, &mut maker, &mut bases)?;
                done += 1;
                job.watch
                    .progress(Phase::Resolving, done, Some(self.deltas));
            }
        }
        if done != self.deltas {
            return Err(Error::Bad("the pack holds a delta whose base is missing"));
        }
        Ok(())
    }

    fn resolve_one(
        &mut self,
        i: u32,
        base: Content,
        kind: Kind,
        pack: &File,
        maker: &mut Maker,
        bases: &mut Bases,
    ) -> Result<()> {
        let mut object = self.objects.get(i)?;
        // Whether a delta names this object is known only once it has its name.
        let keep = object.child != NONE || !self.by_name.is_empty();
        let (_, data) = Entry::read(pack, object.off)?;
        let to = if keep { Target::Keep } else { Target::Drop };
        let (content, oid) = maker.delta(pack, data, &base, kind, to, true)?;
        bases.push(Some(base), object.sibling, maker.heap)?;
        object.oid = oid.map(|o| field(o.as_slice())).unwrap_or_default();
        object.unresolved = false;
        self.objects.set(i, object)?;
        let child = self.take_children(i, &object, maker.heap.job)?;
        bases.push(content, child, maker.heap)
    }

    /// The first of the deltas against object `i`, taken from it so that it is not a base twice.
    fn take_children(&mut self, i: u32, object: &Object, job: &Job) -> Result<u32> {
        let mut child = object.child;
        if !self.by_name.is_empty() {
            self.by_name
                .link(&Oid::Sha1(object.oid), i, &mut self.objects, job)?;
            child = self.objects.get(i)?.child;
        }
        if child != NONE {
            self.objects.set(
                i,
                Object {
                    child: NONE,
                    ..self.objects.get(i)?
                },
            )?;
        }
        Ok(child)
    }
}

/// The objects with deltas still to apply, the deepest last. A hostile pack can nest a million of them, so what is
/// kept for each goes to a file as well.
struct Bases {
    /// The next delta, and the content's length and place in the file: 20 bytes.
    frames: Rows<20>,
    /// The contents in memory, in the order of their frames.
    contents: Vec<Vec<u8>>,
}

const IN_MEMORY: u64 = u64::MAX;

impl Bases {
    /// Adds a base whose next delta is `next`, or lets it go if there is none.
    fn push(&mut self, content: Option<Content>, next: u32, heap: &Heap) -> Result<()> {
        let Some(content) = content else {
            return Ok(());
        };
        if next == NONE {
            return heap.free(content);
        }
        let mut frame = [0; 20];
        frame[..4].copy_from_slice(&next.to_be_bytes());
        frame[4..12].copy_from_slice(&content.len().to_be_bytes());
        let at = match content {
            Content::File { at, .. } => at,
            Content::Memory(v) => {
                self.contents.push(v);
                IN_MEMORY
            }
        };
        frame[12..].copy_from_slice(&at.to_be_bytes());
        self.frames.push(frame, heap.job)
    }

    fn pop(&mut self) -> Result<Option<(Content, u32)>> {
        let Some(f) = self.frames.pop()? else {
            return Ok(None);
        };
        let len = u64::from_be_bytes(field(&f[4..12]));
        let content = match u64::from_be_bytes(field(&f[12..])) {
            IN_MEMORY => Content::Memory(self.contents.pop().unwrap_or_default()),
            at => Content::File { at, len },
        };
        Ok(Some((content, u32::from_be_bytes(field(&f[..4])))))
    }
}
