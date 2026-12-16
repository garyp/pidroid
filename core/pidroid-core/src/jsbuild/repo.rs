//! PiDroid's own source as git on the phone: the store Rust keeps (`<data>/js/git`, a bare repository only Rust
//! writes) and the user's working copy (`/files/repos/pidroid`), both seeded from the pack the base archive ships
//! (`<data>/js/base/repo/`, see `runtime-js/scripts/pack-repo.mjs`). Design:
//! `docs/superpowers/specs/2026-12-16-pidroid-v2-git-source-editing-design.md` sections 1 and 2.
//!
//! The pack holds the shipped commit ([`super::BaseManifest::repo_commit`]) and the trees and blobs of its tree,
//! never its parents. In a dirty build it also holds the commit the synthetic "Uncommitted changes in this build"
//! commit sits on, without that commit's tree. A repository that has the pack therefore needs a `shallow` file
//! naming the commit whose parents are not in the pack (the shipped commit itself in a clean build, its parent in a
//! dirty one), so git does not look for the missing history.
//!
//! Rust checks out only in folders it created itself: the store has no work tree, and a new working copy is built in
//! a `.pidroid-seed-<pid>` folder and renamed into place, so a cut-off start leaves only that folder (removed by the
//! next call). A working copy that already exists is the user's: Rust adds the pack's files, the `shallow` entry and
//! the base tag to it, writing plain files only after checking that the directories involved are real directories,
//! and touches nothing else (not `HEAD`, branches, the index, the configuration or the work tree).

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use gix::ObjectId;

use super::git::{self, GitError};
use super::source::BaseTree;
use crate::broker::capability::Mode;
use crate::broker::path::{self, Match, Verb};
use crate::broker::{BrokerError, GrantAdmin, GrantScope, GrantSpec};

/// The working copy's VFS path.
pub const WORKING_COPY: &str = "/files/repos/pidroid";

/// `origin` of the working copy (unused until the user fetches or pushes).
pub const ORIGIN: &str = "https://github.com/garyp/pidroid";

/// The branch the working copy starts on.
const BRANCH: &str = "main";

/// The name of the tag that marks a shipped commit in the working copy.
pub fn base_tag(repo_commit: &str) -> String {
    format!("pidroid-base-{}", &repo_commit[..12.min(repo_commit.len())])
}

/// Prefix of the folder a new working copy is built in, inside `<files>/repos`.
const SEED_PREFIX: &str = ".pidroid-seed-";

/// The file in `<data>/js` that says the write grant on the working copy is still owed ([`ensure_grant`]).
const GRANT_PENDING: &str = "working-copy-grant";

/// The bare store Rust keeps: `<data>/js/git`.
pub fn store_dir(root: &Path) -> PathBuf {
    root.join("js").join("git")
}

/// What [`seed`] did to the working copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SeedReport {
    /// It did not exist: built from the shipped pack and checked out.
    Created,
    /// It existed: the shipped pack, its `shallow` entry or its tag was added.
    Updated,
    /// It existed and already had everything.
    Unchanged,
    /// Something is at its path (or its parent's) that is not a repository Rust may add files to; left alone.
    NotARepo,
}

