//! Checking out a commit: the files of the work folder and the index, from the packs on disk.
//!
//! It does what isomorphic-git 1.46.0's `checkout` does after it has found the commit (`analyze` and the end of
//! `_checkout` in its index.js), so the rest of the `git` tool, which stays isomorphic-git's, sees no difference. The
//! commit, the work folder and the index are compared path by path; nothing is written when a file that would be
//! replaced or removed holds something the repository does not. The caller moves HEAD.
//!
//! The index is replaced last, so whatever ends a checkout early (Stop, a full disk, a killed process) leaves the old
//! index, against which another checkout completes the work.
//!
//! Where it differs from isomorphic-git, on purpose:
//! - `force` always completes. isomorphic-git also refuses, or fails part way, when a file and a folder have changed
//!   places in the work folder.
//! - A file whose contents are already the wanted ones is never a conflict, whatever its mode: files here have none.
//!   A linked or executable file replaced by a folder is compared by its contents alone, for the same reason.
//! - Empty folders are never in the way of a file. (Neither removes the folders a checkout empties.)
//! - With `filepaths`, only the named paths and what is below them change; isomorphic-git also drops index entries, and
//!   writes files, at the folders on the way to them.
//! - A submodule and a file or folder can replace each other, and a submodule gets its index entry when its folder is
//!   there already.
//! - A file with a merge conflict in the index is settled when it has the wanted contents, and is a conflict otherwise.
//!   isomorphic-git leaves it unmerged when the common ancestor is what the commit has.
//! - `core.autocrlf` is not applied, so a file it converted counts as changed.
//! - An index entry is trusted for an unchanged file only when it is older than the index, as git does, so an edit in
//!   the instant after a checkout is seen.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{self, BufWriter, Read, Write};
use std::ops::Range;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Mutex, PoisonError};

use gitpack::{Error, Kind, Limits, Oid, Phase, Store, Watch};
use gix::bstr::{BStr, BString, ByteSlice};
use gix::index::entry::stat::Time;
use gix::index::entry::{Flags, Mode, Stat};
use gix::object::tree::EntryKind;

use crate::vfs::{mtime_ms, valid_tree_name, validated_path};

/// The largest commit or folder listing read. A listing takes about 40 bytes for each name.
const MAX_LISTING: u64 = 64 << 20;
/// The most files and folders in one commit. A small pack can describe more than any memory holds, by naming the same
/// folder again and again.
const MAX_PATHS: usize = 1_000_000;
/// The longest path. The file system takes no longer one.
const MAX_PATH: usize = 4096;
/// Files take up whole blocks.
const BLOCK: u64 = 4096;
/// Free space is looked up once for this many bytes written.
const SPACE_STEP: u64 = 8 << 20;

