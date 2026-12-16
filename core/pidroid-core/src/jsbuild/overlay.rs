//! The overlay: the phone's local edits to PiDroid's JS, as a set of changes on top of the base
//! source tree ([`super::source`]). Pure data and checks; storage is [`super::generations`].
//!
//! The overlay's content comes from the agent's edits, so it is untrusted: [`Overlay::validate`]
//! is the gate (paths under `src/` only, the snapshot rules' file types, the size caps, and each
//! edit tied to the exact base file it was made against by hash).

use std::collections::BTreeMap;

use pidroid_bundle::Tree;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::source::BaseManifest;

/// Most files an overlay may touch.
pub const MAX_FILES: usize = 128;
/// Most bytes in one file.
pub const MAX_FILE_BYTES: usize = 512 * 1024;
/// Most bytes in all files together.
pub const MAX_TOTAL_BYTES: usize = 4 * 1024 * 1024;
/// The file types of an extension snapshot ([`crate::ext::snapshot::FILE_TYPES`]) plus `.d.ts`
/// (also covered by `.ts`, listed so the rule reads as stated).
pub const FILE_TYPES: [&str; 7] = [".ts", ".d.ts", ".js", ".mjs", ".json", ".md", ".txt"];

/// One changed path.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum OverlayEntry {
    /// A base file with new content; `base_hash` is the SHA-256 (hex) of the base file it replaces.
    Edited { bytes: Vec<u8>, base_hash: String },
    /// A file the base does not have.
    New { bytes: Vec<u8> },
    /// A base file removed; `base_hash` as for `Edited`.
    Deleted { base_hash: String },
}

impl OverlayEntry {
    fn len(&self) -> usize {
        match self {
            Self::Edited { bytes, .. } | Self::New { bytes } => bytes.len(),
            Self::Deleted { .. } => 0,
        }
    }
}

/// Why an overlay was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum OverlayError {
    #[error("unsafe or unsupported path: {0}")]
    BadPath(String),
    #[error("{0}: not a file the base has")]
    NotInBase(String),
    #[error("{0}: the base already has this file")]
    AlreadyInBase(String),
    #[error("{0}: the base file changed since the edit was made")]
    StaleBase(String),
    #[error("an overlay may change at most {MAX_FILES} files")]
    TooManyFiles,
    #[error("{0}: larger than {MAX_FILE_BYTES} bytes")]
    FileTooLarge(String),
    #[error("an overlay may hold at most {MAX_TOTAL_BYTES} bytes in all")]
    TooLarge,
}

/// The local edits: path (relative to the tree root, e.g. `src/agent.ts`) to change.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Overlay {
    pub files: BTreeMap<String, OverlayEntry>,
}

/// SHA-256 as lowercase hex, the form the base manifest uses.
pub fn hex_sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Whether `path` is a safe overlay path: `src/...`, `/`-separated, no empty, `.` or `..`
/// segment, no backslash or NUL, and one of [`FILE_TYPES`].
pub fn check_path(path: &str) -> Result<(), OverlayError> {
    let bad = || OverlayError::BadPath(path.escape_debug().to_string());
    if path.contains('\\') || path.contains('\0') {
        return Err(bad());
    }
    let mut segments = path.split('/');
    if segments.next() != Some("src") {
        return Err(bad());
    }
    let mut n = 0;
    for s in segments {
        if s.is_empty() || s == "." || s == ".." {
            return Err(bad());
        }
        n += 1;
    }
    if n == 0 || !FILE_TYPES.iter().any(|t| path.ends_with(t)) {
        return Err(bad());
    }
    Ok(())
}

