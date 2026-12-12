// Packs a directory into a deterministic gzip tar (plan 1d Task 4). Shared by build.rs, which
// packs `runtime-js/dist/resources` into the archive the core embeds, and by the unit tests of
// `resources.rs` (`#[path]`); it is not a module of the library otherwise.
//
// Entries are sorted by path (bytewise), directories before their contents; each has mtime 0,
// uid/gid 0, no owner names, and mode 0755 (directories) or 0644 (files). Anything but a regular
// file or a directory (a symlink) fails the pack. The gzip header carries no name and mtime 0.

use std::io::Write;
use std::path::Path;

/// The gzip tar of everything under `dir` (not `dir` itself), as described above.
pub fn pack_dir(dir: &Path) -> std::io::Result<Vec<u8>> {
    let gz = flate2::GzBuilder::new()
        .mtime(0)
        .write(Vec::new(), flate2::Compression::best());
    let mut tar = tar::Builder::new(gz);
    tar.mode(tar::HeaderMode::Deterministic);
    add_dir(&mut tar, dir, "")?;
    let mut gz = tar.into_inner()?;
    gz.flush()?;
    gz.finish()
}

fn header(kind: tar::EntryType, mode: u32, size: u64) -> tar::Header {
    let mut h = tar::Header::new_gnu();
    h.set_entry_type(kind);
    h.set_mode(mode);
    h.set_size(size);
    h.set_mtime(0);
    h.set_uid(0);
    h.set_gid(0);
    h
}

fn add_dir<W: Write>(tar: &mut tar::Builder<W>, dir: &Path, rel: &str) -> std::io::Result<()> {
    let mut names = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name().into_string().map_err(|n| {
            std::io::Error::other(format!("{}: name is not UTF-8: {n:?}", dir.display()))
        })?;
        names.push(name);
    }
    names.sort();
    for name in names {
        let path = dir.join(&name);
        let child = if rel.is_empty() {
            name
        } else {
            format!("{rel}/{name}")
        };
        let meta = std::fs::symlink_metadata(&path)?;
        if meta.is_dir() {
            let mut h = header(tar::EntryType::Directory, 0o755, 0);
            tar.append_data(&mut h, format!("{child}/"), std::io::empty())?;
            add_dir(tar, &path, &child)?;
        } else if meta.is_file() {
            let bytes = std::fs::read(&path)?;
            let mut h = header(tar::EntryType::Regular, 0o644, bytes.len() as u64);
            tar.append_data(&mut h, &child, bytes.as_slice())?;
        } else {
            return Err(std::io::Error::other(format!(
                "{}: not a regular file or directory",
                path.display()
            )));
        }
    }
    Ok(())
}
