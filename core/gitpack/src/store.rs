//! Reading a repository's objects.

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::OnceLock;

use crate::delta::Maker;
use crate::entry::{Entry, Form};
use crate::files::{no_link, open_plain, Job};
use crate::hash::Hash;
use crate::index::Index;
use crate::spill::{Heap, Sink, Target};
use crate::table::Rows;
use crate::{Error, Kind, Limits, Oid, Result, Watch};

/// The packs and loose objects of a repository, as they were when it was opened: a pack received later needs a new
/// `Store`. Opening one reads about 1 KiB from each pack's index.
///
/// Reading an object holds up to 32 MiB, whatever the object's size.
pub struct Store {
    git_dir: PathBuf,
    packs: Vec<Pack>,
    /// The pack that had the last object found, which often has the next.
    last: AtomicUsize,
    damaged: bool,
}

struct Pack {
    path: PathBuf,
    index: Index,
    file: OnceLock<File>,
}

/// Where an object is.
enum Found<'s> {
    Packed(&'s Pack, u64),
    Loose(File),
}

/// How many names [`Store::expand`] answers at most.
const MAX_NAMES: usize = 256;

impl Store {
    pub fn open(git_dir: &Path) -> Result<Self> {
        let mut store = Store {
            git_dir: git_dir.to_owned(),
            packs: Vec::new(),
            last: AtomicUsize::new(0),
            damaged: false,
        };
        for entry in listing(&git_dir.join("objects/pack"))? {
            let path = entry?.path();
            if path.extension().is_none_or(|e| e != "idx") {
                continue;
            }
            let pack = path.with_extension("pack");
            if !pack.exists() {
                continue;
            }
            match Index::open(&path) {
                Ok(index) => store.packs.push(Pack {
                    path: pack,
                    index,
                    file: OnceLock::new(),
                }),
                // One damaged index leaves the other packs usable. A lookup that fails tells.
                Err(Error::Bad(_)) => store.damaged = true,
                Err(e) => return Err(e),
            }
        }
        Ok(store)
    }

    pub fn contains(&self, oid: &Oid) -> Result<bool> {
        Ok(self.find(oid)?.is_some())
    }

    /// The object's kind and size, without making it.
    pub fn header(&self, oid: &Oid, w: &dyn Watch) -> Result<(Kind, u64)> {
        let job = self.job(w);
        let heap = Heap::new(&job);
        let mut maker = Maker::new(&heap);
        job.finish(match self.locate(oid)? {
            Found::Loose(file) => loose_header(&file, &mut maker).map(|h| (h.kind, h.size)),
            Found::Packed(pack, off) => pack.chain(off, &mut maker).map(|c| (c.kind, c.size)),
        })
    }

    /// The object's contents, unless it is over `max` bytes.
    pub fn read(&self, oid: &Oid, max: u64, w: &dyn Watch) -> Result<(Kind, Vec<u8>)> {
        let mut out = Vec::new();
        let (kind, _) = self.emit(oid, max, &mut out, w)?;
        Ok((kind, out))
    }

    /// Writes the object's contents to `out`. They are checked against `oid` at the end, so on an error `out` may hold
    /// some that are wrong.
    pub fn write_to(&self, oid: &Oid, out: &mut dyn Write, w: &dyn Watch) -> Result<(Kind, u64)> {
        self.emit(oid, u64::MAX, out, w)
    }

