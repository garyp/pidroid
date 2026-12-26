//! Git pushes (architecture spec §7.3, "Git pushes"): what a receive-pack request does to the remote's branches and
//! tags, read from its own bytes, so that a delete or an overwrite is sent only when the user allowed exactly that
//! ([`Request::git_push`]). JavaScript's word for what a push does counts for nothing here.
//!
//! **The request** (git's `gitprotocol-pack`, "Reference Update Request"): `shallow` lines, then commands
//! `<old id> <new id> <ref>`, a flush, then a pack. No field says "force". What the commands alone show:
//! - a zero new id deletes the ref;
//! - a zero old id creates it, and equal ids change nothing: harmless. The server checks the old id against the ref as
//!   it applies the command, so a false one is refused there;
//! - any other change of a tag overwrites it, which git itself does only when forced.
//!
//! **Fast-forwards.** Any other update is harmless only if the new commit descends from the old one. A commit's id is
//! the hash of its content, its parents' ids included, so commits that hash to the right ids prove that whoever gives
//! them. They are taken from the request's header [`ANCESTRY`], which is never sent, and from the pack, which holds the
//! commits the remote lacks. An update they do not prove counts as an overwrite.
//!
//! **Recognising one.** By the path's last segment, the content type, or a body that starts with a ref command: a
//! server has to be told at least one of them. A body that is compressed (`git http-backend` inflates gzip), signed (a
//! push certificate) or malformed is refused, since what it does cannot be read.

use std::collections::{HashMap, HashSet, VecDeque};

use base64::Engine as _;
use flate2::{Decompress, FlushDecompress, Status};
use percent_encoding::percent_decode_str;
use sha2::Digest as _;
use url::Url;

use super::secrets::PreparedRequest;
use crate::broker::{RefChange, RefOp, Request};

/// The request header that carries commits proving an update to be a fast-forward: base64 of whole commit objects
/// (`commit <length>\0<content>`), one after another. Egress reads it and never sends it.
pub const ANCESTRY: &str = "x-pidroid-git-ancestry";

/// The path segment and the content type's name of the service that takes pushes.
const SERVICE: &str = "git-receive-pack";
/// Why a push that cannot be read is refused.
const UNREADABLE: &str =
    "PiDroid cannot read what this git push changes (a push must be neither compressed nor signed)";
/// Longest commit read from a pack or a header; a longer one proves nothing.
const MAX_COMMIT_BYTES: usize = 1 << 20;
/// Most bytes one pack may inflate to before the rest is left unread.
const MAX_INFLATED_BYTES: u64 = 512 << 20;
/// Longest ancestry header read, in base64 characters.
const MAX_ANCESTRY_CHARS: usize = 8 << 20;

/// An object id's bytes: 20 for SHA-1, 32 for SHA-256.
type Oid = Vec<u8>;

/// Whether `req` may be a git push, which [`destructive`] then reads.
pub(super) fn is_push(req: &PreparedRequest) -> bool {
    let Some(body) = req.body.as_deref().filter(|b| !b.is_empty()) else {
        return false;
    };
    at_service(&req.url)
        || header(req, "content-type").any(|v| v.to_ascii_lowercase().contains(SERVICE))
        || starts_as_push(body)
}

/// The request the user has to have allowed for `req`, a push ([`is_push`]), to be sent: the refs it deletes or
/// overwrites, or `None` when it does neither. `Err` says why it cannot be sent at all.
pub(super) fn destructive(req: &PreparedRequest) -> Result<Option<Request>, String> {
    let body = req.body.as_deref().unwrap_or_default();
    if header(req, "content-encoding").any(|v| !v.trim().eq_ignore_ascii_case("identity")) {
        return Err(UNREADABLE.into());
    }
    let push = read_commands(body).ok_or(UNREADABLE)?;
    let mut proof = Proof {
        // A shallow line hides history from the server, so no chain of commits shows what it keeps.
        given: (!push.shallow).then(|| Commits::from_headers(&req.git_ancestry)),
        pack: (!push.shallow).then_some(push.rest),
        packed: None,
    };
    let mut changes = Vec::new();
    for c in push.commands {
        let op = if is_zero(&c.new) {
            RefOp::Delete
        } else if is_zero(&c.old) || c.old == c.new {
            continue;
        } else if !c.name.starts_with("refs/tags/") && proof.fast_forward(&c) {
            continue;
        } else {
            RefOp::Force
        };
        changes.push(RefChange { name: c.name, op });
    }
    if changes.is_empty() {
        return Ok(None);
    }
    Request::git_push(&repo(&req.url), &changes)
        .map(Some)
        .map_err(|e| format!("this git push cannot be asked about: {}", e.0))
}

