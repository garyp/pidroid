//! Stop and full storage at every point, and files a killed process left.

mod common;

use std::fs;
use std::io::{self, Read};
use std::path::Path;
use std::sync::mpsc;

use common::*;
use gitpack::{hash_file, Error, Limits, Store};

/// Every kind of entry, with enough data that tight limits use all the files there are.
fn pack() -> Vec<u8> {
    let dir = tempfile::tempdir().unwrap();
    let mut w = PackWriter::new(&dir.path().join("p"), 64);
    let data = Noise(3).data(200_000);
    let mut at = w.blob(&data);
    for i in 1..60 {
        let d = Delta::append(data.len() + i - 1, b"x").0;
        if i % 20 == 5 {
            // A second child.
            w.delta_at(at, &Delta::append(data.len() + i - 1, b"branch").0);
        }
        at = w.delta_at(at, &d);
    }
    w.delta_of(&oid("blob", &data), &Delta::append(data.len(), b"named").0);
    w.bytes()
}

/// Runs `f` with each number from 0, about `most` of them, until it succeeds.
fn until_it_works(most: u64, mut f: impl FnMut(u64) -> bool) -> u64 {
    let mut n = 0;
    while !f(n) {
        // Every early point, then fewer.
        n += 1 + n / most;
    }
    n
}

#[test]
fn stopping_at_any_point_leaves_nothing() {
    let pack = pack();
    let points = until_it_works(200, |n| {
        let dir = tempfile::tempdir().unwrap();
        let w = Watcher {
            stop_at: Some(n),
            ..Watcher::default()
        };
        match gitpack::receive(&*pack, dir.path(), &tight(), &w) {
            Ok(_) => true,
            Err(e) => {
                assert!(matches!(e, Error::Stopped), "{e:?}");
                assert_eq!(object_files(dir.path()), [""; 0], "stopped at {n}");
                false
            }
        }
    });
    assert!(points > 100, "{points}");
}

#[test]
fn full_storage_at_any_point_leaves_nothing() {
    let pack = pack();
    let points = until_it_works(200, |n| {
        let dir = tempfile::tempdir().unwrap();
        let w = Watcher {
            full_at: Some(n),
            ..Watcher::default()
        };
        match gitpack::receive(&*pack, dir.path(), &tight(), &w) {
            Ok(_) => true,
            Err(e) => {
                assert!(
                    matches!(
                        e,
                        Error::Full {
                            needed: None,
                            free: 1234
                        }
                    ),
                    "{e:?}"
                );
                assert_eq!(object_files(dir.path()), [""; 0], "full at {n}");
                false
            }
        }
    });
    // Once for each phase, and once for each 8 MiB of the 12 MiB of objects.
    assert!(points >= 4, "{points}");
}

#[test]
fn a_failure_keeps_what_the_repository_had() {
    let dir = tempfile::tempdir().unwrap();
    let pack = pack();
    receive(&pack, dir.path(), &Limits::default()).unwrap();
    let before = object_files(dir.path());
    assert_eq!(before.len(), 2);
    for n in [0, 5, 100, 400] {
        let w = Watcher {
            stop_at: Some(n),
            ..Watcher::default()
        };
        gitpack::receive(&*pack, dir.path(), &tight(), &w).unwrap_err();
        assert_eq!(object_files(dir.path()), before);
    }
    // The same pack again is no error.
    receive(&pack, dir.path(), &Limits::default()).unwrap();
    assert_eq!(object_files(dir.path()), before);
}

/// Hands out a pack in two halves, waiting for a word in between.
struct Gated<'a> {
    pack: &'a [u8],
    half: usize,
    reached: mpsc::Sender<()>,
    go: mpsc::Receiver<()>,
}

impl Read for Gated<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.half == 0 && !self.pack.is_empty() {
            self.half = usize::MAX;
            self.reached.send(()).unwrap();
            self.go.recv().unwrap();
        }
        let most = buf.len().min(self.half);
        let n = (&self.pack[..self.pack.len().min(most)]).read(buf)?;
        self.pack = &self.pack[n..];
        self.half -= if self.half == usize::MAX { 0 } else { n };
        Ok(n)
    }
}

#[test]
fn a_new_receive_removes_only_what_a_killed_process_left() {
    let dir = tempfile::tempdir().unwrap();
    let packs = dir.path().join("objects/pack");
    fs::create_dir_all(&packs).unwrap();
    fs::write(packs.join("tmp_pack_1_0"), b"left").unwrap();
    fs::write(packs.join("tmp_idx_abc"), b"left").unwrap();
    fs::write(packs.join("pack-1.keep"), b"").unwrap();
    // Not a file this crate made, and nothing that should stop a receive.
    fs::create_dir(packs.join("tmp_folder")).unwrap();
    let pack = pack();
    let (reached, has_reached) = mpsc::channel();
    let (go, may_go) = mpsc::channel();
    std::thread::scope(|s| {
        let (pack, path) = (&pack, dir.path());
        let slow = s.spawn(move || {
            let body = Gated {
                pack,
                half: pack.len() / 2,
                reached,
                go: may_go,
            };
            gitpack::receive(body, path, &Limits::default(), &Watcher::default())
        });
        has_reached.recv().unwrap();
        let running = object_files(path);
        assert_eq!(running.len(), 2, "one temporary file: {running:?}");
        // Another spelling of the same folder.
        let other = PackWriter::new(&path.join("p"), 0).bytes();
        receive(&other, &path.join("objects/.."), &Limits::default()).unwrap();
        assert_eq!(object_files(path), running);
        go.send(()).unwrap();
        slow.join().unwrap().unwrap();
    });
    assert_eq!(object_files(dir.path()).len(), 3);
}