    /// The objects whose names start with `prefix`, at least 4 hexadecimal digits: at most 256, sorted.
    pub fn expand(&self, prefix: &str) -> Result<Vec<Oid>> {
        let prefix = prefix.to_ascii_lowercase();
        if !(4..=40).contains(&prefix.len()) || !prefix.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(Error::Bad(
                "the start of an object id is 4 to 40 hexadecimal digits",
            ));
        }
        let Ok(first) = Oid::from_hex(format!("{prefix:0<40}").as_bytes()) else {
            return Ok(Vec::new());
        };
        let mut found = Vec::new();
        for pack in &self.packs {
            for i in pack.index.first(&name(&first))?..pack.index.len() {
                let oid = Oid::Sha1(pack.index.name(i)?);
                if found.len() >= MAX_NAMES || !oid.to_string().starts_with(&prefix) {
                    break;
                }
                found.push(oid);
            }
        }
        let (dir, rest) = prefix.split_at(2);
        let folder = self.git_dir.join("objects").join(dir);
        no_link(&folder)?;
        for entry in listing(&folder)? {
            let entry = entry?.file_name();
            let Some(file) = entry.to_str().filter(|f| f.starts_with(rest)) else {
                continue;
            };
            if let Ok(oid) = Oid::from_hex(format!("{dir}{file}").as_bytes()) {
                found.push(oid);
            }
        }
        found.sort();
        found.dedup();
        found.truncate(MAX_NAMES);
        Ok(found)
    }

    fn job<'a>(&self, w: &'a dyn Watch) -> Job<'a> {
        // One object is made at a time from one base, so each may take half the budget. Then only objects over 16 MiB
        // need storage to be read.
        let limits = Limits::default();
        let in_memory = limits.held / 2 - 1024;
        Job::new(
            &self.git_dir.join("objects/pack"),
            Limits {
                in_memory,
                ..limits
            },
            w,
        )
    }

    fn find(&self, oid: &Oid) -> Result<Option<Found<'_>>> {
        let last = self.last.load(Ordering::Relaxed);
        for n in 0..self.packs.len() {
            let i = (last + n) % self.packs.len();
            if let Some(off) = self.packs[i].index.find(&name(oid))? {
                self.last.store(i, Ordering::Relaxed);
                return Ok(Some(Found::Packed(&self.packs[i], off)));
            }
        }
        let path = loose_path(&self.git_dir, oid);
        path.parent().map_or(Ok(()), no_link)?;
        match open_plain(&path) {
            Ok(file) => Ok(Some(Found::Loose(file))),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    fn locate(&self, oid: &Oid) -> Result<Found<'_>> {
        self.find(oid)?.ok_or(if self.damaged {
            Error::Bad("an object is missing, and a pack's index is damaged")
        } else {
            Error::Missing(*oid)
        })
    }

    fn emit(&self, oid: &Oid, max: u64, out: &mut dyn Write, w: &dyn Watch) -> Result<(Kind, u64)> {
        let job = self.job(w);
        let heap = Heap::new(&job);
        let mut maker = Maker::new(&heap);
        job.finish((|| {
            let small = |size| {
                if size > max {
                    Err(Error::TooLarge { size })
                } else {
                    Ok(())
                }
            };
            let (kind, size, made) = match self.locate(oid)? {
                Found::Loose(file) => {
                    let head = loose_header(&file, &mut maker)?;
                    small(head.size)?;
                    (head.kind, head.size, loose(&file, &head, out, &mut maker)?)
                }
                Found::Packed(pack, off) => {
                    let chain = pack.chain(off, &mut maker)?;
                    small(chain.size)?;
                    (chain.kind, chain.size, pack.make(chain, out, &mut maker)?)
                }
            };
            if made != *oid {
                return Err(Error::Bad(
                    "an object in the repository does not match its name",
                ));
            }
            Ok((kind, size))
        })())
    }
}

/// The way from an object to the whole one its deltas start from.
struct Chain {
    /// Where the data of each delta is, the object's own first.
    deltas: Rows<8>,
    /// The whole object's data and size.
    data: u64,
    base_size: u64,
    kind: Kind,
    /// The size of the object at the end of it all.
    size: u64,
}

impl Pack {
    fn file(&self) -> Result<&File> {
        if let Some(f) = self.file.get() {
            return Ok(f);
        }
        let opened = open_plain(&self.path)?;
        Ok(self.file.get_or_init(|| opened))
    }

    fn chain(&self, mut off: u64, maker: &mut Maker) -> Result<Chain> {
        let job = maker.heap.job;
        let file = self.file()?;
        let mut deltas = Rows::new(1 << 16);
        let mut size = None;
        loop {
            job.check()?;
            let (entry, data) = Entry::read(file, off)?;
            off = match entry.form {
                Form::Whole(kind) => {
                    let size = size.unwrap_or(entry.size);
                    return Ok(Chain {
                        deltas,
                        data,
                        base_size: entry.size,
                        kind,
                        size,
                    });
                }
                Form::AtOffset(base) => base,
                Form::Named(name) => self
                    .index
                    .find(&name)?
                    .ok_or(Error::Bad("the pack holds a delta whose base is missing"))?,
            };
            // Bases found by name can lead round in a circle.
            if deltas.len() >= self.index.len().into() {
                return Err(Error::Bad(
                    "the pack holds deltas that are based on each other",
                ));
            }
            deltas.push(data.to_be_bytes(), job)?;
            if size.is_none() {
                size = Some(maker.result_size(file, data)?);
            }
        }
    }

