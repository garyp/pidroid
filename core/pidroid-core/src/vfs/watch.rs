//! Durable's `watch` (spec §7.4; ruling O6): OS events through `notify` (inotify on Linux and
//! Android), with polling every 200 ms only as the fallback.
//!
//! | Function | Args | Result |
//! |---|---|---|
//! | `vfs_watch` | `{targets: [{path, recursive?, exclude?: {hidden?, names?}}]}` | `{id, mode: "native" \| "polling"}` |
//! | `vfs_watch_next` | `{id}` | `{changes: FileChange[], mode?: "polling"}` once there is one, or `{stopped: true}` |
//! | `vfs_watch_stop` | `{id}` | `{}`; idempotent |
//!
//! `vfs_watch` takes a snapshot of `(kind, size, mtime_ns, inode)` per path, keyed by absolute
//! VFS path, and puts the watch in the shared handle table. Every later change is found by
//! diffing a new snapshot against the last one, inside a pending `vfs_watch_next`, so no task
//! outlives the runtime that awaits it.
//!
//! **Native mode.** Each watch owns one `notify` watcher, set up before the first snapshot. It
//! watches every existing directory from the mount root down to each target (non-recursively),
//! and each target directory itself (recursively when the target is recursive), so a missing
//! target, or one whose parent is renamed, is followed as its ancestors change. The event
//! handler (on notify's thread) only marks what changed in [`Dirty`] and wakes the watch:
//! the parent directory of an event inside a target, or "everything" for an event on a target
//! or one of its ancestors. Access events (opens and closes, which reading a snapshot causes)
//! and events in excluded entries are ignored, so an idle watch costs nothing.
//! `vfs_watch_next` waits for a wake (no timer), then [`BATCH_DELAY`] more to batch events,
//! and re-reads only the dirty directories ([`rescan`]); "everything" also re-plans the OS
//! watches and takes a full snapshot.
//!
//! **Polling mode.** Where creating the watcher or adding a watch fails, or with
//! [`WatchBackend::Polling`], the watch takes a full snapshot every [`POLL_INTERVAL`] and
//! reports `mode: "polling"`. A native watch that later hits a watch limit
//! ([`is_limit_error`]) switches to polling, and its next `vfs_watch_next` answer says
//! `mode: "polling"` (with the changes of a full snapshot, possibly none). Each native watch
//! uses one inotify instance, and Linux allows 128 per user by default
//! (`fs.inotify.max_user_instances`), fewer than [`MAX_VFS_HANDLES`]: watches past that limit
//! (less any instances other code in the process holds) fail to start natively and poll.
//!
//! A watch of a folder that holds the job root ([`crate::broker::JOB_ROOT`]) records nothing
//! in it and ignores events from there.
//!
//! **Lost events.** When the kernel queue overflows (`IN_Q_OVERFLOW`, an event that
//! `need_rescan`), events were dropped, including the creation of directories inside a recursive
//! target that notify would have watched. The next batch then removes and adds again every OS
//! watch (rebuilding notify's sub-watches) and takes a full snapshot.
//!
//! A directory is compared by kind and inode only: its entries are in the snapshot themselves,
//! so a new file reports the file, not its parent. A missing target is recorded as missing, so
//! creating it (or any ancestor of it) is a change. Symbolic links are recorded, never followed;
//! a target whose path meets one is treated as missing.
//!
//! Every snapshot counts its entries against [`MAX_WATCH_ENTRIES`], one budget across all
//! watches (ruling S4/S5). `vfs_watch` over it fails `LimitExceeded`; a later change that would
//! pass it reports `{kind: "failed", error: {code: "invalid"}}` and stops the watch.
//!
//! Each target is authorized for `fs:<m>:read` ([`Vfs::authorize`]); a grant on a folder covers
//! its whole subtree (ruling O3), and a lease of the tool call `vfs_watch` names (`call`,
//! ruling O9) covers it too. Before reporting any change, each target is checked again
//! ([`recheck`], ruling W2); a refused target stops the watch with a `failed` change whose
//! error is `permission_denied`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::FutureExt;
use notify::event::{CreateKind, ModifyKind, RenameMode};
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::sync::Notify;

use super::readers::Handle;
use super::{
    parse_args, path::validated_path, FsError, IdArgs, Resolved, Vfs, WatchBackend, MAX_VFS_HANDLES,
};
use crate::broker::capability::{FsOp, Mount};
use crate::broker::in_job_root;
use crate::host_args::lenient;
use crate::runtime::{json_host_fn, HostFn};

/// Most snapshot entries across all watches.
pub const MAX_WATCH_ENTRIES: usize = 20_000;
/// Time between two snapshots of a polling watch.
const POLL_INTERVAL: Duration = Duration::from_millis(200);
/// How long a native watch waits after a wake, so one batch takes in a burst of events.
const BATCH_DELAY: Duration = Duration::from_millis(50);
/// Most dirty directories one batch re-reads; past it, the batch takes a full snapshot.
const MAX_DIRTY_DIRS: usize = 1024;
/// Most paths one `paths` change carries, and their total bytes; past either, `overflow`.
const MAX_REPORTED_PATHS: usize = 256;
const MAX_REPORTED_BYTES: usize = 64 << 10;
/// Directories whose VFS path is longer than this are recorded but not entered.
const MAX_DESCEND_PATH_BYTES: usize = 4096;

/// One target of a watch.
struct Target {
    mount: Mount,
    /// Normalized VFS path.
    vfs: String,
    mount_root: PathBuf,
    /// Path relative to the mount root.
    rel: String,
    recursive: bool,
    hidden: bool,
    names: Vec<String>,
}

impl Target {
    fn excluded(&self, name: &str) -> bool {
        (self.hidden && name.starts_with('.')) || self.names.iter().any(|n| n == name)
    }

    /// Whether `vfs` is in the job root and this target is not: a watch from outside sees
    /// nothing there.
    fn hides(&self, vfs: &str) -> bool {
        in_job_root(vfs) && !in_job_root(&self.vfs)
    }
}

/// What a snapshot records of one path. Directories keep `size` and `mtime_ns` at zero.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Stat {
    kind: u8,
    size: u64,
    mtime_ns: i128,
    ino: u64,
}

