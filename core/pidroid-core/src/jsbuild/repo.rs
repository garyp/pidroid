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
//! The store's packs are exactly the packs PiDroid shipped: [`seed`] is the only thing that writes a pack there, and
//! proposals are imported as loose objects. [`super::follow`] relies on this to tell a commit PiDroid shipped from one
//! of the user's: a commit in a store pack is shipped. Anything that would write other packs there (pruning,
//! repacking) has to mark shipped commits another way first.
//!
//! Rust checks out only in folders it created itself: the store has no work tree, and a new working copy is built in
//! `<data>/js/working-copy.tmp` (Rust's own state, on the same file system as `/files`, which is `<data>/vfs/files`)
//! and renamed into place, so a cut-off start leaves only that folder (removed by the next call). A working copy that already exists is the user's: Rust adds the pack's files, the `shallow` entry and
//! the base tag to it, writing plain files only after checking that the directories involved are real directories,
//! and touches nothing else (not `HEAD`, branches, the index, the configuration or the work tree). The one exception is
//! [`super::follow`], which after an update moves a current branch that holds nothing of the user's.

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

/// The folder in `<data>/js` a new working copy is built in.
const SEED_DIR: &str = "working-copy.tmp";

/// The file in `<data>/js` that says the write grant on the working copy is still owed ([`ensure_grant`]).
const GRANT_PENDING: &str = "working-copy-grant";

/// The file in `<data>/js` that says a working copy was created once, so its write grant was owed once: a working copy
/// created again later (the user deleted it) gets no grant ([`ensure_grant`]).
const GRANT_STAMP: &str = "working-copy-seeded";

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
pub(super) fn remove_any(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

pub(super) fn is_real_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_dir())
}

