//! Unpacks an npm tarball (gzip tar) as it is read, into the records of
//! `pidroid-convert-wire` ([`UnpackRecord`]). The tarball, its names and its `package.json` are
//! hostile. What is refused is a shape a package may not have, never its size: nothing here
//! counts bytes or entries, and only `package.json` is held in memory.

use std::cell::Cell;
use std::io::{self, Read, Write};
use std::rc::Rc;

use pidroid_convert_wire::{
    write_record, UnpackRecord, COMPLETE, MAX_RECORD_NAME, MAX_RECORD_PATH,
};

/// The most header data that may be read on the way to the next entry: its headers and their
/// extensions (pax records, GNU long names and links), which are held in memory whole. A path and
/// a link target are at most 4096 bytes, so a real one is a few kilobytes. What an entry holds is
/// not counted.
const HEADER_ROOM: u64 = 1 << 20;
/// How much of a file is held at once.
const PIECE: usize = 64 * 1024;

/// Unpacks `tgz` to `out`. A tarball that is not taken ends in a `Refused` record and is `Ok`;
/// one that cannot be read is an error, and the output has no status byte. A file named twice is
/// sent twice: its writer refuses the second.
pub fn unpack(tgz: impl Read, out: &mut impl Write) -> io::Result<()> {
    let left = Rc::new(Cell::new(u64::MAX));
    let mut archive = tar::Archive::new(Budgeted {
        inner: flate2::read::GzDecoder::new(tgz),
        left: left.clone(),
    });
    let last = match walk(&mut archive, &left, out) {
        Ok(done) => {
            // The end of the gzip stream holds its check.
            left.set(u64::MAX);
            io::copy(&mut archive.into_inner(), &mut io::sink())?;
            done
        }
        Err(Stop::Refused(why)) => UnpackRecord::Refused(why),
        Err(Stop::Io(_)) if left.get() == 0 => {
            UnpackRecord::Refused("its archive has an oversized header".into())
        }
        Err(Stop::Io(e)) => return Err(e),
    };
    write_record(out, &last)?;
    out.write_all(&[COMPLETE])?;
    out.flush()
}

/// Reads at most `left` more bytes, then fails.
struct Budgeted<R> {
    inner: R,
    left: Rc<Cell<u64>>,
}

impl<R: Read> Read for Budgeted<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let left = self.left.get();
        if left == 0 && !buf.is_empty() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let most = buf.len().min(usize::try_from(left).unwrap_or(usize::MAX));
        let n = self.inner.read(&mut buf[..most])?;
        if left != u64::MAX {
            self.left.set(left - n as u64);
        }
        Ok(n)
    }
}

/// Why the walk ended early.
enum Stop {
    Refused(String),
    Io(io::Error),
}

