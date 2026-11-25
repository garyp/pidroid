//! Durable's `watch` by polling (spec §7.4, "`watch` polls every 200 ms").
//!
//! | Function | Args | Result |
//! |---|---|---|
//! | `vfs_watch` | `{targets: [{path, recursive?, exclude?: {hidden?, names?}}]}` | `{id, mode: "polling"}` |
//! | `vfs_watch_next` | `{id}` | `{changes: FileChange[]}` once there is one, or `{stopped: true}` |
//! | `vfs_watch_stop` | `{id}` | `{}`; idempotent |
//!
//! `vfs_watch` takes a snapshot of `(kind, size, mtime_ns, inode)` per path, keyed by absolute
//! VFS path, and puts the watch in the shared handle table. Polling runs inside a pending
//! `vfs_watch_next`: every [`POLL_INTERVAL`] it takes a new snapshot on the blocking pool
//! (charged to the runtime's [`CpuAccount`](crate::runtime::CpuAccount)) and answers as soon as
//! one differs from the last. Changes made while no `vfs_watch_next` is pending are found by the
//! next one's first poll, since it compares against the last snapshot. Polling therefore ends
//! with the runtime that awaits it: no task outlives it.
//!
//! A directory is compared by kind and inode only: its entries are in the snapshot themselves,
//! so a new file reports the file, not its parent. A missing target is recorded as missing, so
//! creating it (or any ancestor of it) is a change. Symbolic links are recorded, never followed;
//! a target whose path meets one is treated as missing.
//!
//! Every snapshot counts its entries against [`MAX_WATCH_ENTRIES`], one budget across all
//! watches (ruling S4/S5). `vfs_watch` over it fails `LimitExceeded`; a later poll that would
//! pass it reports `{kind: "failed", error: {code: "invalid"}}` and stops the watch.
//!
//! Watching a directory reads its tree: like `vfs_list_files`, each target is refused when a
//! deny or ask grant of `fs:<m>:read` covers a path below it ([`Vfs::check_below`]), checked
//! before [`Vfs::authorize`]. Every poll checks each target again without consuming a grant
//! ([`recheck`], ruling W2); a refused target stops the watch with a `failed` change whose
//! error is `permission_denied`.

use std::collections::{HashMap, HashSet};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::FutureExt;
use serde_json::{json, Value};
use tokio::sync::Notify;

use super::readers::Handle;
use super::{
    bool_arg, path::validated_path, str_arg, uint_arg, FsError, Resolved, Vfs, MAX_VFS_HANDLES,
};
use crate::broker::capability::{Capability, CapabilityRequest, FsOp, Mode, Mount, Params};
use crate::runtime::HostFn;

/// Most snapshot entries across all watches.
pub const MAX_WATCH_ENTRIES: usize = 20_000;
/// Time between two snapshots of a watch.
const POLL_INTERVAL: Duration = Duration::from_millis(200);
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
}

/// What a snapshot records of one path. Directories keep `size` and `mtime_ns` at zero.
#[derive(Clone, Copy, PartialEq, Eq)]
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
        if t.excluded(&name) {
            continue;
        }
        let child = format!("{vfs}/{name}");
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
    /// The last snapshot; held for a whole poll, so polls of one watch never overlap.
    snapshot: Mutex<Snapshot>,
    /// Entries this watch holds in `Handles::watch_entries`; changed under the table's lock.
    entries: AtomicUsize,
    /// Set (under the table's lock) once the watch has left the table.
    stopped: AtomicBool,
    /// Woken by `vfs_watch_stop`, so a pending `vfs_watch_next` answers at once.
    wake: Notify,
}

enum Poll {
    Changes(Vec<Value>),
    Stopped,
}

