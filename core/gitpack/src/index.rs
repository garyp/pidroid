//! Pack index files, version 2 (gitformat-pack(5)).

use std::fs::File;
use std::io::{BufWriter, Write};
use std::os::unix::fs::FileExt;
use std::path::Path;

use crate::files::{open_plain, Job};
use crate::hash::Hash;
use crate::table::{field, Object, Rows, OBJECT};
use crate::{Error, Oid, Result, CHUNK};

const MAGIC: &[u8; 8] = b"\xfftOc\0\0\0\x02";
/// Where the names start: after the magic and the counts by first byte.
const NAMES: u64 = 8 + 256 * 4;
/// In the table of offsets, marks a place in the table of 8-byte ones.
const LARGE: u32 = 1 << 31;

/// Writes the index of a pack with these objects, sorted by name.
pub(crate) fn write(objects: &Rows<OBJECT>, pack_sum: &Oid, file: &File, job: &Job) -> Result<()> {
    let mut out = Out {
        file: BufWriter::with_capacity(CHUNK, file),
        hash: Hash::new(),
        job,
    };
    let mut counts = [0u32; 256];
    objects.each(job, |r| {
        counts[usize::from(r[0])] += 1;
        Ok(())
    })?;
    out.put(MAGIC)?;
    let mut sum = 0;
    for n in counts {
        sum += n;
        out.put(&sum.to_be_bytes())?;
    }
    objects.each(job, |r| out.put(&Object::from_row(&r).oid))?;
    objects.each(job, |r| out.put(&Object::from_row(&r).crc.to_be_bytes()))?;
    let mut large = 0;
    objects.each(job, |r| {
        let off = match Object::from_row(&r).off {
            off if off < LARGE.into() => off as u32,
            _ => {
                large += 1;
                LARGE | (large - 1)
            }
        };
        out.put(&off.to_be_bytes())
    })?;
    if large > 0 {
        objects.each(job, |r| match Object::from_row(&r).off {
            off if off < LARGE.into() => Ok(()),
            off => out.put(&off.to_be_bytes()),
        })?;
    }
    out.put(pack_sum.as_slice())?;
    let Out { mut file, hash, .. } = out;
    file.write_all(hash.done()?.as_slice())?;
    file.flush()?;
    Ok(())
}

struct Out<'a> {
    file: BufWriter<&'a File>,
    hash: Hash,
    job: &'a Job<'a>,
}

impl Out<'_> {
    fn put(&mut self, b: &[u8]) -> Result<()> {
        self.job.writing(b.len())?;
        self.hash.update(b);
        Ok(self.file.write_all(b)?)
    }
}

/// An index on disk. Only the counts by first byte are in memory.
pub(crate) struct Index {
    file: File,
    counts: Box<[u32; 256]>,
    large: u64,
}

const DAMAGED: Error = Error::Bad("a pack's index is damaged");

impl Index {
    pub fn open(path: &Path) -> Result<Self> {
        let file = open_plain(path)?;
        let len = file.metadata()?.len();
        let mut head = [0; NAMES as usize];
        if len < NAMES {
            return Err(DAMAGED);
        }
        file.read_exact_at(&mut head, 0)?;
        let mut counts = Box::new([0; 256]);
        for (n, b) in counts.iter_mut().zip(head[8..].chunks(4)) {
            *n = u32::from_be_bytes(field(b));
        }
        // The tables of 28 bytes an object, the large offsets, and two checksums.
        let large = len.checked_sub(NAMES + u64::from(counts[255]) * 28 + 40);
        match large {
            Some(n) if n % 8 == 0 && head[..8] == *MAGIC && counts.is_sorted() => Ok(Index {
                file,
                counts,
                large: n / 8,
            }),
            _ => Err(DAMAGED),
        }
    }

    pub fn len(&self) -> u32 {
        self.counts[255]
    }

    pub fn name(&self, i: u32) -> Result<[u8; 20]> {
        let mut name = [0; 20];
        self.file
            .read_exact_at(&mut name, NAMES + u64::from(i) * 20)?;
        Ok(name)
    }

    /// The first object whose name is not before `name`.
    pub fn first(&self, name: &[u8; 20]) -> Result<u32> {
        let b = usize::from(name[0]);
        let mut from = if b == 0 { 0 } else { self.counts[b - 1] };
        let mut to = self.counts[b];
        while from < to {
            let mid = from + (to - from) / 2;
            if self.name(mid)? < *name {
                from = mid + 1;
            } else {
                to = mid;
            }
        }
        Ok(from)
    }

    /// The offset of the object in the pack.
    pub fn find(&self, name: &[u8; 20]) -> Result<Option<u64>> {
        let i = self.first(name)?;
        if i == self.len() || self.name(i)? != *name {
            return Ok(None);
        }
        let n = u64::from(self.len());
        let mut b = [0; 4];
        self.file
            .read_exact_at(&mut b, NAMES + n * 24 + u64::from(i) * 4)?;
        let off = u32::from_be_bytes(b);
        if off < LARGE {
            return Ok(Some(off.into()));
        }
        let at = u64::from(off - LARGE);
        if at >= self.large {
            return Err(DAMAGED);
        }
        let mut b = [0; 8];
        self.file.read_exact_at(&mut b, NAMES + n * 28 + at * 8)?;
        Ok(Some(u64::from_be_bytes(b)))
    }
}

