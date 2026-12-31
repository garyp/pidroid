//! The VFS (spec §7.4): five mounts under `<data>/vfs/` (`/resources` read-only, unpacked by
//! [`crate::resources`]), `/shared` over a [`SharedFs`]
//! provider ([`shared`]), canonical paths and fs grants.
//!
//! Every host function takes absolute VFS paths (JS resolves `cwd` first) and returns Durable's
//! `Result` shape: `{"ok":true,"value":…}` or `{"ok":false,"error":{"code","message"}}`, with
//! `code` a Durable `FileErrorCode`. Each call checks its capability with
//! [`Broker::authorize`] and runs its blocking work on tokio's blocking pool. A call that
//! takes a path, and `vfs_watch`, may name its tool call with `call` (its lease token; a task
//! id names nothing); that call's leases then cover it (ruling O9).
//!
//! **Asking** (plan 2c, owner answer 4). The checks are synchronous, inside the operations. In a
//! host call, a check that needs the user for a live call files that call's approval card
//! ([`Broker::ask_pass`]) and fails with [`FsError::ask`] set, before any effect. The host
//! function waits for the answer ([`Broker::wait_answer`]) and runs the operation once more. Each
//! distinct request may ask once per host call (a move asks for both of its paths); one still
//! not allowed after its wait fails `CapabilityRequired` and files no second card. A watch's
//! recheck never asks. A host call whose JS caller aborts (its `abortId`, `broker_abort`)
//! stops waiting, its card is cancelled, and the operation is not run again.
//!
//! | Function | Request |
//! |---|---|
//! | `vfs_info`, `vfs_list`, `vfs_list_files`, `vfs_grep_file`, `vfs_canonical`, `vfs_exists`, `vfs_open_reader`, `vfs_watch` (each target) | `read /fs/…` |
//! | `vfs_write`, `vfs_truncate`, `vfs_flush`, `vfs_flush_dir`, `vfs_rename` and `vfs_move` (both sides), `vfs_mkdir`, `vfs_remove` | `write /fs/…`; a folder taken away with what it holds needs `write` on its contents (`/fs<folder>/`) |
//! | `vfs_temp` | `write /fs/workspace/…` |
//! | `vfs_glob_match` | none (touches no file) |
//! | `vfs_open_writer` | `write /fs/…`; `read /fs/…` too for `r+` |
//! | `vfs_writer_write`, `vfs_writer_close` with `commit`, `vfs_reader_read` of a writer | the writer's own, checked again without asking ([`writers`]) |
//! | `vfs_reader_info`, `vfs_reader_read`, `vfs_reader_close`, `vfs_watch_next`, `vfs_watch_stop` | none (by handle) |
//!
//! The job root ([`crate::broker::JOB_ROOT`]) is closed to every call but its own job's, and
//! listings, walks and watches of the folders above it leave it out.
//!
//! Removing, or moving away, what the call itself created on a disk mount is a plain `write`,
//! so cleaning up after itself asks for nothing more than creating did (`broker::made`).
//!
//! `vfs_exists` with `quiet` never asks: a request that is not already allowed is refused with no
//! card, notice or audit row.
//!
//! `vfs_mkdir` of an existing directory with `recursive` needs only read. At `/`, `vfs_list`
//! lists the mounts as synthetic directories (`/shared` only with a provider; without one it
//! does not exist); `vfs_list_files` there is `not_supported`.

pub mod glob;
pub mod grep;
mod list;
mod ops;
pub(crate) mod path;
mod readers;
mod shared;
mod staging;
mod watch;
mod writers;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use futures::FutureExt;
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::boundary::Bufs;
use crate::broker::capability::{FsOp, Mode, Mount};
use crate::broker::Request;
use crate::broker::{ApprovalId, AskPass, Broker, CardExtras, ABORTED_BEFORE_ANSWER};
use crate::datadir::DataDir;
use crate::disk_space::{Claim, DiskSpace, Space, RESERVE_BYTES};
use crate::host_args::{self, lenient, safe_uint};
use crate::runtime::{refuse_bufs, HostFn, HostTable, Message};

pub(crate) use path::{normalize, validated_path};
use readers::Handles;
#[cfg(feature = "test-hooks")]
pub use shared::DirSharedFs;
use shared::SharedAt;
pub use shared::{Prepared, SharedEntry, SharedFs, SharedKind, SharedStat};
pub(crate) use staging::sweep_job_root;
pub use watch::MAX_WATCH_ENTRIES;