impl Stat {
    fn of(meta: &std::fs::Metadata) -> Self {
        let ft = meta.file_type();
        if ft.is_dir() {
            return Self {
                kind: b'd',
                size: 0,
                mtime_ns: 0,
                ino: meta.ino(),
            };
        }
        let kind = if ft.is_file() {
            b'f'
        } else if ft.is_symlink() {
            b'l'
        } else {
            b'o'
        };
        Self {
            kind,
            size: meta.len(),
            mtime_ns: i128::from(meta.mtime()) * 1_000_000_000 + i128::from(meta.mtime_nsec()),
            ino: meta.ino(),
        }
    }
}

type Snapshot = HashMap<String, Stat>;

/// A snapshot that would hold more than its limit of entries.
struct TooMany;

/// Records `targets` in a new snapshot of at most `limit` entries.
fn snapshot(targets: &[Target], limit: usize) -> Result<Snapshot, TooMany> {
    let mut snap = Snapshot::new();
    for t in targets {
        // A path through a symlink is recorded as missing, and nothing behind it is read.
        let Ok(disk) = validated_path(&t.mount_root, &t.rel) else {
            continue;
        };
        let Ok(meta) = std::fs::symlink_metadata(&disk) else {
            continue;
        };
        record(&mut snap, limit, t.vfs.clone(), &meta)?;
        if meta.is_dir() {
            walk(&mut snap, limit, t, &disk, &t.vfs)?;
        }
    }
    Ok(snap)
}

fn record(
    snap: &mut Snapshot,
    limit: usize,
    vfs: String,
    meta: &std::fs::Metadata,
) -> Result<(), TooMany> {
    snap.insert(vfs, Stat::of(meta));
    if snap.len() > limit {
        return Err(TooMany);
    }
    Ok(())
}

/// Records the entries of directory `dir` (VFS path `vfs`), and below them if `t` is recursive.
fn walk(
    snap: &mut Snapshot,
    limit: usize,
    t: &Target,
    dir: &Path,
    vfs: &str,
) -> Result<(), TooMany> {
    let Ok(read) = std::fs::read_dir(dir) else {
        return Ok(());
    };
    // Collected first, so no directory stays open while its subdirectories are walked. Counted
    // while collecting: a directory with more new entries than the room left ends the walk at
    // once, so a poll never reads (or holds) more than about `limit` names.
    let mut children: Vec<(String, PathBuf)> = Vec::new();
    let mut new = 0;
    for e in read.filter_map(Result::ok) {
        let Ok(name) = e.file_name().into_string() else {
            continue;
        };
        let child = format!("{vfs}/{name}");
        if t.excluded(&name) || t.hides(&child) {
            continue;
        }
        if !snap.contains_key(&child) {
            new += 1;
            if snap.len() + new > limit {
                return Err(TooMany);
            }
        }
        children.push((child, e.path()));
    }
    for (child, path) in children {
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        record(snap, limit, child.clone(), &meta)?;
        if t.recursive && meta.is_dir() && child.len() <= MAX_DESCEND_PATH_BYTES {
            walk(snap, limit, t, &path, &child)?;
        }
    }
    Ok(())
}

/// What changed since the last snapshot, as the event handler marks it.
#[derive(Default)]
struct Dirty {
    /// VFS directories inside a target whose entries changed.
    dirs: HashSet<String>,
    /// VFS directories created or moved in (each also has its parent in `dirs`): read again
    /// with everything below them, even if the same inode is back.
    fresh: HashSet<String>,
    /// Re-read everything (and re-plan the OS watches).
    all: bool,
    /// Targets or ancestors that were removed or renamed (disk paths): their OS watches are
    /// added again even if the same inode is back.
    gone: HashSet<PathBuf>,
    /// A watch limit was hit: switch to polling.
    limit: bool,
    /// Events were lost (a queue overflow): every OS watch is added again, rebuilding notify's
    /// watches inside recursive ones.
    resync: bool,
}

impl Dirty {
    fn everything() -> Self {
        Self {
            all: true,
            ..Self::default()
        }
    }

    fn is_empty(&self) -> bool {
        self.dirs.is_empty() && self.fresh.is_empty() && !self.all && !self.limit
    }
}

/// `true` if `path` is strictly below `ancestor` (both VFS paths).
fn is_below(path: &str, ancestor: &str) -> bool {
    path.strip_prefix(ancestor)
        .is_some_and(|rest| rest.starts_with('/'))
}

/// Whether a snapshot of `t` lists the entries of VFS directory `d`: `t` itself, or (when
/// recursive) a directory below it that a walk enters.
fn covers(t: &Target, d: &str) -> bool {
    if d == t.vfs {
        return true;
    }
    let Some(rest) = d
        .strip_prefix(t.vfs.as_str())
        .and_then(|r| r.strip_prefix('/'))
    else {
        return false;
    };
    t.recursive
        && !t.hides(d)
        && d.len() <= MAX_DESCEND_PATH_BYTES
        && !rest.split('/').any(|n| t.excluded(n))
}

/// What an event at VFS path `p` makes dirty.
enum Mark {
    /// `p` is a target or an ancestor of one.
    All,
    /// `p` is an entry of this directory, which a target lists.
    Dir(String),
    Ignore,
}

fn mark(targets: &[Target], p: &str) -> Mark {
    if targets.iter().any(|t| t.vfs == p || is_below(&t.vfs, p)) {
        return Mark::All;
    }
    let Some((dir, name)) = p.rsplit_once('/') else {
        return Mark::Ignore;
    };
    if targets.iter().any(|t| covers(t, dir) && !t.excluded(name)) {
        Mark::Dir(dir.to_string())
    } else {
        Mark::Ignore
    }
}

/// The VFS path of disk path `p` under one of the targets' mounts.
fn vfs_of(targets: &[Target], p: &Path) -> Option<String> {
    let t = targets.iter().find(|t| p.starts_with(&t.mount_root))?;
    let rel = p.strip_prefix(&t.mount_root).ok()?.to_str()?;
    Some(if rel.is_empty() {
        t.mount.as_str().to_string()
    } else {
        format!("{}/{rel}", t.mount.as_str())
    })
}

/// Removes `p` (when `with_self`) and every entry below it from `snap`.
fn drop_tree(snap: &mut Snapshot, p: &str, with_self: bool) {
    snap.retain(|k, _| !(is_below(k, p) || (with_self && k == p)));
}