/// The shipped pack and the commit it carries.
struct Shipped {
    pack: PathBuf,
    idx: PathBuf,
    /// `pack-<hash>`.
    stem: String,
    commit: ObjectId,
    tag: String,
    /// The commit whose parents are not in the pack, and those parents; read from the pack on first use.
    shallow: Option<(ObjectId, Vec<ObjectId>)>,
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

fn from_git(e: GitError) -> io::Error {
    match e {
        GitError::Io(e) => e,
        other => invalid(format!("PiDroid's shipped repository: {other}")),
    }
}

impl Shipped {
    /// The pack in `<base>/repo/`: exactly one `pack-<40 hex>.pack` with its `.idx`.
    fn find(base: &BaseTree) -> io::Result<Shipped> {
        let hex = &base.manifest.repo_commit;
        let commit = ObjectId::from_hex(hex.as_bytes())
            .map_err(|_| invalid("the base manifest's repo_commit is not a commit id"))?;
        let dir = base.dir.join("repo");
        let mut stems = Vec::new();
        for entry in fs::read_dir(&dir)? {
            let name = entry?.file_name();
            let Some(name) = name.to_str() else { continue };
            if let Some(stem) = name.strip_suffix(".pack") {
                let hash = stem.strip_prefix("pack-").unwrap_or("");
                if hash.len() == 40 && hash.bytes().all(|b| b.is_ascii_hexdigit()) {
                    stems.push(stem.to_string());
                }
            }
        }
        let [stem] = <[String; 1]>::try_from(stems)
            .map_err(|_| invalid("the base archive's repo/ does not hold exactly one pack"))?;
        let (pack, idx) = (
            dir.join(format!("{stem}.pack")),
            dir.join(format!("{stem}.idx")),
        );
        if !idx.is_file() {
            return Err(invalid("the base archive's pack has no index"));
        }
        Ok(Shipped {
            pack,
            idx,
            stem,
            tag: base_tag(hex),
            commit,
            shallow: None,
        })
    }

    /// The commit of the pack whose parents the pack lacks, found by reading the pack alone (a repository that
    /// has other commits too would hide the boundary): from the shipped commit, down the parents the pack has.
    fn shallow(&mut self, root: &Path) -> io::Result<(ObjectId, Vec<ObjectId>)> {
        if let Some(found) = &self.shallow {
            return Ok(found.clone());
        }
        let scratch = root.join("js").join("git-scratch");
        remove_any(&scratch)?;
        let found = (|| -> io::Result<_> {
            skeleton(&scratch, true)?;
            let packs = scratch.join("objects").join("pack");
            fs::copy(&self.pack, packs.join(format!("{}.pack", self.stem)))?;
            fs::copy(&self.idx, packs.join(format!("{}.idx", self.stem)))?;
            let repo = git::open_isolated(&scratch).map_err(from_git)?;
            let mut at = self.commit;
            for _ in 0..1000 {
                let commit = git::read_commit(&repo, at).map_err(from_git)?;
                match commit
                    .parents
                    .iter()
                    .copied()
                    .find(|p| repo.find_header(*p).is_ok())
                {
                    Some(parent) => at = parent,
                    None => return Ok((at, commit.parents.to_vec())),
                }
            }
            Err(invalid("the shipped repository has too many commits"))
        })();
        let _ = fs::remove_dir_all(&scratch);
        let found = found?;
        self.shallow = Some(found.clone());
        Ok(found)
    }
}

/// Removes a file, directory or symlink if it exists (never following a symlink).
fn remove_any(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

fn is_real_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_dir())
}