/// Whether `name` can name a `/shared` tree: one VFS path segment (no `/`, not `.` or `..`, no
/// control or format character).
pub(crate) fn valid_tree_name(name: &str) -> bool {
    path::valid_segment(name)
}

/// How `vfs_watch` finds changes: OS events (`notify`; inotify on Linux and Android), or
/// snapshots every 200 ms. A native watch falls back to polling where OS events are unavailable
/// or a watch limit is hit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WatchBackend {
    #[default]
    Native,
    Polling,
}

/// The shared cap of VFS handles: readers, writers and watches together.
pub const MAX_VFS_HANDLES: usize = 256;

/// How the message of a write that found storage full ends.
const STORAGE_FULL: &str = "your phone's storage is full";

/// A failed VFS call: `code` is a Durable `FileErrorCode`.
#[derive(Debug, Clone)]
pub struct FsError {
    pub code: &'static str,
    pub message: String,
    /// Set when a check filed (or found) a live call's pending approval: the host call waits
    /// for its answer and runs again (see the module docs). `permission_denied` otherwise.
    pub(crate) ask: Option<ApprovalId>,
}

impl FsError {
    pub(crate) fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            ask: None,
        }
    }

    pub(crate) fn invalid(message: impl Into<String>) -> Self {
        Self::new("invalid", message)
    }

    pub(crate) fn permission_denied(message: impl Into<String>) -> Self {
        Self::new("permission_denied", message)
    }

    pub(crate) fn not_found(message: impl Into<String>) -> Self {
        Self::new("not_found", message)
    }

    pub(crate) fn not_supported(message: impl Into<String>) -> Self {
        Self::new("not_supported", message)
    }

    /// `what` could not be written because storage is full. Durable has no code for it, so an
    /// extension recognises it by the message's ending: `extensions.md` documents that text.
    pub(crate) fn storage_full(what: &str) -> Self {
        Self::new("unknown", format!("{what}: {STORAGE_FULL}"))
    }

    /// Maps a host OS error on `what` (a VFS path) to `not_found`, `is_directory`,
    /// `not_directory` or `unknown`.
    pub(crate) fn io(what: &str, e: &std::io::Error) -> Self {
        use std::io::ErrorKind as K;
        if e.kind() == K::StorageFull {
            return Self::storage_full(what);
        }
        let code = match e.kind() {
            K::NotFound => "not_found",
            K::IsADirectory => "is_directory",
            K::NotADirectory => "not_directory",
            _ => match e.raw_os_error() {
                // A file in the middle of a path, or a directory that should be empty.
                Some(libc::ENOTDIR) => "not_directory",
                Some(libc::EISDIR) => "is_directory",
                _ => "unknown",
            },
        };
        Self::new(code, format!("{what}: {e}"))
    }
}

/// Where a resolved path points.
pub(crate) enum At {
    /// On disk, under one of the five disk mounts.
    Disk(PathBuf),
    /// In `/shared`, served by the provider.
    Shared(SharedAt),
}

/// A resolved VFS path: its mount, normalized VFS path and location.
pub(crate) struct Resolved {
    pub mount: Mount,
    pub vfs: String,
    pub at: At,
}

impl Resolved {
    /// Whether this is the mount's root directory.
    pub fn is_mount_root(&self) -> bool {
        self.vfs == self.mount.as_str()
    }

    /// The on-disk path; a `/shared` path is `not_supported` (the operations `/shared` serves
    /// check [`Resolved::shared`] first).
    pub fn disk(&self) -> Result<&Path, FsError> {
        match &self.at {
            At::Disk(p) => Ok(p),
            At::Shared(_) => Err(FsError::not_supported(format!(
                "{}: not supported on /shared",
                self.vfs
            ))),
        }
    }

    /// The `/shared` location, if this is a `/shared` path.
    pub fn shared(&self) -> Option<&SharedAt> {
        match &self.at {
            At::Shared(s) => Some(s),
            At::Disk(_) => None,
        }
    }
}

pub struct Vfs {
    /// `<data>/vfs`, parent of the mount directories.
    root: PathBuf,
    broker: Arc<Broker>,
    handles: Mutex<Handles>,
    watch_backend: WatchBackend,
    /// The provider of `/shared`; without one `/shared` does not exist.
    shared: Option<Arc<dyn SharedFs>>,
    /// The free storage that every write of a file takes its room from.
    disk: DiskSpace,
    /// The data directory's lock, held until the last owner of this VFS (an in-flight
    /// blocking closure included) is gone.
    _data_dir: Option<Arc<DataDir>>,
}