#[derive(Clone, Debug, Default)]
pub struct Options {
    /// Replace changed files too.
    pub force: bool,
    /// Only these paths, and what is below them.
    pub filepaths: Option<Vec<String>>,
    /// Look for conflicts and change nothing.
    pub dry_run: bool,
    /// Whether files and folders may be removed, not only created and changed.
    pub may_remove: bool,
    /// Paths that must not change, with what is below them.
    pub denied: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Files and folders compared. The total is unknown.
    Comparing,
    /// Files written.
    Writing,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    pub written: usize,
    pub removed: usize,
    /// Files with a name the file system, or PiDroid's own tools, cannot hold. They are in the index and not in the
    /// folder.
    pub skipped: Vec<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum Failure {
    /// These files have changes that would be lost.
    #[error("the checkout would overwrite changes in {}", .0.join(", "))]
    Conflicts(Vec<String>),
    /// Something has to be removed, and [`Options::may_remove`] is off. Nothing has changed.
    #[error("the checkout has to remove files")]
    Removes,
    /// A path in [`Options::denied`] would change. Nothing has changed.
    #[error("{0} may not be changed")]
    Denied(String),
    #[error("{0}")]
    Bad(String),
    #[error(transparent)]
    Git(#[from] Error),
}

impl From<io::Error> for Failure {
    fn from(e: io::Error) -> Self {
        Failure::Git(e.into())
    }
}

type Result<T, E = Failure> = std::result::Result<T, E>;

fn bad<T>(message: impl Into<String>) -> Result<T> {
    Err(Failure::Bad(message.into()))
}

/// Makes the files of `work`, and the index of the repository `git_dir`, those of `commit` (a tree does too).
pub fn checkout(
    git_dir: &Path,
    work: &Path,
    commit: Oid,
    options: &Options,
    watch: &dyn Watch,
    progress: &dyn Fn(Step, u64, Option<u64>),
) -> Result<Outcome> {
    let _running = Running::start(git_dir)?;
    let watch = &Quiet(watch);
    let store = Store::open(git_dir)?;
    let tree = root_tree(&store, commit, watch)?;
    let (index, written) = read_index(git_dir)?;
    let mut plan = Plan {
        work,
        store: &store,
        options,
        watch,
        progress,
        index: &index,
        index_written: written,
        seen: 0,
        wanted: 0,
        conflicts: BTreeSet::new(),
        entries: BTreeMap::new(),
        removals: Vec::new(),
        folders: Vec::new(),
        writes: Vec::new(),
        submodules: Vec::new(),
    };
    plan.compare(tree)?;
    if !plan.conflicts.is_empty() {
        return Err(Failure::Conflicts(
            plan.conflicts.iter().map(|p| p.to_string()).collect(),
        ));
    }
    if options.dry_run {
        return Ok(Outcome::default());
    }
    plan.check_allowed()?;
    plan.check_space()?;
    let outcome = plan.apply()?;
    let entries = plan.entries;
    if !entries.is_empty() {
        write_index(git_dir, index, entries)?;
    }
    Ok(outcome)
}

/// Passes on Stop and the free space: the crate's own progress is about single objects.
struct Quiet<'a>(&'a dyn Watch);

impl Watch for Quiet<'_> {
    fn stopped(&self) -> bool {
        self.0.stopped()
    }

    fn progress(&self, _: Phase, _: u64, _: Option<u64>) {}

    fn free_space(&self, path: &Path) -> io::Result<u64> {
        self.0.free_space(path)
    }
}

/// The repositories a checkout runs in: two at once would each write its own index over a mix of files.
static RUNNING: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());

struct Running(PathBuf);

impl Running {
    fn start(git_dir: &Path) -> Result<Self> {
        let mut running = RUNNING.lock().unwrap_or_else(PoisonError::into_inner);
        if !running.insert(git_dir.to_owned()) {
            return bad("another checkout is running in this repository");
        }
        Ok(Running(git_dir.to_owned()))
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let mut running = RUNNING.lock().unwrap_or_else(PoisonError::into_inner);
        running.remove(&self.0);
    }
}

fn root_tree(store: &Store, commit: Oid, watch: &dyn Watch) -> Result<Oid> {
    match store.read(&commit, MAX_LISTING, watch)? {
        (Kind::Tree, _) => Ok(commit),
        (Kind::Commit, data) => gix::objs::CommitRefIter::from_bytes(&data, commit.kind())
            .tree_id()
            .or_else(|_| bad(format!("the commit {commit} is damaged"))),
        _ => bad(format!("{commit} is not a commit")),
    }
}

/// When a file changed, as the index holds it.
type Stamp = (u32, u32);

/// The index, and when it was written.
fn read_index(git_dir: &Path) -> Result<(gix::index::State, Option<Stamp>)> {
    let empty = gix::index::State::new(gix::hash::Kind::Sha1);
    let opened = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(git_dir.join("index"));
    let mut file = match opened {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok((empty, None)),
        Err(e) => return Err(e.into()),
    };
    let written = stat(&file.metadata()?).mtime;
    let mut data = Vec::new();
    file.read_to_end(&mut data)?;
    let options = gix::index::decode::Options {
        thread_limit: Some(1),
        ..Default::default()
    };
    let decoded =
        gix::index::State::from_bytes(&data, empty.timestamp(), empty.object_hash(), options);
    let index = match decoded {
        Ok((index, _)) => index,
        Err(e) => return bad(format!("the repository's index is damaged: {e}")),
    };
    if index.is_sparse() || index.link().is_some() {
        return bad("the repository's index is a sparse or split one, which PiDroid cannot use");
    }
    Ok((index, Some((written.secs, written.nsecs))))
}

