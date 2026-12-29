//! A kept version's commits as a patch file that `git am` applies, in the format `git format-patch` writes
//! (git's `format-patch` and `mailinfo` documentation). Design:
//! `docs/superpowers/specs/2026-12-29-own-code-changes-and-pull-requests-design.md` section 5.6.
//!
//! A commit whose diff holds CRLF line endings is mailed quoted-printable, so that plain `git am` keeps them.

use std::fmt::Write as _;
use std::path::Path;

use gix::date::time::format::GIT_RFC2822;
use gix::objs::tree::EntryKind;
use gix::ObjectId;
use similar::udiff::UnifiedHunkHeader;
use similar::{ChangeTag, TextDiff};

use super::{id_of, meta_of, read_error, Sides, Source, DIFF_TIMEOUT, MAX_COMMITS};
use crate::ext::proposal::clean;

const NO_ID: &str = "0000000000000000000000000000000000000000";
const UNREADABLE: &str =
    "PiDroid could not read every change of this version, so it can't be shared.";

/// The commits of version `id` on top of the release's commit, oldest first, as one mbox. A commit that changes no file
/// is left out, since `git am` stops at it. Refused when a commit changes a binary file (one that is not UTF-8 text) or
/// there is no commit with a change.
///
/// The changed files and the patch are each held whole in memory. That is acceptable only because this is PiDroid's
/// own source, and at most [`MAX_COMMITS`] commits are read.
pub fn patch_file(root: &Path, id: u64) -> Result<String, String> {
    let meta = meta_of(root, id)?;
    let source = Source::open(root)?;
    let base = id_of(&meta.base_commit)?;
    let mut chain = Vec::new();
    let mut at = id_of(&meta.commit)?;
    while at != base {
        let commit = source.commit(at)?;
        match commit.parents.as_slice() {
            [parent] if chain.len() < MAX_COMMITS => {
                chain.push((at, *parent, commit.clone()));
                at = *parent;
            }
            _ => return Err(UNREADABLE.into()),
        }
    }
    let mut changes = Vec::new();
    for (id, parent, commit) in chain.into_iter().rev() {
        let paths = source.paths(parent, id)?;
        if !paths.is_empty() {
            changes.push((id, parent, commit, paths));
        }
    }
    if changes.is_empty() {
        return Err("This version has no changes to share.".into());
    }
    let mut out = String::new();
    let total = changes.len();
    for (n, (id, parent, commit, paths)) in changes.into_iter().enumerate() {
        let (subject, mut body) = message_parts(&commit);
        for path in paths {
            file_diff(&mut body, &source, &path, source.sides(parent, id, &path)?)?;
        }
        if n == 0 {
            // What the series applies to, as `git format-patch --base` says it.
            let _ = write!(body, "\nbase-commit: {base}\n");
        }
        body.push_str("-- \nPiDroid\n\n");
        // `git am` drops the carriage return of a CRLF line in the mail, but not one the transfer encoding holds.
        let encoding = if body.contains("\r\n") {
            body = body.replace('=', "=3D").replace('\r', "=0D");
            "quoted-printable"
        } else {
            "8bit"
        };
        mail_head(&mut out, id, &commit, &subject, (n + 1, total), encoding);
        out.push_str(&body);
    }
    Ok(out)
}

/// The mail headers of one commit.
fn mail_head(
    out: &mut String,
    id: ObjectId,
    commit: &gix::objs::Commit,
    subject: &str,
    (n, total): (usize, usize),
    encoding: &str,
) {
    let header = |bytes: &[u8]| String::from_utf8_lossy(bytes).replace(['\n', '\r', '<', '>'], " ");
    let _ = write!(
        out,
        "From {id} Mon Sep 17 00:00:00 2001\n\
         From: {} <{}>\n\
         Date: {}\n\
         Subject: [PATCH {n}/{total}] {subject}\n\
         MIME-Version: 1.0\n\
         Content-Type: text/plain; charset=UTF-8\n\
         Content-Transfer-Encoding: {encoding}\n\n",
        encoded(header(&commit.author.name)),
        header(&commit.author.email).replace("=?", "= ?"),
        commit.author.time.format_or_unix(GIT_RFC2822),
    );
}