fn header<'a>(req: &'a PreparedRequest, name: &'a str) -> impl Iterator<Item = &'a str> {
    req.headers
        .iter()
        .filter(move |h| h.name.eq_ignore_ascii_case(name))
        .map(|h| h.value.as_str())
}

/// Whether path segment `s`, as a server decodes it, names the service.
fn is_service(s: &str) -> bool {
    percent_decode_str(s)
        .collect::<Vec<u8>>()
        .eq_ignore_ascii_case(SERVICE.as_bytes())
}

/// Whether the last segment of `url`'s path names the service.
fn at_service(url: &Url) -> bool {
    url.path()
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .is_some_and(is_service)
}

/// The repository a push to `url` is for: `url` without the service's segment.
fn repo(url: &Url) -> Url {
    let mut repo = url.clone();
    let path = url.path().trim_end_matches('/');
    if at_service(url) {
        let end = path.rfind('/').unwrap_or(0);
        repo.set_path(path[..end].trim_end_matches('/'));
    }
    repo
}

/// One ref command.
struct Command {
    old: Oid,
    new: Oid,
    name: String,
}

fn is_zero(oid: &[u8]) -> bool {
    oid.iter().all(|b| *b == 0)
}

/// A pkt-line of `body` (git's `gitprotocol-common`): its text and what follows it.
enum Packet<'a> {
    Line(&'a [u8], &'a [u8]),
    Flush(&'a [u8]),
}

fn packet(body: &[u8]) -> Option<Packet<'_>> {
    let (len, rest) = body.split_at_checked(4)?;
    if !len.iter().all(u8::is_ascii_hexdigit) {
        return None;
    }
    let len = usize::from_str_radix(std::str::from_utf8(len).ok()?, 16).ok()?;
    match len {
        0 => Some(Packet::Flush(rest)),
        // Lengths 1 to 3 are protocol v2's; 4 is an empty line, which no push has.
        1..=4 => None,
        n => {
            let (line, rest) = rest.split_at_checked(n - 4)?;
            Some(Packet::Line(line, rest))
        }
    }
}

/// A hex object id.
fn oid(hex: &[u8]) -> Option<Oid> {
    if !matches!(hex.len(), 40 | 64) || !hex.iter().all(u8::is_ascii_hexdigit) {
        return None;
    }
    let text = std::str::from_utf8(hex).ok()?;
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).ok())
        .collect()
}

/// The command on `line`, its capabilities dropped, read as git's receive-pack reads it.
fn command(line: &[u8]) -> Option<Command> {
    let line = line.split(|b| *b == 0).next()?;
    let line = line.strip_suffix(b"\n").unwrap_or(line);
    let mut parts = line.splitn(3, |b| *b == b' ');
    let (old, new) = (oid(parts.next()?)?, oid(parts.next()?)?);
    let name = std::str::from_utf8(parts.next()?).ok()?.to_owned();
    (old.len() == new.len()).then_some(Command { old, new, name })
}

/// Whether `body`'s first line is one only a push starts with: a ref command, a shallow line or a push certificate.
fn starts_as_push(body: &[u8]) -> bool {
    let Some(Packet::Line(line, _)) = packet(body) else {
        return false;
    };
    let hex = |at: usize| line.get(at..at + 40).is_some_and(|h| oid(h).is_some());
    line.starts_with(b"push-cert") || (line.starts_with(b"shallow ") && hex(8)) || {
        // By its two ids alone, so a line that then reads oddly is refused, not let through.
        let new = line.iter().position(|b| *b == b' ').map_or(0, |p| p + 1);
        hex(0) && new >= 41 && hex(new)
    }
}

/// What a push's body says before its pack.
struct Push<'a> {
    commands: Vec<Command>,
    /// Whether it has a `shallow` line.
    shallow: bool,
    /// What follows the commands' flush.
    rest: &'a [u8],
}