fn exists(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

/// Creates a new file at `path`, replacing whatever entry is there: a planted symlink is removed, never written
/// through, and `create_new` refuses to open one that appears in between.
fn create_new_file(path: &Path) -> io::Result<File> {
    remove_any(path)?;
    OpenOptions::new().write(true).create_new(true).open(path)
}

/// Writes `bytes` to `dest` through a temporary file beside it, syncing both.
fn write_atomic(dest: &Path, bytes: &[u8]) -> io::Result<()> {
    let tmp = dest.with_extension("pidroid-tmp");
    let mut f = create_new_file(&tmp)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    fs::rename(&tmp, dest)?;
    crate::datadir::sync_dir(dest.parent().unwrap_or(Path::new(".")))
}

/// Copies `src` to `tmp` (synced), then renames it to `dest`.
fn copy_synced(src: &Path, tmp: &Path, dest: &Path) -> io::Result<()> {
    let mut input = File::open(src)?;
    let mut out = create_new_file(tmp)?;
    io::copy(&mut input, &mut out)?;
    out.sync_all()?;
    drop(out);
    fs::rename(tmp, dest)?;
    crate::datadir::sync_dir(dest.parent().unwrap_or(Path::new(".")))
}

/// The directories of a git directory at `dir` (bare or the `.git` of a working copy), with `HEAD` on the branch.
fn skeleton(dir: &Path, bare: bool) -> io::Result<()> {
    for sub in ["objects/pack", "objects/info", "refs/heads", "refs/tags"] {
        fs::create_dir_all(dir.join(sub))?;
    }
    write_atomic(
        &dir.join("HEAD"),
        format!("ref: refs/heads/{BRANCH}\n").as_bytes(),
    )?;
    let mut config = format!(
        "[core]\n\trepositoryformatversion = 0\n\tfilemode = true\n\tbare = {bare}\n"
    );
    if !bare {
        config.push_str(&format!(
            "\tlogallrefupdates = true\n[remote \"origin\"]\n\turl = {ORIGIN}\n\tfetch = +refs/heads/*:refs/remotes/origin/*\n\
             [branch \"{BRANCH}\"]\n\tremote = origin\n\tmerge = refs/heads/{BRANCH}\n"
        ));
    }
    write_atomic(&dir.join("config"), config.as_bytes())
}

/// Adds `id` to the `shallow` file in git directory `dir` (one commit id per line), keeping what it has.
fn add_shallow(dir: &Path, id: ObjectId) -> io::Result<()> {
    let file = dir.join("shallow");
    let mut text = match fs::symlink_metadata(&file) {
        Ok(m) if m.is_file() => fs::read_to_string(&file)?,
        Ok(_) => return Err(invalid("shallow is not a regular file")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e),
    };
    let hex = id.to_string();
    if text.lines().any(|l| l.trim() == hex) {
        return Ok(());
    }
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(&hex);
    text.push('\n');
    write_atomic(&file, text.as_bytes())
}

/// Puts the shipped pack into the `objects/pack` directory `packs` unless its index is already there.
/// Returns whether it was added.
fn add_pack(shipped: &Shipped, packs: &Path) -> io::Result<bool> {
    let idx = packs.join(format!("{}.idx", shipped.stem));
    if exists(&idx) {
        return Ok(false);
    }
    let tmp = packs.join(format!("tmp_pack_pidroid_{}", std::process::id()));
    copy_synced(
        &shipped.pack,
        &tmp,
        &packs.join(format!("{}.pack", shipped.stem)),
    )?;
    // git finds a pack through its index, so the index goes last.
    copy_synced(&shipped.idx, &tmp, &idx)?;
    Ok(true)
}

/// Whether the repository (`git_dir`) has the tag `refs/tags/<tag>`, loose or packed.
fn ref_exists(git_dir: &Path, tag: &str) -> bool {
    if exists(&git_dir.join("refs").join("tags").join(tag)) {
        return true;
    }
    let name = format!(" refs/tags/{tag}");
    fs::read_to_string(git_dir.join("packed-refs")).is_ok_and(|p| p.lines().any(|l| l.ends_with(&name)))
}

/// Writes the tag `refs/tags/<tag>` at `commit` unless the repository (`git_dir`) already has a ref of that name.
/// Never overwrites. Returns whether it was written.
fn add_tag(git_dir: &Path, tag: &str, commit: ObjectId) -> io::Result<bool> {
    let file = git_dir.join("refs").join("tags").join(tag);
    if ref_exists(git_dir, tag) {
        return Ok(false);
    }
    let tmp = git_dir.join(format!("pidroid-tag-{}.tmp", std::process::id()));
    {
        let mut f = create_new_file(&tmp)?;
        writeln!(f, "{commit}")?;
        f.sync_all()?;
    }
    // A hard link fails when the name exists, where a rename would replace it.
    let linked = fs::hard_link(&tmp, &file);
    let _ = fs::remove_file(&tmp);
    match linked {
        Ok(()) => {
            crate::datadir::sync_dir(&git_dir.join("refs").join("tags"))?;
            Ok(true)
        }
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(false),
        Err(e) => Err(e),
    }
}

#[cfg(feature = "test-hooks")]
static SKIPPED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Test-only: makes [`seed`] do nothing (`AgentConfig::debug_skip_source_repo`). Process-wide.
#[cfg(feature = "test-hooks")]
pub fn debug_skip(skip: bool) {
    SKIPPED.store(skip, std::sync::atomic::Ordering::SeqCst);
}

/// Seeds the store and the working copy from the base's shipped pack. See the module documentation.
///
/// `root` is the data directory, `vfs_files` its `vfs/files` directory.
pub fn seed(root: &Path, vfs_files: &Path, base: &BaseTree) -> io::Result<SeedReport> {
    #[cfg(feature = "test-hooks")]
    if SKIPPED.load(std::sync::atomic::Ordering::SeqCst) {
        return Ok(SeedReport::Unchanged);
    }
    let mut shipped = Shipped::find(base)?;
    seed_store(root, &mut shipped)?;
    seed_working_copy(root, vfs_files, &mut shipped)
}

fn seed_store(root: &Path, shipped: &mut Shipped) -> io::Result<()> {
    let store = store_dir(root);
    if !exists(&store) {
        let tmp = root.join("js").join("git.tmp");
        remove_any(&tmp)?;
        skeleton(&tmp, true)?;
        fs::rename(&tmp, &store)?;
        crate::datadir::sync_dir(&root.join("js"))?;
    }
    for sub in ["", "objects", "objects/pack"] {
        if !is_real_dir(&store.join(sub)) {
            return Err(invalid(
                "PiDroid's source store is damaged. Delete the app's data directory and start again.",
            ));
        }
    }
    let packs = store.join("objects").join("pack");
    if exists(&packs.join(format!("{}.idx", shipped.stem))) {
        return Ok(());
    }
    let (shallow, _) = shipped.shallow(root)?;
    add_shallow(&store, shallow)?;
    add_pack(shipped, &packs)?;
    // The store's reads check every object's hash; reading the shipped commit here fails the start early on a
    // pack that is not the one the manifest names.
    let repo = git::open_isolated(&store).map_err(from_git)?;
    git::read_commit(&repo, shipped.commit).map_err(from_git)?;
    Ok(())
}

fn seed_working_copy(
    root: &Path,
    vfs_files: &Path,
    shipped: &mut Shipped,
) -> io::Result<SeedReport> {
    fs::create_dir_all(vfs_files)?;
    let repos = vfs_files.join("repos");
    match fs::symlink_metadata(&repos) {
        Ok(m) if m.is_dir() => {}
        Ok(_) => return Ok(SeedReport::NotARepo),
        Err(e) if e.kind() == io::ErrorKind::NotFound => fs::create_dir(&repos)?,
        Err(e) => return Err(e),
    }
    // Leftovers of a cut-off start (this process's id is not the id of the one that was cut off).
    for entry in fs::read_dir(&repos)? {
        let entry = entry?;
        if entry.file_name().to_string_lossy().starts_with(SEED_PREFIX) {
            remove_any(&entry.path())?;
        }
    }
    let target = repos.join("pidroid");
    match fs::symlink_metadata(&target) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => create_working_copy(root, &repos, &target, shipped),
        Err(e) => Err(e),
        Ok(_) => update_working_copy(root, &target, shipped),
    }
}