impl Watch {
    /// Takes a new snapshot of watch `id` (this one) and returns the changes since the last
    /// one (possibly none).
    fn poll(&self, vfs: &Vfs, id: u64) -> Poll {
        let mut last = self.snapshot.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(e) = self.targets.iter().find_map(|t| recheck(vfs, t).err()) {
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
        let snap = snapshot(&self.targets, room);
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

/// Whether target `t` may still be read (ruling W2), checked on every poll. A deny or ask grant
/// below it refuses it ([`Vfs::check_below`]), and so does any mode but `Allow` for the target
/// itself from [`Broker::check`](crate::broker::Broker::check), which consumes nothing and
/// records nothing. Only once that check refuses is the target passed to [`Vfs::authorize`],
/// which audits the refusal and adds its notice (one per capability per local day) as the
/// watch stops; a refusing `authorize` consumes nothing either.
///
/// A watch started under a `Once` grant therefore ends on its first poll: that grant allowed
/// one read, the first snapshot. One started under a `1 h` grant ends when the grant expires.
fn recheck(vfs: &Vfs, t: &Target) -> Result<(), FsError> {
    if let Ok(disk) = validated_path(&t.mount_root, &t.rel) {
        let r = Resolved {
            mount: t.mount,
            vfs: t.vfs.clone(),
            disk,
        };
        vfs.check_below(&r, FsOp::Read)?;
    }
    let req = CapabilityRequest::new(
        Capability::Fs {
            mount: t.mount,
            op: FsOp::Read,
        },
        Params::Fs {
            path: t.vfs.clone(),
        },
    )
    .map_err(|e| FsError::invalid(e.to_string()))?;
    if vfs.broker.check(&req) == Mode::Allow {
        return Ok(());
    }
    let r = Resolved {
        mount: t.mount,
        vfs: t.vfs.clone(),
        disk: t.mount_root.join(&t.rel),
    };
    vfs.authorize(&r, FsOp::Read)
}

/// Removes watch `id` from `handles`, giving back its entries. Not a watch: nothing.
fn remove(handles: &mut super::readers::Handles, id: u64) {
    if let Some(Handle::Watch(w)) = handles.map.get(&id) {
        let w = w.clone();
        handles.map.remove(&id);
        handles.watch_entries -= w.entries.load(Ordering::SeqCst);
        w.stopped.store(true, Ordering::SeqCst);
        w.wake.notify_one();
    }
}

fn limit_exceeded_entries() -> FsError {
    FsError::invalid(format!(
        "LimitExceeded: at most {MAX_WATCH_ENTRIES} entries may be watched across all watches"
    ))
}

/// The targets of `args`, each resolved, checked below with [`Vfs::check_below`] and then
/// authorized for `fs:<m>:read`.
fn targets(vfs: &Vfs, args: &Value) -> Result<Vec<Target>, FsError> {
    let list = args
        .get("targets")
        .and_then(Value::as_array)
        .ok_or_else(|| FsError::invalid("targets must be an array"))?;
    let mut out = Vec::with_capacity(list.len());
    let mut resolved = Vec::with_capacity(list.len());
    for t in list {
        let exclude = t.get("exclude").unwrap_or(&Value::Null);
        let names = match exclude.get("names") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(names)) => names
                .iter()
                .map(|n| n.as_str().map(str::to_owned))
                .collect::<Option<_>>()
                .ok_or_else(|| FsError::invalid("exclude.names must be an array of names"))?,
            Some(_) => return Err(FsError::invalid("exclude.names must be an array of names")),
        };
        let r = vfs.resolve_unchecked(str_arg(t, "path")?)?;
        // Refused before any `authorize`, so a refusal spends no `Once` grant.
        vfs.check_below(&r, FsOp::Read)?;
        out.push(Target {
            mount: r.mount,
            mount_root: vfs.mount_root(r.mount),
            rel: r.vfs[r.mount.as_str().len()..]
                .trim_start_matches('/')
                .to_string(),
            vfs: r.vfs.clone(),
            recursive: bool_arg(t, "recursive"),
            hidden: bool_arg(exclude, "hidden"),
            names,
        });
        resolved.push(r);
    }
    for r in &resolved {
        vfs.authorize(r, FsOp::Read)?;
    }
    Ok(out)
}

pub(super) fn watch(vfs: &Vfs, args: &Value) -> Result<Value, FsError> {
    let targets = targets(vfs, args)?;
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
    let snap = snapshot(&targets, room).map_err(|TooMany| limit_exceeded_entries())?;
    let mut handles = vfs.handles();
    if handles.watch_entries + snap.len() > MAX_WATCH_ENTRIES {
        return Err(limit_exceeded_entries());
    }
    let entries = snap.len();
    let w = Arc::new(Watch {
        targets,
        snapshot: Mutex::new(snap),
        entries: AtomicUsize::new(entries),
        stopped: AtomicBool::new(false),
        wake: Notify::new(),
    });
    let id = handles.insert(Handle::Watch(w))?;
    handles.watch_entries += entries;
    Ok(json!({ "id": id, "mode": "polling" }))
}

pub(super) fn stop(vfs: &Vfs, args: &Value) -> Result<Value, FsError> {
    remove(&mut vfs.handles(), uint_arg(args, "id")?);
    Ok(json!({}))
}

/// `vfs_watch_next`: polls watch `id` until a snapshot differs, or the watch stops.
pub(super) fn next_fn(vfs: Arc<Vfs>) -> HostFn {
    Arc::new(move |json: String| {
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
                .and_then(|args| uint_arg(&args, "id"))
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
                tokio::select! {
                    () = tokio::time::sleep(POLL_INTERVAL) => {}
                    () = w.wake.notified() => {}
                }
                if w.stopped.load(Ordering::SeqCst) {
                    return stopped();
                }
                let (pw, pvfs) = (w.clone(), vfs.clone());
                let polled = vfs.cpu.spawn_blocking(move || pw.poll(&pvfs, id)).await;
                match polled {
                    Ok(Poll::Stopped) => return stopped(),
                    Ok(Poll::Changes(c)) if c.is_empty() => {}
                    Ok(Poll::Changes(c)) => return answer(json!({ "changes": c })),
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

    #[test]
    fn diff_overflows_past_its_limits() {
        let many: Snapshot = (0..=MAX_REPORTED_PATHS)
            .map(|i| (format!("/w/{i}"), stat(b'f', 0)))
            .collect();
        assert_eq!(diff(&Snapshot::new(), &many), [json!({"kind": "overflow"})]);
    }
}