#[cfg(test)]
mod tests {
    use std::process::{Command, Stdio};

    use super::*;
    use crate::table::NONE;
    use crate::{Limits, Phase, Watch};

    struct Quiet;
    impl Watch for Quiet {
        fn stopped(&self) -> bool {
            false
        }
        fn progress(&self, _: Phase, _: u64, _: Option<u64>) {}
    }

    /// Writes an index of objects with these offsets and answers its path and the names.
    fn index(
        dir: &Path,
        offsets: &[u64],
        limit: usize,
    ) -> (std::path::PathBuf, Vec<([u8; 20], u64, u32)>) {
        let job = Job::new(dir, Limits::default(), &Quiet);
        let mut rows = Rows::new(limit);
        let mut all = Vec::new();
        for (i, &off) in offsets.iter().enumerate() {
            let mut h = Hash::new();
            h.update(&i.to_be_bytes());
            let oid = field(h.done().unwrap().as_slice());
            let crc = i as u32 * 7;
            rows.push(
                Object {
                    oid,
                    off,
                    unresolved: false,
                    crc,
                    child: NONE,
                    sibling: NONE,
                }
                .to_row(),
                &job,
            )
            .unwrap();
            all.push((oid, off, crc));
        }
        rows.sort(&job).unwrap();
        all.sort();
        let path = dir.join(format!("{limit}.idx"));
        let file = File::create(&path).unwrap();
        write(&rows, &Oid::null(gix_hash::Kind::Sha1), &file, &job).unwrap();
        (path, all)
    }

    #[test]
    fn offsets_past_2_gib_are_read_by_git_and_by_us() {
        let dir = tempfile::tempdir().unwrap();
        let offsets = [12, (1 << 31) - 1, 1 << 31, (1 << 32) + 5, 1 << 40, 99];
        let (path, all) = index(dir.path(), &offsets, 100);
        let shown = Command::new("git")
            .arg("show-index")
            .stdin(File::open(&path).unwrap())
            .output()
            .unwrap();
        let want: String = all
            .iter()
            .map(|(oid, off, crc)| format!("{off} {} ({crc:08x})\n", Oid::Sha1(*oid)))
            .collect();
        assert_eq!(String::from_utf8(shown.stdout).unwrap(), want);
        let read = Index::open(&path).unwrap();
        for (oid, off, _) in &all {
            assert_eq!(read.find(oid).unwrap(), Some(*off));
        }
        assert_eq!(read.find(&[0; 20]).unwrap(), None);
        assert_eq!(read.find(&[255; 20]).unwrap(), None);
    }

    #[test]
    fn a_table_in_a_file_writes_the_same_index() {
        let dir = tempfile::tempdir().unwrap();
        let offsets: Vec<u64> = (0..5000).map(|i| 12 + i * 1_000_003).collect();
        let (in_memory, _) = index(dir.path(), &offsets, 10_000);
        for limit in [1, 10, 4999] {
            let (in_file, _) = index(dir.path(), &offsets, limit);
            assert!(
                std::fs::read(&in_memory).unwrap() == std::fs::read(in_file).unwrap(),
                "limit {limit}"
            );
        }
    }

    #[test]
    fn an_empty_pack_gets_the_index_git_writes() {
        let dir = tempfile::tempdir().unwrap();
        let mut pack = b"PACK\0\0\0\x02\0\0\0\0".to_vec();
        let mut h = Hash::new();
        h.update(&pack);
        let sum = h.done().unwrap();
        pack.extend_from_slice(sum.as_slice());
        std::fs::write(dir.path().join("a.pack"), pack).unwrap();
        let git = Command::new("git")
            .args(["index-pack", "a.pack"])
            .current_dir(&dir)
            .stdout(Stdio::null())
            .status();
        assert!(git.unwrap().success());
        let job = Job::new(dir.path(), Limits::default(), &Quiet);
        let ours = dir.path().join("ours.idx");
        write(&Rows::new(1), &sum, &File::create(&ours).unwrap(), &job).unwrap();
        assert_eq!(
            std::fs::read(ours).unwrap(),
            std::fs::read(dir.path().join("a.idx")).unwrap()
        );
    }

    #[test]
    fn damaged_indexes_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let (path, _) = index(dir.path(), &[12, 1 << 33], 10);
        let good = std::fs::read(&path).unwrap();
        for len in [0, 8, 1031, good.len() - 1, good.len() - 8] {
            std::fs::write(&path, &good[..len]).unwrap();
            // Eight bytes less is an index without its large offset, which only a lookup can tell.
            let r = Index::open(&path).and_then(|i| {
                let mut name = [0; 20];
                for n in 0..i.len() {
                    name = i.name(n)?;
                    i.find(&name)?;
                }
                i.find(&name)
            });
            assert!(matches!(r, Err(Error::Bad(_))), "{len}: {r:?}");
        }
        let mut unsorted = good.clone();
        unsorted[8] = 1;
        std::fs::write(&path, unsorted).unwrap();
        assert!(matches!(Index::open(&path), Err(Error::Bad(_))));
    }
}