#[test]
fn files_hash_and_store_as_git_does() {
    let dir = tempfile::tempdir().unwrap();
    git(dir.path(), &["init", "-q"], b"").unwrap();
    let git_dir = dir.path().join(".git");
    let f = dir.path().join("f");
    for data in [
        vec![],
        b"some text\n".to_vec(),
        Noise(1).data(65536),
        vec![b'a'; 1_000_001],
    ] {
        fs::write(&f, &data).unwrap();
        let want = (blob_id(&data), data.len() as u64);
        assert_eq!(hash_file(&f, None, &Watcher::default()).unwrap(), want);
        let before = object_files(&git_dir);
        assert_eq!(
            hash_file(&f, Some(&git_dir), &Watcher::default()).unwrap(),
            want
        );
        assert_eq!(object_files(&git_dir).len(), before.len() + 1);
        assert_eq!(
            hash_file(&f, Some(&git_dir), &Watcher::default()).unwrap(),
            want
        );
        assert_eq!(object_files(&git_dir).len(), before.len() + 1);
        assert_eq!(
            git(dir.path(), &["cat-file", "blob", &want.0.to_string()], b"").unwrap(),
            data
        );
        assert!(
            Store::open(&git_dir)
                .unwrap()
                .read(&want.0, want.1, &Watcher::default())
                .unwrap()
                .1
                == data
        );
    }
    git(dir.path(), &["fsck", "--full"], b"").unwrap();
}

#[test]
fn a_packed_object_is_not_stored_again() {
    let dir = tempfile::tempdir().unwrap();
    let mut p = PackWriter::new(&dir.path().join("p"), 1);
    p.blob(b"in the pack");
    receive(&p.bytes(), dir.path(), &Limits::default()).unwrap();
    let f = dir.path().join("f");
    fs::write(&f, b"in the pack").unwrap();
    hash_file(&f, Some(dir.path()), &Watcher::default()).unwrap();
    assert_eq!(object_files(dir.path()).len(), 2);
}

/// The folders of loose objects are looked through and written to only when they are the repository's own.
#[test]
fn a_linked_folder_of_objects_is_not_followed() {
    let dir = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let f = dir.path().join("f");
    fs::write(&f, b"mine").unwrap();
    let id = blob_id(b"mine");
    let git_dir = dir.path().join("git");
    let fanout = git_dir.join("objects").join(&id.to_string()[..2]);
    fs::create_dir_all(fanout.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(outside.path(), &fanout).unwrap();
    let stored = hash_file(&f, Some(&git_dir), &Watcher::default());
    assert!(matches!(stored, Err(Error::Bad(_))), "{stored:?}");
    assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 0);

    fs::write(outside.path().join(&id.to_string()[2..]), b"").unwrap();
    let store = Store::open(&git_dir).unwrap();
    assert!(matches!(store.contains(&id), Err(Error::Bad(_))));
    let found = store.expand(&id.to_string()[..6]);
    assert!(matches!(found, Err(Error::Bad(_))), "{found:?}");
}

#[test]
fn storing_a_file_that_fails_leaves_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("f");
    fs::write(&f, Noise(1).data(9 << 20)).unwrap();
    let run = |w: &Watcher| hash_file(&f, Some(dir.path()), w);
    let mut points = until_it_works(50, |n| {
        match run(&Watcher {
            stop_at: Some(n),
            ..Watcher::default()
        }) {
            Ok(_) => true,
            Err(e) => {
                assert!(
                    matches!(e, Error::Stopped) && object_files(dir.path()).is_empty(),
                    "{e:?}"
                );
                false
            }
        }
    });
    assert!(points > 100, "{points}");
    fs::remove_dir_all(dir.path().join("objects")).unwrap();
    points = until_it_works(50, |n| {
        match run(&Watcher {
            full_at: Some(n),
            ..Watcher::default()
        }) {
            Ok(_) => true,
            Err(e) => {
                assert!(
                    matches!(e, Error::Full { free: 1234, .. })
                        && object_files(dir.path()).is_empty(),
                    "{e:?}"
                );
                false
            }
        }
    });
    // Before the first byte, and after 8 MiB.
    assert_eq!(points, 2);
}

#[test]
fn only_plain_files_are_hashed() {
    let dir = tempfile::tempdir().unwrap();
    let secret = dir.path().join("secret");
    fs::write(&secret, b"secret").unwrap();
    let link = dir.path().join("link");
    std::os::unix::fs::symlink(&secret, &link).unwrap();
    let pipe = dir.path().join("pipe");
    let made = std::process::Command::new("mkfifo")
        .arg(&pipe)
        .status()
        .unwrap();
    assert!(made.success());
    for p in [&link, &pipe, dir.path(), &dir.path().join("none")] as [&Path; 4] {
        assert!(
            matches!(hash_file(p, None, &Watcher::default()), Err(Error::Io(_))),
            "{p:?}"
        );
    }
}