/// `None` when `body` does not start with a plain list of commands.
fn read_commands(mut body: &[u8]) -> Option<Push<'_>> {
    let (mut commands, mut shallow) = (Vec::new(), false);
    loop {
        match packet(body)? {
            Packet::Flush(rest) => {
                return Some(Push {
                    commands,
                    shallow,
                    rest,
                })
            }
            Packet::Line(line, rest) => {
                if line.starts_with(b"shallow ") {
                    shallow = true;
                } else {
                    commands.push(command(line)?);
                }
                body = rest;
            }
        }
    }
}

/// The commits that may prove a push's updates to be fast-forwards.
struct Proof<'a> {
    /// Those its [`ANCESTRY`] headers give.
    given: Option<Commits>,
    /// Where its pack is, read into `packed` only when `given` is not enough.
    pack: Option<&'a [u8]>,
    packed: Option<Commits>,
}

impl Proof<'_> {
    fn fast_forward(&mut self, c: &Command) -> bool {
        let (Some(given), Some(pack)) = (&self.given, self.pack) else {
            return false;
        };
        descends(c, &[given]) || {
            let packed = self
                .packed
                .get_or_insert_with(|| Commits::from_pack(pack, c.new.len()));
            descends(c, &[given, packed])
        }
    }
}

/// The parents of each commit read, by its id.
#[derive(Default)]
struct Commits(HashMap<Oid, Vec<Oid>>);

impl Commits {
    /// The commits of the [`ANCESTRY`] headers `values`.
    fn from_headers(values: &[String]) -> Self {
        let mut out = Self::default();
        for v in values.iter().filter(|v| v.len() <= MAX_ANCESTRY_CHARS) {
            let Ok(raw) = base64::engine::general_purpose::STANDARD.decode(v) else {
                continue;
            };
            let mut rest = raw.as_slice();
            while let Some((content, next)) = loose_commit(rest) {
                // Whichever hash the repository uses: an id of the other never matches.
                for len in [20, 32] {
                    out.add(content, len);
                }
                rest = next;
            }
        }
        out
    }

    /// The commits stored whole in the pack that `rest`, what follows a push's commands, holds (git's
    /// `gitformat-pack`), with ids of `id_len` bytes; as many as can be read. A commit stored as a delta is skipped.
    fn from_pack(rest: &[u8], id_len: usize) -> Self {
        let mut out = Self::default();
        out.read_pack(rest, id_len);
        out
    }

    /// `None` where the pack ends early or cannot be read on.
    fn read_pack(&mut self, rest: &[u8], id_len: usize) -> Option<()> {
        // Push options, when a client sends them, come first and end with a flush of their own.
        let mut rest = rest;
        while !rest.starts_with(b"PACK") {
            rest = match packet(rest)? {
                Packet::Line(_, next) | Packet::Flush(next) => next,
            };
        }
        let count = u32::from_be_bytes(rest.get(8..12)?.try_into().ok()?);
        let mut data = &rest[12..];
        let mut budget = MAX_INFLATED_BYTES;
        let mut z = Decompress::new(true);
        for _ in 0..count {
            let (kind, size, next) = entry(data, id_len)?;
            const COMMIT: u8 = 1;
            let keep = kind == COMMIT && size <= MAX_COMMIT_BYTES as u64;
            let (content, used) = inflate(&mut z, next, size, keep, &mut budget)?;
            if keep {
                self.add(&content, id_len);
            }
            data = &next[used..];
        }
        Some(())
    }

    fn add(&mut self, content: &[u8], id_len: usize) {
        let head = format!("commit {}\0", content.len());
        let id = match id_len {
            20 => sha1::Sha1::new()
                .chain_update(&head)
                .chain_update(content)
                .finalize()
                .to_vec(),
            _ => sha2::Sha256::new()
                .chain_update(&head)
                .chain_update(content)
                .finalize()
                .to_vec(),
        };
        self.0.insert(id, parents(content, id_len));
    }
}

/// The parents a commit's `content` names: the `parent` lines right after its `tree` line, as git reads them, so a
/// line in its message is none.
fn parents(content: &[u8], id_len: usize) -> Vec<Oid> {
    let mut lines = content.split(|b| *b == b'\n');
    if !lines.next().is_some_and(|l| l.starts_with(b"tree ")) {
        return Vec::new();
    }
    lines
        .map_while(|l| oid(l.strip_prefix(b"parent ")?))
        .take_while(|p| p.len() == id_len)
        .collect()
}