fn create_working_copy(
    root: &Path,
    repos: &Path,
    target: &Path,
    shipped: &mut Shipped,
) -> io::Result<SeedReport> {
    let tmp = repos.join(format!("{SEED_PREFIX}{}", std::process::id()));
    let built = (|| -> io::Result<()> {
        fs::create_dir(&tmp)?;
        let dot_git = tmp.join(".git");
        skeleton(&dot_git, false)?;
        let (shallow, _) = shipped.shallow(root)?;
        add_shallow(&dot_git, shallow)?;
        add_pack(shipped, &dot_git.join("objects").join("pack"))?;
        let commit = shipped.commit.to_string();
        write_atomic(
            &dot_git.join("refs").join("heads").join(BRANCH),
            format!("{commit}\n").as_bytes(),
        )?;
        add_tag(&dot_git, &shipped.tag, shipped.commit)?;
        let repo = git::open_isolated(&tmp).map_err(from_git)?;
        git::checkout(&repo, shipped.commit, &tmp).map_err(from_git)?;
        drop(repo);
        crate::export::sync_tree(&tmp)?;
        // The grant is owed before the folder appears, so a cut between the two never leaves a working copy
        // without it.
        write_atomic(&root.join("js").join(GRANT_PENDING), b"pending\n")?;
        fs::rename(&tmp, target)?;
        crate::datadir::sync_dir(repos)
    })();
    match built {
        Ok(()) => Ok(SeedReport::Created),
        Err(e) => {
            let _ = fs::remove_dir_all(&tmp);
            Err(e)
        }
    }
}

