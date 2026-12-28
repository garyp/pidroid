//! The server's answer around the pack.

mod common;

use std::io::{self, Read};

use common::*;
use gitpack::{Error, Limits, Phase};

const LINES: &[u8] = b"0035shallow 0123456789012345678901234567890123456789\n00000008NAK\n0004";

fn pack() -> Vec<u8> {
    let dir = tempfile::tempdir().unwrap();
    let mut w = PackWriter::new(&dir.path().join("p"), 2);
    let base = w.blob(b"hello, this is a blob");
    w.delta_at(base, &Delta::append(21, b" and more").0);
    w.bytes()
}

/// Answers reads with these pieces, one each.
struct Pieces(Vec<Vec<u8>>);
impl Read for Pieces {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        while self.0.first().is_some_and(Vec::is_empty) {
            self.0.remove(0);
        }
        let Some(p) = self.0.first_mut() else {
            return Ok(0);
        };
        let n = p.len().min(buf.len());
        buf[..n].copy_from_slice(&p[..n]);
        p.drain(..n);
        Ok(n)
    }
}

#[test]
fn lines_before_the_pack_come_back_unchanged() {
    let pack = pack();
    for size in [1, 7, 65515] {
        let dir = tempfile::tempdir().unwrap();
        let got = receive(
            &side_band(LINES, &pack, size),
            dir.path(),
            &Limits::default(),
        )
        .unwrap();
        assert_eq!(got.preamble, LINES);
        assert_eq!(std::fs::read(pack_path(dir.path(), &got)).unwrap(), pack);
    }
    // Without a side band, and without the last flush.
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(
        receive(&[LINES, &pack].concat(), dir.path(), &Limits::default())
            .unwrap()
            .preamble,
        LINES
    );
    let mut open = side_band(LINES, &pack, 100);
    open.truncate(open.len() - 4);
    receive(&open, dir.path(), &Limits::default()).unwrap();
}

#[test]
fn an_answer_split_anywhere_is_the_same() {
    let pack = pack();
    for answer in [side_band(LINES, &pack, 40), [LINES, &pack].concat()] {
        for cut in 0..=answer.len() {
            let dir = tempfile::tempdir().unwrap();
            let body = Pieces(vec![answer[..cut].to_vec(), answer[cut..].to_vec()]);
            let got = gitpack::receive(body, dir.path(), &Limits::default(), &Watcher::default())
                .unwrap();
            assert_eq!(
                (got.preamble.as_slice(), got.objects),
                (LINES, 2),
                "cut at {cut}"
            );
        }
        let dir = tempfile::tempdir().unwrap();
        let bytes = Pieces(answer.iter().map(|b| vec![*b]).collect());
        gitpack::receive(bytes, dir.path(), &Limits::default(), &Watcher::default()).unwrap();
    }
}

#[test]
fn progress_is_reported() {
    let pack = pack();
    let mut answer = LINES.to_vec();
    answer.extend(packet(b"\x02Counting objects: 50% (1/2)\rCounting obj"));
    answer.extend(packet(b"\x01"));
    answer.extend(packet(b"\x02ects: 100% (2/2), done.\n"));
    answer.extend(packet(&[b"\x01", &pack[..50]].concat()));
    answer.extend(packet(
        &[b"\x02", "x".repeat(5000).as_bytes(), b"\n"].concat(),
    ));
    answer.extend(b"0004");
    answer.extend(packet(&[b"\x01", &pack[50..]].concat()));
    answer.extend(packet(b"\x02Total 2\n"));
    answer.extend(b"0000");
    let dir = tempfile::tempdir().unwrap();
    let w = Watcher::default();
    let got = gitpack::receive(&*answer, dir.path(), &Limits::default(), &w).unwrap();
    assert_eq!(got.preamble, LINES);
    let cut = "x".repeat(1000);
    let want = [
        "Counting objects: 50% (1/2)",
        "Counting objects: 100% (2/2), done.",
        &cut,
        "Total 2",
    ];
    assert_eq!(*w.lines.lock().unwrap(), want);
    let want = [
        (Phase::Receiving, pack.len() as u64, None),
        (Phase::Resolving, 1, Some(1)),
        (Phase::Indexing, 2, Some(2)),
    ];
    assert_eq!(*w.phases.lock().unwrap(), want);
}

