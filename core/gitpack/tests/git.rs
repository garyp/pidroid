//! Against real git: the same indexes, and every object reads back.

mod common;

use std::fs;
use std::path::Path;

use common::*;
use gitpack::{Error, Kind, Limits, Oid, Store};

struct Repo(tempfile::TempDir);

impl Repo {
    fn new() -> Self {
        let r = Repo(tempfile::tempdir().unwrap());
        r.git(&["init", "-q", "-b", "main"]);
        r
    }

    fn path(&self) -> &Path {
        self.0.path()
    }

    fn git(&self, args: &[&str]) -> String {
        String::from_utf8_lossy(&git(self.path(), args, b"").unwrap()).into_owned()
    }

    fn commit(&self, files: &[(&str, &[u8])]) {
        for (name, data) in files {
            let p = self.path().join(name);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, data).unwrap();
        }
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "-m", "a change"]);
    }

    fn pack(&self, args: &[&str]) -> Vec<u8> {
        git(
            self.path(),
            &[&["pack-objects", "--all", "--stdout", "-q"], args].concat(),
            b"",
        )
        .unwrap()
    }

    /// Every object's id, type and size.
    fn objects(&self) -> Vec<(Oid, String, u64)> {
        let all = self.git(&["cat-file", "--batch-check", "--batch-all-objects"]);
        all.lines()
            .map(|l| {
                let f: Vec<&str> = l.split(' ').collect();
                (
                    Oid::from_hex(f[0].as_bytes()).unwrap(),
                    f[1].to_owned(),
                    f[2].parse().unwrap(),
                )
            })
            .collect()
    }
}

fn small() -> Repo {
    let r = Repo::new();
    r.commit(&[("a.txt", b"one\n"), ("dir/b.txt", b"two\n"), ("empty", b"")]);
    r.commit(&[("a.txt", b"one\nmore\n")]);
    r.git(&["tag", "-a", "v1", "-m", "a tag"]);
    r
}

fn text(seed: u64, lines: usize) -> Vec<u8> {
    let mut n = Noise(seed);
    (0..lines)
        .flat_map(|i| format!("line {i} says {:x}\n", n.next()).into_bytes())
        .collect()
}

/// A text file of several MiB in versions that become deltas, and a file that does not compress.
fn large() -> Repo {
    let r = Repo::new();
    let mut t = text(1, 100_000);
    r.commit(&[("text", &t), ("noise", &Noise(2).data(2_500_000))]);
    for v in 0..4 {
        let at = 500_000 * (v + 1);
        t.splice(at..at + 10, text(v as u64 + 10, 30));
        r.commit(&[("text", &t)]);
    }
    r
}

fn many() -> Repo {
    let r = Repo::new();
    let files: Vec<(String, Vec<u8>)> = (0..3000)
        .map(|i| {
            (
                format!("d{}/f{i}", i % 40),
                text(i as u64 % 2900, 1 + i % 30),
            )
        })
        .collect();
    let files: Vec<(&str, &[u8])> = files
        .iter()
        .map(|(n, d)| (n.as_str(), d.as_slice()))
        .collect();
    r.commit(&files);
    r
}

fn check_objects(git_dir: &Path, objects: &[(Oid, String, u64)]) {
    let w = Watcher::default();
    let store = Store::open(git_dir).unwrap();
    for (oid, kind, size) in objects {
        assert!(store.contains(oid).unwrap());
        let (k, n) = store.header(oid, &w).unwrap();
        assert_eq!((k.name(), n), (kind.as_str(), *size));
        let (k, data) = store.read(oid, *size, &w).unwrap();
        assert_eq!(
            (k.name(), Oid::Sha1(common::oid(kind, &data))),
            (kind.as_str(), *oid)
        );
        let mut out = Vec::new();
        assert_eq!(store.write_to(oid, &mut out, &w).unwrap(), (k, n));
        assert!(out == data);
        if *size > 0 {
            assert!(
                matches!(store.read(oid, size - 1, &w), Err(Error::TooLarge { size: s }) if s == *size)
            );
        }
    }
}