impl Overlay {
    /// The base with this overlay applied. Every `Edited` and `Deleted` entry must match the base
    /// file it was made against.
    pub fn apply(&self, base: &Tree) -> Result<Tree, OverlayError> {
        let mut files = base.files.clone();
        for (path, entry) in &self.files {
            match entry {
                OverlayEntry::Edited { bytes, base_hash } => {
                    Self::expect(base, path, base_hash)?;
                    files.insert(path.clone(), bytes.clone());
                }
                OverlayEntry::New { bytes } => {
                    if base.files.contains_key(path) {
                        return Err(OverlayError::AlreadyInBase(path.clone()));
                    }
                    files.insert(path.clone(), bytes.clone());
                }
                OverlayEntry::Deleted { base_hash } => {
                    Self::expect(base, path, base_hash)?;
                    files.remove(path);
                }
            }
        }
        Ok(Tree { files })
    }

    /// [`Self::apply`] on file digests: the digests of the tree `apply` would return, without its bytes, so the
    /// effective tree's identity ([`pidroid_bundle::tree_hash_of_digests`]) is known from the base manifest and the
    /// overlay alone. Every check of `apply` holds here, against the base's digests.
    pub fn apply_digests(
        &self,
        base: &BTreeMap<String, [u8; 32]>,
    ) -> Result<BTreeMap<String, [u8; 32]>, OverlayError> {
        let hex_of = |d: &[u8; 32]| d.iter().map(|b| format!("{b:02x}")).collect::<String>();
        let expect = |path: &str, base_hash: &str| match base.get(path) {
            None => Err(OverlayError::NotInBase(path.into())),
            Some(have) if hex_of(have) != base_hash => Err(OverlayError::StaleBase(path.into())),
            Some(_) => Ok(()),
        };
        let mut files = base.clone();
        for (path, entry) in &self.files {
            match entry {
                OverlayEntry::Edited { bytes, base_hash } => {
                    expect(path, base_hash)?;
                    files.insert(path.clone(), Sha256::digest(bytes).into());
                }
                OverlayEntry::New { bytes } => {
                    if base.contains_key(path) {
                        return Err(OverlayError::AlreadyInBase(path.clone()));
                    }
                    files.insert(path.clone(), Sha256::digest(bytes).into());
                }
                OverlayEntry::Deleted { base_hash } => {
                    expect(path, base_hash)?;
                    files.remove(path);
                }
            }
        }
        Ok(files)
    }

    fn expect(base: &Tree, path: &str, base_hash: &str) -> Result<(), OverlayError> {
        let have = base
            .files
            .get(path)
            .ok_or_else(|| OverlayError::NotInBase(path.into()))?;
        if hex_sha256(have) != base_hash {
            return Err(OverlayError::StaleBase(path.into()));
        }
        Ok(())
    }

    /// A SHA-256 over the entries in path order; the same overlay always has the same digest.
    pub fn digest(&self) -> [u8; 32] {
        let mut h = Sha256::new();
        for (path, entry) in &self.files {
            h.update((path.len() as u64).to_le_bytes());
            h.update(path.as_bytes());
            match entry {
                OverlayEntry::Edited { bytes, base_hash } => {
                    h.update([1u8]);
                    h.update((base_hash.len() as u64).to_le_bytes());
                    h.update(base_hash.as_bytes());
                    h.update((bytes.len() as u64).to_le_bytes());
                    h.update(bytes);
                }
                OverlayEntry::New { bytes } => {
                    h.update([2u8]);
                    h.update((bytes.len() as u64).to_le_bytes());
                    h.update(bytes);
                }
                OverlayEntry::Deleted { base_hash } => {
                    h.update([3u8]);
                    h.update((base_hash.len() as u64).to_le_bytes());
                    h.update(base_hash.as_bytes());
                }
            }
        }
        h.finalize().into()
    }

    /// Checks the caps alone: the number of files, each file's size and the total. A backup checks every generation it
    /// carries with this, as it has no base to compare against.
    pub fn check_caps(&self) -> Result<(), OverlayError> {
        if self.files.len() > MAX_FILES {
            return Err(OverlayError::TooManyFiles);
        }
        let mut total = 0usize;
        for (path, entry) in &self.files {
            if entry.len() > MAX_FILE_BYTES {
                return Err(OverlayError::FileTooLarge(path.clone()));
            }
            total += entry.len();
        }
        if total > MAX_TOTAL_BYTES {
            return Err(OverlayError::TooLarge);
        }
        Ok(())
    }