impl Vfs {
    /// A VFS over the mount directories under `root`, creating any that are missing, whose
    /// watches use `watch_backend`.
    pub fn new(root: PathBuf, broker: Arc<Broker>, watch_backend: WatchBackend) -> Arc<Self> {
        for m in path::DISK_MOUNTS {
            let dir = root.join(&m.as_str()[1..]);
            if let Err(e) = std::fs::create_dir_all(&dir) {
                log::error!(target: "pidroid::vfs", "cannot create {}: {e}", dir.display());
            }
        }
        Arc::new(Self {
            root,
            broker,
            handles: Mutex::new(Handles::default()),
            watch_backend,
            shared: None,
            disk: DiskSpace::default(),
            _data_dir: None,
        })
    }

    /// A VFS over `data_dir`'s mounts ([`DataDir::vfs_root`]) and `/shared` over `shared`
    /// (if any), that keeps the data directory (and its lock) open while it lives and takes the
    /// room of its writes from `disk`.
    pub fn in_data_dir(
        data_dir: Arc<DataDir>,
        broker: Arc<Broker>,
        watch_backend: WatchBackend,
        shared: Option<Arc<dyn SharedFs>>,
        disk: DiskSpace,
    ) -> Arc<Self> {
        let vfs = Self::new(data_dir.vfs_root(), broker, watch_backend);
        let mut vfs = Arc::into_inner(vfs).expect("a new Vfs has one owner");
        vfs._data_dir = Some(data_dir);
        vfs.shared = shared;
        vfs.disk = disk;
        vfs.sweep_staging();
        Arc::new(vfs)
    }

    /// The `vfs_*` host functions.
    pub fn host_fns(self: Arc<Self>) -> HostTable {
        let mut t = HostTable::new();
        // The byte paths take or attach buffers; every other op is JSON only and refuses a
        // request that carries any.
        t.insert("vfs_write".to_string(), self.host_fn(ops::write));
        t.insert("vfs_writer_write".to_string(), self.host_fn(writers::write));
        t.insert(
            "vfs_reader_read".to_string(),
            refuse_bufs(self.host_fn(readers::read)),
        );
        let mut add = |name: &str, op: fn(&Vfs, &Value) -> Result<Value, FsError>| {
            t.insert(
                name.to_string(),
                refuse_bufs(
                    self.host_fn(move |vfs: &Vfs, args: &Value, _: &mut Bufs| op(vfs, args)),
                ),
            );
        };
        add("vfs_info", ops::info);
        add("vfs_list", ops::list);
        add("vfs_list_files", list::list_files);
        add("vfs_grep_file", grep::grep_file);
        add("vfs_glob_match", glob::glob_match);
        add("vfs_truncate", ops::truncate);
        add("vfs_flush", ops::flush);
        add("vfs_flush_dir", ops::flush_dir);
        add("vfs_rename", ops::rename);
        add("vfs_move", ops::move_entry);
        add("vfs_mkdir", ops::mkdir);
        add("vfs_remove", ops::remove);
        add("vfs_canonical", ops::canonical);
        add("vfs_exists", ops::exists);
        add("vfs_temp", ops::temp);
        add("vfs_open_reader", readers::open);
        add("vfs_reader_info", readers::info);
        add("vfs_reader_close", readers::close);
        add("vfs_open_writer", writers::open);
        add("vfs_writer_close", writers::close);
        add("vfs_watch", watch::watch);
        add("vfs_watch_stop", watch::stop);
        // `json_host_fn`: refuses buffers too.
        t.insert("vfs_watch_next".to_string(), watch::next_fn(self.clone()));
        t
    }