impl From<io::Error> for Stop {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

/// `why`, with the entry's name, cut to what a message can show.
fn refused(why: &str, path: &[u8]) -> Stop {
    let path: String = String::from_utf8_lossy(path)
        .chars()
        .take(200)
        .flat_map(char::escape_debug)
        .collect();
    Stop::Refused(format!("{why} ({path})"))
}

/// Sends every file of the archive; `Ok` is the `Done` record.
fn walk<R: Read>(
    archive: &mut tar::Archive<R>,
    left: &Cell<u64>,
    out: &mut impl Write,
) -> Result<UnpackRecord, Stop> {
    let mut entries = archive.entries()?;
    // The one folder everything is in, which is not part of the package.
    let mut top: Option<String> = None;
    let mut manifest: Option<Vec<u8>> = None;
    let mut piece = vec![0; PIECE];
    loop {
        left.set(HEADER_ROOM);
        let Some(entry) = entries.next() else { break };
        let mut entry = entry?;
        left.set(u64::MAX);
        let kind = entry.header().entry_type();
        if kind == tar::EntryType::XGlobalHeader {
            continue;
        }
        let path = entry.path_bytes().into_owned();
        if !matches!(kind, tar::EntryType::Regular | tar::EntryType::Directory) {
            return Err(refused("it holds a link or a special file", &path));
        }
        let folder = kind == tar::EntryType::Directory;
        let unusable = || refused("it holds a path that cannot be used", &path);
        let mut text = std::str::from_utf8(&path).map_err(|_| unusable())?;
        if folder {
            text = text.strip_suffix('/').unwrap_or(text);
        }
        if text.contains(['\\', '\0'])
            || text.split('/').any(|part| matches!(part, "" | "." | ".."))
        {
            return Err(unusable());
        }
        let (first, rel) = text.split_once('/').unwrap_or((text, ""));
        if (rel.is_empty() && !folder) || *top.get_or_insert_with(|| first.to_string()) != first {
            return Err(refused("its files are not in one folder", &path));
        }
        if rel.split('/').any(|part| part == "node_modules") {
            return Err(refused("it carries its own node_modules", &path));
        }
        if folder {
            // Else the next header's room would be spent reading past it.
            io::copy(&mut entry, &mut io::sink())?;
            continue;
        }
        if rel.ends_with(".node") || rel == "binding.gyp" {
            return Err(refused("it has a native add-on", &path));
        }
        if rel.len() > MAX_RECORD_PATH {
            return Err(refused(
                "it holds a path too long for the file system",
                &path,
            ));
        }
        let size = entry.size();
        write_record(
            out,
            &UnpackRecord::File {
                path: rel.to_string(),
                size,
            },
        )?;
        let mut kept = (rel == "package.json").then(Vec::new);
        let mut sent = 0;
        loop {
            let n = entry.read(&mut piece)?;
            if n == 0 {
                break;
            }
            out.write_all(&piece[..n])?;
            out.flush()?;
            sent += n as u64;
            if let Some(kept) = &mut kept {
                kept.extend_from_slice(&piece[..n]);
            }
        }
        if sent != size {
            return Err(Stop::Io(io::ErrorKind::UnexpectedEof.into()));
        }
        out.flush()?;
        manifest = kept.or(manifest);
    }
    done(manifest.as_deref())
}

/// The `Done` record of a package with this `package.json`.
fn done(manifest: Option<&[u8]>) -> Result<UnpackRecord, Stop> {
    #[derive(serde::Deserialize)]
    struct Manifest {
        name: String,
        version: String,
    }
    let refuse = || Stop::Refused("it has no package.json with a name and a version".into());
    let bytes = manifest.ok_or_else(refuse)?;
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    // An array would fill the fields by position.
    if bytes.trim_ascii_start().first() != Some(&b'{') {
        return Err(refuse());
    }
    let m: Manifest = serde_json::from_slice(bytes).map_err(|_| refuse())?;
    if m.name.len() > MAX_RECORD_NAME || m.version.len() > MAX_RECORD_NAME {
        return Err(refuse());
    }
    Ok(UnpackRecord::Done {
        name: m.name,
        version: m.version,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::{write::GzEncoder, Compression};
    use pidroid_convert_wire::{read_record, UnpackRecord, COMPLETE};
    use tar::EntryType;

    const MANIFEST: &[u8] = br#"{"name":"demo","version":"1.2.3","main":"x.js"}"#;

    /// One entry, its name put in the header as it is: `tar::Builder` refuses bad ones.
    fn raw(tar: &mut tar::Builder<Vec<u8>>, kind: EntryType, path: &[u8], data: &[u8]) {
        let mut header = tar::Header::new_gnu();
        header.as_old_mut().name[..path.len()].copy_from_slice(path);
        header.set_entry_type(kind);
        header.set_size(data.len() as u64);
        header.set_mode(0o644);
        if kind == EntryType::GNUSparse {
            // A sparse file of no bytes: its sizes must be numbers for it to be read at all.
            header.as_gnu_mut().unwrap().realsize = *b"00000000000\0";
        }
        header.set_cksum();
        tar.append(&header, data).unwrap();
    }

    fn gz(bytes: &[u8]) -> Vec<u8> {
        let mut gz = GzEncoder::new(Vec::new(), Compression::fast());
        gz.write_all(bytes).unwrap();
        gz.finish().unwrap()
    }

    fn tgz(entries: &[(EntryType, &[u8], &[u8])]) -> Vec<u8> {
        let mut tar = tar::Builder::new(Vec::new());
        for (kind, path, data) in entries {
            raw(&mut tar, *kind, path, data);
        }
        gz(&tar.into_inner().unwrap())
    }

    /// A tarball of the manifest and then `entries`.
    fn with_manifest(entries: &[(EntryType, &[u8], &[u8])]) -> Vec<u8> {
        let mut all = vec![(EntryType::Regular, &b"package/package.json"[..], MANIFEST)];
        all.extend_from_slice(entries);
        tgz(&all)
    }

    /// The files of a finished unpack and its last record.
    fn unpacked(tgz: &[u8]) -> (Vec<(String, Vec<u8>)>, UnpackRecord) {
        let mut out = Vec::new();
        unpack(tgz, &mut out).unwrap();
        assert_eq!(out.pop(), Some(COMPLETE));
        let mut wire = out.as_slice();
        let mut files = Vec::new();
        loop {
            match read_record(&mut wire).unwrap() {
                UnpackRecord::File { path, size } => {
                    let (data, rest) = wire.split_at(size as usize);
                    files.push((path, data.to_vec()));
                    wire = rest;
                }
                last => {
                    assert!(wire.is_empty());
                    return (files, last);
                }
            }
        }
    }

    fn refusal(tgz: &[u8]) -> String {
        match unpacked(tgz).1 {
            UnpackRecord::Refused(why) => why,
            other => panic!("not refused: {other:?}"),
        }
    }

    fn done() -> UnpackRecord {
        UnpackRecord::Done {
            name: "demo".into(),
            version: "1.2.3".into(),
        }
    }

    #[test]
    fn a_package_reads_back_file_for_file() {
        let big = vec![7u8; 300_000];
        let (files, last) = unpacked(&with_manifest(&[
            (
                EntryType::XGlobalHeader,
                b"pax_global_header",
                b"17 comment=abcde\n",
            ),
            (EntryType::Directory, b"package/", b""),
            (EntryType::Directory, b"package/lib/", b""),
            (EntryType::Regular, b"package/lib/big.bin", &big),
            (EntryType::Regular, b"package/lib/empty", b""),
        ]));
        assert_eq!(last, done());
        assert_eq!(
            files,
            [
                ("package.json".to_string(), MANIFEST.to_vec()),
                ("lib/big.bin".to_string(), big),
                ("lib/empty".to_string(), Vec::new()),
            ]
        );
    }

    #[test]
    fn the_top_folder_may_have_any_name() {
        let (files, last) = unpacked(&tgz(&[(
            EntryType::Regular,
            b"demo/package.json",
            MANIFEST,
        )]));
        assert_eq!((files[0].0.as_str(), last), ("package.json", done()));
    }

    #[test]
    fn a_link_or_a_special_file_is_refused() {
        for kind in [
            EntryType::Symlink,
            EntryType::Link,
            EntryType::Fifo,
            EntryType::Char,
            EntryType::Block,
            EntryType::GNUSparse,
        ] {
            let why = refusal(&with_manifest(&[(kind, b"package/x", b"")]));
            assert!(why.contains("link or a special file"), "{kind:?}: {why}");
        }
    }

    #[test]
    fn a_path_that_cannot_be_used_is_refused() {
        for path in [
            &b"package/../x"[..],
            b"/package/x",
            b"package//x",
            b"package/./x",
            b"package/a\\b",
            b"package/\xff",
            b"package/x/",
            b"..",
        ] {
            let why = refusal(&with_manifest(&[(EntryType::Regular, path, b"a")]));
            assert!(why.contains("cannot be used"), "{path:?}: {why}");
        }
    }

    #[test]
    fn a_second_top_folder_and_a_file_at_the_top_are_refused() {
        for path in [&b"other/x"[..], b"x"] {
            let why = refusal(&with_manifest(&[(EntryType::Regular, path, b"a")]));
            assert!(why.contains("one folder"), "{why}");
        }
    }

    #[test]
    fn its_own_node_modules_and_a_native_add_on_are_refused() {
        for (path, want) in [
            (&b"package/node_modules/a/i.js"[..], "node_modules"),
            (b"package/lib/node_modules/i.js", "node_modules"),
            (b"package/build/a.node", "native add-on"),
            (b"package/binding.gyp", "native add-on"),
        ] {
            let why = refusal(&with_manifest(&[(EntryType::Regular, path, b"a")]));
            assert!(why.contains(want), "{why}");
        }
        // Only a top-level one says it is built from source.
        let ok = with_manifest(&[(EntryType::Regular, b"package/docs/binding.gyp", b"")]);
        assert_eq!(unpacked(&ok).1, done());
    }

    #[test]
    fn a_manifest_with_a_name_and_a_version_is_required() {
        for manifest in [
            &b""[..],
            b"not json",
            b"[]",
            br#"{"name":"demo"}"#,
            br#"{"version":"1.0.0"}"#,
            br#"{"name":1,"version":"1.0.0"}"#,
        ] {
            let why = refusal(&tgz(&[(
                EntryType::Regular,
                b"package/package.json",
                manifest,
            )]));
            assert!(why.contains("package.json"), "{why}");
        }
        let long = format!(r#"{{"name":"{}","version":"1.0.0"}}"#, "a".repeat(257));
        let why = refusal(&tgz(&[(
            EntryType::Regular,
            b"package/package.json",
            long.as_bytes(),
        )]));
        assert!(why.contains("package.json"), "{why}");
        let why = refusal(&tgz(&[(EntryType::Regular, b"package/x.js", b"")]));
        assert!(why.contains("package.json"), "{why}");
        // A nested one is a file like any other, and a byte order mark is not a mistake.
        let bom = [&b"\xef\xbb\xbf"[..], MANIFEST].concat();
        let good = tgz(&[
            (EntryType::Regular, b"package/package.json", &bom),
            (EntryType::Regular, b"package/sub/package.json", b"{}"),
        ]);
        assert_eq!(unpacked(&good).1, done());
    }

    fn read_error(tgz: &[u8]) -> io::Error {
        let mut out = Vec::new();
        let e = unpack(tgz, &mut out).unwrap_err();
        assert_ne!(out.last(), Some(&COMPLETE));
        e
    }

    #[test]
    fn what_cannot_be_read_is_an_error() {
        read_error(b"this is not gzip at all");
        let good = with_manifest(&[(EntryType::Regular, b"package/x", &[1; 100_000])]);
        read_error(&good[..good.len() / 2]);
        // Only the check at the end of the gzip stream is missing.
        read_error(&good[..good.len() - 4]);

        // A header that claims 8 GiB, with no data.
        let mut header = tar::Header::new_gnu();
        header.set_path("package/huge").unwrap();
        header.set_entry_type(EntryType::Regular);
        header.set_size(8 << 30);
        header.set_cksum();
        read_error(&gz(header.as_bytes()));
    }

    #[test]
    fn an_oversized_header_is_refused_and_says_so() {
        // A long name, a long link and pax records are each read whole before the entry they
        // describe is seen.
        for kind in [
            EntryType::GNULongName,
            EntryType::GNULongLink,
            EntryType::XHeader,
            EntryType::XGlobalHeader,
        ] {
            let mut tar = tar::Builder::new(Vec::new());
            raw(&mut tar, kind, b"././@LongLink", &vec![b'a'; 4 << 20]);
            raw(&mut tar, EntryType::Regular, b"package/x", b"");
            let why = refusal(&gz(&tar.into_inner().unwrap()));
            assert_eq!(why, "its archive has an oversized header", "{kind:?}");
        }
    }

    #[test]
    fn what_an_entry_holds_is_not_header_data() {
        // A folder has no use for content, but it is not a header.
        let big = vec![0; 4 << 20];
        let tgz = with_manifest(&[
            (EntryType::Directory, b"package/lib/", &big),
            (EntryType::Regular, b"package/lib/x", b"x"),
        ]);
        let (files, last) = unpacked(&tgz);
        assert_eq!((files.len(), last), (2, done()));
    }

    #[test]
    fn a_long_path_is_taken_and_one_too_long_is_refused() {
        let build = |name: String| {
            let mut tar = tar::Builder::new(Vec::new());
            raw(
                &mut tar,
                EntryType::Regular,
                b"package/package.json",
                MANIFEST,
            );
            let mut header = tar::Header::new_gnu();
            header.set_size(1);
            header.set_entry_type(EntryType::Regular);
            tar.append_data(&mut header, name, &b"a"[..]).unwrap();
            gz(&tar.into_inner().unwrap())
        };
        let long = format!("{}/{}", "d".repeat(100), "f".repeat(100));
        let (files, last) = unpacked(&build(format!("package/{long}")));
        assert_eq!((files[1].0.as_str(), last), (long.as_str(), done()));
        let why = refusal(&build(format!("package/{}f", "d/".repeat(2100))));
        assert!(why.contains("too long"), "{why}");
    }

    #[test]
    fn any_number_of_files_is_taken() {
        let names: Vec<String> = (0..20_000).map(|i| format!("package/e/{i}")).collect();
        let entries: Vec<(EntryType, &[u8], &[u8])> = names
            .iter()
            .map(|n| (EntryType::Regular, n.as_bytes(), &b""[..]))
            .collect();
        let (files, last) = unpacked(&with_manifest(&entries));
        assert_eq!((files.len(), last), (20_001, done()));
    }
}