    /// Checks the overlay against the base manifest and the caps.
    pub fn validate(&self, base: &BaseManifest) -> Result<(), OverlayError> {
        if self.files.len() > MAX_FILES {
            return Err(OverlayError::TooManyFiles);
        }
        let mut total = 0usize;
        for (path, entry) in &self.files {
            check_path(path)?;
            if entry.len() > MAX_FILE_BYTES {
                return Err(OverlayError::FileTooLarge(path.clone()));
            }
            total += entry.len();
            match entry {
                OverlayEntry::Edited { base_hash, .. } | OverlayEntry::Deleted { base_hash } => {
                    match base.files.get(path) {
                        None => return Err(OverlayError::NotInBase(path.clone())),
                        Some(h) if h != base_hash => {
                            return Err(OverlayError::StaleBase(path.clone()))
                        }
                        Some(_) => {}
                    }
                }
                OverlayEntry::New { .. } => {
                    if base.files.contains_key(path) {
                        return Err(OverlayError::AlreadyInBase(path.clone()));
                    }
                }
            }
        }
        if total > MAX_TOTAL_BYTES {
            return Err(OverlayError::TooLarge);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base_tree() -> Tree {
        let mut files = BTreeMap::new();
        files.insert("src/a.ts".to_string(), b"a".to_vec());
        files.insert("src/b.ts".to_string(), b"b".to_vec());
        files.insert("src/c.ts".to_string(), b"c".to_vec());
        files.insert("build-config.json".to_string(), b"{}".to_vec());
        Tree { files }
    }

    fn manifest(t: &Tree) -> BaseManifest {
        BaseManifest {
            files: t
                .files
                .iter()
                .map(|(p, b)| (p.clone(), hex_sha256(b)))
                .collect(),
            build_commit: "c".into(),
            repo_commit: String::new(),
            interface_version: 1,
            rolldown: "r".into(),
            quickjs: "q".into(),
        }
    }

    fn edited(base: &Tree, path: &str, bytes: &[u8]) -> OverlayEntry {
        OverlayEntry::Edited {
            bytes: bytes.to_vec(),
            base_hash: hex_sha256(&base.files[path]),
        }
    }

    #[test]
    fn apply_replaces_adds_and_deletes() {
        let base = base_tree();
        let mut o = Overlay::default();
        o.files
            .insert("src/a.ts".into(), edited(&base, "src/a.ts", b"A"));
        o.files.insert(
            "src/new.ts".into(),
            OverlayEntry::New {
                bytes: b"n".to_vec(),
            },
        );
        o.files.insert(
            "src/b.ts".into(),
            OverlayEntry::Deleted {
                base_hash: hex_sha256(b"b"),
            },
        );
        o.validate(&manifest(&base)).unwrap();
        let t = o.apply(&base).unwrap();
        assert_eq!(t.files["src/a.ts"], b"A");
        assert_eq!(t.files["src/new.ts"], b"n");
        assert!(!t.files.contains_key("src/b.ts"));
        assert_eq!(t.files["src/c.ts"], b"c");
        // The base is untouched.
        assert_eq!(base.files["src/a.ts"], b"a");
    }

    #[test]
    fn apply_digests_is_the_identity_of_apply() {
        let base = base_tree();
        let base_digests = pidroid_bundle::file_digests(&base);
        let identity = |o: &Overlay| {
            pidroid_bundle::tree_hash_of_digests(&o.apply_digests(&base_digests).unwrap())
        };
        // No overlay: the base's own hash.
        assert_eq!(
            identity(&Overlay::default()),
            pidroid_bundle::tree_hash(&base)
        );
        let mut o = Overlay::default();
        o.files
            .insert("src/a.ts".into(), edited(&base, "src/a.ts", b"A"));
        o.files.insert(
            "src/new.ts".into(),
            OverlayEntry::New {
                bytes: b"n".to_vec(),
            },
        );
        o.files.insert(
            "src/b.ts".into(),
            OverlayEntry::Deleted {
                base_hash: hex_sha256(b"b"),
            },
        );
        // The hash of the digests is the hash of the tree `apply` returns.
        assert_eq!(
            identity(&o),
            pidroid_bundle::tree_hash(&o.apply(&base).unwrap())
        );
        assert_ne!(identity(&o), pidroid_bundle::tree_hash(&base));
        // A changed overlay file changes the key; the same bytes do not.
        let mut o2 = o.clone();
        o2.files
            .insert("src/a.ts".into(), edited(&base, "src/a.ts", b"A2"));
        assert_ne!(identity(&o), identity(&o2));
        let mut o3 = o.clone();
        o3.files
            .insert("src/a.ts".into(), edited(&base, "src/a.ts", b"A"));
        assert_eq!(identity(&o), identity(&o3));
        // The refusals are `apply`'s.
        let mut stale = Overlay::default();
        stale.files.insert(
            "src/a.ts".into(),
            OverlayEntry::Edited {
                bytes: b"A".to_vec(),
                base_hash: hex_sha256(b"older a"),
            },
        );
        assert_eq!(
            stale.apply_digests(&base_digests).unwrap_err(),
            stale.apply(&base).unwrap_err()
        );
        let mut again = Overlay::default();
        again.files.insert(
            "src/a.ts".into(),
            OverlayEntry::New {
                bytes: b"x".to_vec(),
            },
        );
        assert_eq!(
            again.apply_digests(&base_digests).unwrap_err(),
            again.apply(&base).unwrap_err()
        );
        let mut gone = Overlay::default();
        gone.files.insert(
            "src/zz.ts".into(),
            OverlayEntry::Deleted {
                base_hash: hex_sha256(b"z"),
            },
        );
        assert_eq!(
            gone.apply_digests(&base_digests).unwrap_err(),
            gone.apply(&base).unwrap_err()
        );
    }

    #[test]
    fn apply_refuses_a_stale_base_hash() {
        let base = base_tree();
        let mut o = Overlay::default();
        o.files.insert(
            "src/a.ts".into(),
            OverlayEntry::Edited {
                bytes: b"A".to_vec(),
                base_hash: hex_sha256(b"older a"),
            },
        );
        assert_eq!(
            o.apply(&base).unwrap_err(),
            OverlayError::StaleBase("src/a.ts".into())
        );
        assert_eq!(
            o.validate(&manifest(&base)).unwrap_err(),
            OverlayError::StaleBase("src/a.ts".into())
        );
        let mut d = Overlay::default();
        d.files.insert(
            "src/a.ts".into(),
            OverlayEntry::Deleted {
                base_hash: hex_sha256(b"x"),
            },
        );
        assert!(matches!(d.apply(&base), Err(OverlayError::StaleBase(_))));
        // Edits of files the base lacks, and new files the base has, are refused too.
        let mut e = Overlay::default();
        e.files.insert(
            "src/zzz.ts".into(),
            OverlayEntry::Edited {
                bytes: vec![],
                base_hash: hex_sha256(b"a"),
            },
        );
        assert!(matches!(e.apply(&base), Err(OverlayError::NotInBase(_))));
        let mut n = Overlay::default();
        n.files
            .insert("src/a.ts".into(), OverlayEntry::New { bytes: vec![] });
        assert!(matches!(
            n.apply(&base),
            Err(OverlayError::AlreadyInBase(_))
        ));
    }

    #[test]
    fn validate_rejects_paths_outside_src() {
        let base = base_tree();
        let m = manifest(&base);
        for path in [
            "node_modules/x",
            "node_modules/x.js",
            "../x.ts",
            "/abs.ts",
            "src/../../x.ts",
            "src/../build-config.json",
            "src/./a.ts",
            "src//a.ts",
            "src/a\\b.ts",
            "src/a\0.ts",
            "build-config.json",
            "src/",
            "src",
            "src/a.exe",
            "src/a.ts/",
            "srcx/a.ts",
        ] {
            let mut o = Overlay::default();
            o.files
                .insert(path.into(), OverlayEntry::New { bytes: vec![] });
            assert!(
                matches!(o.validate(&m), Err(OverlayError::BadPath(_))),
                "{path:?}"
            );
        }
        for path in [
            "src/x.ts",
            "src/lib/x.d.ts",
            "src/x.mjs",
            "src/x.json",
            "src/x.md",
            "src/x.txt",
            "src/x.js",
        ] {
            let mut o = Overlay::default();
            o.files
                .insert(path.into(), OverlayEntry::New { bytes: vec![] });
            o.validate(&m).unwrap_or_else(|e| panic!("{path}: {e}"));
        }
    }

    #[test]
    fn validate_enforces_size_caps() {
        let base = base_tree();
        let m = manifest(&base);
        let new = |n: usize| OverlayEntry::New { bytes: vec![0; n] };
        // File count: 128 is fine, 129 is not.
        let mut o = Overlay::default();
        for i in 0..MAX_FILES {
            o.files.insert(format!("src/n{i}.ts"), new(1));
        }
        o.validate(&m).unwrap();
        o.files.insert("src/n128.ts".into(), new(1));
        assert_eq!(o.validate(&m).unwrap_err(), OverlayError::TooManyFiles);
        // One file: 512 KiB is fine, one more byte is not.
        let mut o = Overlay::default();
        o.files.insert("src/big.ts".into(), new(MAX_FILE_BYTES));
        o.validate(&m).unwrap();
        o.files.insert("src/big.ts".into(), new(MAX_FILE_BYTES + 1));
        assert_eq!(
            o.validate(&m).unwrap_err(),
            OverlayError::FileTooLarge("src/big.ts".into())
        );
        // Total: 8 x 512 KiB = 4 MiB is fine, one more byte is not.
        let mut o = Overlay::default();
        for i in 0..8 {
            o.files.insert(format!("src/f{i}.ts"), new(MAX_FILE_BYTES));
        }
        o.validate(&m).unwrap();
        o.files.insert("src/g.ts".into(), new(1));
        assert_eq!(o.validate(&m).unwrap_err(), OverlayError::TooLarge);
    }

    #[test]
    fn digest_is_stable_and_order_independent() {
        let base = base_tree();
        let mut a = Overlay::default();
        a.files
            .insert("src/a.ts".into(), edited(&base, "src/a.ts", b"A"));
        a.files.insert(
            "src/n.ts".into(),
            OverlayEntry::New {
                bytes: b"n".to_vec(),
            },
        );
        let mut b = Overlay::default();
        b.files.insert(
            "src/n.ts".into(),
            OverlayEntry::New {
                bytes: b"n".to_vec(),
            },
        );
        b.files
            .insert("src/a.ts".into(), edited(&base, "src/a.ts", b"A"));
        assert_eq!(a.digest(), b.digest());
        assert_eq!(a.digest(), a.clone().digest());
        b.files.insert(
            "src/n.ts".into(),
            OverlayEntry::New {
                bytes: b"m".to_vec(),
            },
        );
        assert_ne!(a.digest(), b.digest());
        // Kind matters: an edit and a new file with the same bytes differ.
        let mut c = Overlay::default();
        c.files.insert(
            "src/x.ts".into(),
            OverlayEntry::New {
                bytes: b"n".to_vec(),
            },
        );
        let mut d = Overlay::default();
        d.files.insert(
            "src/x.ts".into(),
            OverlayEntry::Edited {
                bytes: b"n".to_vec(),
                base_hash: String::new(),
            },
        );
        assert_ne!(c.digest(), d.digest());
    }
}
