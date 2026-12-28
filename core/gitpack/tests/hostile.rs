//! Packs made to do harm. Each is refused or gets a valid index; none panics.

mod common;

use std::fs;
use std::io::{self, Read};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use common::*;
use flate2::Compression;
use gitpack::{Error, Limits, Phase, Store, Watch};
use proptest::prelude::*;

/// Writes a pack of `count` entries.
fn pack(count: u32, f: impl FnOnce(&mut PackWriter)) -> Vec<u8> {
    let dir = tempfile::tempdir().unwrap();
    let mut w = PackWriter::new(&dir.path().join("p"), count);
    f(&mut w);
    w.bytes()
}

fn refused(pack: &[u8]) -> &'static str {
    let mut why = "";
    for l in [Limits::default(), tight()] {
        let dir = tempfile::tempdir().unwrap();
        match receive(pack, dir.path(), &l) {
            Err(Error::Bad(m)) => why = m,
            r => panic!("not refused: {r:?}"),
        }
        assert_eq!(object_files(dir.path()), [""; 0]);
    }
    why
}

/// The pack is taken, with the entries git finds in it.
fn like_git(pack: &[u8], l: &Limits) {
    let dir = tempfile::tempdir().unwrap();
    let path = pack_path(dir.path(), &receive(pack, dir.path(), l).unwrap());
    let ours = fs::read(path.with_extension("idx")).unwrap();
    assert_eq!(entries(&ours), entries(&git_index(&path).unwrap()));
}

#[test]
fn a_million_one_byte_copies() {
    let mut d = Delta::new(256, 1_000_000);
    for i in 0..1_000_000 {
        d = d.copy(i % 251, 1);
    }
    let p = pack(2, |w| {
        let base = w.blob(&Noise(1).data(256));
        w.delta_at(base, &d.0);
    });
    like_git(&p, &Limits::default());
    // The base is in a file.
    like_git(
        &p,
        &Limits {
            in_memory: 0,
            ..Limits::default()
        },
    );
}

#[test]
fn a_chain_of_300_000_deltas() {
    let d = |i: u32| {
        // As long as its base, with another number in it.
        Delta::new(8, 8).copy(0, 4).insert(&i.to_le_bytes()).0
    };
    let mut last = 0;
    let p = pack(300_001, |w| {
        last = w.blob(b"basebase");
        for i in 0..300_000 {
            last = w.delta_at(last, &d(i));
        }
    });
    let dir = tempfile::tempdir().unwrap();
    let got = receive(&p, dir.path(), &Limits::default()).unwrap();
    assert_eq!(got.objects, 300_001);
    let end = [b"base", &299_999u32.to_le_bytes()[..]].concat();
    let store = Store::open(dir.path()).unwrap();
    assert_eq!(
        store
            .read(&blob_id(&end), 8, &Watcher::default())
            .unwrap()
            .1,
        end
    );
    let w = Watcher {
        stop_at: Some(1000),
        ..Watcher::default()
    };
    assert!(matches!(
        store.read(&blob_id(&end), 8, &w),
        Err(Error::Stopped)
    ));
}