    /// Wraps `op` as a host function run on the blocking pool, asking (see the module docs).
    /// `op` reads bytes from, and attaches bytes to, the call's [`Bufs`].
    fn host_fn<F>(self: &Arc<Self>, op: F) -> HostFn
    where
        F: Fn(&Vfs, &Value, &mut Bufs) -> Result<Value, FsError> + Copy + Send + Sync + 'static,
    {
        let vfs = self.clone();
        Arc::new(move |msg: Message| {
            let vfs = vfs.clone();
            async move {
                let args: Result<Value, FsError> = serde_json::from_str(&msg.json)
                    .map_err(|e| FsError::invalid(format!("bad host-call arguments: {e}")));
                let res = match args {
                    Err(e) => Err(e),
                    Ok(args) => {
                        let attempt_vfs = vfs.clone();
                        let attempt = move |(bufs, args): &mut (Bufs, Value)| {
                            let value = op(&attempt_vfs, args, bufs)?;
                            let out = std::mem::replace(bufs, Bufs::new(Vec::new()));
                            Ok((value, out.into_outbound()))
                        };
                        let abort = args
                            .get("abortId")
                            .and_then(Value::as_str)
                            .map(str::to_owned);
                        let state = (Bufs::new(msg.bufs), args);
                        run_asking(&vfs.broker, abort.as_deref(), state, attempt).await
                    }
                };
                Ok(match res {
                    Ok((value, bufs)) => Message {
                        json: json!({ "ok": true, "value": value }).to_string(),
                        bufs,
                    },
                    Err(e) => Message::json(
                        json!({ "ok": false, "error": { "code": e.code, "message": e.message } })
                            .to_string(),
                    ),
                })
            }
            .boxed()
        })
    }

    /// Resolves `vfs_path` (normalized, symlinks refused) and authorizes `op` on it for tool
    /// call `call` ([`PathArgs::call`]).
    pub(crate) fn resolve(
        &self,
        vfs_path: &str,
        op: FsOp,
        call: Option<&str>,
    ) -> Result<Resolved, FsError> {
        let r = self.resolve_unchecked(vfs_path)?;
        self.authorize(&r, op, call)?;
        Ok(r)
    }

    /// Resolves `vfs_path` without a capability check. Without a provider, `/shared` paths
    /// are `not_found`.
    pub(crate) fn resolve_unchecked(&self, vfs_path: &str) -> Result<Resolved, FsError> {
        let (mount, vfs) = normalize(vfs_path)?;
        let rel = vfs[mount.as_str().len()..].trim_start_matches('/');
        let at = if mount == Mount::Shared {
            if self.shared.is_none() {
                return Err(FsError::not_found(format!("{vfs}: no such directory")));
            }
            At::Shared(SharedAt::new(rel))
        } else {
            At::Disk(validated_path(&self.mount_root(mount), rel)?)
        };
        Ok(Resolved { mount, vfs, at })
    }

    /// Resolves `vfs_path` when `op` on it is allowed now with no tool call, else
    /// `permission_denied` with no card, notice or audit row ([`Broker::allows`]).
    pub(crate) fn resolve_if_allowed(&self, vfs_path: &str, op: FsOp) -> Result<Resolved, FsError> {
        let r = self.resolve_unchecked(vfs_path)?;
        let req = Request::fs(op.verb(), &r.vfs).map_err(|e| FsError::invalid(e.to_string()))?;
        if !self.broker.allows(&req) {
            return Err(FsError::permission_denied(format!(
                "CapabilityRequired: {req}"
            )));
        }
        Ok(r)
    }

    /// `<op> /fs<path>` for the path of `r`, through [`Broker::authorize`], for tool call
    /// `call`, whose leases count. Inside [`asking`] (a host call) it asks instead
    /// ([`Broker::ask_pass`]): a request of a live call that needs the user files its card and
    /// fails with [`FsError::ask`] set.
    pub(crate) fn authorize(
        &self,
        r: &Resolved,
        op: FsOp,
        call: Option<&str>,
    ) -> Result<(), FsError> {
        let req = Request::fs(op.verb(), &r.vfs).map_err(|e| FsError::invalid(e.to_string()))?;
        self.authorize_request(req, call)
    }

    /// Authorizes taking `r` away: removing it, or moving it from where it is. A folder's
    /// `contents` go with it ([`Vfs::authorize_contents`]). What the call itself created needs
    /// no more than the permission to write it.
    pub(crate) fn authorize_taking(
        &self,
        r: &Resolved,
        contents: bool,
        call: Option<&str>,
    ) -> Result<(), FsError> {
        // A deny on the folder's contents holds whoever created them.
        let denied = contents
            && Request::fs_contents(FsOp::Write.verb(), &r.vfs)
                .is_ok_and(|req| self.broker.check(&req, call) == Mode::Deny);
        if !denied && self.made_all(r, contents, call) {
            return self.authorize(r, FsOp::Write, call);
        }
        if contents {
            self.authorize_contents(r, call)
        } else {
            self.authorize_removal(r, call)
        }
    }