fn same_as_git(r: &Repo, pack_args: &[&str]) {
    let pack = r.pack(pack_args);
    let objects = r.objects();
    for l in [
        Limits::default(),
        Limits {
            table: 10,
            ..Limits::default()
        },
        tight(),
    ] {
        let to = tempfile::tempdir().unwrap();
        git(to.path(), &["init", "-q", "--bare"], b"").unwrap();
        let got = receive(&pack, to.path(), &l).unwrap();
        assert_eq!(got.objects as usize, objects.len());
        let path = pack_path(to.path(), &got);
        assert!(fs::read(&path).unwrap() == pack);
        assert!(
            fs::read(path.with_extension("idx")).unwrap() == git_index(&path).unwrap(),
            "another index, {l:?}"
        );
        assert_eq!(object_files(to.path()).len(), 2);
        git(to.path(), &["fsck", "--full"], b"").unwrap();
        check_objects(to.path(), &objects);
    }
}

#[test]
fn small_repository() {
    same_as_git(&small(), &["--delta-base-offset"]);
}

#[test]
fn large_files_with_deltas() {
    let r = large();
    same_as_git(&r, &["--delta-base-offset"]);
    let shown = r.pack(&["--delta-base-offset"]);
    assert!(
        shown.len() < 8_000_000,
        "the versions are deltas: {}",
        shown.len()
    );
}

#[test]
fn deltas_that_name_their_base() {
    same_as_git(&large(), &[]);
    same_as_git(&many(), &[]);
}

#[test]
fn many_files() {
    same_as_git(&many(), &["--delta-base-offset"]);
}

#[test]
fn loose_objects_and_several_packs() {
    let r = small();
    let git_dir = r.path().join(".git");
    check_objects(&git_dir, &r.objects());
    r.git(&["repack", "-q", "-d"]);
    r.commit(&[("c", b"three\n")]);
    r.git(&["repack", "-q", "-d"]);
    r.commit(&[("d", b"four\n")]);
    check_objects(&git_dir, &r.objects());

    let store = Store::open(&git_dir).unwrap();
    let missing = Oid::Sha1([7; 20]);
    assert!(!store.contains(&missing).unwrap());
    assert!(
        matches!(store.header(&missing, &Watcher::default()), Err(Error::Missing(o)) if o == missing)
    );
    for (oid, ..) in r.objects() {
        let hex = oid.to_string();
        let git: Vec<Oid> = r
            .git(&["rev-parse", &format!("--disambiguate={}", &hex[..4])])
            .lines()
            .map(|l| Oid::from_hex(l.as_bytes()).unwrap())
            .collect();
        assert_eq!(store.expand(&hex[..4]).unwrap(), git);
        assert_eq!(store.expand(&hex.to_uppercase()).unwrap(), [oid]);
        assert_eq!(store.expand(&hex[..11]).unwrap(), [oid]);
    }
    assert!(store.expand("ffffffffff").unwrap().is_empty());
    for bad in ["", "abc", "../..", "zzzz", &"a".repeat(41)] {
        assert!(matches!(store.expand(bad), Err(Error::Bad(_))), "{bad}");
    }
    let empty = tempfile::tempdir().unwrap();
    assert!(!Store::open(empty.path())
        .unwrap()
        .contains(&missing)
        .unwrap());
}

#[test]
fn a_damaged_index_leaves_the_other_packs() {
    let r = small();
    let git_dir = r.path().join(".git");
    r.git(&["repack", "-q", "-a", "-d"]);
    let packed = r.objects();
    fs::write(git_dir.join("objects/pack/pack-0.pack"), b"").unwrap();
    fs::write(git_dir.join("objects/pack/pack-0.idx"), b"cut").unwrap();
    check_objects(&git_dir, &packed);
    let missing = Oid::Sha1([7; 20]);
    let store = Store::open(&git_dir).unwrap();
    assert!(matches!(
        store.read(&missing, 9, &Watcher::default()),
        Err(Error::Bad(_))
    ));
}