#[test]
fn a_tree_that_branches_at_every_level() {
    // A leaf before or after the delta that goes deeper, so that either order of work holds the bases.
    for leaf_first in [true, false] {
        let p = pack(601, |w| {
            let mut at = w.blob(&[0; 1000]);
            for i in 0..300 {
                let (leaf, deeper) = (
                    Delta::append(1000 + i, b"l").0,
                    Delta::append(1000 + i, b"d").0,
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
        });
        like_git(&p, &Limits::default());
        like_git(
            &p,
            &Limits {
                held: 10_000,
                table: 100,
                ..Limits::default()
            },
        );
        like_git(&p, &tight());
    }
}

#[test]
fn sizes_that_lie() {
    let data = b"twelve bytes";
    for size in [0, 11, 13, 1 << 20, 1 << 40, u64::MAX >> 1, u64::MAX] {
        refused(&pack(1, |w| {
            w.head(BLOB, size);
            w.raw(&deflate(data));
        }));
        // The size of the delta itself.
        refused(&pack(2, |w| {
            let base = w.blob(data);
            let at = w.head(OFS, size);
            w.distance(at - base);
            w.raw(&deflate(&Delta::append(12, b"more").0));
        }));
        // The size of what it makes, then of its base.
        for (from, to) in [(12, size), (size, 12)] {
            refused(&pack(2, |w| {
                let base = w.blob(data);
                w.delta_at(base, &Delta::new(from, to).copy(0, 12).0[..]);
            }));
        }
        // Again for an object that others need.
        refused(&pack(3, |w| {
            let base = w.blob(data);
            let next = w.delta_at(base, &Delta::new(12, size).copy(0, 12).0);
            w.delta_at(next, &Delta::append(12, b"x").0);
        }));
    }
    // More than 64 bits.
    refused(&pack(1, |w| {
        w.raw(&[0xbf]);
        w.raw(&[0xff; 9]);
        w.raw(&[1]);
        w.raw(&deflate(data));
    }));
}

#[test]
fn copies_past_the_base() {
    for (off, len) in [(0, 13), (12, 1), (5, 8), (u32::MAX, 0xff_ffff)] {
        let why = refused(&pack(2, |w| {
            let base = w.blob(b"twelve bytes");
            w.delta_at(base, &Delta::new(12, len.into()).copy(off, len).0);
        }));
        assert!(why.contains("past the end"), "{why}");
    }
}

#[test]
fn bases_that_are_not_earlier_objects() {
    let d = Delta::append(5, b"!").0;
    let missing = pack(2, |w| {
        w.blob(b"hello");
        w.delta_of(&[9; 20], &d);
    });
    assert!(refused(&missing).contains("missing"));
    // Two deltas against each other, by name.
    refused(&pack(2, |w| {
        w.delta_of(&oid("blob", b"a"), &d);
        w.delta_of(&oid("blob", b"b"), &d);
    }));
    // Itself, the pack's header, before the file, the middle of an entry, and far before the file.
    for back in [0u64, 5, 13, 200, u64::MAX >> 1] {
        refused(&pack(2, |w| {
            w.blob(b"hello");
            w.head(OFS, d.len() as u64);
            w.distance(back);
            w.raw(&deflate(&d));
        }));
    }
    // A distance of more than 64 bits.
    refused(&pack(2, |w| {
        w.blob(b"hello");
        w.head(OFS, d.len() as u64);
        w.raw(&[0xff; 12]);
        w.raw(&[1]);
        w.raw(&deflate(&d));
    }));
}

#[test]
fn a_base_that_comes_later_is_found_by_name() {
    let p = pack(2, |w| {
        w.delta_of(&oid("blob", b"hello"), &Delta::append(5, b"!").0);
        w.blob(b"hello");
    });
    like_git(&p, &Limits::default());
    like_git(&p, &tight());
}

#[test]
fn damaged_packs() {
    let good = pack(2, |w| {
        let base = w.blob(b"hello");
        w.delta_at(base, &Delta::append(5, b" there").0);
    });
    like_git(&good, &Limits::default());
    for len in 0..good.len() {
        refused(&good[..len]);
        let mut sealed = good[..len].to_vec();
        seal(&mut sealed);
        if len != good.len() - 20 {
            refused(&sealed);
        }
    }
    for bit in 0..8 {
        let mut p = good.clone();
        *p.last_mut().unwrap() ^= 1 << bit;
        assert!(refused(&p).contains("checksum"));
    }
    for (at, b) in [
        (0, b'X'),
        (7, 3),
        (7, 4),
        (11, 1),
        (11, 3),
        (8, 255),
        (12, 5 << 4),
        (12, 0),
    ] {
        let mut p = good[..good.len() - 20].to_vec();
        p[at] = b;
        seal(&mut p);
        refused(&p);
    }
    let mut most = good[..good.len() - 20].to_vec();
    most[8..12].copy_from_slice(&[255; 4]);
    seal(&mut most);
    refused(&most);
}

#[test]
fn an_object_that_expands_without_end_can_be_stopped() {
    // 2 GiB from 2 MB, then a delta of a few hundred KB that declares 1 TiB.
    let dir = tempfile::tempdir().unwrap();
    let mut w = PackWriter::new(&dir.path().join("p"), 2);
    let base = w.big_blob(2 << 30, Compression::fast(), io::repeat(0).take(2 << 30));
    let mut d = Delta::new(2 << 30, 1 << 40);
    for _ in 0..1 << 16 {
        d = d.copy(0, 0xff_ffff);
    }
    w.delta_at(base, &d.0);
    let pack = w.bytes();
    for stop_at in [100, 40_000] {
        let w = Watcher {
            stop_at: Some(stop_at),
            ..Watcher::default()
        };
        let e = gitpack::receive(&*pack, dir.path(), &Limits::default(), &w).unwrap_err();
        assert!(matches!(e, Error::Stopped));
        assert_eq!(object_files(dir.path()), [""; 0], "stopped at {stop_at}");
    }
    // Or it meets the storage check, when its base is written to a file.
    let w = Watcher {
        full_at: Some(3),
        ..Watcher::default()
    };
    let e = gitpack::receive(&*pack, dir.path(), &Limits::default(), &w).unwrap_err();
    assert!(matches!(e, Error::Full { free: 1234, .. }));
}

#[test]
fn looking_for_a_missing_base_can_be_stopped() {
    // Says stop once resolving starts, which looks up the free space for the second time.
    struct Resolving(AtomicU64);
    impl Watch for Resolving {
        fn stopped(&self) -> bool {
            self.0.load(Ordering::Relaxed) >= 2
        }
        fn progress(&self, _: Phase, _: u64, _: Option<u64>) {}
        fn free_space(&self, _: &Path) -> io::Result<u64> {
            self.0.fetch_add(1, Ordering::Relaxed);
            Ok(1 << 40)
        }
    }
    let p = pack(1001, |w| {
        for i in 0..1000u32 {
            w.blob(&i.to_le_bytes());
        }
        w.delta_of(&[9; 20], &Delta::append(4, b"!").0);
    });
    let dir = tempfile::tempdir().unwrap();
    let w = Resolving(AtomicU64::new(0));
    let e = gitpack::receive(&*p, dir.path(), &Limits::default(), &w).unwrap_err();
    assert!(matches!(e, Error::Stopped), "{e:?}");
}

/// A repository can come with a pack and an index that no one received through this crate.
#[test]
fn deltas_that_go_round_in_a_circle_on_disk() {
    let dir = tempfile::tempdir().unwrap();
    let packs = dir.path().join("objects/pack");
    fs::create_dir_all(&packs).unwrap();
    let (a, b) = ([0x11; 20], [0x22; 20]);
    let d = Delta::append(5, b"!").0;
    let mut w = PackWriter::new(&packs.join("pack-1.pack"), 2);
    let at = [w.delta_of(&b, &d), w.delta_of(&a, &d)];
    w.finish();
    let write = |offsets: [u32; 2]| {
        let mut idx = b"\xfftOc\0\0\0\x02".to_vec();
        for n in 0..256u32 {
            idx.extend((u32::from(n >= 0x11) + u32::from(n >= 0x22)).to_be_bytes());
        }
        idx.extend([a, b].concat());
        idx.extend([0; 8]);
        idx.extend(offsets.map(u32::to_be_bytes).concat());
        idx.extend([0; 40]);
        fs::write(packs.join("pack-1.idx"), idx).unwrap();
    };
    let try_all = || {
        let store = Store::open(dir.path()).unwrap();
        let id = gitpack::Oid::Sha1(a);
        let w = Watcher::default();
        for bad in [
            store.header(&id, &w).map(|_| ()),
            store.read(&id, 100, &w).map(|_| ()),
        ] {
            assert!(matches!(bad, Err(Error::Bad(_))), "{bad:?}");
        }
    };
    write(at.map(|o| o as u32));
    try_all();
    // Offsets outside the pack, and in the table that is not there.
    write([1 << 30, 1 << 30]);
    try_all();
    write([1 << 31, 1 << 31]);
    try_all();
}

/// One entry of a made-up pack. Numbers are taken modulo what makes sense, or not at all when the entry lies.
#[derive(Debug, Clone)]
struct Made {
    kind: u8,
    base: usize,
    data: Vec<u8>,
    ops: Vec<(u32, u32, u8)>,
    lie: u8,
}

fn made() -> impl Strategy<Value = Made> {
    let ops = prop::collection::vec((0..40u32, 1..40u32, any::<u8>()), 1..5);
    (
        0..3u8,
        any::<prop::sample::Index>(),
        prop::collection::vec(any::<u8>(), 0..40),
        ops,
        0..60u8,
    )
        .prop_map(|(kind, base, data, ops, lie)| Made {
            kind,
            base: base.index(1000),
            data,
            ops,
            lie,
        })
}

/// Writes the entries. Without lies the pack is good.
fn write(entries: &[Made], lies: bool) -> Vec<u8> {
    pack(entries.len() as u32, |w| {
        let mut objects: Vec<(u64, Vec<u8>)> = Vec::new();
        for e in entries {
            if e.kind == 0 || objects.is_empty() {
                let at = w.head(BLOB, e.data.len() as u64 + u64::from(lies && e.lie == 0));
                w.raw(&deflate(&e.data));
                objects.push((at, e.data.clone()));
                continue;
            }
            let (base_at, base) = objects[e.base % objects.len()].clone();
            let mut ops = Delta(Vec::new());
            let mut result = Vec::new();
            for &(off, len, b) in &e.ops {
                if b % 2 == 0 && !base.is_empty() {
                    let off = off as usize % base.len();
                    let len = (len as usize).min(base.len() - off);
                    let more = usize::from(lies && e.lie == 1) * base.len();
                    ops = ops.copy(off as u32, (len + more) as u32);
                    result.extend_from_slice(&base[off..off + len]);
                } else {
                    ops = ops.insert(&vec![b; len as usize]);
                    result.extend(vec![b; len as usize]);
                }
            }
            let mut from = base.len() as u64;
            let mut to = result.len() as u64;
            match e.lie {
                2 if lies => from += 1,
                3 if lies => to += 1,
                4 if lies => to = to.saturating_sub(1),
                5 if lies => ops.0.push(0x91),
                6 if lies => ops.0.insert(0, 0),
                _ => {}
            }
            let mut delta = Delta::new(from, to).0;
            delta.extend(ops.0);
            let at = if e.kind == 1 {
                w.delta_at(base_at + u64::from(lies && e.lie == 7), &delta)
            } else {
                let mut name = oid("blob", &base);
                name[19] ^= u8::from(lies && e.lie == 8);
                w.delta_of(&name, &delta)
            };
            objects.push((at, result));
        }
    })
}

/// Checks a pack against git: both take it, with the same entries, or both refuse it.
fn same_verdict(pack: &[u8]) -> Result<(), TestCaseError> {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("p.pack");
    fs::write(&file, pack).unwrap();
    let theirs = git_index(&file);
    for l in [Limits::default(), tight()] {
        let ours = receive(pack, dir.path(), &l);
        match (&ours, &theirs) {
            (Ok(r), Ok(idx)) => {
                if r.pack.is_some() {
                    let idx_path = pack_path(dir.path(), r).with_extension("idx");
                    prop_assert_eq!(entries(&fs::read(&idx_path).unwrap()), entries(idx));
                    reads_back(dir.path(), idx)?;
                    fs::remove_dir_all(dir.path().join("objects")).unwrap();
                }
            }
            (Err(Error::Bad(_)), Err(_)) => prop_assert_eq!(object_files(dir.path()), [""; 0]),
            // git does not choose between repeated bases.
            (Ok(_), Err(e)) if e.contains("already resolved") => {
                fs::remove_dir_all(dir.path().join("objects")).unwrap();
            }
            _ => prop_assert!(
                false,
                "ours {ours:?}, git {:?}",
                theirs.as_ref().map(|_| ())
            ),
        }
    }
    Ok(())
}

/// Every object of the index can be read, which checks its name.
fn reads_back(git_dir: &Path, idx: &[u8]) -> Result<(), TestCaseError> {
    let store = Store::open(git_dir).unwrap();
    for line in entries(idx) {
        let id = gitpack::Oid::from_hex(line.split(' ').nth(1).unwrap().as_bytes()).unwrap();
        let (kind, size) = store.header(&id, &Watcher::default()).unwrap();
        let read = store.read(&id, size, &Watcher::default());
        prop_assert!(
            matches!(&read, Ok((k, d)) if *k == kind && d.len() as u64 == size),
            "{read:?}"
        );
    }
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 150, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn made_up_packs_get_gits_index(entries in prop::collection::vec(made(), 1..40)) {
        same_verdict(&write(&entries, false))?;
    }

    #[test]
    fn packs_that_lie_are_judged_as_git_does(entries in prop::collection::vec(made(), 1..12)) {
        same_verdict(&write(&entries, true))?;
    }

    #[test]
    fn damaged_packs_are_judged_as_git_does(
        entries in prop::collection::vec(made(), 1..12),
        damage in prop::collection::vec((any::<prop::sample::Index>(), any::<u8>(), 0..3u8), 1..4),
    ) {
        let mut p = write(&entries, false);
        p.truncate(p.len() - 20);
        for (at, b, how) in damage {
            // The header stays, mostly: a pack without it is refused at once.
            let at = 11 + at.index(p.len() - 11);
            match how {
                0 => p[at] = b,
                1 => { p.remove(at); }
                _ => p.insert(at, b),
            }
        }
        seal(&mut p);
        same_verdict(&p)?;
    }

    /// The files of a repository the user copied in, damaged after they were written.
    #[test]
    fn damaged_files_on_disk_are_read_without_a_panic(
        entries in prop::collection::vec(made(), 1..12),
        damage in prop::collection::vec((any::<bool>(), any::<prop::sample::Index>(), any::<u8>()), 1..6),
    ) {
        let dir = tempfile::tempdir().unwrap();
        let r = receive(&write(&entries, false), dir.path(), &Limits::default()).unwrap();
        let pack = pack_path(dir.path(), &r);
        let idx = pack.with_extension("idx");
        let names = common::entries(&fs::read(&idx).unwrap());
        let (mut p, mut i) = (fs::read(&pack).unwrap(), fs::read(&idx).unwrap());
        for (in_pack, at, b) in damage {
            let f = if in_pack { &mut p } else { &mut i };
            let at = at.index(f.len());
            f[at] = b;
        }
        fs::write(&pack, p).unwrap();
        fs::write(&idx, i).unwrap();
        let store = Store::open(dir.path()).unwrap();
        for line in names {
            let hex = line.split(' ').nth(1).unwrap();
            let id = gitpack::Oid::from_hex(hex.as_bytes()).unwrap();
            let w = Watcher::default();
            let _ = store.expand(&hex[..4]);
            let _ = store.header(&id, &w);
            if let Ok((kind, data)) = store.read(&id, 1 << 20, &w) {
                prop_assert_eq!(oid(kind.name(), &data), id.as_slice());
            }
        }
    }
}