/// `old` brought up to date by re-reading only the directories `dirty` names (or everything,
/// when `dirty.all`), in at most `limit` entries. Directories not named keep their entries:
/// their own OS watches report their changes.
fn rescan(
    old: &Snapshot,
    targets: &[Target],
    dirty: &Dirty,
    limit: usize,
) -> Result<Snapshot, TooMany> {
    if dirty.all {
        return snapshot(targets, limit);
    }
    let mut new = old.clone();
    let mut dirs: Vec<&String> = dirty.dirs.iter().collect();
    // Outermost first.
    dirs.sort_unstable_by_key(|d| d.len());
    for d in dirs {
        let covering: Vec<&Target> = targets.iter().filter(|t| covers(t, d)).collect();
        let Some(t0) = covering.first() else {
            continue;
        };
        let rel = d[t0.mount.as_str().len()..].trim_start_matches('/');
        let found = validated_path(&t0.mount_root, rel)
            .ok()
            .and_then(|disk| Some((std::fs::symlink_metadata(&disk).ok()?, disk)));
        let Some((meta, disk)) = found else {
            drop_tree(&mut new, d, true);
            continue;
        };
        record(&mut new, limit, d.clone(), &meta)?;
        if !meta.is_dir() {
            drop_tree(&mut new, d, false);
            continue;
        }
        let Ok(read) = std::fs::read_dir(&disk) else {
            continue;
        };
        let mut listed: HashMap<String, PathBuf> = HashMap::new();
        for e in read.filter_map(Result::ok) {
            let Ok(name) = e.file_name().into_string() else {
                continue;
            };
            let child = format!("{d}/{name}");
            if covering
                .iter()
                .all(|t| t.excluded(&name) || t.hides(&child))
            {
                continue;
            }
            listed.insert(child, e.path());
        }
        // Only names some covering target lists: an entry every one of them excludes is in the
        // snapshot only as (or below) another target, which this listing says nothing about.
        let gone: Vec<String> = new
            .keys()
            .filter(|k| {
                k.rsplit_once('/').is_some_and(|(p, name)| {
                    p == d.as_str() && covering.iter().any(|t| !t.excluded(name))
                })
            })
            .filter(|k| !listed.contains_key(*k))
            .cloned()
            .collect();
        for k in gone {
            drop_tree(&mut new, &k, true);
        }
        for (child, path) in listed {
            let Ok(meta) = std::fs::symlink_metadata(&path) else {
                drop_tree(&mut new, &child, true);
                continue;
            };
            let was = new.get(&child).copied();
            record(&mut new, limit, child.clone(), &meta)?;
            let st = Stat::of(&meta);
            if !meta.is_dir() {
                // Nothing is below a file (one may have replaced a directory).
                drop_tree(&mut new, &child, false);
                continue;
            }
            let replaced = was.is_none_or(|w| w.kind != st.kind || w.ino != st.ino)
                || dirty.fresh.contains(&child);
            if replaced && child.len() <= MAX_DESCEND_PATH_BYTES {
                drop_tree(&mut new, &child, false);
                // As `snapshot` would: each target that enters `child` walks it.
                for t in covering.iter().filter(|t| covers(t, &child)) {
                    walk(&mut new, limit, t, &path, &child)?;
                }
            }
        }
    }
    Ok(new)
}

/// Whether `e` means a watch limit was hit: inotify's watch limit (`ENOSPC`, reported as
/// `MaxFilesWatch`) or too many inotify instances or open files (`EMFILE`).
fn is_limit_error(e: &notify::Error) -> bool {
    match &e.kind {
        notify::ErrorKind::MaxFilesWatch => true,
        notify::ErrorKind::Io(io) => {
            matches!(io.raw_os_error(), Some(libc::ENOSPC | libc::EMFILE))
        }
        _ => false,
    }
}

/// The directories to watch (disk path to `(recursive, inode)`): every existing directory from
/// each target's mount root down to the target, and the target itself, recursively if it is a
/// recursive directory. Directories inside a recursive one are left to it.
fn wanted(targets: &[Target]) -> BTreeMap<PathBuf, (bool, u64)> {
    let mut want: BTreeMap<PathBuf, (bool, u64)> = BTreeMap::new();
    for t in targets {
        let segs: Vec<&str> = t.rel.split('/').filter(|s| !s.is_empty()).collect();
        let mut dir = t.mount_root.clone();
        for i in 0..=segs.len() {
            if i > 0 {
                dir.push(segs[i - 1]);
            }
            let Ok(meta) = std::fs::symlink_metadata(&dir) else {
                break;
            };
            if !meta.is_dir() {
                break;
            }
            let e = want.entry(dir.clone()).or_insert((false, meta.ino()));
            e.0 |= i == segs.len() && t.recursive;
        }
    }
    let recursive: Vec<PathBuf> = want
        .iter()
        .filter(|(_, (r, _))| *r)
        .map(|(p, _)| p.clone())
        .collect();
    want.retain(|p, _| !recursive.iter().any(|r| p != r && p.starts_with(r)));
    want
}

/// The OS watches to remove (and add again if still wanted): those no longer wanted as they
/// are, those in `gone`, and with `resync` all of them.
fn stale_watches(
    watched: &HashMap<PathBuf, (bool, u64)>,
    want: &BTreeMap<PathBuf, (bool, u64)>,
    gone: &HashSet<PathBuf>,
    resync: bool,
) -> Vec<PathBuf> {
    watched
        .iter()
        .filter(|(p, v)| resync || want.get(*p) != Some(*v) || gone.contains(*p))
        .map(|(p, _)| p.clone())
        .collect()
}

/// A native watch's `notify` watcher and what it watches (as [`wanted`] gives it).
struct Native {
    watcher: RecommendedWatcher,
    watched: HashMap<PathBuf, (bool, u64)>,
}

/// The `FileChange`s from `old` to `new`: one `paths` change listing each differing path not
/// already covered by a differing ancestor, or `overflow` when that list is too big.
fn diff(old: &Snapshot, new: &Snapshot) -> Vec<Value> {
    let changed: HashSet<&str> = old
        .iter()
        .filter(|(p, s)| new.get(*p) != Some(*s))
        .map(|(p, _)| p.as_str())
        .chain(
            new.keys()
                .filter(|p| !old.contains_key(*p))
                .map(String::as_str),
        )
        .collect();
    if changed.is_empty() {
        return Vec::new();
    }
    let covered = |p: &str| {
        let mut p = p;
        while let Some(i) = p.rfind('/') {
            p = &p[..i];
            if changed.contains(p) {
                return true;
            }
        }
        false
    };
    let mut paths: Vec<&str> = changed.iter().copied().filter(|p| !covered(p)).collect();
    let bytes: usize = paths.iter().map(|p| p.len() + 3).sum();
    if paths.len() > MAX_REPORTED_PATHS || bytes > MAX_REPORTED_BYTES {
        return vec![json!({ "kind": "overflow" })];
    }
    paths.sort_unstable();
    vec![json!({ "kind": "paths", "paths": paths })]
}

