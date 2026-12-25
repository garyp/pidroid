//! The bundled resources (plan 1d Task 4): the read-only `/resources` mount, holding PiDroid's
//! agent docs, examples, generated skills and the sources of the packages extensions import.
//!
//! `build.rs` packs `runtime-js/dist/resources` into one deterministic gzip tar, embedded here.
//! It is one archive, not loose files, because native libraries are stored uncompressed in the
//! APK. [`install_resources`] unpacks it into `<data>/vfs/resources` when its digest changed;
//! the VFS serves that directory read-only (`fs:/resources:read` allow, write denied), and the
//! export leaves it out (it only exports `vfs/files` and `vfs/extensions`).

use std::io::Write;
use std::path::{Component, Path};

/// The packed `/resources` tree (gzip tar), as `build.rs` wrote it.
pub static RESOURCES_TGZ: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/resources.tar.gz"));

/// The SHA-256 of [`RESOURCES_TGZ`] (lowercase hex), computed by `build.rs`.
pub const RESOURCES_SHA256: &str = env!("PIDROID_RESOURCES_SHA256");

/// The mount's directory under the VFS root.
const DIR: &str = "resources";
/// The built-in skills' directory under [`DIR`].
pub const SKILLS_DIR: &str = "skills";
/// The stamp inside an installed directory: the digest of the archive it was unpacked from.
pub(crate) const STAMP: &str = ".sha256";
/// Where the archive is unpacked before it replaces its directory: `<name>.tmp`.
#[cfg(test)]
const TMP: &str = "resources.tmp";
/// Where the old tree goes during the swap, deleted right after: `<name>.old`.
#[cfg(test)]
const OLD: &str = "resources.old";

/// Unpacks [`RESOURCES_TGZ`] into `<vfs_root>/resources` (through `resources.tmp`, then a swap)
/// unless `<vfs_root>/resources/.sha256` already holds [`RESOURCES_SHA256`]; returns whether it
/// unpacked. A tree left by an interrupted install is replaced: the unpacked tree is synced,
/// then the stamp is written last. Failing to delete the replaced tree afterwards is only
/// logged (`Ok(true)`); the next start removes it.
pub fn install_resources(vfs_root: &Path) -> std::io::Result<bool> {
    install(vfs_root, RESOURCES_TGZ, RESOURCES_SHA256, true)
}

/// [`install_resources`] without the sync of the unpacked tree (test hooks): a test agent in a
/// throwaway directory does not need a power-loss guarantee, and syncing ~1,500 files costs
/// about a second per start. Shipped builds have no such entry point.
#[cfg(feature = "test-hooks")]
pub fn install_resources_unsynced(vfs_root: &Path) -> std::io::Result<bool> {
    install(vfs_root, RESOURCES_TGZ, RESOURCES_SHA256, false)
}

fn install(vfs_root: &Path, archive: &[u8], sha256: &str, sync: bool) -> std::io::Result<bool> {
    install_archive(vfs_root, DIR, archive, sha256, sync)
}

/// Unpacks the gzip tar `archive` into `<parent>/<name>` (through `<name>.tmp`, then a swap) unless
/// `<parent>/<name>/.sha256` already holds `sha256`; returns whether it unpacked. The one
/// install both archives share: the resources and the base of PiDroid's JavaScript
/// ([`crate::jsbuild::source`]).
pub(crate) fn install_archive(
    parent: &Path,
    name: &str,
    archive: &[u8],
    sha256: &str,
    sync: bool,
) -> std::io::Result<bool> {
    let vfs_root = parent;
    let dir = vfs_root.join(name);
    let (tmp, old) = (
        vfs_root.join(format!("{name}.tmp")),
        vfs_root.join(format!("{name}.old")),
    );
    for leftover in [&tmp, &old] {
        if leftover.exists() {
            std::fs::remove_dir_all(leftover)?;
        }
    }
    if std::fs::read_to_string(dir.join(STAMP)).is_ok_and(|s| s == sha256) {
        return Ok(false);
    }
    std::fs::create_dir_all(&tmp)?;
    unpack(archive, &tmp)?;
    // Every unpacked file and directory reaches the disk before the stamp that vouches for them,
    // so a power loss cannot leave short files behind a matching stamp.
    if sync {
        crate::export::sync_tree(&tmp)?;
    }
    let mut stamp = std::fs::File::create(tmp.join(STAMP))?;
    stamp.write_all(sha256.as_bytes())?;
    stamp.sync_all()?;
    if dir.exists() {
        std::fs::rename(&dir, &old)?;
    }
    std::fs::rename(&tmp, &dir)?;
    crate::datadir::sync_dir(vfs_root)?;
    // The new tree is in place; a leftover old one is only wasted space, removed at the next start.
    match std::fs::remove_dir_all(&old) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => log::warn!(
            target: "pidroid::resources",
            "resources installed, but {} could not be removed: {e}",
            old.display()
        ),
    }
    Ok(true)
}

