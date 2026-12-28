//! What the tests share: a watcher, a pack writer that can lie, and git itself.
#![allow(dead_code)]

use std::fs::{self, File};
use std::io::{self, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use flate2::write::ZlibEncoder;
use flate2::Compression;
use gitpack::{Limits, Oid, Phase, Received, Watch};
use sha1::{Digest, Sha1};

/// Stops or runs out of storage at the call it is told to, and remembers what it was told.
#[derive(Default)]
pub struct Watcher {
    /// Answers "stop" from this call on.
    pub stop_at: Option<u64>,
    /// Reports nothing free from this call on.
    pub full_at: Option<u64>,
    pub stop_calls: AtomicU64,
    pub free_calls: AtomicU64,
    pub phases: Mutex<Vec<(Phase, u64, Option<u64>)>>,
    pub lines: Mutex<Vec<String>>,
}

impl Watch for Watcher {
    fn stopped(&self) -> bool {
        let n = self.stop_calls.fetch_add(1, Ordering::Relaxed);
        self.stop_at.is_some_and(|at| n >= at)
    }

    fn progress(&self, phase: Phase, done: u64, total: Option<u64>) {
        let mut phases = self.phases.lock().unwrap();
        match phases.last_mut() {
            Some(last) if last.0 == phase => {
                assert!(done >= last.1, "progress goes back");
                *last = (phase, done, total);
            }
            _ => phases.push((phase, done, total)),
        }
    }

    fn message(&self, line: &str) {
        self.lines.lock().unwrap().push(line.to_owned());
    }

    fn free_space(&self, _: &Path) -> io::Result<u64> {
        let n = self.free_calls.fetch_add(1, Ordering::Relaxed);
        Ok(if self.full_at.is_some_and(|at| n >= at) {
            1234
        } else {
            1 << 40
        })
    }
}

/// Limits that send almost everything to files.
pub fn tight() -> Limits {
    Limits {
        held: 4096,
        in_memory: 1000,
        table: 10,
        ..Limits::default()
    }
}

pub fn receive(pack: &[u8], git_dir: &Path, l: &Limits) -> Result<Received, gitpack::Error> {
    gitpack::receive(pack, git_dir, l, &Watcher::default())
}

/// Every file under `objects`, by its path there.
pub fn object_files(git_dir: &Path) -> Vec<String> {
    fn walk(dir: &Path, base: &Path, out: &mut Vec<String>) {
        for e in fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                walk(&p, base, out);
            } else {
                out.push(p.strip_prefix(base).unwrap().to_str().unwrap().to_owned());
            }
        }
    }
    let mut out = Vec::new();
    let base = git_dir.join("objects");
    if base.exists() {
        walk(&base, &base, &mut out);
    }
    out.sort();
    out
}

pub fn pack_path(git_dir: &Path, r: &Received) -> PathBuf {
    git_dir.join(format!("objects/pack/pack-{}.pack", r.pack.unwrap()))
}