    /// Whether the call created `r` and, with `contents`, everything in it. `/shared` is not
    /// tracked, and a symlink is never followed.
    fn made_all(&self, r: &Resolved, contents: bool, call: Option<&str>) -> bool {
        let Ok(disk) = r.disk() else {
            return false;
        };
        if !self.made_by(call, &r.vfs) {
            return false;
        }
        if !contents {
            return true;
        }
        let mut folders = vec![(disk.to_path_buf(), r.vfs.clone())];
        while let Some((dir, vfs)) = folders.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                return false;
            };
            for entry in entries {
                let Ok(entry) = entry else {
                    return false;
                };
                let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                    return false;
                };
                let child = format!("{vfs}/{name}");
                if !self.made_by(call, &child) {
                    return false;
                }
                let Ok(kind) = entry.file_type() else {
                    return false;
                };
                if kind.is_dir() {
                    folders.push((entry.path(), child));
                }
            }
        }
        true
    }

    /// [`Vfs::make_folders`] for the folder that holds `disk` (VFS path `vfs`).
    pub(crate) fn make_parents(
        &self,
        disk: &Path,
        vfs: &str,
        call: Option<&str>,
    ) -> std::io::Result<()> {
        match (disk.parent(), vfs.rsplit_once('/')) {
            (Some(parent), Some((above, _))) => self.make_folders(parent, above, call),
            _ => Ok(()),
        }
    }

    /// Creates the folder `disk` (VFS path `vfs`) and its missing parents, recording for the
    /// call each one it creates, one at a time so that none made by another is claimed. An
    /// existing `disk` is left to the caller's next step.
    pub(crate) fn make_folders(
        &self,
        disk: &Path,
        vfs: &str,
        call: Option<&str>,
    ) -> std::io::Result<()> {
        let mut missing = Vec::new();
        let mut at = vfs;
        for path in disk.ancestors() {
            if std::fs::symlink_metadata(path).is_ok() {
                break;
            }
            missing.push((path, at));
            at = at.rsplit_once('/').map_or("", |(parent, _)| parent);
        }
        for (path, at) in missing.into_iter().rev() {
            match std::fs::create_dir(path) {
                Ok(()) => self.note_made(call, at),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && path.is_dir() => {}
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    /// Whether the live call `call` names created `vfs` (`broker::made`).
    fn made_by(&self, call: Option<&str>, vfs: &str) -> bool {
        self.broker
            .call_task(call)
            .is_some_and(|task| self.broker.made.has(&task, vfs))
    }

    pub(crate) fn note_made(&self, call: Option<&str>, vfs: &str) {
        self.broker.made.note(|| self.broker.call_task(call), vfs);
    }

    pub(crate) fn disown(&self, call: Option<&str>, vfs: &str) {
        let task = self.broker.call_task(call);
        self.broker.made.disown(task.as_deref(), vfs);
    }

    pub(crate) fn unmake(&self, vfs: &str) {
        self.broker.made.unmake(vfs);
    }

    /// [`Vfs::authorize`] of a `write` that removes what `r` names, which permission to write
    /// the files of a folder does not give ([`Request::removing`]).
    fn authorize_removal(&self, r: &Resolved, call: Option<&str>) -> Result<(), FsError> {
        let req =
            Request::fs(FsOp::Write.verb(), &r.vfs).map_err(|e| FsError::invalid(e.to_string()))?;
        self.authorize_request(req.removing(), call)
    }

    /// `write` on what the folder `r` holds ([`Request::fs_contents`]): permission to take it
    /// away (a recursive remove, a folder move or rename).
    pub(crate) fn authorize_contents(
        &self,
        r: &Resolved,
        call: Option<&str>,
    ) -> Result<(), FsError> {
        let req = Request::fs_contents(FsOp::Write.verb(), &r.vfs)
            .map_err(|e| FsError::invalid(e.to_string()))?;
        self.authorize_request(req, call)
    }

    fn authorize_request(&self, req: Request, call: Option<&str>) -> Result<(), FsError> {
        let key = format!("CapabilityRequired: {req}");
        // Asking, and whether this host call already waited on `req` (it files no second card).
        let asking = ASKING.with_borrow(|a| a.as_ref().map(|asked| !asked.contains(&key)));
        let Some(may_file) = asking else {
            return self
                .broker
                .authorize(&req, None, call)
                .map(|_| ())
                .map_err(|e| FsError::permission_denied(e.to_string()));
        };
        match self
            .broker
            .ask_pass(&req, None, call, None, may_file, &CardExtras::default())
        {
            Ok(_) => Ok(()),
            Err(AskPass::Refused(e)) => Err(FsError::permission_denied(e.to_string())),
            Err(AskPass::Wait(id)) => Err(FsError {
                code: "permission_denied",
                message: key,
                ask: Some(id),
            }),
        }
    }

    /// The whole file at `vfs_path`, at most `max` bytes (a larger one is `invalid` with
    /// `LimitExceeded`), for a caller that has authorized the read itself (surface media,
    /// [`crate::media`]). Symlinks are refused as everywhere; `/shared` is read through its
    /// provider.
    pub(crate) fn read_bounded(&self, vfs_path: &str, max: u64) -> Result<Vec<u8>, FsError> {
        use std::io::Read;
        let r = self.resolve_unchecked(vfs_path)?;
        let over = || {
            FsError::invalid(format!(
                "LimitExceeded: {} is larger than {max} bytes",
                r.vfs
            ))
        };
        let file = if r.shared().is_some() {
            shared::open(self, &r)?.0
        } else {
            ops::open_nofollow(std::fs::OpenOptions::new().read(true), r.disk()?, &r.vfs)?
        };
        let meta = file.metadata().map_err(|e| FsError::io(&r.vfs, &e))?;
        if !meta.is_file() {
            return Err(FsError::invalid(format!("{}: not a file", r.vfs)));
        }
        if meta.len() > max {
            return Err(over());
        }
        let mut out = Vec::new();
        file.take(max + 1)
            .read_to_end(&mut out)
            .map_err(|e| FsError::io(&r.vfs, &e))?;
        if out.len() as u64 > max {
            return Err(over());
        }
        Ok(out)
    }

    /// `(mtime_ms, size)` of the file at `vfs_path`, for a caller that has authorized it
    /// (surface media key their cache on it, so an edited file is staged again).
    pub(crate) fn file_stamp(&self, vfs_path: &str) -> Result<(u64, u64), FsError> {
        let r = self.resolve_unchecked(vfs_path)?;
        if r.shared().is_some() {
            return shared::file_stamp(self, &r);
        }
        let meta = std::fs::symlink_metadata(r.disk()?).map_err(|e| FsError::io(&r.vfs, &e))?;
        let mtime = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_nanos() as u64);
        Ok((mtime, meta.len()))
    }

    /// Whether `space` is that of the storage this VFS is on. Android serves a picked folder on
    /// the phone's storage through a file system of its own, which reports the same size.
    pub(crate) fn is_own_storage(&self, space: Space) -> bool {
        std::fs::File::open(&self.root)
            .and_then(|f| Space::of(&f))
            .is_ok_and(|own| own.total == space.total)
    }

    /// Room for writing `bytes` more to `what` (a VFS path), held while it is written: "storage
    /// is full" when the write would take of the core's reserve ([`DiskSpace::claim`]).
    pub(crate) fn claim(&self, what: &str, bytes: u64) -> Result<Claim, FsError> {
        self.disk.claim(&self.root, bytes).map_err(|_| {
            // Not the file system's own refusal: it says whose limit this is.
            FsError::storage_full(&format!(
                "{what}: PiDroid keeps {} MB free for its own data",
                RESERVE_BYTES >> 20
            ))
        })
    }

    fn mount_root(&self, m: Mount) -> PathBuf {
        self.root.join(&m.as_str()[1..])
    }

    /// Closes every reader and writer (their runtime is gone), even while something still holds
    /// this VFS.
    pub(crate) fn close_files(&self) {
        self.handles().close_files();
    }

    pub(crate) fn handles(&self) -> std::sync::MutexGuard<'_, Handles> {
        self.handles.lock().unwrap_or_else(|e| e.into_inner())
    }
}

