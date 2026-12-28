//! Object names, and files hashed and stored as blobs.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::Path;

use flate2::write::ZlibEncoder;
use flate2::Compression;

use crate::files::{no_link, open_plain, Job};
use crate::store::loose_path;
use crate::{Error, Kind, Limits, Oid, Phase, Result, Store, Watch, CHUNK};

pub(crate) struct Hash(gix_hash::Hasher);

impl Hash {
    pub fn new() -> Self {
        Hash(gix_hash::hasher(gix_hash::Kind::Sha1))
    }

    /// The hash of an object, with its header already in.
    pub fn object(kind: Kind, size: u64) -> Self {
        let mut h = Self::new();
        h.update(format!("{} {size}\0", kind.name()).as_bytes());
        h
    }

    pub fn update(&mut self, b: &[u8]) {
        self.0.update(b);
    }

    pub fn done(self) -> Result<Oid> {
        self.0
            .try_finalize()
            .map_err(|_| Error::Bad("the data carries a SHA-1 collision attack"))
    }
}

/// The name git gives the file's contents, and its size. With `store_in`, a repository's git folder, the contents are
/// also written there as a loose object, unless the repository has them.
pub fn hash_file(path: &Path, store_in: Option<&Path>, w: &dyn Watch) -> Result<(Oid, u64)> {
    let file = open_plain(path)?;
    let Some(git_dir) = store_in else {
        let job = Job::new(Path::new("."), Limits::default(), w);
        return pass(&file, &job, Phase::Hashing, &mut io::sink());
    };
    let packs = git_dir.join("objects/pack");
    fs::create_dir_all(&packs)?;
    let job = Job::new(&packs, Limits::default(), w);
    job.finish(store(path, &file, git_dir, &job))
}

fn store(path: &Path, file: &File, git_dir: &Path, job: &Job) -> Result<(Oid, u64)> {
    // The name comes first: compressing takes far longer than hashing, and a file is often stored already.
    let named = pass(file, job, Phase::Hashing, &mut io::sink())?;
    if Store::open(git_dir)?.contains(&named.0)? {
        return Ok(named);
    }
    job.check_space()?;
    let temp = job.temp("object")?;
    let mut z = ZlibEncoder::new(
        Counted {
            file: &temp.file,
            job,
            failed: None,
        },
        Compression::default(),
    );
    let header = z
        .write_all(format!("blob {}\0", named.1).as_bytes())
        .map_err(Error::from);
    let again = header
        .and_then(|()| pass(&open_plain(path)?, job, Phase::Storing, &mut z))
        .and_then(|again| {
            z.try_finish()?;
            Ok(again)
        });
    // The encoder passes on only an I/O error, so the reason it stood for comes from the writer.
    if let Some(e) = z.get_mut().failed.take() {
        return Err(e);
    }
    if again? != named {
        return Err(CHANGED);
    }
    temp.file.sync_all()?;
    let to = loose_path(git_dir, &named.0);
    if let Some(dir) = to.parent() {
        fs::create_dir_all(dir)?;
        no_link(dir)?;
    }
    temp.keep(&to)?;
    Ok(named)
}

const CHANGED: Error = Error::Bad("the file changed while it was read");

/// Reads the whole file into the hash and `out`.
fn pass(mut file: &File, job: &Job, phase: Phase, out: &mut dyn Write) -> Result<(Oid, u64)> {
    let size = file.metadata()?.len();
    let mut hash = Hash::object(Kind::Blob, size);
    let mut buf = vec![0; CHUNK];
    let mut done = 0;
    loop {
        job.check()?;
        let n = match file.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e.into()),
        };
        hash.update(&buf[..n]);
        out.write_all(&buf[..n])?;
        done += n as u64;
        if done > size {
            return Err(CHANGED);
        }
        job.watch.progress(phase, done, Some(size));
    }
    if done != size {
        return Err(CHANGED);
    }
    Ok((hash.done()?, size))
}

/// Writes to the file while storage stays free.
struct Counted<'a> {
    file: &'a File,
    job: &'a Job<'a>,
    failed: Option<Error>,
}

impl Write for Counted<'_> {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        if let Err(e) = self.job.writing(b.len()) {
            self.failed = Some(e);
            return Err(io::Error::other("storage is full"));
        }
        self.file.write(b)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