#[test]
fn damaged_objects_are_not_handed_out_as_good() {
    let r = Repo::new();
    r.commit(&[("a", b"some text\n")]);
    let git_dir = r.path().join(".git");
    let id = blob_id(b"some text\n");
    let hex = id.to_string();
    let path = git_dir.join("objects").join(&hex[..2]).join(&hex[2..]);
    fs::remove_file(&path).unwrap();
    let read = || {
        Store::open(&git_dir)
            .unwrap()
            .read(&id, 100, &Watcher::default())
    };
    let long = deflate(b"blob 9999999999999999999999999999999999\0");
    let bad: [&[u8]; 9] = [
        b"",
        b"nothing",
        &deflate(b"blob 10\0other text"),
        &deflate(b"blob 9\0some text\n"),
        &deflate(b"blob 11\0some text\n"),
        &deflate(b"blob +10\0some text\n"),
        &deflate(b"thing 10\0some text\n"),
        &deflate(b"blob 10"),
        &long,
    ];
    for b in bad {
        fs::write(&path, b).unwrap();
        assert!(matches!(read(), Err(Error::Bad(_))), "{b:?}");
    }
    let good = deflate(b"blob 10\0some text\n");
    fs::write(&path, &good[..good.len() - 5]).unwrap();
    assert!(matches!(read(), Err(Error::Bad(_))));
    fs::write(&path, &good).unwrap();
    assert_eq!(read().unwrap(), (Kind::Blob, b"some text\n".to_vec()));
}

#[test]
fn repeated_objects() {
    const BASE: &[u8] = b"the base of it all";
    let dir = tempfile::tempdir().unwrap();
    // The first five entries, which git takes too: it refuses to choose between two bases of one name.
    for named in [false, true] {
        let mut w = PackWriter::new(&dir.path().join("p"), if named { 10 } else { 5 });
        let base = w.blob(BASE);
        w.blob(BASE);
        let made = w.delta_at(base, &Delta::append(18, b"!").0);
        w.delta_at(base, &Delta::append(18, b"!").0);
        w.delta_at(made, &Delta::append(19, b"?").0);
        if named {
            w.delta_of(&oid("blob", BASE), &Delta::append(18, b"!").0);
            w.delta_of(&oid("blob", BASE), &Delta::append(18, b"!").0);
            w.delta_of(
                &oid("blob", b"the base of it all!"),
                &Delta::append(19, b"?").0,
            );
            w.blob(b"the base of it all!?");
            w.delta_of(
                &oid("blob", b"the base of it all!?"),
                &Delta::append(20, b".").0,
            );
        }
        let pack = w.bytes();
        for l in [Limits::default(), tight()] {
            let got = receive(&pack, dir.path(), &l).unwrap();
            let path = pack_path(dir.path(), &got);
            let ours = entries(&fs::read(path.with_extension("idx")).unwrap());
            if !named {
                assert_eq!(ours, entries(&git_index(&path).unwrap()));
                continue;
            }
            let mut names: Vec<&str> = ours.iter().map(|l| l.split(' ').nth(1).unwrap()).collect();
            names.sort();
            let mut want: Vec<String> = [(2, ""), (4, "!"), (3, "!?"), (1, "!?.")]
                .into_iter()
                .flat_map(|(n, end)| vec![blob_id(&[BASE, end.as_bytes()].concat()).to_string(); n])
                .collect();
            want.sort();
            assert_eq!(names, want);
        }
    }
}

#[test]
fn an_empty_pack_is_not_kept() {
    let dir = tempfile::tempdir().unwrap();
    let pack = PackWriter::new(&dir.path().join("p"), 0).bytes();
    let got = receive(&pack, dir.path(), &Limits::default()).unwrap();
    assert_eq!((got.pack, got.objects), (None, 0));
    assert_eq!(object_files(dir.path()), [""; 0]);
}