fn update_working_copy(
    root: &Path,
    target: &Path,
    shipped: &mut Shipped,
) -> io::Result<SeedReport> {
    let dot_git = target.join(".git");
    let packs = dot_git.join("objects").join("pack");
    let tags = dot_git.join("refs").join("tags");
    if !is_real_dir(target)
        || !is_real_dir(&dot_git)
        || !is_real_dir(&dot_git.join("objects"))
        || !is_real_dir(&packs)
        || !is_real_dir(&dot_git.join("refs"))
        || !is_real_dir(&tags)
        || exists(&dot_git.join("commondir"))
    {
        return Ok(SeedReport::NotARepo);
    }
    // Each piece is checked on its own, so a start after a cut-off one finishes what is missing. The shallow entry
    // is written before the pack, so a pack that is there has its entry.
    let has_pack = exists(&packs.join(format!("{}.idx", shipped.stem)));
    if has_pack && ref_exists(&dot_git, &shipped.tag) {
        return Ok(SeedReport::Unchanged);
    }
    if has_pack {
        add_tag(&dot_git, &shipped.tag, shipped.commit)?;
        return Ok(SeedReport::Updated);
    }
    // The shallow entry goes first: a repository that has the pack and not the entry would look for history the
    // pack lacks. The entry is skipped when the repository has the parents (a clone that has the full history).
    let (shallow, parents) = shipped.shallow(root)?;
    let have_parents = !parents.is_empty()
        && git::open_isolated(target)
            .ok()
            .is_some_and(|repo| parents.iter().all(|p| repo.find_header(*p).is_ok()));
    if !have_parents {
        match add_shallow(&dot_git, shallow) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::InvalidData => return Ok(SeedReport::NotARepo),
            Err(e) => return Err(e),
        }
    }
    add_pack(shipped, &packs)?;
    add_tag(&dot_git, &shipped.tag, shipped.commit)?;
    Ok(SeedReport::Updated)
}

/// The grant on the working copy: an always-allow `write` on `/fs/files/repos/pidroid` and below.
pub fn grant_spec() -> GrantSpec {
    GrantSpec {
        verb: Verb::Write,
        path: path::fs(WORKING_COPY).expect("the working copy path is a VFS path"),
        matching: Match::Prefix,
        mode: Mode::Allow,
        scope: GrantScope::Always,
        conversation: None,
        label: None,
    }
}

/// Sets the write grant on the working copy once: [`seed`] leaves a marker in `<data>/js` (Rust's own state, not the
/// user's files) when it creates the working copy; this sets the grant (unless an equal one exists) and removes the
/// marker, so a grant the user revokes is never set again. Does nothing while the working copy is missing.
pub fn ensure_grant(root: &Path, vfs_files: &Path, admin: &GrantAdmin) -> Result<(), BrokerError> {
    let marker = root.join("js").join(GRANT_PENDING);
    if !exists(&marker) || !is_real_dir(&vfs_files.join("repos").join("pidroid")) {
        return Ok(());
    }
    let spec = grant_spec();
    let have = admin.list()?.into_iter().any(|g| {
        g.verb == spec.verb
            && g.path == spec.path
            && g.matching == spec.matching
            && g.mode == spec.mode
            && g.scope == spec.scope
    });
    if !have {
        admin.set(spec)?;
    }
    if let Err(e) = fs::remove_file(&marker) {
        log::warn!(target: "pidroid::jsbuild", "removing the working-copy grant marker: {e}");
    }
    Ok(())
}
