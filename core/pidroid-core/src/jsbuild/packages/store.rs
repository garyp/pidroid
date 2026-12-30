//! The packages on the phone, each under the hash of its compressed file:
//! `downloaded/<sha512 hex>/{pkg.tgz, meta.json, files/…}`, and `staging/` for the one being
//! made. A folder appears under `downloaded/` only whole and checked, by a rename.
//! `incoming/<sha512 hex>.tgz` are compressed files a restored backup brought, not yet checked
//! or unpacked ([`super::add_incoming`]).

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

use super::Integrity;
use crate::disk_space::DiskSpace;

/// The format of `meta.json`. An entry with another, or one that cannot be read, is absent. Once
/// a release has written a format, a later one must migrate the stored packages rather than treat
/// them as absent.
pub const STORE_FORMAT: u32 = 1;
/// The folder, in the store's, of the compressed files a restore brought.
const INCOMING: &str = "incoming";

/// Where the store in `packages_dir` keeps the compressed file of `integrity`, unpacked or not yet.
pub(crate) fn tarball_in(packages_dir: &Path, integrity: &Integrity) -> Option<PathBuf> {
    let hex = integrity.hex();
    let unpacked = packages_dir.join("downloaded").join(&hex).join("pkg.tgz");
    let incoming = packages_dir.join(INCOMING).join(format!("{hex}.tgz"));
    [unpacked, incoming].into_iter().find(|path| path.is_file())
}

pub struct PackageStore {
    dir: PathBuf,
    shipped: Option<PathBuf>,
    disk: DiskSpace,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredPackage {
    pub name: String,
    pub version: String,
    /// The folder of its files.
    pub files: PathBuf,
    /// The bytes of its files.
    pub bytes: u64,
    /// The hash of its compressed file.
    pub integrity: Integrity,
}

/// `meta.json`.
#[derive(serde::Serialize, serde::Deserialize)]
pub(super) struct Meta {
    pub format: u32,
    pub name: String,
    pub version: String,
    pub bytes: u64,
}

/// A folder of its own under `staging/`, removed when dropped unless committed.
pub(super) struct Staging(tempfile::TempDir);

impl Staging {
    /// The folder itself, for what is made in it and not stored.
    pub(super) fn path(&self) -> &Path {
        self.0.path()
    }

    /// Where the compressed file goes, which the entry keeps.
    pub(super) fn tarball(&self) -> PathBuf {
        self.0.path().join("pkg.tgz")
    }

    /// Where the unpacked files go.
    pub(super) fn files(&self) -> PathBuf {
        self.0.path().join("files")
    }
}

/// The package in `folder`, if it holds one of this format.
fn read_entry(folder: &Path) -> Option<StoredPackage> {
    let integrity = Integrity::from_hex(folder.file_name()?.to_str()?)?;
    let meta: Meta = serde_json::from_slice(&fs::read(folder.join("meta.json")).ok()?).ok()?;
    (meta.format == STORE_FORMAT).then(|| StoredPackage {
        name: meta.name,
        version: meta.version,
        files: folder.join("files"),
        bytes: meta.bytes,
        integrity,
    })
}

impl PackageStore {
    /// The store in `packages_dir`, with the build's own packages in the read-only `shipped`
    /// (laid out as `downloaded/` is). Removes what an earlier process left in `staging/`, so
    /// one process opens a store once.
    pub fn open(
        packages_dir: PathBuf,
        shipped: Option<PathBuf>,
        disk: DiskSpace,
    ) -> io::Result<Self> {
        let store = Self {
            dir: packages_dir,
            shipped,
            disk,
        };
        match fs::remove_dir_all(store.dir.join("staging")) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        fs::create_dir_all(store.dir.join("staging"))?;
        fs::create_dir_all(store.downloaded())?;
        crate::datadir::sync_dir(&store.dir)?;
        Ok(store)
    }

    fn downloaded(&self) -> PathBuf {
        self.dir.join("downloaded")
    }

    /// The roots packages are read from, the shipped one first.
    fn roots(&self) -> impl Iterator<Item = PathBuf> + '_ {
        self.shipped.clone().into_iter().chain([self.downloaded()])
    }

    /// The package whose compressed file has this hash.
    pub fn get(&self, integrity: &Integrity) -> Option<StoredPackage> {
        let hex = integrity.hex();
        self.roots().find_map(|root| read_entry(&root.join(&hex)))
    }

    /// Where a restore leaves the compressed file of `integrity`.
    pub(super) fn incoming(&self, integrity: &Integrity) -> PathBuf {
        self.dir
            .join(INCOMING)
            .join(format!("{}.tgz", integrity.hex()))
    }

    /// Every stored package, once each.
    pub fn list(&self) -> io::Result<Vec<StoredPackage>> {
        let mut found = BTreeMap::new();
        for root in self.roots() {
            for entry in fs::read_dir(root)? {
                let entry = entry?;
                if let Some(package) = read_entry(&entry.path()) {
                    found.entry(entry.file_name()).or_insert(package);
                }
            }
        }
        Ok(found.into_values().collect())
    }

    /// Where free storage is claimed.
    pub(super) fn disk(&self) -> &DiskSpace {
        &self.disk
    }

    pub(super) fn staging(&self) -> io::Result<Staging> {
        tempfile::tempdir_in(self.dir.join("staging")).map(Staging)
    }