/// A watch in the handle table.
pub(crate) struct Watch {
    targets: Vec<Target>,
    /// The tool call `vfs_watch` named: its leases count in every [`recheck`].
    call: Option<String>,
    /// The last snapshot; held for a whole poll, so polls of one watch never overlap.
    snapshot: Mutex<Snapshot>,
    /// Entries this watch holds in `Handles::watch_entries`; changed under the table's lock.
    entries: AtomicUsize,
    /// Set (under the table's lock) once the watch has left the table.
    stopped: AtomicBool,
    /// Woken by `vfs_watch_stop`, so a pending `vfs_watch_next` answers at once, and by the
    /// event handler of a native watch.
    wake: Notify,
    /// The OS watcher of a native watch; `None` once polling or stopped.
    watcher: Mutex<Option<Native>>,
    /// What the event handler marked since the last batch.
    dirty: Mutex<Dirty>,
    /// The mode in effect: set once the watch polls.
    polling: AtomicBool,
}

enum Poll {
    Changes(Vec<Value>),
    Stopped,
}

impl Watch {
    fn new(targets: Vec<Target>, call: Option<String>, polling: bool) -> Arc<Self> {
        Arc::new(Self {
            targets,
            call,
            snapshot: Mutex::new(Snapshot::new()),
            entries: AtomicUsize::new(0),
            stopped: AtomicBool::new(false),
            wake: Notify::new(),
            watcher: Mutex::new(None),
            dirty: Mutex::new(Dirty::default()),
            polling: AtomicBool::new(polling),
        })
    }

    /// Starts native watching: a `notify` watcher over the [`wanted`] directories.
    fn start_native(self: &Arc<Self>) -> Result<(), notify::Error> {
        let weak = Arc::downgrade(self);
        let watcher = RecommendedWatcher::new(
            move |res: notify::Result<notify::Event>| {
                if let Some(w) = weak.upgrade() {
                    w.on_event(res);
                }
            },
            notify::Config::default().with_follow_symlinks(false),
        )?;
        *self.watcher.lock().unwrap_or_else(|e| e.into_inner()) = Some(Native {
            watcher,
            watched: HashMap::new(),
        });
        self.replan(&HashSet::new(), false)
    }

    /// The event handler, on notify's thread: marks what changed and wakes the watch. It never
    /// reads the disk or the snapshot.
    fn on_event(&self, res: notify::Result<notify::Event>) {
        let mut wake = false;
        {
            let mut d = self.dirty.lock().unwrap_or_else(|e| e.into_inner());
            match res {
                Err(e) => {
                    d.limit |= is_limit_error(&e);
                    d.all = true;
                    wake = true;
                }
                Ok(ev) => {
                    // Opens and closes change nothing, and reading a snapshot causes them.
                    if matches!(ev.kind, EventKind::Access(_)) {
                        return;
                    }
                    if ev.need_rescan() {
                        d.all = true;
                        d.resync = true;
                        wake = true;
                    }
                    let moved = matches!(
                        ev.kind,
                        EventKind::Remove(_) | EventKind::Modify(ModifyKind::Name(_))
                    );
                    // Paths that may be a new directory, whose contents are read again whole.
                    let arrived = |i: usize| match ev.kind {
                        EventKind::Create(CreateKind::Folder | CreateKind::Any) => true,
                        EventKind::Modify(ModifyKind::Name(m)) => match m {
                            RenameMode::To => true,
                            RenameMode::Both => i == 1,
                            RenameMode::From => false,
                            _ => true,
                        },
                        _ => false,
                    };
                    for (i, p) in ev.paths.iter().enumerate() {
                        let Some(v) = vfs_of(&self.targets, p) else {
                            continue;
                        };
                        match mark(&self.targets, &v) {
                            Mark::All => {
                                d.all = true;
                                if moved {
                                    d.gone.insert(p.clone());
                                }
                                wake = true;
                            }
                            Mark::Dir(dir) => {
                                if arrived(i) && self.targets.iter().any(|t| covers(t, &v)) {
                                    d.fresh.insert(v);
                                }
                                d.dirs.insert(dir);
                                wake = true;
                            }
                            Mark::Ignore => {}
                        }
                    }
                    if d.dirs.len() + d.fresh.len() > MAX_DIRTY_DIRS {
                        d.all = true;
                        d.dirs.clear();
                        d.fresh.clear();
                    }
                }
            }
        }
        if wake {
            self.wake.notify_one();
        }
    }

    /// Brings the OS watches in line with [`wanted`]; `gone` paths (every path, with `resync`)
    /// are watched again even if unchanged. A path that vanished meanwhile is skipped and marks
    /// everything dirty, so the next batch plans again; any other failure is returned.
    ///
    /// `wanted` checks each path is a directory, not a symlink, but one can be swapped for a
    /// symlink before it is watched, and inotify then watches where the link points. Harmless:
    /// its events name paths under the mount, which [`rescan`] and [`snapshot`] read through
    /// [`validated_path`] and so never follow, and the swap itself is an event on a target or
    /// ancestor, so the next batch plans again and drops that watch.
    fn replan(&self, gone: &HashSet<PathBuf>, resync: bool) -> Result<(), notify::Error> {
        let mut vanished = false;
        {
            let mut guard = self.watcher.lock().unwrap_or_else(|e| e.into_inner());
            let Some(native) = guard.as_mut() else {
                return Ok(());
            };
            let want = wanted(&self.targets);
            let stale = stale_watches(&native.watched, &want, gone, resync);
            // Removed first: a directory that becomes part of a recursive watch is added again
            // by it.
            for p in stale {
                // It may already be gone, with its OS watch.
                let _ = native.watcher.unwatch(&p);
                native.watched.remove(&p);
            }
            for (p, v) in want {
                if native.watched.contains_key(&p) {
                    continue;
                }
                let mode = if v.0 {
                    RecursiveMode::Recursive
                } else {
                    RecursiveMode::NonRecursive
                };
                match native.watcher.watch(&p, mode) {
                    Ok(()) => {
                        native.watched.insert(p, v);
                    }
                    Err(e) if matches!(e.kind, notify::ErrorKind::PathNotFound) => vanished = true,
                    Err(e) => return Err(e),
                }
            }
        }
        if vanished {
            self.dirty.lock().unwrap_or_else(|e| e.into_inner()).all = true;
            self.wake.notify_one();
        }
        Ok(())
    }