/// Replaces the entries of the paths in `entries`, which is all of a path's stages, and writes the index.
fn write_index(
    git_dir: &Path,
    mut index: gix::index::State,
    entries: BTreeMap<BString, Option<Entry>>,
) -> Result<()> {
    let mut skip_worktree = BTreeSet::new();
    index.remove_entries(|_, path, entry| match entries.get(path) {
        None => false,
        Some(new) => {
            if new.is_some() && entry.flags.contains(Flags::SKIP_WORKTREE) {
                skip_worktree.insert(path.to_owned());
            }
            true
        }
    });
    for (path, entry) in &entries {
        let Some(e) = entry else { continue };
        let flags = if skip_worktree.contains(path) {
            Flags::EXTENDED | Flags::SKIP_WORKTREE
        } else {
            Flags::empty()
        };
        index.dangerously_push_entry(e.stat, e.id, flags, e.mode, path.as_ref());
    }
    index.sort_entries();

    let path = git_dir.join("index");
    // One checkout at a time runs in a repository, so what has the name is a killed process's.
    let temp = git_dir.join("index.pidroid");
    remove_file(&temp)?;
    let options = gix::index::write::Options {
        extensions: gix::index::write::Extensions::None,
        skip_hash: false,
    };
    let write = || -> Result<()> {
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)?;
        let mut out = BufWriter::new(file);
        if let Err(e) = gix::index::File::from_state(index, &path).write_to(&mut out, options) {
            out.flush()?;
            return bad(format!("the index could not be written: {e}"));
        }
        let file = out.into_inner().map_err(|e| e.into_error())?;
        file.sync_all()?;
        Ok(fs::rename(&temp, &path)?)
    };
    write().inspect_err(|_| {
        let _ = fs::remove_file(&temp);
    })
}

/// Removes a file; one that is gone already is no error.
fn remove_file(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// A file's fields in the index, exactly as isomorphic-git computes them from what `runtime-js/src/iso-fs.ts` tells it.
/// If one differed, every `status` would read and hash the file.
fn stat(meta: &Metadata) -> Stat {
    let ms = mtime_ms(meta);
    let secs = (ms / 1000.0).floor();
    let time = Time {
        secs: secs as u64 as u32,
        nsecs: ((ms - secs * 1000.0) * 1_000_000.0).floor() as u32,
    };
    Stat {
        mtime: time,
        ctime: time,
        dev: 1,
        ino: 0,
        uid: 1,
        gid: 1,
        size: if meta.is_dir() { 0 } else { meta.len() as u32 },
    }
}

/// A path's new index entry.
struct Entry {
    mode: Mode,
    id: Oid,
    stat: Stat,
}

/// What the commit has at a path.
#[derive(Clone, Copy)]
enum Want {
    Folder(Oid),
    File(Mode, Oid),
    Submodule(Oid),
}

/// What the work folder has at a path. Links are never followed.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Work {
    Folder,
    File,
    Other,
}

/// One name in a folder.
#[derive(Default)]
struct Child {
    want: Option<Want>,
    work: Option<Work>,
    /// The index entries of the path itself: several when it has a merge conflict.
    staged: Range<usize>,
    /// The index entries below it.
    below: Range<usize>,
}

/// A folder to compare.
struct Folder {
    path: BString,
    want: Option<Oid>,
    /// Whether the work folder has it.
    work: bool,
    below: Range<usize>,
    /// The folder a file is to replace, when this is it or in it.
    replaced: Option<Rc<BString>>,
}

struct NewFile {
    path: BString,
    mode: Mode,
    id: Oid,
    /// Whether a file is there now.
    replaces: bool,
}

struct Plan<'a> {
    work: &'a Path,
    store: &'a Store,
    options: &'a Options,
    watch: &'a dyn Watch,
    progress: &'a dyn Fn(Step, u64, Option<u64>),
    index: &'a gix::index::State,
    index_written: Option<Stamp>,
    /// Names looked at, and those of them the commit has.
    seen: u64,
    wanted: usize,
    conflicts: BTreeSet<BString>,
    /// The index entries that change; `None` for one that goes.
    entries: BTreeMap<BString, Option<Entry>>,
    removals: Vec<BString>,
    /// Folders that files replace.
    folders: Vec<BString>,
    writes: Vec<NewFile>,
    submodules: Vec<(BString, Oid)>,
}