/// The content of the loose commit object at the start of `raw`, and what follows it.
fn loose_commit(raw: &[u8]) -> Option<(&[u8], &[u8])> {
    let raw = raw.strip_prefix(b"commit ")?;
    let end = raw.iter().take(8).position(|b| *b == 0)?;
    let len: usize = std::str::from_utf8(&raw[..end]).ok()?.parse().ok()?;
    (len <= MAX_COMMIT_BYTES)
        .then(|| raw[end + 1..].split_at_checked(len))
        .flatten()
}

/// A pack entry's type, its inflated size, and its compressed data with everything after it.
fn entry(data: &[u8], id_len: usize) -> Option<(u8, u64, &[u8])> {
    let first = *data.first()?;
    let (kind, mut size) = ((first >> 4) & 7, u64::from(first & 15));
    let (mut at, mut shift, mut more) = (1, 4, first & 0x80 != 0);
    while more {
        let b = *data.get(at)?;
        size |= u64::from(b & 0x7f).checked_shl(shift)?;
        (at, shift, more) = (at + 1, shift + 7, b & 0x80 != 0);
    }
    match kind {
        // A commit, a tree, a blob, a tag.
        1..=4 => {}
        // A delta against an earlier entry, by its distance.
        6 => {
            while *data.get(at)? & 0x80 != 0 {
                at += 1;
            }
            at += 1;
        }
        // A delta against an object, by its id.
        7 => at += id_len,
        _ => return None,
    }
    Some((kind, size, data.get(at..)?))
}

/// Inflates, with `z`, the zlib stream at the start of `data`, which must hold `size` bytes: its content (empty unless `keep`) and
/// the length of the stream. `None` when it is malformed, holds more, or uses up `budget`.
fn inflate(
    z: &mut Decompress,
    data: &[u8],
    size: u64,
    keep: bool,
    budget: &mut u64,
) -> Option<(Vec<u8>, usize)> {
    z.reset(true);
    let mut out = Vec::new();
    let mut buf = [0u8; 16 << 10];
    *budget = budget.checked_sub(size)?;
    loop {
        let (read, wrote) = (z.total_in(), z.total_out());
        let status = z
            .decompress(
                &data[usize::try_from(read).ok()?..],
                &mut buf,
                FlushDecompress::None,
            )
            .ok()?;
        let n = usize::try_from(z.total_out() - wrote).ok()?;
        if z.total_out() > size {
            return None;
        }
        if keep {
            out.extend_from_slice(&buf[..n]);
        }
        match status {
            Status::StreamEnd => {
                return (z.total_out() == size)
                    .then_some((out, usize::try_from(z.total_in()).ok()?))
            }
            // No progress: the data ends within the stream.
            _ if n == 0 && z.total_in() == read => return None,
            _ => {}
        }
    }
}