/// The file under `/resources` that says which commit of PiDroid's source this app was built from: `{"base": "<40 hex>"}`,
/// the commit tagged `pidroid-base-*` in the source repository.
const SOURCE_INFO: &str = "pidroid-source.json";

/// Writes [`SOURCE_INFO`] unless it already says `repo_commit`. It runs after [`install_resources`], which replaces the
/// whole `resources` directory when the app's copy changed.
pub fn write_source_info(vfs_root: &Path, repo_commit: &str) -> std::io::Result<()> {
    let resources = vfs_root.join(DIR);
    std::fs::create_dir_all(&resources)?;
    let text = serde_json::json!({ "base": repo_commit }).to_string();
    let path = resources.join(SOURCE_INFO);
    if std::fs::read_to_string(&path).is_ok_and(|have| have == text) {
        return Ok(());
    }
    let tmp = resources.join(format!("{SOURCE_INFO}.tmp"));
    let mut file = std::fs::File::create(&tmp)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    std::fs::rename(&tmp, &path)?;
    crate::datadir::sync_dir(&resources)
}

/// Installs the built-in skills of the running build (`/resources/skills/<name>/<file>`): packs `skills` into a gzip tar
/// and unpacks it through [`install_archive`] (so the swap is atomic and a bad path is refused), stamped by `key`, the
/// build's cache key. Returns whether it unpacked; a build already installed is left alone. It runs after
/// [`install_resources`], which replaces the whole `resources` directory when the app's copy changed.
pub fn install_skills(
    vfs_root: &Path,
    skills: &[crate::jsbuild::SkillFiles],
    key: &str,
    sync: bool,
) -> std::io::Result<bool> {
    let resources = vfs_root.join(DIR);
    std::fs::create_dir_all(&resources)?;
    let mut tar = tar::Builder::new(flate2::write::GzEncoder::new(
        Vec::new(),
        flate2::Compression::fast(),
    ));
    for skill in skills {
        for (path, text) in &skill.files {
            let mut header = tar::Header::new_gnu();
            header.set_size(text.len() as u64);
            header.set_mode(0o644);
            header.set_mtime(0);
            tar.append_data(
                &mut header,
                format!("{}/{path}", skill.name),
                text.as_bytes(),
            )?;
        }
    }
    let archive = tar.into_inner()?.finish()?;
    install_archive(&resources, SKILLS_DIR, &archive, key, sync)
}

/// Unpacks the gzip tar `archive` into `to`: regular files and directories only, each path
/// relative and without `..`.
fn unpack(archive: &[u8], to: &Path) -> std::io::Result<()> {
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(archive));
    tar.set_preserve_mtime(false);
    tar.set_preserve_permissions(false);
    tar.set_overwrite(false);
    for entry in tar.entries()? {
        let mut entry = entry?;
        let kind = entry.header().entry_type();
        if !matches!(kind, tar::EntryType::Regular | tar::EntryType::Directory) {
            return Err(std::io::Error::other(format!(
                "resources: unexpected entry type {kind:?}"
            )));
        }
        let path = entry.path()?.into_owned();
        if !path
            .components()
            .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
        {
            return Err(std::io::Error::other(format!(
                "resources: bad path {}",
                path.display()
            )));
        }
        entry.unpack_in(to)?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "resources_pack.rs"]
mod pack;

#[cfg(test)]
mod tests {
    use super::*;