    /// Makes the object and answers its name.
    fn make(&self, mut chain: Chain, out: &mut dyn Write, maker: &mut Maker) -> Result<Oid> {
        let file = self.file()?;
        let kind = chain.kind;
        let mut out = Some(out);
        // Only the last object goes out, and only its name matters.
        let mut target = |last: bool| match out.take_if(|_| last) {
            Some(out) => Target::Write(out),
            None => Target::Keep,
        };
        let mut last = chain.deltas.len() == 0;
        let (mut base, mut oid) =
            maker.whole(file, chain.data, kind, chain.base_size, target(last), last)?;
        while let (Some(content), Some(data)) = (base.take(), chain.deltas.pop()?) {
            last = chain.deltas.len() == 0;
            let made = maker.delta(
                file,
                u64::from_be_bytes(data),
                &content,
                kind,
                target(last),
                last,
            )?;
            maker.heap.free(content)?;
            (base, oid) = made;
        }
        oid.ok_or(Error::Bad("the pack is damaged"))
    }
}

struct LooseHeader {
    kind: Kind,
    size: u64,
    /// How many inflated bytes it takes.
    len: usize,
}

/// `blob 123` and a zero byte.
fn loose_header(file: &File, maker: &mut Maker) -> Result<LooseHeader> {
    const BAD: Error = Error::Bad("a loose object is damaged");
    let mut head = Vec::new();
    maker.inflater.read(file, 0, maker.heap.job, |b| {
        head.extend_from_slice(&b[..b.len().min(32 - head.len())]);
        Ok(head.len() < 32 && !head.contains(&0))
    })?;
    let len = head.iter().position(|&b| b == 0).ok_or(BAD)?;
    let space = head
        .iter()
        .position(|&b| b == b' ')
        .filter(|&s| s < len)
        .ok_or(BAD)?;
    let digits = &head[space + 1..len];
    let kind = Kind::from_name(&head[..space]).ok_or(BAD)?;
    if digits.is_empty() || !digits.iter().all(u8::is_ascii_digit) {
        return Err(BAD);
    }
    let size = std::str::from_utf8(digits)
        .ok()
        .and_then(|d| d.parse().ok())
        .ok_or(BAD)?;
    Ok(LooseHeader {
        kind,
        size,
        len: len + 1,
    })
}

/// Writes a loose object's contents and answers its name.
fn loose(file: &File, head: &LooseHeader, out: &mut dyn Write, maker: &mut Maker) -> Result<Oid> {
    let hash = Hash::object(head.kind, head.size);
    let mut sink = Sink::new(maker.heap, head.size, Target::Write(out), Some(hash));
    let mut skip = head.len;
    maker.inflater.read(file, 0, maker.heap.job, |b| {
        let now = skip.min(b.len());
        skip -= now;
        sink.put(&b[now..])?;
        Ok(true)
    })?;
    sink.done()?
        .1
        .ok_or(Error::Bad("a loose object is damaged"))
}

/// The entries of a folder; none if it does not exist.
fn listing(dir: &Path) -> Result<impl Iterator<Item = io::Result<fs::DirEntry>>> {
    match fs::read_dir(dir) {
        Ok(entries) => Ok(Some(entries).into_iter().flatten()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None.into_iter().flatten()),
        Err(e) => Err(e.into()),
    }
}

fn name(oid: &Oid) -> [u8; 20] {
    crate::table::field(oid.as_slice())
}

pub(crate) fn loose_path(git_dir: &Path, oid: &Oid) -> PathBuf {
    let hex = oid.to_string();
    git_dir.join("objects").join(&hex[..2]).join(&hex[2..])
}