pub(super) fn exists(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

/// Creates a new file at `path`, replacing whatever entry is there: a planted symlink is removed, never written
/// through, and `create_new` refuses to open one that appears in between.
pub(super) fn create_new_file(path: &Path) -> io::Result<File> {
    remove_any(path)?;
    OpenOptions::new().write(true).create_new(true).open(path)
}

/// Writes `bytes` to `dest` through a temporary file beside it, syncing both.
pub(super) fn write_atomic(dest: &Path, bytes: &[u8]) -> io::Result<()> {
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

/// The `HEAD` Rust writes: on the branch.
fn head_text() -> String {
    format!("ref: refs/heads/{BRANCH}\n")
}

/// The `config` Rust writes for the store (`bare`) or a new working copy. The working copy's says `symlinks` and
/// `filemode` are false: [`git::checkout`] writes symlinks and executables as plain files, because the VFS the agent
/// works through has neither.
fn config_text(bare: bool) -> String {
    if bare {
        return "[core]\n\trepositoryformatversion = 0\n\tfilemode = true\n\tbare = true\n"
            .to_string();
    }
    format!(
        "[core]\n\trepositoryformatversion = 0\n\tfilemode = false\n\tsymlinks = false\n\tbare = false\n\
         \tlogallrefupdates = true\n[remote \"origin\"]\n\turl = {ORIGIN}\n\tfetch = +refs/heads/*:refs/remotes/origin/*\n\
         [branch \"{BRANCH}\"]\n\tremote = origin\n\tmerge = refs/heads/{BRANCH}\n"
    )
}

/// The directories of a git directory at `dir` (bare or the `.git` of a working copy), with `HEAD` on the branch.
pub(super) fn skeleton(dir: &Path, bare: bool) -> io::Result<()> {
    for sub in ["objects/pack", "objects/info", "refs/heads", "refs/tags"] {
        fs::create_dir_all(dir.join(sub))?;
    }
    write_atomic(&dir.join("HEAD"), head_text().as_bytes())?;
    write_atomic(&dir.join("config"), config_text(bare).as_bytes())
}

/// Makes the store at `store` (an existing directory) Rust's own again, whatever a restore or anything else left in it:
/// its `HEAD` and `config` are the ones Rust writes (rewritten only when they differ), its `info/` directory (attributes,
/// excludes, grafts: Rust writes none) is removed, and the directories a repository needs exist. Only `objects/` and
/// `shallow` are kept as they are. gix reads the repository's own `config` even in isolation, and a merge's drivers come
/// from it, so this runs before the store is used at every start, and on a restored store before it is checked.
pub fn own_store(store: &Path) -> io::Result<()> {
    if !is_real_dir(store) {
        return Err(invalid("the source store is not a directory"));
    }
    for sub in ["objects/pack", "objects/info", "refs/heads", "refs/tags"] {
        fs::create_dir_all(store.join(sub))?;
    }
    for (name, text) in [("HEAD", head_text()), ("config", config_text(true))] {
        let path = store.join(name);
        let same = fs::symlink_metadata(&path).is_ok_and(|m| m.is_file())
            && fs::read(&path).is_ok_and(|have| have == text.as_bytes());
        if !same {
            write_atomic(&path, text.as_bytes())?;
        }
    }
    remove_any(&store.join("info"))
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

/// Whether the repository (`git_dir`) has the ref `refs/<dir>/<name>`, loose or packed.
pub(super) fn ref_exists_in(git_dir: &Path, dir: &[&str], name: &str) -> bool {
    let mut loose = git_dir.join("refs");
    for part in dir {
        loose.push(part);
    }
    if exists(&loose.join(name)) {
        return true;
    }
    let full = format!(" refs/{}/{name}", dir.join("/"));
    fs::read_to_string(git_dir.join("packed-refs"))
        .is_ok_and(|p| p.lines().any(|l| l.ends_with(&full)))
}

/// Whether the repository (`git_dir`) has the tag `refs/tags/<tag>`, loose or packed.
fn ref_exists(git_dir: &Path, tag: &str) -> bool {
    ref_exists_in(git_dir, &["tags"], tag)
}

/// Moves the finished temp file `tmp` to `to`, only if `to` does not exist (a plain rename would replace it), and
/// removes `tmp` afterwards if it is still there. Fails [`io::ErrorKind::AlreadyExists`] when `to` exists. It hard
/// links first; Android's SELinux policy refuses `link(2)` for app files (`EACCES`), so on `PermissionDenied` it
/// falls back to `renameat2(RENAME_NOREPLACE)` ([`rename_no_replace`](crate::rename::rename_no_replace)),
/// which is just as create-only.
pub(super) fn link_new(tmp: &Path, to: &Path) -> io::Result<()> {
    let result = match fs::hard_link(tmp, to) {
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => rename_new(tmp, to),
        r => r,
    };
    let _ = fs::remove_file(tmp);
    result
}

/// The create-only rename [`link_new`] falls back to.
fn rename_new(tmp: &Path, to: &Path) -> io::Result<()> {
    crate::rename::rename_no_replace(tmp, to)
}

/// Writes the ref `refs/<dir>/<name>` at `commit` unless the repository (`git_dir`) already has a ref of that name.
/// `refs/<dir>` must already be real directories. Never overwrites. Returns whether it was written.
pub(super) fn add_ref(
    git_dir: &Path,
    dir: &[&str],
    name: &str,
    commit: ObjectId,
) -> io::Result<bool> {
    let mut parent = git_dir.join("refs");
    for part in dir {
        parent.push(part);
    }
    let file = parent.join(name);
    if ref_exists_in(git_dir, dir, name) {
        return Ok(false);
    }
    let tmp = git_dir.join(format!("pidroid-ref-{}.tmp", std::process::id()));
    {
        let mut f = create_new_file(&tmp)?;
        writeln!(f, "{commit}")?;
        f.sync_all()?;
    }
    let linked = link_new(&tmp, &file);
    match linked {
        Ok(()) => {
            crate::datadir::sync_dir(&parent)?;
            Ok(true)
        }
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(false),
        Err(e) => Err(e),
    }
}

/// Writes the tag `refs/tags/<tag>` at `commit` unless the repository (`git_dir`) already has a ref of that name.
/// Never overwrites. Returns whether it was written.
fn add_tag(git_dir: &Path, tag: &str, commit: ObjectId) -> io::Result<bool> {
    add_ref(git_dir, &["tags"], tag, commit)
}

/// The name of the ref, under `refs/pidroid/rebased/`, that holds the installed commits replayed onto the shipped
/// commit `repo_commit`.
pub fn rebased_name(repo_commit: &str) -> String {
    repo_commit[..12.min(repo_commit.len())].to_string()
}

/// The full name of the ref [`add_rebased`] writes for the shipped commit `repo_commit`.
pub fn rebased_ref(repo_commit: &str) -> String {
    format!("refs/pidroid/rebased/{}", rebased_name(repo_commit))
}

/// What [`add_rebased`] did. The names are under `refs/pidroid/rebased/`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RebasedReport {
    /// The ref of this name was written (with the objects it needs).
    Written(String),
    /// The ref of this name was already there, at the same commit.
    Exists(String),
    /// Both names the replay may use are taken by other commits; nothing written.
    Taken,
    /// There is no working copy, it lacks the new shipped commit, or something at its path is not a repository Rust
    /// may add files to; nothing written.
    NotARepo,
}

/// The commit the ref `refs/<dir>/<name>` of the repository (`git_dir`) names, loose or packed, if it has one.
pub(super) fn ref_value(git_dir: &Path, dir: &[&str], name: &str) -> Option<String> {
    let mut loose = git_dir.join("refs");
    for part in dir {
        loose.push(part);
    }
    let loose = loose.join(name);
    if fs::symlink_metadata(&loose).is_ok_and(|m| m.is_file()) {
        return fs::read_to_string(&loose)
            .ok()
            .map(|t| t.trim().to_string());
    }
    let full = format!("refs/{}/{name}", dir.join("/"));
    fs::read_to_string(git_dir.join("packed-refs"))
        .ok()?
        .lines()
        .find_map(|l| {
            let (id, r) = l.split_once(' ')?;
            (r == full).then(|| id.to_string())
        })
}

/// Creates `dir` if it is missing; whether it is a real directory afterwards.
pub(super) fn ensure_real_dir(dir: &Path) -> io::Result<bool> {
    match fs::create_dir(dir) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
    }
    Ok(is_real_dir(dir))
}

/// Writes one object as a loose object of the git directory `git_dir`, unless it is there already. `objects` must be
/// a real directory; its fan-out directory is created when missing and must be a real directory too (`Ok(false)`
/// otherwise, nothing written).
pub(super) fn add_loose_object(
    git_dir: &Path,
    id: ObjectId,
    kind: gix::objs::Kind,
    data: &[u8],
) -> io::Result<bool> {
    use flate2::write::ZlibEncoder;
    let hex = id.to_string();
    let fan = git_dir.join("objects").join(&hex[..2]);
    if !ensure_real_dir(&fan)? {
        return Ok(false);
    }
    let file = fan.join(&hex[2..]);
    if exists(&file) {
        return Ok(true);
    }
    let tmp = fan.join(format!("tmp_obj_pidroid_{}", std::process::id()));
    {
        let out = create_new_file(&tmp)?;
        let mut z = ZlibEncoder::new(out, flate2::Compression::default());
        z.write_all(format!("{} {}\0", kind, data.len()).as_bytes())?;
        z.write_all(data)?;
        z.finish()?.sync_all()?;
    }
    let linked = link_new(&tmp, &file);
    match linked {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
    }
    Ok(true)
}

/// Adds the replayed commits to the user's working copy at `work`: the objects of `commits` (parents first, ending
/// with `tip`) that it lacks, read from Rust's `store` and written as loose objects, then a ref at `tip` under
/// `refs/pidroid/rebased/`. The ref is [`rebased_ref`]`(repo_commit)`; when that name already holds another commit (an
/// earlier replay of other commits onto the same shipped commit), it is `<12 hex of repo_commit>-<12 hex of tip>`.
/// Objects go first, so the ref never names a commit the working copy does not have. Only plain files are written,
/// each after checking that every directory from `.git` down is a real directory, and an existing file or ref is never
/// overwritten; `HEAD`, branches, the index, the configuration and the work tree are not touched.
pub fn add_rebased(
    work: &Path,
    store: &gix::Repository,
    commits: &[ObjectId],
    tip: ObjectId,
    repo_commit: &str,
) -> io::Result<RebasedReport> {
    let dot_git = work.join(".git");
    let objects = dot_git.join("objects");
    if !is_real_dir(work)
        || !is_real_dir(&dot_git)
        || !is_real_dir(&objects)
        || !is_real_dir(&dot_git.join("refs"))
        || exists(&dot_git.join("commondir"))
    {
        return Ok(RebasedReport::NotARepo);
    }
    let dir = ["pidroid", "rebased"];
    let tip_hex = tip.to_string();
    let first = rebased_name(repo_commit);
    let second = format!("{first}-{}", &tip_hex[..12]);
    let mut name = None;
    for candidate in [first, second] {
        match ref_value(&dot_git, &dir, &candidate) {
            Some(v) if v == tip_hex => return Ok(RebasedReport::Exists(candidate)),
            Some(_) => {}
            None if ref_exists_in(&dot_git, &dir, &candidate) => {}
            None => {
                name = Some(candidate);
                break;
            }
        }
    }
    let Some(name) = name else {
        return Ok(RebasedReport::Taken);
    };
    let Ok(repo) = git::open_isolated(work) else {
        return Ok(RebasedReport::NotARepo);
    };
    // The replayed commits sit on the new shipped commit, which the start's seeding adds; without it they would be
    // commits with a missing parent.
    let shipped = ObjectId::from_hex(repo_commit.as_bytes()).ok();
    if !shipped.is_some_and(|id| repo.has_object(id)) {
        return Ok(RebasedReport::NotARepo);
    }
    let has = |id: ObjectId| repo.has_object(id);
    let missing =
        git::missing_objects(store, &has, commits, git::ImportCaps::default()).map_err(from_git)?;
    drop(repo);
    for (id, kind, data) in &missing {
        if !add_loose_object(&dot_git, *id, *kind, data)? {
            return Ok(RebasedReport::NotARepo);
        }
    }
    let mut at = dot_git.join("refs");
    for part in dir {
        at.push(part);
        if !ensure_real_dir(&at)? {
            return Ok(RebasedReport::NotARepo);
        }
    }
    Ok(if add_ref(&dot_git, &dir, &name, tip)? {
        RebasedReport::Written(name)
    } else if ref_value(&dot_git, &dir, &name).as_deref() == Some(tip_hex.as_str()) {
        RebasedReport::Exists(name)
    } else {
        RebasedReport::Taken
    })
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
    // The store is made Rust's own before anything else can fail: the start's replay merges in it.
    let store = store_dir(root);
    if is_real_dir(&store) && fs::read_dir(&store)?.next().is_some() {
        own_store(&store)?;
    }
    let mut shipped = Shipped::find(base)?;
    seed_store(root, &mut shipped)?;
    seed_working_copy(root, vfs_files, &mut shipped)
}

fn seed_store(root: &Path, shipped: &mut Shipped) -> io::Result<()> {
    let store = store_dir(root);
    // An empty directory is what a restore of a backup without a store leaves: the same as none.
    if is_real_dir(&store) && fs::read_dir(&store)?.next().is_none() {
        fs::remove_dir(&store)?;
    }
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
    let target = repos.join("pidroid");
    match fs::symlink_metadata(&target) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            create_working_copy(root, &repos, &target, shipped)
        }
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
    let js = root.join("js");
    let tmp = js.join(SEED_DIR);
    // What a cut-off start left.
    remove_any(&tmp)?;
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
        // The grant is owed before the folder appears, so a cut between the two never leaves a first working copy
        // without it; the stamp after it, so a cut between those two owes it again (once more).
        if !exists(&js.join(GRANT_STAMP)) {
            write_atomic(&js.join(GRANT_PENDING), b"pending\n")?;
            write_atomic(&js.join(GRANT_STAMP), b"seeded\n")?;
        }
        fs::rename(&tmp, target)?;
        crate::datadir::sync_dir(repos)?;
        crate::datadir::sync_dir(&js)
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
/// user's files) when it creates the first working copy of this data directory; this sets the grant (unless an equal
/// one exists) and removes the marker, so a grant the user revokes is never set again, even when the user deletes the
/// working copy and a later start creates it again. Does nothing while the working copy is missing.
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

#[cfg(test)]
mod tests {
    #[test]
    fn rename_fallback_keeps_create_only_semantics() {
        let d = tempfile::tempdir().unwrap();
        let (a, b) = (d.path().join("a"), d.path().join("b"));
        fs::write(&a, "new").unwrap();
        rename_new(&a, &b).unwrap();
        assert_eq!(fs::read_to_string(&b).unwrap(), "new");
        assert!(!a.exists());
        fs::write(&a, "other").unwrap();
        let e = rename_new(&a, &b).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read_to_string(&b).unwrap(), "new");
        let e = link_new(&a, &b).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::AlreadyExists);
        assert!(!a.exists());
    }

    use super::*;
    use crate::jsbuild::reconcile::test_git;

    /// A store with a base commit and two commits on it, and a working copy that has only the base.
    struct Rebased {
        _dir: tempfile::TempDir,
        store: PathBuf,
        work: PathBuf,
        base: String,
        commits: Vec<ObjectId>,
    }

    fn rebased() -> Rebased {
        let dir = tempfile::tempdir().unwrap();
        let (store, work) = (dir.path().join("store"), dir.path().join("work"));
        test_git::init(&store);
        let base = test_git::commit(
            &store,
            &[],
            [("a.ts", &b"a\n"[..]), ("d/b.ts", b"b\n")],
            "base",
        );
        let one = test_git::commit(
            &store,
            &[&base],
            [("a.ts", &b"one\n"[..]), ("d/b.ts", b"b\n")],
            "one",
        );
        let two = test_git::commit(
            &store,
            &[&one],
            [("a.ts", &b"one\n"[..]), ("d/b.ts", b"two\n")],
            "two",
        );
        test_git::init(&work);
        test_git::run(
            &work,
            &["fetch", "-q", &store.to_string_lossy(), &base],
            &[],
        );
        let commits = [one, two]
            .iter()
            .map(|h| ObjectId::from_hex(h.as_bytes()).unwrap())
            .collect();
        Rebased {
            _dir: dir,
            store,
            work,
            base,
            commits,
        }
    }

    fn add(r: &Rebased) -> io::Result<RebasedReport> {
        let store = git::open_isolated(&r.store).unwrap();
        add_rebased(&r.work, &store, &r.commits, r.commits[1], &r.base)
    }

    #[test]
    fn the_rebased_commits_and_their_ref_are_added_and_nothing_else_moves() {
        let r = rebased();
        let head = std::fs::read(r.work.join(".git/HEAD")).unwrap();
        assert_eq!(
            add(&r).unwrap(),
            RebasedReport::Written(r.base[..12].to_string())
        );
        let name = rebased_ref(&r.base);
        assert_eq!(name, format!("refs/pidroid/rebased/{}", &r.base[..12]));
        let tip = test_git::run(&r.work, &["rev-parse", &name], &[]);
        assert_eq!(tip, r.commits[1].to_string());
        // Every object is there and readable by git.
        test_git::run(&r.work, &["fsck", "--no-dangling", &tip], &[]);
        assert_eq!(
            test_git::run(&r.work, &["show", &format!("{tip}:d/b.ts")], &[]),
            "two"
        );
        assert_eq!(std::fs::read(r.work.join(".git/HEAD")).unwrap(), head);
        assert!(!r.work.join(".git/index").exists());
        assert!(!r.work.join(".git/refs/heads/main").exists());
        // A second time: the ref is there, at the same commit.
        assert_eq!(
            add(&r).unwrap(),
            RebasedReport::Exists(r.base[..12].to_string())
        );
    }

    #[test]
    fn a_ref_at_other_commits_is_kept_and_a_sibling_names_these() {
        let r = rebased();
        // An earlier replay onto the same shipped commit left the ref at other commits.
        let store = git::open_isolated(&r.store).unwrap();
        add_rebased(&r.work, &store, &r.commits[..1], r.commits[0], &r.base).unwrap();
        let tip = r.commits[1].to_string();
        let sibling = format!("{}-{}", &r.base[..12], &tip[..12]);
        assert_eq!(add(&r).unwrap(), RebasedReport::Written(sibling.clone()));
        assert_eq!(
            test_git::run(&r.work, &["rev-parse", &rebased_ref(&r.base)], &[]),
            r.commits[0].to_string(),
            "the earlier ref is not overwritten"
        );
        assert_eq!(
            test_git::run(
                &r.work,
                &["rev-parse", &format!("refs/pidroid/rebased/{sibling}")],
                &[]
            ),
            tip
        );
        // A rerun finds the sibling; a third set of commits finds both names taken.
        assert_eq!(add(&r).unwrap(), RebasedReport::Exists(sibling));
        test_git::run(&r.work, &["pack-refs", "--all"], &[]);
        assert_eq!(
            add_rebased(&r.work, &store, &r.commits[..1], r.commits[0], &r.base).unwrap(),
            RebasedReport::Exists(r.base[..12].to_string()),
            "packed refs are read too"
        );
    }

    #[test]
    fn a_working_copy_without_the_new_shipped_commit_gets_nothing() {
        let r = rebased();
        let store = git::open_isolated(&r.store).unwrap();
        let other = "0".repeat(40);
        assert_eq!(
            add_rebased(&r.work, &store, &r.commits, r.commits[1], &other).unwrap(),
            RebasedReport::NotARepo
        );
        assert!(!r.work.join(".git/refs/pidroid").exists());
    }

    #[test]
    fn a_missing_or_odd_working_copy_gets_nothing() {
        let r = rebased();
        std::fs::remove_dir_all(&r.work).unwrap();
        assert_eq!(add(&r).unwrap(), RebasedReport::NotARepo);
        assert!(!r.work.exists());

        #[cfg(unix)]
        {
            // A planted symlink in refs/ or objects/ is never written through.
            let r = rebased();
            let outside = tempfile::tempdir().unwrap();
            std::os::unix::fs::symlink(outside.path(), r.work.join(".git/refs/pidroid")).unwrap();
            assert_eq!(add(&r).unwrap(), RebasedReport::NotARepo);
            assert_eq!(std::fs::read_dir(outside.path()).unwrap().count(), 0);

            let r = rebased();
            let fan = &r.commits[1].to_string()[..2];
            let _ = std::fs::remove_dir_all(r.work.join(".git/objects").join(fan));
            std::os::unix::fs::symlink(outside.path(), r.work.join(".git/objects").join(fan))
                .unwrap();
            assert_eq!(add(&r).unwrap(), RebasedReport::NotARepo);
            assert_eq!(std::fs::read_dir(outside.path()).unwrap().count(), 0);
            assert!(!r.work.join(".git/refs/pidroid").exists());
        }
    }
}
