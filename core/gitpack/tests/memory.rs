//! The memory of the whole process while it receives packs that are far larger. One test, because the peak it reads
//! covers everything the process did.

mod common;

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::time::Instant;

use common::*;
use flate2::Compression;
use gitpack::{hash_file, Limits, Store};

const MIB: u64 = 1 << 20;
const MOST: u64 = 80;

/// The most memory this process has had, in MiB.
fn peak() -> u64 {
    let status = fs::read_to_string("/proc/self/status").unwrap();
    let line = status.lines().find(|l| l.starts_with("VmHWM:")).unwrap();
    line.split_whitespace()
        .nth(1)
        .unwrap()
        .parse::<u64>()
        .unwrap()
        / 1024
}

#[test]
fn receiving_and_reading_stay_within_80_mib() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("p");
    let receive = |pack: File, what: &str| {
        let start = Instant::now();
        let r =
            gitpack::receive(pack, dir.path(), &Limits::default(), &Watcher::default()).unwrap();
        println!(
            "{what}: {} objects in {:.1?}, peak {} MiB",
            r.objects,
            start.elapsed(),
            peak()
        );
        assert!(peak() < MOST, "{what}: {} MiB", peak());
        r
    };
    /// Counts what it is given.
    struct Count(u64);
    impl Write for Count {
        fn write(&mut self, b: &[u8]) -> io::Result<usize> {
            self.0 += b.len() as u64;
            Ok(b.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let read_all = |r: &gitpack::Received, what: &str| {
        let store = Store::open(dir.path()).unwrap();
        for line in entries(&fs::read(pack_path(dir.path(), r).with_extension("idx")).unwrap()) {
            let id = gitpack::Oid::from_hex(line.split(' ').nth(1).unwrap().as_bytes()).unwrap();
            let mut out = Count(0);
            let (_, size) = store.write_to(&id, &mut out, &Watcher::default()).unwrap();
            assert_eq!(out.0, size);
        }
        println!("{what}, read: peak {} MiB", peak());
        assert!(peak() < MOST, "{what}, read: {} MiB", peak());
        fs::remove_dir_all(dir.path().join("objects")).unwrap();
    };

    let mut w = PackWriter::new(&path, 1);
    w.big_blob(300 * MIB, Compression::none(), Noise(1).take(300 * MIB));
    let r = receive(w.finish(), "one file of 300 MiB");
    read_all(&r, "one file of 300 MiB");

    // Six versions of a file of 193 MB, each with a change in the middle of the one before.
    let size = 191_500_000u32;
    let mut w = PackWriter::new(&path, 6);
    let mut at = w.big_blob(
        size.into(),
        Compression::fast(),
        Hex(Noise(2)).take(size.into()),
    );
    for i in 1..6u8 {
        let mut d = Delta::new(size.into(), size.into());
        let middle = u32::from(i) * 30_000_000;
        let mut from = 0;
        while from < size {
            let end = if from < middle { middle } else { size };
            let n = (end - from).min(0xff_ffff);
            d = d.copy(from, n);
            from += n;
            if from == middle {
                d = d.insert(&[i; 100]);
                from += 100;
            }
        }
        at = w.delta_at(at, &d.0);
    }
    let r = receive(w.finish(), "six versions of 193 MB");
    read_all(&r, "six versions of 193 MB");

    // The largest objects that are kept in memory, in a tree that branches at each level. The order of the two deltas
    // decides which is worked on first, and so whether the bases have to be held.
    for (leaf_first, levels) in [(true, 1500), (false, 300)] {
        let mut w = PackWriter::new(&path, 2 * levels + 1);
        let len = MIB as usize - 1500;
        let mut at = w.blob(&vec![0; len]);
        for i in 0..levels as usize {
            let (leaf, deeper) = (
                Delta::append(len + i, b"l").0,
                Delta::append(len + i, b"d").0,
            );
            let base = at;
            if leaf_first {
                w.delta_at(base, &leaf);
            }
            at = w.delta_at(base, &deeper);
            if !leaf_first {
                w.delta_at(base, &leaf);
            }
        }
        receive(w.finish(), "a branching tree");
        fs::remove_dir_all(dir.path().join("objects")).unwrap();
    }

    // Tiny objects in a tree as deep as the pack is long, where what is kept for each counts.
    let levels = 500_000;
    let mut w = PackWriter::new(&path, 2 * levels + 1);
    let mut at = w.blob(b"basebase");
    for i in 0..levels {
        let d = |n: u32| Delta::new(8, 8).copy(0, 4).insert(&n.to_le_bytes()).0;
        let base = at;
        w.delta_at(base, &d(2 * i));
        at = w.delta_at(base, &d(2 * i + 1));
    }
    receive(w.finish(), "a deep tree of tiny objects");
    fs::remove_dir_all(dir.path().join("objects")).unwrap();

    // The same object over and over: no way of dividing the table by name splits it.
    let mut w = PackWriter::new(&path, 1_500_000);
    let entry = [&[BLOB << 4 | 1][..], &deflate(b"x")].concat();
    for _ in 0..1_500_000 {
        w.raw(&entry);
    }
    receive(w.finish(), "1,500,000 repeats");
    fs::remove_dir_all(dir.path().join("objects")).unwrap();

    io::copy(
        &mut Noise(3).take(100 * MIB),
        &mut File::create(&path).unwrap(),
    )
    .unwrap();
    hash_file(&path, Some(dir.path()), &Watcher::default()).unwrap();
    println!("storing a file of 100 MiB: peak {} MiB", peak());
    assert!(peak() < MOST);
}

/// Text that compresses to half.
struct Hex(Noise);
impl Read for Hex {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        for part in buf.chunks_mut(16) {
            let mut n = self.0.next();
            for b in part {
                *b = b"0123456789abcde\n"[(n & 15) as usize];
                n >>= 4;
            }
        }
        Ok(buf.len())
    }
}