/// Whether `known` shows that `c`'s new commit descends from its old one.
fn descends(c: &Command, known: &[&Commits]) -> bool {
    let mut seen: HashSet<&[u8]> = HashSet::new();
    let mut next = VecDeque::from([c.new.as_slice()]);
    while let Some(id) = next.pop_front() {
        for p in known.iter().filter_map(|k| k.0.get(id)).flatten() {
            if *p == c.old {
                return true;
            }
            if seen.insert(p) {
                next.push_back(p);
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;

    use super::*;
    use crate::egress::secrets::PreparedHeader;

    const ZERO: &str = "0000000000000000000000000000000000000000";
    const TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

    fn hex(id: &[u8]) -> String {
        id.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// A commit's content and its id.
    fn commit(parents: &[&str], message: &str) -> (Vec<u8>, String) {
        let mut text = format!("tree {TREE}\n");
        for p in parents {
            text += &format!("parent {p}\n");
        }
        text += &format!("author T <t@e> 0 +0000\ncommitter T <t@e> 0 +0000\n\n{message}\n");
        let mut one = Commits::default();
        one.add(text.as_bytes(), 20);
        let id = hex(one.0.keys().next().unwrap());
        (text.into_bytes(), id)
    }

    fn zlib(data: &[u8]) -> Vec<u8> {
        let mut e = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        e.write_all(data).unwrap();
        e.finish().unwrap()
    }

    /// A pack entry's header for type `kind` and `size`.
    fn head(kind: u8, mut size: usize) -> Vec<u8> {
        let mut out = vec![(kind << 4) | (size & 15) as u8];
        size >>= 4;
        while size > 0 {
            *out.last_mut().unwrap() |= 0x80;
            out.push((size & 0x7f) as u8);
            size >>= 7;
        }
        out
    }

    fn whole(kind: u8, content: &[u8]) -> Vec<u8> {
        [head(kind, content.len()), zlib(content)].concat()
    }

    fn pack(entries: &[Vec<u8>]) -> Vec<u8> {
        let count = (entries.len() as u32).to_be_bytes();
        [
            b"PACK\0\0\0\x02".as_slice(),
            &count,
            &entries.concat(),
            &[0; 20],
        ]
        .concat()
    }

    fn pkt(line: &str) -> String {
        format!("{:04x}{line}", line.len() + 4)
    }

    fn update(old: &str, new: &str, name: &str) -> String {
        pkt(&format!("{old} {new} {name}\0 report-status\n")) + "0000"
    }

    fn push(commands: &str, pack: &[u8]) -> PreparedRequest {
        PreparedRequest {
            method: "POST".into(),
            url: Url::parse("https://git.test/o/r.git/git-receive-pack").unwrap(),
            headers: vec![],
            body: Some([commands.as_bytes(), pack].concat()),
            provider_tag: None,
            git_ancestry: vec![],
        }
    }

    /// What `req` needs an answer for, as `<op> <ref>`.
    fn found(req: &PreparedRequest) -> Vec<String> {
        assert!(is_push(req));
        destructive(req)
            .unwrap()
            .map(|r| r.push())
            .unwrap_or_default()
            .iter()
            .map(|c| format!("{:?} {}", c.op, c.name))
            .collect()
    }

    #[test]
    fn a_pack_that_links_the_tips_proves_a_fast_forward() {
        let (_, old) = commit(&[], "old");
        let (a, a_id) = commit(&[&old], "a");
        let (other, other_id) = commit(&[], "other");
        let (b, b_id) = commit(&[&other_id, &a_id], "a merge");
        let blob = vec![7u8; 100_000];
        let entries = [
            whole(3, &blob),
            whole(1, &b),
            whole(2, b""),
            whole(1, &other),
            whole(1, &a),
        ];
        let main = update(&old, &b_id, "refs/heads/main");
        assert!(found(&push(&main, &pack(&entries))).is_empty());
        // Without the commit in between, or with a push that hides history, there is no proof.
        assert_eq!(
            found(&push(&main, &pack(&entries[..4]))),
            ["Force refs/heads/main"]
        );
        let shallow = pkt(&format!("shallow {a_id}")) + &main;
        assert_eq!(
            found(&push(&shallow, &pack(&entries))),
            ["Force refs/heads/main"]
        );
        // Deltas are stepped over, and push options too.
        let mut deltas = vec![
            [head(7, 4), vec![1; 20], zlib(b"abcd")].concat(),
            [head(6, 4), vec![0x81, 0x01], zlib(b"abcd")].concat(),
        ];
        deltas.extend(entries);
        let options = main.clone() + &pkt("ci.skip") + "0000";
        assert!(found(&push(&options, &pack(&deltas))).is_empty());
    }

    #[test]
    fn only_a_commits_own_parents_count() {
        let (_, old) = commit(&[], "old");
        let (fake, fake_id) = commit(&[], &format!("x\nparent {old}"));
        let main = update(&old, &fake_id, "refs/heads/main");
        assert_eq!(
            found(&push(&main, &pack(&[whole(1, &fake)]))),
            ["Force refs/heads/main"]
        );
        // Nor does a commit that is not the one pushed.
        let (real, _) = commit(&[&old], "real");
        assert_eq!(
            found(&push(&main, &pack(&[whole(1, &real)]))),
            ["Force refs/heads/main"]
        );
    }

    #[test]
    fn a_header_proves_what_the_pack_cannot() {
        let (_, old) = commit(&[], "old");
        let (a, a_id) = commit(&[&old], "a");
        let (b, b_id) = commit(&[&a_id], "b");
        let loose = |c: &[u8]| [format!("commit {}\0", c.len()).as_bytes(), c].concat();
        let header = |raw: &[u8]| base64::engine::general_purpose::STANDARD.encode(raw);
        let mut req = push(&update(&old, &b_id, "refs/heads/main"), &pack(&[]));
        assert_eq!(found(&req), ["Force refs/heads/main"]);
        req.git_ancestry = vec![header(&[loose(&b), loose(&a)].concat())];
        assert!(found(&req).is_empty());
        // The header and the pack may each hold a part.
        let mut req = push(
            &update(&old, &b_id, "refs/heads/main"),
            &pack(&[whole(1, &b)]),
        );
        req.git_ancestry = vec!["not base64".into(), header(&loose(&a))];
        assert!(found(&req).is_empty());
        // Neither covers a tag.
        let mut req = push(&update(&old, &a_id, "refs/tags/v1"), &pack(&[]));
        req.git_ancestry = vec![header(&loose(&a))];
        assert_eq!(found(&req), ["Force refs/tags/v1"]);
    }

    #[test]
    fn creating_and_leaving_alone_are_harmless_and_deleting_is_not() {
        let (_, a) = commit(&[], "a");
        for (old, new) in [(ZERO, a.as_str()), (&a, &a)] {
            assert!(found(&push(&update(old, new, "refs/tags/v1"), &pack(&[]))).is_empty());
        }
        let both = pkt(&format!("{} {ZERO} refs/tags/v1", a.to_uppercase()))
            + &pkt(&format!("{a} {ZERO} refs/heads/x\n"))
            + "0000";
        assert_eq!(
            found(&push(&both, b"")),
            ["Delete refs/heads/x", "Delete refs/tags/v1"]
        );
        // A client's probe before a large push names no ref.
        assert!(found(&push("0000", b"")).is_empty());
    }

    #[test]
    fn a_pack_cannot_make_work_without_end() {
        let (_, old) = commit(&[], "old");
        let (a, a_id) = commit(&[&old], "a");
        let main = update(&old, &a_id, "refs/heads/main");
        let forced = ["Force refs/heads/main"];
        // An entry that inflates past the size it gives, one that claims more than all may
        // hold, one cut short, and a size with too many digits.
        let bomb = [head(3, 10), zlib(&vec![0; 1 << 20])].concat();
        let huge = [head(3, 1 << 40), zlib(b"")].concat();
        let long = [vec![0xb0], vec![0xff; 12]].concat();
        for bad in [bomb, huge, long, head(3, 5)] {
            let entries = [bad, whole(1, &a)];
            assert_eq!(found(&push(&main, &pack(&entries))), forced);
        }
        // A count beyond what is there.
        let mut short = pack(&[whole(1, &a)]);
        short[8..12].copy_from_slice(&u32::MAX.to_be_bytes());
        assert!(found(&push(&main, &short)).is_empty());
    }

    #[test]
    fn a_push_is_known_by_its_path_its_type_or_its_body() {
        let (_, a) = commit(&[], "a");
        let delete = update(&a, ZERO, "refs/heads/x");
        let at = |url: &str, body: &str, kind: &str| PreparedRequest {
            url: Url::parse(url).unwrap(),
            headers: vec![PreparedHeader::new("Content-Type", kind)],
            ..push(body, b"")
        };
        for (url, body, kind) in [
            ("https://h.test/r/git-receive-pack", "x", "text/plain"),
            ("https://h.test/r/GIT%2dreceive-pack/", "x", "text/plain"),
            (
                "https://h.test/x",
                "x",
                "Application/X-Git-Receive-Pack-Request",
            ),
            ("https://h.test/x", &delete, "text/plain"),
            ("https://h.test/x", "0011push-cert\0 x\n", "text/plain"),
        ] {
            assert!(is_push(&at(url, body, kind)), "{url} {body}");
        }
        for (url, body) in [
            ("https://h.test/r/git-upload-pack", "0032want 1"),
            ("https://h.test/r/git-receive-pack", ""),
            ("https://h.test/git-receive-pack/issues", "{}"),
            ("https://h.test/x", "{\"a\": 1}"),
        ] {
            assert!(!is_push(&at(url, body, "text/plain")), "{url} {body}");
        }
        // The card names the repository, whatever the address was written like.
        for url in [
            "https://h.test/o/r.git/git-receive-pack",
            "https://h.test/o/r.git//git%2Dreceive-pack/?x=1",
            "https://h.test/o/r.git",
        ] {
            let r = destructive(&at(url, &delete, "text/plain"))
                .unwrap()
                .unwrap();
            assert_eq!(r.url(), Some("https://h.test/o/r.git/force-push"), "{url}");
        }
    }

    #[test]
    fn a_ref_the_card_could_not_show_is_refused() {
        let (_, a) = commit(&[], "a");
        for name in ["refs/heads/a\u{202e}b", "HEAD", "refs/heads/a b"] {
            let req = push(&update(&a, ZERO, name), b"");
            assert!(destructive(&req).is_err(), "{name:?}");
        }
    }
}