/// `text` as a mail header holds it: `git am` decodes what reads as an encoded word (RFC 2047), so text holding the
/// start of one is itself sent as encoded words, folded between characters.
fn encoded(text: String) -> String {
    if !text.contains("=?") {
        return text;
    }
    let mut words = vec![String::new()];
    for c in text.chars() {
        let mut bytes = [0; 4];
        let mut one = String::new();
        for &b in c.encode_utf8(&mut bytes).as_bytes() {
            if b.is_ascii_alphanumeric() {
                one.push(b.into());
            } else {
                let _ = write!(one, "={b:02X}");
            }
        }
        match words.last_mut() {
            Some(word) if word.len() + one.len() <= 60 => word.push_str(&one),
            _ => words.push(one),
        }
    }
    let words: Vec<String> = words.iter().map(|w| format!("=?UTF-8?q?{w}?=")).collect();
    words.join("\n ")
}

/// The subject of one commit, and the mail body up to its diff. The message is the agent's: nothing in it may add to
/// what `git am` applies, or change the author, date or subject.
fn message_parts(commit: &gix::objs::Commit) -> (String, String) {
    let message = String::from_utf8_lossy(&commit.message);
    // A carriage return ends a line too, with a line feed or alone.
    let message = message.replace("\r\n", "\n").replace('\r', "\n");
    let mut lines = message
        .trim_end()
        .lines()
        .skip_while(|l| l.trim().is_empty());
    // As git reads it: the first paragraph, up to a blank line, is the subject.
    let subject: Vec<&str> = lines
        .by_ref()
        .take_while(|l| !l.trim().is_empty())
        .collect();
    let subject = subject.join(" ");
    let mut out = String::new();
    // `git am` reads headers from the first lines of the body that are not blank.
    let mut at_start = true;
    for line in lines {
        if at_start && line.is_empty() {
            continue;
        }
        // A line that `git am` would take for the start of the patch or of the next mail, or, at the start of the
        // body, for a header that replaces the mail's, is indented.
        let patch = ["---", "diff -", "Index: ", "From "]
            .iter()
            .any(|start| line.starts_with(start));
        if patch || (at_start && is_inbody_header(line)) {
            out.push(' ');
        }
        at_start = false;
        // `git am --scissors` drops what is above a scissors line, indented or not: its marks are split.
        if is_scissors(line) {
            out.push_str(
                &line
                    .replace(">8", "> 8")
                    .replace("8<", "8 <")
                    .replace(">%", "> %")
                    .replace("%<", "% <"),
            );
        } else {
            out.push_str(line);
        }
        out.push('\n');
    }
    out.push_str("---\n\n");
    (encoded(subject), out)
}

/// Whether `git mailinfo` takes `line` for a header when it starts the body. Header names match in any letter case.
fn is_inbody_header(line: &str) -> bool {
    let named = ["from:", "subject:", "date:"].iter().any(|name| {
        line.get(..name.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(name))
    });
    named || line.starts_with("[PATCH]") || line.starts_with(">From ")
}

/// `is_scissors_line` of git's `mailinfo.c`, over a line with its line feed.
fn is_scissors(line: &str) -> bool {
    let bytes = [line.as_bytes(), b"\n"].concat();
    let (mut marks, mut perforation, mut gap) = (0, 0, 0);
    let (mut first, mut last) = (None, 0);
    let mut in_perforation = false;
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i];
        // git's `isspace`, which leaves out the form feed and the vertical tab.
        if matches!(c, b' ' | b'\t' | b'\n' | b'\r') {
            if in_perforation {
                perforation += 1;
                gap += 1;
            }
            i += 1;
            continue;
        }
        first.get_or_insert(i);
        last = i;
        if c == b'-' {
            in_perforation = true;
            perforation += 1;
        } else if [b">8", b"8<", b">%", b"%<"]
            .iter()
            .any(|mark| bytes[i..].starts_with(*mark))
        {
            in_perforation = true;
            perforation += 2;
            marks += 2;
            // git steps over the second byte of a mark, so it does not count as the last visible one.
            i += 1;
        } else {
            in_perforation = false;
        }
        i += 1;
    }
    let visible = first.map_or(0, |first| last - first + 1);
    marks > 0 && visible >= 8 && visible < perforation * 3 && gap * 2 < perforation
}