    /// Switches this watch to polling, ending its OS watches.
    fn fall_back(&self, e: &notify::Error) {
        log::warn!(target: "pidroid::vfs", "native watch unavailable, polling instead: {e}");
        self.polling.store(true, Ordering::SeqCst);
        drop(
            self.watcher
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .take(),
        );
    }

    /// One batch of watch `id` (this one): the changes since the last snapshot (possibly
    /// none), and whether the watch has just switched to polling.
    fn batch(&self, vfs: &Vfs, id: u64) -> (Poll, bool) {
        if self.polling.load(Ordering::SeqCst) {
            return (self.poll(vfs, id, &Dirty::everything()), false);
        }
        let dirty = std::mem::take(&mut *self.dirty.lock().unwrap_or_else(|e| e.into_inner()));
        let replanned = if dirty.limit {
            Err(notify::Error::new(notify::ErrorKind::MaxFilesWatch))
        } else if dirty.all {
            self.replan(&dirty.gone, dirty.resync)
        } else {
            Ok(())
        };
        if let Err(e) = replanned {
            self.fall_back(&e);
            return (self.poll(vfs, id, &Dirty::everything()), true);
        }
        if dirty.is_empty() {
            return (Poll::Changes(Vec::new()), false);
        }
        (self.poll(vfs, id, &dirty), false)
    }

    /// Brings the snapshot of watch `id` (this one) up to date by re-reading what `dirty`
    /// names, and returns the changes since the last one (possibly none).
    fn poll(&self, vfs: &Vfs, id: u64, dirty: &Dirty) -> Poll {
        let mut last = self.snapshot.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(e) = self
            .targets
            .iter()
            .find_map(|t| recheck(vfs, t, self.call.as_deref()).err())
        {
            let mut handles = vfs.handles();
            if self.stopped.load(Ordering::SeqCst) {
                return Poll::Stopped;
            }
            remove(&mut handles, id);
            return Poll::Changes(vec![failed(&e)]);
        }
        let room = {
            let handles = vfs.handles();
            if self.stopped.load(Ordering::SeqCst) {
                return Poll::Stopped;
            }
            MAX_WATCH_ENTRIES - (handles.watch_entries - self.entries.load(Ordering::SeqCst))
        };
        let snap = rescan(&last, &self.targets, dirty, room);
        let mut handles = vfs.handles();
        if self.stopped.load(Ordering::SeqCst) {
            return Poll::Stopped;
        }
        let mine = self.entries.load(Ordering::SeqCst);
        let snap = match snap {
            Ok(s) if handles.watch_entries - mine + s.len() <= MAX_WATCH_ENTRIES => s,
            _ => {
                remove(&mut handles, id);
                return Poll::Changes(vec![failed(&FsError::invalid(format!(
                    "LimitExceeded: the watched trees grew past {MAX_WATCH_ENTRIES} entries across all watches"
                )))]);
            }
        };
        handles.watch_entries = handles.watch_entries - mine + snap.len();
        self.entries.store(snap.len(), Ordering::SeqCst);
        drop(handles);
        let changes = diff(&last, &snap);
        *last = snap;
        Poll::Changes(changes)
    }
}

/// The `failed` change for `e`.
fn failed(e: &FsError) -> Value {
    json!({ "kind": "failed", "error": { "code": e.code, "message": e.message } })
}

/// Whether target `t` may still be read (ruling W2), checked on every poll, for the tool call
/// `call` the watch named. [`Vfs::authorize`] consumes nothing; a refusal is audited and adds
/// its notice (one per capability per local day) as the watch stops.
///
/// A watch started under a lease (ruling O9) therefore ends at its first wake after the lease
/// ends: with its tool call, or 10 minutes after the call's gate let it run. One started under a
/// `1 h` grant ends when the grant expires.
fn recheck(vfs: &Vfs, t: &Target, call: Option<&str>) -> Result<(), FsError> {
    let r = Resolved {
        mount: t.mount,
        vfs: t.vfs.clone(),
        at: super::At::Disk(t.mount_root.join(&t.rel)),
    };
    vfs.authorize(&r, FsOp::Read, call)
}

/// Removes watch `id` from `handles`, giving back its entries. Not a watch: nothing.
fn remove(handles: &mut super::readers::Handles, id: u64) {
    if let Some(Handle::Watch(w)) = handles.map.get(&id) {
        let w = w.clone();
        handles.map.remove(&id);
        handles.watch_entries -= w.entries.load(Ordering::SeqCst);
        w.stopped.store(true, Ordering::SeqCst);
        // Ends its OS watches.
        drop(w.watcher.lock().unwrap_or_else(|e| e.into_inner()).take());
        w.wake.notify_one();
    }
}

fn limit_exceeded_entries() -> FsError {
    FsError::invalid(format!(
        "LimitExceeded: at most {MAX_WATCH_ENTRIES} entries may be watched across all watches"
    ))
}

#[derive(Deserialize)]
struct WatchArgs {
    targets: Vec<Value>,
    #[serde(default, deserialize_with = "lenient")]
    call: Option<String>,
}

/// One entry of `targets`, parsed in turn (so an earlier target's path is checked before a
/// later target's arguments).
#[derive(Deserialize)]
struct TargetArgs {
    path: String,
    #[serde(default, deserialize_with = "lenient")]
    recursive: bool,
    /// Anything but an object excludes nothing.
    #[serde(default, deserialize_with = "exclude_arg")]
    exclude: ExcludeArgs,
}

#[derive(Deserialize, Default)]
struct ExcludeArgs {
    #[serde(default)]
    names: Option<Vec<String>>,
    #[serde(default, deserialize_with = "lenient")]
    hidden: bool,
}

fn exclude_arg<'de, D: serde::Deserializer<'de>>(d: D) -> Result<ExcludeArgs, D::Error> {
    match Value::deserialize(d)? {
        v @ Value::Object(_) => ExcludeArgs::deserialize(v).map_err(serde::de::Error::custom),
        _ => Ok(ExcludeArgs::default()),
    }
}