/// Runs git without the machine's configuration.
pub fn git(dir: &Path, args: &[&str], input: &[u8]) -> Result<Vec<u8>, String> {
    let mut child = Command::new("git")
        .current_dir(dir)
        .args(["-c", "gc.auto=0", "-c", "pack.threads=1"])
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .envs([
            ("GIT_AUTHOR_NAME", "a"),
            ("GIT_AUTHOR_EMAIL", "a@example.com"),
        ])
        .envs([
            ("GIT_COMMITTER_NAME", "a"),
            ("GIT_COMMITTER_EMAIL", "a@example.com"),
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("git is installed");
    let mut stdin = child.stdin.take().unwrap();
    let out = std::thread::scope(|s| {
        // git can stop reading before the end of a bad pack.
        s.spawn(move || stdin.write_all(input));
        child.wait_with_output().unwrap()
    });
    if out.status.success() {
        Ok(out.stdout)
    } else {
        Err(String::from_utf8_lossy(&out.stderr).into_owned())
    }
}

/// The index `git index-pack` writes for a pack, or why it refuses it.
pub fn git_index(pack: &Path) -> Result<Vec<u8>, String> {
    let dir = tempfile::tempdir().unwrap();
    let idx = dir.path().join("out.idx");
    git(
        dir.path(),
        &[
            "index-pack",
            "-o",
            idx.to_str().unwrap(),
            pack.to_str().unwrap(),
        ],
        b"",
    )?;
    Ok(fs::read(idx).unwrap())
}

/// An index's entries, sorted: repeated objects have no fixed order.
pub fn entries(idx: &[u8]) -> Vec<String> {
    let dir = tempfile::tempdir().unwrap();
    let out = String::from_utf8(git(dir.path(), &["show-index"], idx).unwrap()).unwrap();
    let mut lines: Vec<String> = out.lines().map(str::to_owned).collect();
    lines.sort();
    lines
}

pub fn oid(kind: &str, data: &[u8]) -> [u8; 20] {
    let mut h = Sha1::new();
    h.update(format!("{kind} {}\0", data.len()));
    h.update(data);
    h.finalize().into()
}

pub fn blob_id(data: &[u8]) -> Oid {
    Oid::Sha1(oid("blob", data))
}

pub fn deflate(data: &[u8]) -> Vec<u8> {
    let mut z = ZlibEncoder::new(Vec::new(), Compression::fast());
    z.write_all(data).unwrap();
    z.finish().unwrap()
}

pub const BLOB: u8 = 3;
pub const OFS: u8 = 6;
pub const REF: u8 = 7;

/// Writes a pack to a file, entry by entry. It checks nothing, so it can write any lie.
pub struct PackWriter {
    out: BufWriter<File>,
    pos: u64,
}

impl PackWriter {
    pub fn new(path: &Path, count: u32) -> Self {
        let file = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(path)
            .unwrap();
        let mut w = PackWriter {
            out: BufWriter::new(file),
            pos: 0,
        };
        w.raw(b"PACK\0\0\0\x02");
        w.raw(&count.to_be_bytes());
        w
    }

    pub fn raw(&mut self, b: &[u8]) {
        self.out.write_all(b).unwrap();
        self.pos += b.len() as u64;
    }

    pub fn head(&mut self, kind: u8, mut size: u64) -> u64 {
        let at = self.pos;
        let mut c = kind << 4 | (size & 15) as u8;
        size >>= 4;
        while size > 0 {
            self.raw(&[c | 128]);
            c = (size & 127) as u8;
            size >>= 7;
        }
        self.raw(&[c]);
        at
    }

    pub fn blob(&mut self, data: &[u8]) -> u64 {
        let at = self.head(BLOB, data.len() as u64);
        self.raw(&deflate(data));
        at
    }

    /// A blob too large to have in memory.
    pub fn big_blob(&mut self, size: u64, level: Compression, mut data: impl Read) -> u64 {
        let at = self.head(BLOB, size);
        let mut z = ZlibEncoder::new(&mut self.out, level);
        assert_eq!(io::copy(&mut data, &mut z).unwrap(), size);
        z.try_finish().unwrap();
        self.pos += z.total_out();
        at
    }

    /// The distance to a base, as an entry gives it.
    pub fn distance(&mut self, mut back: u64) {
        let mut b = vec![(back & 127) as u8];
        back >>= 7;
        while back > 0 {
            back -= 1;
            b.push((back & 127) as u8 | 128);
            back >>= 7;
        }
        b.reverse();
        self.raw(&b);
    }

    pub fn delta_at(&mut self, base: u64, delta: &[u8]) -> u64 {
        let at = self.head(OFS, delta.len() as u64);
        self.distance(at.wrapping_sub(base));
        self.raw(&deflate(delta));
        at
    }

    pub fn delta_of(&mut self, base: &[u8; 20], delta: &[u8]) -> u64 {
        let at = self.head(REF, delta.len() as u64);
        self.raw(base);
        self.raw(&deflate(delta));
        at
    }

    /// Adds the checksum and answers the file, at its start.
    pub fn finish(self) -> File {
        let mut file = self.out.into_inner().unwrap();
        file.seek(SeekFrom::Start(0)).unwrap();
        let mut h = Sha1::new();
        let mut buf = vec![0; 1 << 16];
        loop {
            match file.read(&mut buf).unwrap() {
                0 => break,
                n => h.update(&buf[..n]),
            }
        }
        file.write_all(&h.finalize()).unwrap();
        file.seek(SeekFrom::Start(0)).unwrap();
        file
    }

    pub fn bytes(self) -> Vec<u8> {
        let mut out = Vec::new();
        self.finish().read_to_end(&mut out).unwrap();
        out
    }
}

/// Puts the right checksum on a damaged pack.
pub fn seal(pack: &mut Vec<u8>) {
    let sum = Sha1::digest(&*pack);
    pack.extend_from_slice(&sum);
}

pub fn varint(mut n: u64) -> Vec<u8> {
    let mut out = Vec::new();
    while n > 127 {
        out.push(n as u8 | 128);
        n >>= 7;
    }
    out.push(n as u8);
    out
}

pub struct Delta(pub Vec<u8>);

impl Delta {
    pub fn new(base: u64, result: u64) -> Self {
        let mut d = varint(base);
        d.extend(varint(result));
        Delta(d)
    }

    /// Copies up to 0xffffff bytes.
    pub fn copy(mut self, off: u32, len: u32) -> Self {
        let mut op = vec![0x80];
        for (i, b) in off
            .to_le_bytes()
            .into_iter()
            .chain(len.to_le_bytes()[..3].iter().copied())
            .enumerate()
        {
            if b != 0 {
                op[0] |= 1 << i;
                op.push(b);
            }
        }
        self.0.extend(op);
        self
    }

    pub fn insert(mut self, b: &[u8]) -> Self {
        for part in b.chunks(127) {
            self.0.push(part.len() as u8);
            self.0.extend_from_slice(part);
        }
        self
    }

    /// The whole base of `len` bytes, with `more` after it.
    pub fn append(len: usize, more: &[u8]) -> Self {
        let mut d = Delta::new(len as u64, (len + more.len()) as u64);
        let mut at = 0;
        while at < len {
            let n = (len - at).min(0xff_ffff);
            d = d.copy(at as u32, n as u32);
            at += n;
        }
        d.insert(more)
    }
}

/// Bytes that do not compress, the same for the same seed.
pub struct Noise(pub u64);

impl Noise {
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ z >> 30).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ z >> 27).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ z >> 31
    }

    pub fn data(&mut self, n: usize) -> Vec<u8> {
        let mut v = vec![0; n];
        self.read_exact(&mut v).unwrap();
        v
    }
}

impl Read for Noise {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        for part in buf.chunks_mut(8) {
            let b = self.next().to_le_bytes();
            part.copy_from_slice(&b[..part.len()]);
        }
        Ok(buf.len())
    }
}

/// A pack in side-band packets of at most `size` bytes of data, after `preamble`.
pub fn side_band(preamble: &[u8], pack: &[u8], size: usize) -> Vec<u8> {
    let mut out = preamble.to_vec();
    for part in pack.chunks(size) {
        out.extend(packet(&[&[1], part].concat()));
    }
    out.extend(b"0000");
    out
}

pub fn packet(data: &[u8]) -> Vec<u8> {
    [format!("{:04x}", data.len() + 4).as_bytes(), data].concat()
}