fn fails(answer: &[u8]) -> Error {
    let dir = tempfile::tempdir().unwrap();
    let e = receive(answer, dir.path(), &Limits::default()).unwrap_err();
    assert_eq!(object_files(dir.path()), [""; 0]);
    e
}

#[test]
fn the_servers_error_is_the_error() {
    let mut early = LINES.to_vec();
    early.extend(packet(b"\x03 access denied \n"));
    let mut midway = side_band(LINES, &pack()[..60], 30);
    midway.truncate(midway.len() - 4);
    midway.extend(packet(b"\x03access denied"));
    let mut late = side_band(LINES, &pack(), 30);
    late.truncate(late.len() - 4);
    late.extend(packet(b"\x03access denied"));
    for answer in [early, midway, late, packet(b"ERR access denied\n")] {
        assert!(matches!(fails(&answer), Error::Remote(m) if m == "access denied"));
    }
}

#[test]
fn answers_that_are_not_gits_are_refused() {
    let pack = pack();
    let good = side_band(LINES, &pack, 30);
    // Cut anywhere, up to the last flush: a pack is never taken for complete, nor its absence for success.
    for len in 0..good.len() - 4 - 1 {
        assert!(matches!(fails(&good[..len]), Error::Bad(_)), "cut at {len}");
    }
    let mut more = pack.clone();
    more.push(0);
    let in_band = [&good[..good.len() - 4], &packet(b"\x01x")].concat();
    let other = [&good[..good.len() - 4], &packet(b"hello")].concat();
    let cases: [&[u8]; 7] = [
        b"<html>",
        b"0003",
        b"00",
        LINES,
        &side_band(LINES, &more, 30),
        &in_band,
        &other,
    ];
    for bad in cases {
        assert!(
            matches!(fails(bad), Error::Bad(_)),
            "{:?}",
            String::from_utf8_lossy(bad)
        );
    }
    assert!(matches!(fails(&more), Error::Bad(_)));
}

/// Lines without end.
struct Lines(&'static [u8], usize);
impl Read for Lines {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        for b in buf.iter_mut() {
            *b = self.0[self.1 % self.0.len()];
            self.1 += 1;
        }
        Ok(buf.len())
    }
}

#[test]
fn lines_without_end_are_refused_or_stopped() {
    let dir = tempfile::tempdir().unwrap();
    let l = Limits::default();
    for line in [&b"0008NAK\n"[..], b"0000", b"0004"] {
        let e = gitpack::receive(Lines(line, 0), dir.path(), &l, &Watcher::default()).unwrap_err();
        assert!(matches!(e, Error::Bad(_)));
    }
    // A server that keeps the connection open with progress alone.
    let w = Watcher {
        stop_at: Some(1000),
        ..Watcher::default()
    };
    let e = gitpack::receive(Lines(b"0007\x02a\n", 0), dir.path(), &l, &w).unwrap_err();
    assert!(matches!(e, Error::Stopped));
}

#[test]
fn an_interrupted_read_is_tried_again() {
    /// Every other read is interrupted.
    struct Interrupted<'a>(&'a [u8], bool);
    impl Read for Interrupted<'_> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.1 = !self.1;
            if self.1 {
                return Err(io::ErrorKind::Interrupted.into());
            }
            self.0.read(&mut buf[..1])
        }
    }
    let pack = pack();
    for answer in [side_band(LINES, &pack, 40), [LINES, &pack].concat()] {
        let dir = tempfile::tempdir().unwrap();
        let body = Interrupted(&answer, false);
        gitpack::receive(body, dir.path(), &Limits::default(), &Watcher::default()).unwrap();
    }
}

#[test]
fn a_connection_that_fails_is_an_io_error() {
    struct Fails;
    impl Read for Fails {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(io::Error::new(io::ErrorKind::TimedOut, "silent"))
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let body = side_band(LINES, &pack()[..60], 30);
    for at in [0, 3, 20, 100, body.len() - 4] {
        let e = gitpack::receive(
            body[..at].chain(Fails),
            dir.path(),
            &Limits::default(),
            &Watcher::default(),
        );
        assert!(
            matches!(e, Err(Error::Io(e)) if e.kind() == io::ErrorKind::TimedOut),
            "at {at}"
        );
        assert_eq!(object_files(dir.path()), [""; 0]);
    }
}