thread_local! {
    /// Whether [`Vfs::authorize`] asks on this thread now ([`asking`]): `Some` with the
    /// requests (their `CapabilityRequired` text) this host call already waited on.
    static ASKING: std::cell::RefCell<Option<Vec<String>>> = const { std::cell::RefCell::new(None) };
}

/// Runs `f` with [`Vfs::authorize`] asking on this thread (a host call's blocking work);
/// `asked` are the requests the host call already waited on, which file no second card.
pub(crate) fn asking<T>(asked: Vec<String>, f: impl FnOnce() -> T) -> T {
    struct Reset(Option<Vec<String>>);
    impl Drop for Reset {
        fn drop(&mut self) {
            ASKING.set(self.0.take());
        }
    }
    let _reset = Reset(ASKING.replace(Some(asked)));
    f()
}

/// Runs `attempt` on `state` on the blocking pool, [`asking`]. When it fails with
/// [`FsError::ask`] set, waits for that approval's answer ([`Broker::wait_answer`]) and runs it
/// again: each distinct request once (plan 2c F4: a move may ask for both of its paths), so a
/// request still not allowed after its wait fails `CapabilityRequired` without a second card,
/// as does a wait that ends without an answer. A request is told apart by its error text, which
/// names its capability and path ([`Vfs::authorize`]). `abort`: the host call's `abortId`; an
/// abort ends the wait, cancels the card ([`Broker::wait_or_abort`]) and runs nothing more.
pub(crate) async fn run_asking<S, T>(
    broker: &Arc<Broker>,
    abort: Option<&str>,
    state: S,
    attempt: impl Fn(&mut S) -> Result<T, FsError> + Clone + Send + 'static,
) -> Result<T, FsError>
where
    S: Send + 'static,
    T: Send + 'static,
{
    let mut state = state;
    let mut asked: Vec<String> = Vec::new();
    let mut aborted = broker.watch_abort(abort);
    loop {
        if aborted.is_aborted() {
            return Err(FsError::permission_denied(format!(
                "CapabilityRequired: {ABORTED_BEFORE_ANSWER}"
            )));
        }
        let f = attempt.clone();
        let before = asked.clone();
        let task = tokio::task::spawn_blocking(move || {
            let res = asking(before, || f(&mut state));
            (res, state)
        });
        let (res, back) = match task.await {
            Ok(done) => done,
            Err(e) => return Err(FsError::new("unknown", format!("vfs task failed: {e}"))),
        };
        state = back;
        let (id, request) = match res {
            Err(FsError {
                ask: Some(id),
                message,
                ..
            }) => (id, message),
            res => return res,
        };
        if asked.contains(&request) {
            return Err(FsError::permission_denied(request));
        }
        broker
            .wait_or_abort(&id, &mut aborted)
            .await
            .map_err(|e| FsError::permission_denied(e.to_string()))?;
        asked.push(request);
    }
}