/// The targets of `args`, each resolved and then authorized for `fs:<m>:read` for tool call
/// `call`.
fn targets(vfs: &Vfs, list: &[Value], call: Option<&str>) -> Result<Vec<Target>, FsError> {
    let mut out = Vec::with_capacity(list.len());
    let mut resolved = Vec::with_capacity(list.len());
    for t in list {
        let t: TargetArgs = parse_args(t)?;
        let r = vfs.resolve_unchecked(&t.path)?;
        r.disk()?;
        out.push(Target {
            mount: r.mount,
            mount_root: vfs.mount_root(r.mount),
            rel: r.vfs[r.mount.as_str().len()..]
                .trim_start_matches('/')
                .to_string(),
            vfs: r.vfs.clone(),
            recursive: t.recursive,
            hidden: t.exclude.hidden,
            names: t.exclude.names.unwrap_or_default(),
        });
        resolved.push(r);
    }
    for r in &resolved {
        vfs.authorize(r, FsOp::Read, call)?;
    }
    Ok(out)
}

pub(super) fn watch(vfs: &Vfs, args: &Value) -> Result<Value, FsError> {
    let WatchArgs {
        targets: list,
        call,
    } = parse_args(args)?;
    let targets = targets(vfs, &list, call.as_deref())?;
    let room = {
        let handles = vfs.handles();
        if handles.map.len() >= MAX_VFS_HANDLES {
            // As `Handles::insert` would, before the snapshot work.
            return Err(FsError::invalid(format!(
                "LimitExceeded: at most {MAX_VFS_HANDLES} VFS handles may be open"
            )));
        }
        MAX_WATCH_ENTRIES - handles.watch_entries
    };
    let w = Watch::new(targets, call, vfs.watch_backend == WatchBackend::Polling);
    // OS watches first, then the snapshot later changes are compared with.
    if !w.polling.load(Ordering::SeqCst) {
        if let Err(e) = w.start_native() {
            w.fall_back(&e);
        }
    }
    let snap = snapshot(&w.targets, room).map_err(|TooMany| limit_exceeded_entries())?;
    let mut handles = vfs.handles();
    if handles.watch_entries + snap.len() > MAX_WATCH_ENTRIES {
        return Err(limit_exceeded_entries());
    }
    let entries = snap.len();
    *w.snapshot.lock().unwrap_or_else(|e| e.into_inner()) = snap;
    w.entries.store(entries, Ordering::SeqCst);
    let mode = if w.polling.load(Ordering::SeqCst) {
        "polling"
    } else {
        "native"
    };
    let id = handles.insert(Handle::Watch(w))?;
    handles.watch_entries += entries;
    Ok(json!({ "id": id, "mode": mode }))
}

pub(super) fn stop(vfs: &Vfs, args: &Value) -> Result<Value, FsError> {
    let IdArgs { id } = parse_args(args)?;
    remove(&mut vfs.handles(), id);
    Ok(json!({}))
}