    fn digest(bytes: &[u8]) -> String {
        use sha2::{Digest, Sha256};
        Sha256::digest(bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    fn tree(root: &Path) {
        std::fs::create_dir_all(root.join("docs/deep")).unwrap();
        std::fs::write(root.join("README.md"), "# hi\n").unwrap();
        std::fs::write(root.join("docs/a.md"), "a").unwrap();
        std::fs::write(root.join("docs/deep/b.js"), "b").unwrap();
        // A name longer than the 100 bytes a plain tar header holds.
        std::fs::write(root.join("docs").join("n".repeat(150)), "long").unwrap();
    }

    #[test]
    fn archive_is_deterministic() {
        let a = tempfile::tempdir().unwrap();
        tree(a.path());
        let first = pack::pack_dir(a.path()).unwrap();
        let second = pack::pack_dir(a.path()).unwrap();
        assert_eq!(digest(&first), digest(&second));
        // Another copy of the same tree, made later (other mtimes, inodes and creation order).
        std::thread::sleep(std::time::Duration::from_millis(20));
        let b = tempfile::tempdir().unwrap();
        tree(b.path());
        assert_eq!(digest(&first), digest(&pack::pack_dir(b.path()).unwrap()));
    }

    #[test]
    fn pack_refuses_symlinks() {
        let a = tempfile::tempdir().unwrap();
        tree(a.path());
        std::os::unix::fs::symlink("/etc", a.path().join("docs/link")).unwrap();
        assert!(pack::pack_dir(a.path()).is_err());
    }

    #[test]
    fn pack_then_install_round_trips() {
        let src = tempfile::tempdir().unwrap();
        tree(src.path());
        let archive = pack::pack_dir(src.path()).unwrap();
        let vfs = tempfile::tempdir().unwrap();
        assert!(install(vfs.path(), &archive, "x", true).unwrap());
        let dir = vfs.path().join(DIR);
        assert_eq!(
            std::fs::read_to_string(dir.join("docs/deep/b.js")).unwrap(),
            "b"
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("docs").join("n".repeat(150))).unwrap(),
            "long"
        );
        assert_eq!(std::fs::read_to_string(dir.join(STAMP)).unwrap(), "x");
        assert!(!install(vfs.path(), &archive, "x", true).unwrap());
        assert!(!vfs.path().join(TMP).exists() && !vfs.path().join(OLD).exists());
    }

    #[test]
    fn embedded_archive_matches_its_digest() {
        assert_eq!(digest(RESOURCES_TGZ), RESOURCES_SHA256);
    }

    fn skill(name: &str, body: &str) -> crate::jsbuild::SkillFiles {
        crate::jsbuild::SkillFiles {
            name: name.into(),
            description: "d".into(),
            files: [
                ("SKILL.md".to_string(), body.to_string()),
                ("deep/more.md".to_string(), "m".to_string()),
            ]
            .into(),
        }
    }

    #[test]
    fn skills_installed_atomically_and_stamped_by_key() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("resources/skills");
        let one = [skill("demo", "one")];
        assert!(install_skills(root.path(), &one, "key-1", true).unwrap());
        assert_eq!(
            std::fs::read_to_string(dir.join("demo/SKILL.md")).unwrap(),
            "one"
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("demo/deep/more.md")).unwrap(),
            "m"
        );
        assert_eq!(std::fs::read_to_string(dir.join(STAMP)).unwrap(), "key-1");
        // The same key is left alone, even if the files were changed by hand.
        std::fs::write(dir.join("demo/SKILL.md"), "hand").unwrap();
        assert!(!install_skills(root.path(), &one, "key-1", true).unwrap());
        assert_eq!(
            std::fs::read_to_string(dir.join("demo/SKILL.md")).unwrap(),
            "hand"
        );
        // Another build replaces the whole directory: a removed skill goes, the stamp follows the key, no
        // temporary or old directory stays.
        let two = [skill("other", "two")];
        assert!(install_skills(root.path(), &two, "key-2", true).unwrap());
        assert!(!dir.join("demo").exists());
        assert_eq!(
            std::fs::read_to_string(dir.join("other/SKILL.md")).unwrap(),
            "two"
        );
        assert_eq!(std::fs::read_to_string(dir.join(STAMP)).unwrap(), "key-2");
        let left: Vec<_> = std::fs::read_dir(root.path().join("resources"))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(left, ["skills"]);
        // A path out of the directory is refused and leaves the installed build as it was.
        let mut bad = skill("bad", "x");
        bad.files.insert("../escape.md".into(), "x".into());
        assert!(install_skills(root.path(), &[bad], "key-3", true).is_err());
        assert_eq!(std::fs::read_to_string(dir.join(STAMP)).unwrap(), "key-2");
    }
}