impl Plan<'_> {
    fn check_stopped(&self) -> Result<()> {
        if self.watch.stopped() {
            return Err(Error::Stopped.into());
        }
        Ok(())
    }

    fn at(&self, path: &BStr) -> PathBuf {
        self.work.join(OsStr::from_bytes(path))
    }

    fn compare(&mut self, tree: Oid) -> Result<()> {
        // Folders wait in a list, so their depth costs no stack.
        let mut folders = vec![Folder {
            path: BString::default(),
            want: Some(tree),
            work: true,
            below: 0..self.index.entries().len(),
            replaced: None,
        }];
        while let Some(folder) = folders.pop() {
            for (name, child) in self.list(&folder)? {
                self.check_stopped()?;
                self.seen += 1;
                (self.progress)(Step::Comparing, self.seen, None);
                let mut path = folder.path.clone();
                if !path.is_empty() {
                    path.push(b'/');
                }
                path.extend_from_slice(&name);
                if path.len() > MAX_PATH {
                    return bad("a path in the repository is too long");
                }
                folders.extend(self.child(path, child, &folder)?);
            }
        }
        Ok(())
    }

    /// The names in a folder, from the commit, the work folder and the index.
    fn list(&mut self, folder: &Folder) -> Result<BTreeMap<BString, Child>> {
        let mut children = BTreeMap::<BString, Child>::new();
        if let Some(id) = folder.want {
            let (kind, data) = self.store.read(&id, MAX_LISTING, self.watch)?;
            if kind != Kind::Tree {
                return bad(format!("{id} is not a folder listing"));
            }
            for entry in gix::objs::TreeRefIter::from_bytes(&data, id.kind()) {
                let Ok(entry) = entry else {
                    return bad(format!("the folder listing {id} is damaged"));
                };
                check_name(entry.filename)?;
                self.wanted += 1;
                if self.wanted > MAX_PATHS {
                    return bad(format!(
                        "this commit has more than {MAX_PATHS} files and folders, which is too many to check out"
                    ));
                }
                let id = entry.oid.to_owned();
                let want = match entry.mode.kind() {
                    EntryKind::Tree => Want::Folder(id),
                    EntryKind::Blob => Want::File(Mode::FILE, id),
                    EntryKind::BlobExecutable => Want::File(Mode::FILE_EXECUTABLE, id),
                    EntryKind::Link => Want::File(Mode::SYMLINK, id),
                    EntryKind::Commit => Want::Submodule(id),
                };
                let child = children.entry(entry.filename.to_owned()).or_default();
                if child.want.replace(want).is_some() {
                    return bad(format!(
                        "the repository has two files with the name {:?} in one folder",
                        entry.filename.to_string()
                    ));
                }
            }
        }
        let skip = if folder.path.is_empty() {
            0
        } else {
            folder.path.len() + 1
        };
        for i in folder.below.clone() {
            let path = &self.index.entry(i).path(self.index)[skip..];
            let name = path.split(|&b| b == b'/').next().unwrap_or_default();
            check_name(name.as_bstr())?;
            let child = children.entry(name.into()).or_default();
            // Entries are sorted by path, so a path's own are together, and so are those below it.
            let range = if name.len() == path.len() {
                &mut child.staged
            } else {
                &mut child.below
            };
            if range.start == range.end {
                range.start = i;
            }
            range.end = i + 1;
        }
        if folder.work {
            for entry in fs::read_dir(self.at(folder.path.as_ref()))? {
                let entry = entry?;
                let name = entry.file_name();
                // The repository itself.
                if folder.path.is_empty() && name == ".git" {
                    continue;
                }
                let kind = entry.file_type()?;
                let work = if kind.is_dir() {
                    Work::Folder
                } else if kind.is_file() {
                    Work::File
                } else {
                    Work::Other
                };
                children.entry(name.as_bytes().into()).or_default().work = Some(work);
            }
        }
        Ok(children)
    }

    /// Decides about one path, and returns its folder when that has to be compared too.
    fn child(&mut self, path: BString, c: Child, folder: &Folder) -> Result<Option<Folder>> {
        let index = self.index;
        let force = self.options.force;
        let has_file = c.work.is_some_and(|w| w != Work::Folder);
        match self.selection(path.as_ref()) {
            Selection::Whole => {}
            Selection::None => return Ok(None),
            // Only a folder leads on, and none may be made or removed for the sake of one path in it.
            Selection::Below => {
                let blocked = match c.want {
                    Some(Want::Folder(_)) => has_file || !c.staged.is_empty(),
                    Some(_) => !c.below.is_empty(),
                    None => false,
                };
                if blocked {
                    self.conflicts.insert(path);
                    return Ok(None);
                }
                return Ok(self.inside(path, &c, folder, None));
            }
        }

        if let Some(Want::File(mode, id)) = c.want {
            let staged = &index.entries()[c.staged.clone()];
            if let ([e], false) = (staged, force) {
                // The commit does not change this file, so what was done to it in the folder stays.
                if e.id == id && e.mode == mode {
                    return Ok(None);
                }
            }
            let write = |replaces| NewFile {
                path: path.clone(),
                mode,
                id,
                replaces,
            };
            match c.work {
                None => self.writes.push(write(false)),
                Some(Work::Folder) => {
                    self.folders.push(path.clone());
                    self.writes.push(write(false));
                    let replaced = Some(Rc::new(path.clone()));
                    return Ok(self.inside(path, &c, folder, replaced));
                }
                Some(work) => {
                    let (have, stat) = self.contents(path.as_ref(), work, staged)?;
                    if have == Some(id) {
                        self.entries
                            .insert(path.clone(), Some(Entry { mode, id, stat }));
                    } else if force || staged.first().is_some_and(|e| have == Some(e.id)) {
                        self.writes.push(write(true));
                    } else {
                        self.conflicts.insert(path.clone());
                    }
                }
            }
            return Ok(self.inside(path, &c, folder, None));
        }

        // The commit has no file here, so one that is here goes.
        let staged = &index.entries()[c.staged.clone()];
        let tracked = staged
            .first()
            .filter(|e| e.mode != Mode::COMMIT)
            .map(|e| e.id);
        if !staged.is_empty() {
            self.entries.insert(path.clone(), None);
        }
        match (c.work, tracked) {
            (None, _) | (Some(Work::Folder), None) => {}
            (Some(Work::Folder), Some(_)) => {
                if !force {
                    self.conflicts.insert(path.clone());
                }
            }
            (Some(work), Some(id)) => {
                if force || self.contents(path.as_ref(), work, staged)?.0 == Some(id) {
                    self.removals.push(path.clone());
                } else {
                    self.conflicts.insert(path.clone());
                }
            }
            // An untracked file.
            (Some(_), None) => match (&folder.replaced, c.want) {
                (Some(replaced), _) if !force => {
                    self.conflicts.insert(BString::clone(replaced));
                }
                (None, Some(_)) if !force => {
                    self.conflicts.insert(path.clone());
                }
                (None, Some(_)) => self.removals.push(path.clone()),
                (None, None) if force && self.is_named(path.as_ref()) => {
                    self.removals.push(path.clone());
                }
                _ => {}
            },
        }
        if let Some(Want::Submodule(id)) = c.want {
            self.submodules.push((path.clone(), id));
        }
        Ok(self.inside(path, &c, folder, folder.replaced.clone()))
    }

    /// The folder at `path`, unless nothing in it matters.
    fn inside(
        &self,
        path: BString,
        c: &Child,
        folder: &Folder,
        replaced: Option<Rc<BString>>,
    ) -> Option<Folder> {
        let want = match c.want {
            Some(Want::Folder(id)) => Some(id),
            _ => None,
        };
        let replaced = replaced.or_else(|| folder.replaced.clone());
        let work = c.work == Some(Work::Folder);
        // Untracked files matter when they would go, with the folder or by name.
        let untracked =
            replaced.is_some() || (self.options.force && self.options.filepaths.is_some());
        (want.is_some() || !c.below.is_empty() || (work && untracked)).then(|| Folder {
            path,
            want,
            work,
            below: c.below.clone(),
            replaced,
        })
    }

    /// The name git gives what the file at `path` holds, and its index fields. Anything but a file has no name.
    fn contents(
        &self,
        path: &BStr,
        work: Work,
        staged: &[gix::index::Entry],
    ) -> Result<(Option<Oid>, Stat)> {
        let full = self.at(path);
        let stat = stat(&fs::symlink_metadata(&full)?);
        if work != Work::File {
            return Ok((None, stat));
        }
        if let Some(e) = staged.first() {
            let same = e.stat.mtime == stat.mtime
                && e.stat.ctime == stat.ctime
                && (e.stat.uid, e.stat.gid, e.stat.ino) == (stat.uid, stat.gid, stat.ino)
                && e.stat.size == stat.size;
            let settled = self
                .index_written
                .is_some_and(|at| (stat.mtime.secs, stat.mtime.nsecs) < at);
            if same && settled {
                return Ok((Some(e.id), stat));
            }
        }
        Ok((Some(gitpack::hash_file(&full, None, self.watch)?.0), stat))
    }

    fn selection(&self, path: &BStr) -> Selection {
        let Some(filepaths) = &self.options.filepaths else {
            return Selection::Whole;
        };
        let mut found = Selection::None;
        for base in filepaths {
            let base = base.strip_suffix('/').unwrap_or(base).as_bytes();
            if base.is_empty() || base == b"." || is_within(path, base) {
                return Selection::Whole;
            }
            if is_within(base, path) {
                found = Selection::Below;
            }
        }
        found
    }

    fn is_named(&self, path: &BStr) -> bool {
        let mut filepaths = self.options.filepaths.iter().flatten();
        filepaths.any(|p| p.as_bytes() == path.as_bytes())
    }

    fn check_allowed(&self) -> Result<()> {
        let removed = self.removals.iter().chain(&self.folders);
        if !self.options.denied.is_empty() {
            let written = self.writes.iter().map(|w| &w.path);
            let made = self.submodules.iter().map(|(path, _)| path);
            for path in written.chain(made).chain(removed.clone()) {
                let denied =
                    |d: &String| is_within(path, d.as_bytes()) || is_within(d.as_bytes(), path);
                if self.options.denied.iter().any(denied) {
                    return Err(Failure::Denied(path.to_string()));
                }
            }
        }
        if !self.options.may_remove && removed.count() > 0 {
            return Err(Failure::Removes);
        }
        Ok(())
    }

    /// Fails unless the new files fit. Every object is looked up, so a missing one is found before the first write.
    fn check_space(&self) -> Result<()> {
        let mut needed = 0u64;
        for file in &self.writes {
            let (kind, size) = self.store.header(&file.id, self.watch)?;
            if kind != Kind::Blob {
                return bad(format!("{} is not a file in the repository", file.path));
            }
            needed = needed.saturating_add(blocks(size));
        }
        let replaced = self.writes.iter().filter(|w| w.replaces).map(|w| &w.path);
        for path in replaced.chain(&self.removals) {
            if let Ok(meta) = fs::symlink_metadata(self.at(path.as_ref())) {
                needed = needed.saturating_sub(blocks(meta.len()));
            }
        }
        let free = self
            .watch
            .free_space(self.work)?
            .saturating_sub(Limits::default().reserve);
        if needed > free {
            return Err(Error::Full {
                needed: Some(needed),
                free,
            }
            .into());
        }
        Ok(())
    }

    fn apply(&mut self) -> Result<Outcome> {
        let mut outcome = Outcome::default();
        for path in &self.removals {
            self.check_stopped()?;
            remove_file(&self.at(path.as_ref()))?;
            outcome.removed += 1;
        }
        for path in &self.folders {
            self.check_stopped()?;
            fs::remove_dir_all(self.at(path.as_ref()))?;
        }
        for (path, id) in std::mem::take(&mut self.submodules) {
            self.check_stopped()?;
            let stat = match self.make_folder(path.as_ref())? {
                Some(folder) => stat(&fs::symlink_metadata(folder)?),
                None => {
                    outcome.skipped.push(path.to_string());
                    Stat::default()
                }
            };
            let mode = Mode::COMMIT;
            self.entries.insert(path, Some(Entry { mode, id, stat }));
        }
        let writes = std::mem::take(&mut self.writes);
        let total = Some(writes.len() as u64);
        let mut parent: Option<BString> = None;
        let mut space = 0;
        for (n, file) in writes.into_iter().enumerate() {
            self.check_stopped()?;
            let stat = match self.write(&file, &mut parent, &mut space)? {
                Some(stat) => {
                    outcome.written += 1;
                    stat
                }
                None => {
                    outcome.skipped.push(file.path.to_string());
                    Stat::default()
                }
            };
            let NewFile { path, mode, id, .. } = file;
            self.entries.insert(path, Some(Entry { mode, id, stat }));
            (self.progress)(Step::Writing, n as u64 + 1, total);
        }
        Ok(outcome)
    }

    /// Makes the folder `path`, and `None` when its name cannot be used.
    fn make_folder(&self, path: &BStr) -> Result<Option<PathBuf>> {
        let Some(name) = usable(path) else {
            return Ok(None);
        };
        // Checked again here: nothing is ever written through a link.
        let full = validated_path(self.work, name).or_else(|e| bad(e.message))?;
        match fs::create_dir_all(&full) {
            Ok(()) => Ok(Some(full)),
            Err(e) if is_bad_name(&e) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    /// Writes one file, and answers `None` when its name cannot be used. `parent` is the folder of the last one.
    fn write(
        &self,
        file: &NewFile,
        parent: &mut Option<BString>,
        space: &mut u64,
    ) -> Result<Option<Stat>> {
        let path = file.path.as_bstr();
        if usable(path).is_none() {
            return Ok(None);
        }
        let folder = path.rfind_byte(b'/').map_or(&path[..0], |at| &path[..at]);
        if parent.as_ref().is_none_or(|p| p != folder) {
            if self.make_folder(folder.as_bstr())?.is_none() {
                return Ok(None);
            }
            *parent = Some(folder.into());
        }
        let full = self.at(path);
        if file.replaces {
            remove_file(&full)?;
        }
        let out = match OpenOptions::new().write(true).create_new(true).open(&full) {
            Ok(out) => out,
            // A file is there that was not when the folder was compared: another name of this commit that the file
            // system takes for the same one, or something made meanwhile.
            Err(e) if is_bad_name(&e) || e.kind() == io::ErrorKind::AlreadyExists => {
                return Ok(None)
            }
            Err(e) => return Err(e.into()),
        };
        let mut sink = Sink {
            file: &out,
            plan: self,
            space,
        };
        let made = self.store.write_to(&file.id, &mut sink, self.watch);
        match made
            .map_err(Failure::from)
            .and_then(|_| Ok(out.metadata()?))
        {
            Ok(meta) => Ok(Some(stat(&meta))),
            Err(e) => {
                let _ = fs::remove_file(&full);
                Err(e)
            }
        }
    }
}

enum Selection {
    None,
    Whole,
    /// It leads to a selected path.
    Below,
}

/// Whether `path` is `base` or below it.
fn is_within(path: &[u8], base: &[u8]) -> bool {
    path.strip_prefix(base)
        .is_some_and(|rest| rest.is_empty() || rest[0] == b'/')
}

fn blocks(size: u64) -> u64 {
    size.div_ceil(BLOCK).saturating_mul(BLOCK)
}

/// Refuses the names that lead out of the folder or into the repository itself. git writes none of them.
fn check_name(name: &BStr) -> Result<()> {
    let climbs = name.is_empty() || name == "." || name == "..";
    if climbs || name.contains(&b'/') || name.contains(&0) || name.eq_ignore_ascii_case(b".git") {
        return bad(format!(
            "the repository has a file or folder with the name {:?}, which is not allowed",
            name.to_string()
        ));
    }
    Ok(())
}

/// `path`, when each of its names can be used in PiDroid's folders; the empty path is the work folder.
fn usable(path: &BStr) -> Option<&str> {
    let path = path.to_str().ok()?;
    (path.is_empty() || path.split('/').all(valid_tree_name)).then_some(path)
}

/// Whether the file system refused the name itself.
fn is_bad_name(e: &io::Error) -> bool {
    matches!(
        e.raw_os_error(),
        Some(libc::ENAMETOOLONG | libc::EINVAL | libc::EILSEQ)
    )
}

/// Writes to a file while storage stays free.
struct Sink<'a> {
    file: &'a File,
    plan: &'a Plan<'a>,
    /// Bytes written since the free space was looked up.
    space: &'a mut u64,
}

impl Write for Sink<'_> {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        *self.space += b.len() as u64;
        if *self.space >= SPACE_STEP {
            *self.space = 0;
            let free = self.plan.watch.free_space(self.plan.work)?;
            if free < Limits::default().reserve + SPACE_STEP {
                return Err(io::ErrorKind::StorageFull.into());
            }
        }
        self.file.write(b)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests;