/// Parses a host call's arguments into `T`; any mismatch is `invalid`.
pub(crate) fn parse_args<T: DeserializeOwned>(args: &Value) -> Result<T, FsError> {
    host_args::parse(args).map_err(|e| FsError::invalid(format!("bad arguments: {e}")))
}

/// `{path, call?}`, the arguments of most path operations.
#[derive(Deserialize)]
pub(crate) struct PathArgs {
    pub path: String,
    /// The lease token of the tool call this host call belongs to, whose leases cover it
    /// (ruling O9). `VfsExecutionEnv` sends it when its tool call's gate bound one; anything
    /// but a string names no call.
    #[serde(default, deserialize_with = "lenient")]
    pub call: Option<String>,
}

/// `{id}`: a reader or watch handle.
#[derive(Deserialize)]
pub(crate) struct IdArgs {
    #[serde(deserialize_with = "safe_uint")]
    pub id: u64,
}

/// `FileInfo` (`name, path, kind, size, mtimeMs`) of `vfs` from `meta` (not followed).
pub(crate) fn file_info(vfs: &str, meta: &std::fs::Metadata) -> Result<Value, FsError> {
    let ft = meta.file_type();
    let kind = if ft.is_file() {
        "file"
    } else if ft.is_dir() {
        "directory"
    } else if ft.is_symlink() {
        "symlink"
    } else {
        return Err(FsError::invalid(format!("{vfs}: unsupported file type")));
    };
    let mtime_ms = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0.0, |d| d.as_secs_f64() * 1000.0);
    Ok(json!({
        "name": vfs_name(vfs),
        "path": vfs,
        "kind": kind,
        "size": meta.len(),
        "mtimeMs": mtime_ms,
    }))
}

/// The last segment of a VFS path (`""` for the root).
pub(crate) fn vfs_name(vfs: &str) -> &str {
    vfs.rsplit('/').next().unwrap_or_default()
}