    /// Makes the finished `staging` the entry of `integrity`, once all of it is on the disk.
    /// An entry already there and whole is kept.
    pub(super) fn commit(
        &self,
        staging: Staging,
        integrity: &Integrity,
        meta: Meta,
    ) -> io::Result<()> {
        let from = staging.0.path();
        let mut file = fs::File::create_new(from.join("meta.json"))?;
        file.write_all(&serde_json::to_vec(&meta)?)?;
        crate::export::sync_tree(from)?;
        let to = self.downloaded().join(integrity.hex());
        if let Err(e) = fs::rename(from, &to) {
            if read_entry(&to).is_some() {
                return Ok(());
            }
            if !to.exists() {
                return Err(e);
            }
            // An entry that cannot be read is absent: this one takes its place.
            fs::remove_dir_all(&to)?;
            fs::rename(from, &to)?;
        }
        // Renamed away: there is nothing left to remove.
        let _ = staging.0.keep();
        crate::datadir::sync_dir(&self.downloaded())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn disk() -> DiskSpace {
        DiskSpace::new(|_| Ok(u64::MAX))
    }

    fn hash(n: u8) -> Integrity {
        Integrity::of([n; 64])
    }

    fn open(dir: &Path, shipped: Option<PathBuf>) -> PackageStore {
        PackageStore::open(dir.join("packages"), shipped, disk()).unwrap()
    }

    fn put(store: &PackageStore, at: &Integrity, name: &str) {
        let staging = store.staging().unwrap();
        fs::write(staging.tarball(), b"tgz").unwrap();
        fs::create_dir_all(staging.files().join("lib")).unwrap();
        fs::write(staging.files().join("lib/a.js"), name).unwrap();
        let meta = Meta {
            format: STORE_FORMAT,
            name: name.into(),
            version: "1.0.0".into(),
            bytes: name.len() as u64,
        };
        store.commit(staging, at, meta).unwrap();
    }

    fn staged(dir: &Path) -> usize {
        fs::read_dir(dir.join("packages/staging")).unwrap().count()
    }

    #[test]
    fn a_committed_package_is_found_again_after_a_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let store = open(dir.path(), None);
        assert_eq!(store.get(&hash(1)), None);
        assert!(store.list().unwrap().is_empty());
        put(&store, &hash(1), "one");
        let found = open(dir.path(), None).get(&hash(1)).unwrap();
        assert_eq!(
            (found.name.as_str(), found.version.as_str(), found.bytes),
            ("one", "1.0.0", 3)
        );
        assert_eq!(fs::read(found.files.join("lib/a.js")).unwrap(), b"one");
        let folder = dir.path().join("packages/downloaded").join(hash(1).hex());
        assert_eq!(fs::read(folder.join("pkg.tgz")).unwrap(), b"tgz");
        assert_eq!(open(dir.path(), None).list().unwrap(), [found]);
        assert_eq!(staged(dir.path()), 0);
    }

    #[test]
    fn staging_is_removed_when_dropped_and_when_opened() {
        let dir = tempfile::tempdir().unwrap();
        let store = open(dir.path(), None);
        drop(store.staging().unwrap());
        assert_eq!(staged(dir.path()), 0);
        // As a process that was killed leaves it.
        fs::create_dir_all(dir.path().join("packages/staging/left/files")).unwrap();
        open(dir.path(), None);
        assert_eq!(staged(dir.path()), 0);
    }

    #[test]
    fn an_entry_that_cannot_be_read_is_absent_and_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let store = open(dir.path(), None);
        put(&store, &hash(1), "one");
        let meta = dir
            .path()
            .join("packages/downloaded")
            .join(hash(1).hex())
            .join("meta.json");
        for text in [
            "",
            "{",
            r#"{"format":2,"name":"one","version":"1.0.0","bytes":3}"#,
        ] {
            fs::write(&meta, text).unwrap();
            assert_eq!(store.get(&hash(1)), None, "{text}");
            assert!(store.list().unwrap().is_empty(), "{text}");
        }
        put(&store, &hash(1), "again");
        assert_eq!(store.get(&hash(1)).unwrap().name, "again");
    }

    #[test]
    fn a_second_commit_of_a_hash_keeps_the_first() {
        let dir = tempfile::tempdir().unwrap();
        let store = open(dir.path(), None);
        put(&store, &hash(1), "one");
        put(&store, &hash(1), "two");
        assert_eq!(store.get(&hash(1)).unwrap().name, "one");
        assert_eq!(staged(dir.path()), 0);
    }

    #[test]
    fn the_shipped_root_is_read_first_and_never_written() {
        let dir = tempfile::tempdir().unwrap();
        // Shipped packages have the layout of downloaded ones.
        put(&open(&dir.path().join("build"), None), &hash(1), "shipped");
        let shipped = dir.path().join("build/packages/downloaded");
        let store = open(dir.path(), Some(shipped.clone()));
        put(&store, &hash(2), "two");
        assert_eq!(store.get(&hash(1)).unwrap().name, "shipped");
        assert!(store.get(&hash(1)).unwrap().files.starts_with(&shipped));
        assert_eq!(fs::read_dir(&shipped).unwrap().count(), 1);
        assert_eq!(store.list().unwrap().len(), 2);
        put(&store, &hash(1), "downloaded");
        assert_eq!(store.get(&hash(1)).unwrap().name, "shipped");
        assert_eq!(store.list().unwrap().len(), 2);
    }
}