/// `vfs_watch_next`: waits for changes to watch `id` (OS events, or polling), or for it to stop.
pub(super) fn next_fn(vfs: Arc<Vfs>) -> HostFn {
    json_host_fn(move |json: String| {
        let vfs = vfs.clone();
        async move {
            let answer = |v: Value| Ok(json!({ "ok": true, "value": v }).to_string());
            let fail = |e: FsError| {
                Ok(
                    json!({ "ok": false, "error": { "code": e.code, "message": e.message } })
                        .to_string(),
                )
            };
            let id = match serde_json::from_str::<Value>(&json)
                .map_err(|e| FsError::invalid(format!("bad host-call arguments: {e}")))
                .and_then(|args| parse_args::<IdArgs>(&args))
                .map(|a| a.id)
            {
                Ok(id) => id,
                Err(e) => return fail(e),
            };
            let stopped = || answer(json!({ "stopped": true }));
            let w = match vfs.handles().map.get(&id) {
                Some(Handle::Watch(w)) => w.clone(),
                _ => return stopped(),
            };
            loop {
                if w.polling.load(Ordering::SeqCst) {
                    tokio::select! {
                        () = tokio::time::sleep(POLL_INTERVAL) => {}
                        () = w.wake.notified() => {}
                    }
                } else {
                    // No timer: an idle native watch does no work.
                    w.wake.notified().await;
                    if !w.stopped.load(Ordering::SeqCst) {
                        tokio::time::sleep(BATCH_DELAY).await;
                    }
                }
                if w.stopped.load(Ordering::SeqCst) {
                    return stopped();
                }
                let (pw, pvfs) = (w.clone(), vfs.clone());
                let polled = tokio::task::spawn_blocking(move || pw.batch(&pvfs, id)).await;
                match polled {
                    Ok((Poll::Stopped, _)) => return stopped(),
                    Ok((Poll::Changes(c), false)) if c.is_empty() => {}
                    Ok((Poll::Changes(c), false)) => return answer(json!({ "changes": c })),
                    Ok((Poll::Changes(c), true)) => {
                        return answer(json!({ "changes": c, "mode": "polling" }))
                    }
                    Err(e) => {
                        return fail(FsError::new("unknown", format!("watch poll failed: {e}")))
                    }
                }
            }
        }
        .boxed()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stat(kind: u8, size: u64) -> Stat {
        Stat {
            kind,
            size,
            mtime_ns: 0,
            ino: 1,
        }
    }

    fn snap(entries: &[(&str, Stat)]) -> Snapshot {
        entries.iter().map(|(p, s)| (p.to_string(), *s)).collect()
    }

    #[test]
    fn diff_reports_topmost_changed_paths() {
        let old = snap(&[("/w/s", stat(b'd', 0)), ("/w/s/x", stat(b'f', 1))]);
        assert!(diff(&old, &old).is_empty());
        // A new directory covers what was created inside it; `/w/s-x` is not below `/w/s/a`.
        let new = snap(&[
            ("/w/s", stat(b'd', 0)),
            ("/w/s/x", stat(b'f', 2)),
            ("/w/s/a", stat(b'd', 0)),
            ("/w/s/a/b", stat(b'd', 0)),
            ("/w/s/a/b/f", stat(b'f', 0)),
            ("/w/s/a-x", stat(b'f', 0)),
        ]);
        assert_eq!(
            diff(&old, &new),
            [json!({"kind": "paths", "paths": ["/w/s/a", "/w/s/a-x", "/w/s/x"]})]
        );
        // A removal reports the removed path.
        assert_eq!(
            diff(&new, &old),
            [json!({"kind": "paths", "paths": ["/w/s/a", "/w/s/a-x", "/w/s/x"]})]
        );
    }

    #[test]
    fn a_watch_skips_the_job_root() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(".jobs/1")).unwrap();
        std::fs::write(dir.path().join(".jobs/1/secret"), "").unwrap();
        std::fs::write(dir.path().join("a"), "").unwrap();
        let ws = Target {
            mount: Mount::Workspace,
            vfs: "/workspace".into(),
            mount_root: dir.path().to_path_buf(),
            rel: String::new(),
            recursive: true,
            hidden: false,
            names: Vec::new(),
        };
        let targets = [ws];
        let paths = |s: &Snapshot| {
            let mut p: Vec<String> = s.keys().cloned().collect();
            p.sort();
            p
        };
        let want = ["/workspace", "/workspace/a"];
        let Ok(first) = snapshot(&targets, 100) else {
            panic!("too many");
        };
        assert_eq!(paths(&first), want);
        // Events from the OS watches inside the root change nothing.
        for p in ["/workspace/.jobs/1", "/workspace/.jobs/1/secret"] {
            assert!(matches!(mark(&targets, p), Mark::Ignore), "{p}");
        }
        let Ok(again) = rescan(&first, &targets, &dirty(&["/workspace"]), 100) else {
            panic!("too many");
        };
        assert_eq!(paths(&again), want);
    }

    #[test]
    fn snapshot_stops_at_its_limit() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("workspace");
        std::fs::create_dir_all(root.join("d")).unwrap();
        for i in 0..50 {
            std::fs::write(root.join(format!("d/f{i}")), b"").unwrap();
        }
        let target = |names: Vec<String>| Target {
            mount: Mount::Workspace,
            vfs: "/workspace/d".into(),
            mount_root: root.clone(),
            rel: "d".into(),
            recursive: true,
            hidden: false,
            names,
        };
        // The directory and its 50 entries.
        assert_eq!(
            snapshot(&[target(vec![])], 51).ok().map(|s| s.len()),
            Some(51)
        );
        assert!(snapshot(&[target(vec![])], 50).is_err());
        // Excluded names do not count; an overlapping target adds no new entries.
        let excluded = target((0..10).map(|i| format!("f{i}")).collect());
        assert_eq!(snapshot(&[excluded], 41).ok().map(|s| s.len()), Some(41));
        assert_eq!(
            snapshot(&[target(vec![]), target(vec![])], 51)
                .ok()
                .map(|s| s.len()),
            Some(51)
        );
    }

    fn tree_target(root: &Path, rel: &str) -> Target {
        Target {
            mount: Mount::Workspace,
            vfs: format!("/workspace/{rel}"),
            mount_root: root.to_path_buf(),
            rel: rel.into(),
            recursive: true,
            hidden: false,
            names: vec![],
        }
    }

    fn dirty(dirs: &[&str]) -> Dirty {
        Dirty {
            dirs: dirs.iter().map(|d| d.to_string()).collect(),
            ..Dirty::default()
        }
    }

    #[test]
    fn rescan_reads_only_dirty_dirs() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("workspace");
        std::fs::create_dir_all(root.join("t/a")).unwrap();
        std::fs::create_dir_all(root.join("t/b")).unwrap();
        let targets = [tree_target(&root, "t")];
        let old = snapshot(&targets, 100).ok().unwrap();
        std::fs::write(root.join("t/a/x"), b"x").unwrap();
        std::fs::write(root.join("t/b/y"), b"y").unwrap();
        let new = rescan(&old, &targets, &dirty(&["/workspace/t/a"]), 100)
            .ok()
            .unwrap();
        assert!(new.contains_key("/workspace/t/a/x"));
        assert!(!new.contains_key("/workspace/t/b/y"));
        assert_eq!(
            diff(&old, &new),
            [json!({"kind": "paths", "paths": ["/workspace/t/a/x"]})]
        );
        // Past the limit, as `snapshot` would.
        assert!(rescan(&old, &targets, &dirty(&["/workspace/t/a"]), old.len()).is_err());
        // `all` re-reads everything.
        let all = Dirty {
            all: true,
            ..Dirty::default()
        };
        assert!(rescan(&old, &targets, &all, 100)
            .ok()
            .unwrap()
            .contains_key("/workspace/t/b/y"));
    }

    #[test]
    fn rescan_handles_replaced_and_removed_dirs() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("workspace");
        std::fs::create_dir_all(root.join("t/a/old")).unwrap();
        std::fs::create_dir_all(root.join("t/b/c")).unwrap();
        std::fs::write(root.join("t/b/c/f"), b"f").unwrap();
        let targets = [tree_target(&root, "t")];
        let old = snapshot(&targets, 100).ok().unwrap();
        // A new directory (a new inode) at `t/a`; the old one stays alive elsewhere, so its
        // inode is not reused.
        std::fs::rename(root.join("t/a"), root.join("a-old")).unwrap();
        std::fs::create_dir(root.join("t/a")).unwrap();
        std::fs::write(root.join("t/a/z"), b"z").unwrap();
        std::fs::remove_dir_all(root.join("t/b")).unwrap();
        let new = rescan(&old, &targets, &dirty(&["/workspace/t"]), 100)
            .ok()
            .unwrap();
        assert!(new.contains_key("/workspace/t/a/z"));
        assert!(!new.contains_key("/workspace/t/a/old"));
        assert!(!new.keys().any(|k| k.starts_with("/workspace/t/b")));
        assert_eq!(new, snapshot(&targets, 100).ok().unwrap());
    }

    #[test]
    fn limit_errors_detected() {
        use notify::{Error, ErrorKind};
        let io = |n| Error::io(std::io::Error::from_raw_os_error(n));
        assert!(is_limit_error(&Error::new(ErrorKind::MaxFilesWatch)));
        assert!(is_limit_error(&io(libc::ENOSPC)));
        assert!(is_limit_error(&io(libc::EMFILE)));
        assert!(!is_limit_error(&io(libc::EACCES)));
        assert!(!is_limit_error(&Error::new(ErrorKind::PathNotFound)));
    }

    fn target(root: &Path, rel: &str, recursive: bool, hidden: bool, names: &[&str]) -> Target {
        Target {
            recursive,
            hidden,
            names: names.iter().map(|n| n.to_string()).collect(),
            ..tree_target(root, rel)
        }
    }

    #[test]
    fn rescan_matches_snapshot_with_overlapping_targets() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("workspace");
        std::fs::create_dir_all(root.join("t")).unwrap();
        std::fs::write(root.join("t/x"), b"x").unwrap();
        // `t/x` is in the snapshot only as its own target: a re-read of `t`, which excludes it,
        // keeps it.
        let targets = [
            target(&root, "t", true, false, &["x"]),
            target(&root, "t/x", false, false, &[]),
        ];
        let old = snapshot(&targets, 100).ok().unwrap();
        assert!(old.contains_key("/workspace/t/x"));
        std::fs::write(root.join("t/y"), b"y").unwrap();
        let new = rescan(&old, &targets, &dirty(&["/workspace/t"]), 100)
            .ok()
            .unwrap();
        assert_eq!(new, snapshot(&targets, 100).ok().unwrap());

        // A new directory is walked only by the targets that enter it, each with its own
        // exclusions: `deep/.h` is excluded by the one target that enters `deep`.
        let targets = [
            target(&root, "t", true, false, &["deep"]),
            target(&root, "t", true, true, &[]),
        ];
        let old = snapshot(&targets, 100).ok().unwrap();
        std::fs::create_dir(root.join("t/deep")).unwrap();
        std::fs::write(root.join("t/deep/.h"), b"").unwrap();
        std::fs::write(root.join("t/deep/f"), b"").unwrap();
        let new = rescan(&old, &targets, &dirty(&["/workspace/t"]), 100)
            .ok()
            .unwrap();
        assert!(!new.contains_key("/workspace/t/deep/.h"));
        assert_eq!(new, snapshot(&targets, 100).ok().unwrap());
    }

    #[test]
    fn rescan_rereads_fresh_dirs_with_the_same_inode() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("workspace");
        std::fs::create_dir_all(root.join("t/a/old")).unwrap();
        let targets = [tree_target(&root, "t")];
        let old = snapshot(&targets, 100).ok().unwrap();
        // As if `t/a` were removed and made again with the same inode: same `Stat`, new
        // contents.
        std::fs::remove_dir(root.join("t/a/old")).unwrap();
        std::fs::write(root.join("t/a/new"), b"").unwrap();
        let mut d = dirty(&["/workspace/t"]);
        let stale = rescan(&old, &targets, &d, 100).ok().unwrap();
        assert!(stale.contains_key("/workspace/t/a/old"));
        d.fresh.insert("/workspace/t/a".into());
        let new = rescan(&old, &targets, &d, 100).ok().unwrap();
        assert_eq!(new, snapshot(&targets, 100).ok().unwrap());
    }

    fn native_watch(targets: Vec<Target>) -> Arc<Watch> {
        let w = Watch::new(targets, None, false);
        w.start_native().unwrap();
        w
    }

    fn take_dirty(w: &Watch) -> Dirty {
        std::mem::take(&mut *w.dirty.lock().unwrap())
    }

    #[test]
    fn new_dirs_are_marked_fresh() {
        use notify::event::{CreateKind, Event, ModifyKind, RenameMode};
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("workspace");
        std::fs::create_dir_all(root.join("t")).unwrap();
        let w = native_watch(vec![tree_target(&root, "t")]);
        take_dirty(&w);
        w.on_event(Ok(
            Event::new(EventKind::Create(CreateKind::Folder)).add_path(root.join("t/a"))
        ));
        w.on_event(Ok(Event::new(EventKind::Modify(ModifyKind::Name(
            RenameMode::Both,
        )))
        .add_path(root.join("t/b"))
        .add_path(root.join("t/c"))));
        w.on_event(Ok(
            Event::new(EventKind::Create(CreateKind::File)).add_path(root.join("t/f"))
        ));
        let d = take_dirty(&w);
        assert_eq!(d.dirs, HashSet::from(["/workspace/t".to_string()]));
        assert_eq!(
            d.fresh,
            HashSet::from(["/workspace/t/a".to_string(), "/workspace/t/c".to_string()])
        );
        assert!(!d.all);
    }

    #[test]
    fn a_lost_event_rebuilds_every_os_watch() {
        use notify::event::{Event, Flag};
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("workspace");
        std::fs::create_dir_all(root.join("t/sub")).unwrap();
        std::fs::create_dir_all(root.join("u")).unwrap();
        let w = native_watch(vec![
            tree_target(&root, "t"),
            target(&root, "u/missing", false, false, &[]),
        ]);
        take_dirty(&w);
        let watched = || w.watcher.lock().unwrap().as_ref().unwrap().watched.clone();
        let before = watched();
        let want = wanted(&w.targets);
        assert_eq!(before.len(), 3, "{before:?}");
        // Nothing changed on disk: no watch is stale, unless events were lost.
        assert!(stale_watches(&before, &want, &HashSet::new(), false).is_empty());

        w.on_event(Ok(Event::new(EventKind::Other).set_flag(Flag::Rescan)));
        let d = take_dirty(&w);
        assert!(d.all && d.resync);
        let mut stale = stale_watches(&before, &want, &d.gone, d.resync);
        stale.sort();
        let mut all: Vec<PathBuf> = before.keys().cloned().collect();
        all.sort();
        assert_eq!(stale, all);
        w.replan(&d.gone, d.resync).unwrap();
        assert_eq!(watched(), before);
        assert!(take_dirty(&w).is_empty());
    }

    #[test]
    fn a_later_limit_error_switches_to_polling() {
        use crate::broker::capability::Defaults;
        use crate::broker::{Broker, SystemClock};
        let tmp = tempfile::tempdir().unwrap();
        let policy = crate::policy::PolicyStore::open(&tmp.path().join("policy.db")).unwrap();
        let broker = Broker::new(policy, Defaults::default(), Arc::new(SystemClock));
        let vfs = Vfs::new(tmp.path().join("vfs"), broker, WatchBackend::Native);
        let root = tmp.path().join("vfs/workspace");
        std::fs::create_dir_all(root.join("t")).unwrap();
        let w = native_watch(vec![tree_target(&root, "t")]);
        take_dirty(&w);
        w.on_event(Err(notify::Error::new(notify::ErrorKind::MaxFilesWatch)));
        // Not in the handle table and without a grant: the poll's answer is a refusal, but
        // the switch is reported with it.
        let (_, switched) = w.batch(&vfs, 1);
        assert!(switched);
        assert!(w.polling.load(Ordering::SeqCst));
        assert!(w.watcher.lock().unwrap().is_none());
        // Already polling: not reported again.
        assert!(!w.batch(&vfs, 1).1);
    }

    #[test]
    fn diff_overflows_past_its_limits() {
        let many: Snapshot = (0..=MAX_REPORTED_PATHS)
            .map(|i| (format!("/w/{i}"), stat(b'f', 0)))
            .collect();
        assert_eq!(diff(&Snapshot::new(), &many), [json!({"kind": "overflow"})]);
    }
}