fn mode(kind: EntryKind) -> &'static str {
    match kind {
        EntryKind::BlobExecutable => "100755",
        EntryKind::Link => "120000",
        EntryKind::Commit => "160000",
        EntryKind::Blob => "100644",
        EntryKind::Tree => "040000",
    }
}

/// Whether an entry can become the other in one diff section; `git apply` wants any other change of kind as a removal
/// and an addition.
fn same_type(a: EntryKind, b: EntryKind) -> bool {
    let file = |k| matches!(k, EntryKind::Blob | EntryKind::BlobExecutable);
    a == b || (file(a) && file(b))
}

/// `prefix` and `path` as git writes a path in a diff: in C quotes when it holds a quote, a backslash or a control.
fn quoted(prefix: &str, path: &str) -> String {
    if !path
        .chars()
        .any(|c| c == '"' || c == '\\' || c.is_ascii_control())
    {
        return format!("{prefix}{path}");
    }
    let mut out = format!("\"{prefix}");
    for c in path.chars() {
        match c {
            '"' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            c if c.is_ascii_control() => {
                let _ = write!(out, "\\{:03o}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn file_diff(out: &mut String, source: &Source, path: &str, sides: Sides) -> Result<(), String> {
    match (sides.old, sides.new) {
        // A path that is not UTF-8 does not name its entry.
        (None, None) => Err(read_error(crate::jsbuild::git::GitError::NotFound)),
        (Some(old), Some(new)) if !same_type(old.1, new.1) => {
            section(out, source, path, Some(old), None)?;
            section(out, source, path, None, Some(new))
        }
        (old, new) => section(out, source, path, old, new),
    }
}

fn section(
    out: &mut String,
    source: &Source,
    path: &str,
    old: Option<(ObjectId, EntryKind)>,
    new: Option<(ObjectId, EntryKind)>,
) -> Result<(), String> {
    let (a, b) = (quoted("a/", path), quoted("b/", path));
    let _ = writeln!(out, "diff --git {a} {b}");
    let id = |e: Option<(ObjectId, EntryKind)>| e.map_or(NO_ID.into(), |e| e.0.to_string());
    match (old, new) {
        (None, Some((_, kind))) => {
            let _ = writeln!(out, "new file mode {}", mode(kind));
        }
        (Some((_, kind)), None) => {
            let _ = writeln!(out, "deleted file mode {}", mode(kind));
        }
        (Some((_, x)), Some((_, y))) if x != y => {
            let _ = writeln!(out, "old mode {}\nnew mode {}", mode(x), mode(y));
        }
        _ => {}
    }
    if old.map(|e| e.0) == new.map(|e| e.0) {
        return Ok(());
    }
    let _ = write!(out, "index {}..{}", id(old), id(new));
    match (old, new) {
        (Some((_, x)), Some((_, y))) if x == y => {
            let _ = writeln!(out, " {}", mode(x));
        }
        _ => out.push('\n'),
    }
    let text = |entry| -> Result<String, String> {
        String::from_utf8(source.content(entry)?)
            .ok()
            .filter(|t| !t.contains('\0'))
            .ok_or_else(|| {
                format!(
                    "This version changes a binary file ({}), so it can't be shared as a patch file.",
                    clean(path)
                )
            })
    };
    let (before, after) = (text(old)?, text(new)?);
    if before.is_empty() && after.is_empty() {
        return Ok(());
    }
    // Lines end at a line feed only, as git has it: a lone carriage return is part of its line.
    let before: Vec<&str> = before.split_inclusive('\n').collect();
    let after: Vec<&str> = after.split_inclusive('\n').collect();
    let diff = TextDiff::configure()
        .timeout(DIFF_TIMEOUT)
        .diff_slices(&before, &after);
    // A name with a space ends at a tab.
    let tab = if path.contains(' ') { "\t" } else { "" };
    let from = if old.is_some() {
        a + tab
    } else {
        "/dev/null".into()
    };
    let to = if new.is_some() {
        b + tab
    } else {
        "/dev/null".into()
    };
    let _ = writeln!(out, "--- {from}\n+++ {to}");
    for hunk in diff.grouped_ops(3) {
        let _ = writeln!(out, "{}", UnifiedHunkHeader::new(&hunk));
        for change in hunk.iter().flat_map(|op| diff.iter_changes(op)) {
            out.push(match change.tag() {
                ChangeTag::Delete => '-',
                ChangeTag::Insert => '+',
                ChangeTag::Equal => ' ',
            });
            let line: &str = change.value();
            out.push_str(line);
            if !line.ends_with('\n') {
                out.push_str("\n\\ No newline at end of file\n");
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::*;
    use crate::jsbuild::generations::GenMeta;
    use crate::jsbuild::reconcile::test_git;
    use crate::jsbuild::{repo, GenerationStore};

    struct Fixture {
        dir: tempfile::TempDir,
        store: GenerationStore,
    }

    impl Fixture {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let store = GenerationStore::open(dir.path()).unwrap();
            test_git::init(&repo::store_dir(dir.path()));
            Self { dir, store }
        }

        fn repo(&self) -> PathBuf {
            repo::store_dir(self.dir.path())
        }

        fn git(&self, args: &[&str], env: &[(&str, &str)]) -> String {
            let index = self.dir.path().join("test-index");
            let git_dir = self.repo().join(".git");
            let mut all: Vec<(&str, &Path)> =
                vec![("GIT_DIR", &git_dir), ("GIT_INDEX_FILE", &index)];
            all.extend(env.iter().map(|(k, v)| (*k, Path::new(v))));
            test_git::run(self.dir.path(), args, &all)
        }

        /// A commit of `parent`'s tree with each of `entries` set to (mode, content), or removed for `None`.
        fn commit(
            &self,
            parent: Option<&str>,
            entries: &[(&str, Option<(&str, &[u8])>)],
            message: &str,
            env: &[(&str, &str)],
        ) -> String {
            match parent {
                Some(p) => self.git(&["read-tree", p], &[]),
                None => self.git(&["read-tree", "--empty"], &[]),
            };
            for (path, entry) in entries {
                match entry {
                    None => self.git(&["update-index", "--force-remove", path], &[]),
                    Some((mode, bytes)) => {
                        let file = self.dir.path().join("blob");
                        std::fs::write(&file, bytes).unwrap();
                        let blob = self.git(&["hash-object", "-w", file.to_str().unwrap()], &[]);
                        let info = format!("{mode},{blob},{path}");
                        self.git(&["update-index", "--add", "--cacheinfo", &info], &[])
                    }
                };
            }
            let tree = self.git(&["write-tree"], &[]);
            let mut args = vec!["commit-tree", tree.as_str(), "-m", message];
            if let Some(p) = parent {
                args.extend(["-p", p]);
            }
            self.git(&args, env)
        }

        fn install(&self, base: &str, tip: &str) -> u64 {
            let meta = GenMeta {
                base_commit: base.into(),
                commit: tip.into(),
                interface: 1,
                created_ms: 1,
                smoke: Default::default(),
                snapshot_digest: "d".into(),
                description: "d".into(),
                changes: Vec::new(),
            };
            self.store.install(&Default::default(), meta).unwrap()
        }

        /// Applies version `id`'s patch file with `git am` on a checkout of `base`; the applied commits, oldest
        /// first.
        fn apply(&self, id: u64, base: &str, am: &[&str]) -> (PathBuf, Vec<String>) {
            let patch = self.dir.path().join("version.patch");
            std::fs::write(&patch, patch_file(self.dir.path(), id).unwrap()).unwrap();
            let clone = self.dir.path().join("clone");
            test_git::init(&clone);
            let from = self.repo();
            self.git(&["update-ref", "refs/heads/base", base], &[]);
            test_git::run(
                &clone,
                &["fetch", "-q", from.to_str().unwrap(), "base"],
                &[],
            );
            test_git::run(&clone, &["reset", "-q", "--hard", "FETCH_HEAD"], &[]);
            let mut args = vec!["am", "-q"];
            args.extend(am);
            args.push(patch.to_str().unwrap());
            test_git::run(&clone, &args, &[]);
            let range = format!("{base}..HEAD");
            let applied = test_git::run(&clone, &["rev-list", "--reverse", &range], &[]);
            let applied = applied.lines().map(str::to_string).collect();
            (clone, applied)
        }
    }

    fn file(bytes: &[u8]) -> Option<(&'static str, &[u8])> {
        Some(("100644", bytes))
    }

    #[test]
    fn git_am_reproduces_every_commits_tree_message_and_author() {
        let f = Fixture::new();
        let long: String = (0..40).map(|n| format!("line {n}\n")).collect();
        let edited = long
            .replace("line 2\n", "two\n")
            .replace("line 30\n", "thirty\nmore\n");
        let base = f.commit(
            None,
            &[
                ("src/a.ts", file(long.as_bytes())),
                ("gone", file(b"bye\n")),
                ("open end", file(b"a\nb")),
                ("tool.sh", file(b"#!/bin/sh\n")),
                ("kind", file(b"a file\n")),
                ("dir/inner", file(b"inner\n")),
                ("cr", file(b"one\rstill one\ntwo\n")),
            ],
            "PiDroid",
            &[],
        );
        let messages = [
            "Edit and remove\n\nWith a body.\n\nAnd a second paragraph.",
            "Modes, spaces and names",
            "A message that looks like mail",
            "Drop the last lines",
        ];
        let one = f.commit(
            Some(&base),
            &[
                ("src/a.ts", file(edited.as_bytes())),
                ("gone", None),
                ("open end", file(b"a\nb\nc")),
            ],
            messages[0],
            &[],
        );
        let two = f.commit(
            Some(&one),
            &[
                ("tool.sh", Some(("100755", b"#!/bin/sh\n"))),
                ("kind", Some(("120000", b"src/a.ts"))),
                ("dir/inner", None),
                ("dir", file(b"now a file\n")),
                ("with space/new file", file(b"new\n")),
                ("empty file", file(b"")),
                ("\u{e9}t\u{e9} \"q\"\t.txt", file(b"ete\n")),
            ],
            messages[1],
            &[
                ("GIT_AUTHOR_NAME", "Zo\u{eb} Ex"),
                ("GIT_AUTHOR_DATE", "2026-03-04T05:06:07+05:30"),
            ],
        );
        let three = f.commit(
            Some(&two),
            &[("open end", file(b"a\nb\nc\n"))],
            messages[2],
            &[],
        );
        let four = f.commit(
            Some(&three),
            &[("open end", file(b"a")), ("empty file", None)],
            messages[3],
            &[],
        );
        let id = f.install(&base, &four);
        let (clone, applied) = f.apply(id, &base, &[]);
        let originals = [&one, &two, &three, &four];
        assert_eq!(applied.len(), originals.len());
        for (new, old) in applied.iter().zip(originals) {
            for format in ["%T", "%B", "%an <%ae> %aD"] {
                let format = format!("--format={format}");
                assert_eq!(
                    test_git::run(&clone, &["log", "-1", &format, new], &[]),
                    f.git(&["log", "-1", &format, old], &[]),
                );
            }
        }
    }

    #[test]
    fn a_message_cannot_add_to_the_patch_or_change_its_author() {
        let f = Fixture::new();
        let base = f.commit(None, &[("a", file(b"a\n"))], "PiDroid", &[]);
        let message = "Subject\n\nFrom: Eve <eve@example.com>\n\
                       From 0000000000000000000000000000000000000000 Mon Sep 17 00:00:00 2001\n\
                       ---\n\
                       diff --git a/evil b/evil\nnew file mode 100644\n--- /dev/null\n+++ b/evil\n\
                       @@ -0,0 +1 @@\n+evil\nIndex: x";
        let one = f.commit(Some(&base), &[("a", file(b"b\n"))], message, &[]);
        let id = f.install(&base, &one);
        let (clone, applied) = f.apply(id, &base, &[]);
        assert_eq!(applied.len(), 1);
        let log = |format: &str| test_git::run(&clone, &["log", "-1", format, "HEAD"], &[]);
        assert_eq!(
            log("--format=%T"),
            f.git(&["log", "-1", "--format=%T", &one], &[])
        );
        assert_eq!(log("--format=%an"), "Ann");
        // Every line of the message arrives, some indented by a space.
        let words = |s: &str| {
            s.lines()
                .map(str::trim_start)
                .collect::<Vec<_>>()
                .join("\n")
        };
        assert_eq!(words(&log("--format=%B")), words(message));
    }

    #[test]
    fn no_message_line_changes_what_git_am_applies() {
        let eve =
            "From: Eve <eve@example.com>\nDate: Mon, 1 Jan 2001 00:00:00 +0000\nSubject: evil";
        let lower =
            "from: Eve <eve@example.com>\ndate: Mon, 1 Jan 2001 00:00:00 +0000\nsubject: evil";
        let upper =
            "FROM: Eve <eve@example.com>\nDATE: Mon, 1 Jan 2001 00:00:00 +0000\nSUBJECT: evil";
        let bodies = [
            eve.to_string(),
            lower.to_string(),
            upper.to_string(),
            format!("\n\n{lower}"),
            format!("\r\n\n{lower}"),
            format!("\r\r\n{upper}"),
            "[PATCH] evil".into(),
            format!("\r\n[PATCH] evil\n{eve}"),
            ">From 0000000000000000000000000000000000000000 Mon Sep 17 00:00:00 2001".into(),
            format!("-- >8 --\n{eve}"),
            format!("text\n\n  ----- 8< -----\n\n{lower}"),
            format!("text\n- - - >% - - -\n{eve}"),
            format!("text\n---%<---\n{eve}"),
            format!("8<8<8<8<\n[PATCH] evil"),
            format!("text\nx\t aa  >%\n{eve}"),
            // A form feed and a vertical tab are not space to git, so they are no gap in a perforation.
            format!("--\x0c\x0c\x0c\x0c\x0c\x0c-->8\n{eve}"),
            format!("--\x0b\x0b\x0b\x0b\x0b\x0b-->8\n{eve}"),
        ];
        for body in &bodies {
            for am in [&[][..], &["--scissors"]] {
                let f = Fixture::new();
                let base = f.commit(None, &[("a", file(b"a\n"))], "PiDroid", &[]);
                let message = format!("Subject\n\n{body}\n\nlast line");
                let one = f.commit(Some(&base), &[("a", file(b"b\n"))], &message, &[]);
                let id = f.install(&base, &one);
                let (clone, applied) = f.apply(id, &base, am);
                assert_eq!(applied.len(), 1, "{body:?} {am:?}");
                for format in ["--format=%T", "--format=%an <%ae> %aD", "--format=%s"] {
                    assert_eq!(
                        test_git::run(&clone, &["log", "-1", format, "HEAD"], &[]),
                        f.git(&["log", "-1", format, &one], &[]),
                        "{body:?} {am:?}"
                    );
                }
                let kept = test_git::run(&clone, &["log", "-1", "--format=%b", "HEAD"], &[]);
                assert!(kept.ends_with("last line"), "{body:?} {am:?} {kept:?}");
                assert!(kept.contains(
                    body.lines()
                        .find(|l| l.len() > 1)
                        .unwrap()
                        .split(['>', '8', '%'])
                        .next()
                        .unwrap()
                        .trim()
                ));
            }
        }
    }

    #[test]
    fn git_am_reads_the_subject_and_author_as_written() {
        let cases = [
            ("=?utf-8?q?evil?=", "=?utf-8?q?evil?=", ""),
            (
                "Say =?UTF-8?B?ZXZpbA==?= \u{e9}t\u{e9}, at a length that takes more than one encoded word to hold",
                "Say =?UTF-8?B?ZXZpbA==?= \u{e9}t\u{e9}, at a length that takes more than one encoded word to hold",
                "",
            ),
            ("Subject\r\n\r\nThe body\r\n", "Subject", "The body"),
            ("Subject\r\rThe body\r", "Subject", "The body"),
        ];
        for (message, subject, body) in cases {
            let f = Fixture::new();
            let base = f.commit(None, &[("a", file(b"a\n"))], "PiDroid", &[]);
            let name = "=?utf-8?q?Eve?=";
            let one = f.commit(
                Some(&base),
                &[("a", file(b"b\n"))],
                message,
                &[("GIT_AUTHOR_NAME", name)],
            );
            let id = f.install(&base, &one);
            let (clone, _) = f.apply(id, &base, &[]);
            let log = |format: &str| test_git::run(&clone, &["log", "-1", format, "HEAD"], &[]);
            assert_eq!(log("--format=%s"), subject, "{message:?}");
            assert_eq!(log("--format=%b").trim_end(), body, "{message:?}");
            assert_eq!(log("--format=%an"), name, "{message:?}");
        }
    }

    #[test]
    fn a_commit_that_changes_no_file_is_left_out() {
        let f = Fixture::new();
        let base = f.commit(None, &[("a", file(b"a\n"))], "PiDroid", &[]);
        let none = f.commit(Some(&base), &[], "Nothing", &[]);
        let one = f.commit(Some(&none), &[("a", file(b"b\n"))], "Change", &[]);
        let after = f.commit(Some(&one), &[], "Nothing again", &[]);
        let id = f.install(&base, &after);
        let patch = patch_file(f.dir.path(), id).unwrap();
        assert!(patch.contains("Subject: [PATCH 1/1] Change\n"), "{patch}");
        assert!(patch.contains(&format!("base-commit: {base}\n")));
        let (_, applied) = f.apply(id, &base, &[]);
        assert_eq!(applied.len(), 1);

        let empty = f.install(&base, &none);
        assert_eq!(
            patch_file(f.dir.path(), empty).unwrap_err(),
            "This version has no changes to share."
        );
    }

    #[test]
    fn crlf_files_apply_with_plain_git_am() {
        for am in [&[][..], &["--keep-cr"]] {
            let f = Fixture::new();
            let base = f.commit(
                None,
                &[
                    ("a.bat", file(b"one\r\ntwo = 2\r\n")),
                    ("end", file(b"x\n")),
                ],
                "PiDroid",
                &[],
            );
            let one = f.commit(
                Some(&base),
                &[
                    ("a.bat", file(b"one\r\ntwo =3D\r\nthree\t\r\n")),
                    ("end", file(b"x\r")),
                ],
                "Two = 2\r\n\r\nA body = here.\r\n",
                &[],
            );
            let id = f.install(&base, &one);
            let (clone, _) = f.apply(id, &base, am);
            assert_eq!(
                test_git::run(&clone, &["rev-parse", "HEAD^{tree}"], &[]),
                f.git(&["rev-parse", &format!("{one}^{{tree}}")], &[]),
            );
        }
    }

    #[test]
    fn a_binary_change_anywhere_in_the_version_cannot_be_shared() {
        for bytes in [&[0xff, 0xfe][..], b"a\0b"] {
            let f = Fixture::new();
            let base = f.commit(None, &[("a", file(b"a\n"))], "PiDroid", &[]);
            let one = f.commit(Some(&base), &[("icon", file(bytes))], "Add", &[]);
            let two = f.commit(Some(&one), &[("icon", None)], "Remove", &[]);
            let id = f.install(&base, &two);
            assert_eq!(
                patch_file(f.dir.path(), id).unwrap_err(),
                "This version changes a binary file (icon), so it can't be shared as a patch file."
            );
        }
    }

    #[test]
    fn a_version_with_no_commits_has_nothing_to_share() {
        let f = Fixture::new();
        let base = f.commit(None, &[("a", file(b"a\n"))], "PiDroid", &[]);
        let id = f.install(&base, &base);
        assert!(patch_file(f.dir.path(), id).is_err());
    }
}