/// `true` if `p` is a path to a directory on disk (not followed).
pub(crate) fn is_dir(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok_and(|m| m.is_dir())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every way a conversation with an Always grant on `/workspace` has into the job root.
    #[test]
    fn a_grant_on_workspace_reaches_no_verb_under_the_job_root() {
        use crate::broker::capability::Defaults;
        use crate::broker::{path as grants, GrantScope, GrantSpec, SystemClock};
        use crate::policy::PolicyStore;

        let dir = tempfile::tempdir().unwrap();
        let policy = PolicyStore::open(&dir.path().join("policy.db")).unwrap();
        let broker = Broker::new(policy, Defaults::default(), Arc::new(SystemClock));
        let vfs = Vfs::new(
            dir.path().join("vfs"),
            broker.clone(),
            WatchBackend::Polling,
        );
        let secret = dir.path().join("vfs/workspace/.jobs/1/secret");
        std::fs::create_dir_all(secret.parent().unwrap()).unwrap();
        std::fs::write(&secret, "as shown").unwrap();
        std::fs::write(dir.path().join("vfs/workspace/a"), "a").unwrap();
        for op in [FsOp::Read, FsOp::Write] {
            let ws = Request::fs(op.verb(), "/workspace").unwrap();
            broker
                .admin()
                .set(GrantSpec {
                    verb: ws.verb(),
                    path: ws.path().clone(),
                    matching: grants::Match::Prefix,
                    mode: Mode::Allow,
                    scope: GrantScope::Always,
                    conversation: None,
                    label: None,
                })
                .unwrap();
        }
        let refused = |what: &str, res: Result<Value, FsError>| match res {
            Err(e) => assert_eq!(e.code, "permission_denied", "{what}: {}", e.message),
            Ok(v) => panic!("{what}: {v}"),
        };
        type Op = fn(&Vfs, &Value) -> Result<Value, FsError>;
        let on_path: [(&str, Op); 10] = [
            ("info", ops::info),
            ("list", ops::list),
            ("list_files", list::list_files),
            ("canonical", ops::canonical),
            ("exists", ops::exists),
            ("flush", ops::flush),
            ("flush_dir", ops::flush_dir),
            ("mkdir", ops::mkdir),
            ("remove", ops::remove),
            ("open_reader", readers::open),
        ];
        for path in [
            "/workspace/.jobs",
            "/workspace/.jobs/1",
            "/workspace/.jobs/1/secret",
            "/workspace/a/../.jobs/1/secret",
        ] {
            for (name, op) in on_path {
                let args = json!({"path": path, "recursive": true, "force": true});
                refused(&format!("{name} {path}"), op(&vfs, &args));
            }
            refused(
                "truncate",
                ops::truncate(&vfs, &json!({"path": path, "size": 0})),
            );
            refused(
                "grep",
                grep::grep_file(
                    &vfs,
                    &json!({"path": path, "pattern": "a", "maxMatches": 1}),
                ),
            );
            refused(
                "open_writer",
                writers::open(&vfs, &json!({"path": path, "flag": "w"})),
            );
            for (name, op) in [("rename", ops::rename as Op), ("move", ops::move_entry)] {
                refused(
                    &format!("{name} from {path}"),
                    op(&vfs, &json!({"from": path, "to": "/workspace/out"})),
                );
                refused(
                    &format!("{name} to {path}"),
                    op(&vfs, &json!({"from": "/workspace/a", "to": path})),
                );
            }
        }
        // The only folder above the root is a mount, which no grant takes away.
        refused(
            "remove /workspace",
            ops::remove(&vfs, &json!({"path": "/workspace", "recursive": true})),
        );
        let names: Vec<String> = ops::list(&vfs, &json!({"path": "/workspace"}))
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["name"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(names, ["a"]);
        assert_eq!(std::fs::read_to_string(&secret).unwrap(), "as shown");
    }

    #[test]
    fn a_full_disk_says_storage_is_full() {
        let e = FsError::io(
            "/files/a",
            &std::io::Error::from(std::io::ErrorKind::StorageFull),
        );
        assert_eq!(e.code, "unknown");
        assert_eq!(e.message, "/files/a: your phone's storage is full");
        let os = std::io::Error::from_raw_os_error(libc::ENOSPC);
        assert_eq!(FsError::io("/files/a", &os).message, e.message);
        // The text is public API: extensions match it.
        let docs = include_str!("../../../../runtime-js/agent-docs/docs/extensions.md");
        assert!(docs.contains(&format!("the message ends with `{STORAGE_FULL}`")));
    }

    #[test]
    fn a_full_shared_folder_says_so_too() {
        let said =
            |m: &str| shared::storage_full("/shared/t/a", FsError::new("unknown", m)).message;
        assert_eq!(
            said(
                "/shared/t/a: java.io.IOException: write failed: ENOSPC (No space left on device)"
            ),
            "/shared/t/a: your phone's storage is full"
        );
        assert_eq!(said("/shared/t/a: not deleted"), "/shared/t/a: not deleted");
    }
}
