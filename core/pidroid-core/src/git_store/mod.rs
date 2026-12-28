//! What git needs done on disk, for `pidroid:git` (`runtime-js/src/pidroid/git.ts`): packs received and indexed, objects
//! read, files hashed, commits checked out. The work is the `gitpack` crate's and [`checkout`]'s, in memory that does
//! not depend on the repository's size; the protocol, refs, commits and merges stay in JS
//! (docs/superpowers/plans/2026-12-28-large-git-clones.md).
//!
//! | Function | Arguments (all take `call?` and `abortId?`) | Value | Needs |
//! |---|---|---|---|
//! | `git_receive` | `{body, gitdir}` (a fetch body's id) | `{preamble: {$buf}, pack?}` | `write` in `gitdir` |
//! | `git_read` | `{gitdir, oid}` | `{type, object: {$buf}}` | `read` in `gitdir` |
//! | `git_has` | `{gitdir, oid}` | boolean | `read` in `gitdir` |
//! | `git_expand` | `{gitdir, prefix}` | object ids | `read` in `gitdir` |
//! | `git_sizes` | `{gitdir, oids}` | sizes | `read` in `gitdir` |
//! | `git_hash` | `{path, storeIn?}` | object id | `read` of `path`, `write` in `storeIn` |
//! | `git_checkout` | `{dir, gitdir, commit, force?, filepaths?, dryRun?}` | `{skipped}` | `write` in `dir` and `gitdir`, `read` in `gitdir`; to remove files, `write` on what `dir` holds |
//! | `git_progress` | `{id}` (a running call's `abortId`) | `{phase, unit, loaded, total?, message?}` or null | none |
//!
//! They answer `{ok: true, value}` or `{ok: false, error: {code, message, …}}`. Folders are on disk: `/shared` is
//! `not_supported`.
//!
//! **Permissions.** A call is authorized for the folder at once ([`Vfs::authorize_folder`]), as the `git` tool declares
//! it, and asks as every VFS call does.
//!
//! **Ending.** Work runs on blocking threads and looks once a chunk whether it should go on. It ends when the caller
//! aborts (`broker_abort`), and when its host call is dropped, which is what the end of the runtime does.

mod checkout;

use std::any::Any;
use std::collections::HashMap;
use std::future::Future;
use std::io;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use futures::FutureExt;
use gitpack::{Error, Limits, Oid, Phase, Store, Watch};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use tokio::sync::{watch, Semaphore};

use crate::broker::capability::{FsOp, Mode};
use crate::broker::{AbortWatch, Broker, Request};
use crate::egress::{Egress, EgressError, TakenBody};
use crate::host_args::{self, lenient, safe_uint};
use crate::runtime::{refuse_bufs, HostFn, HostTable, Message};
use crate::vfs::{is_dir, run_asking_watching, FsError, Resolved, Vfs};
use checkout::{Failure, Step};

/// The largest object JS gets the contents of.
const MAX_TO_JS: u64 = 16 << 20;
/// How long a server may stay silent in the middle of its answer.
const IDLE: Duration = Duration::from_secs(60);
/// Objects read at once. Each may hold 32 MiB while its deltas are applied.
const READS: usize = 4;
/// Packs received, files hashed and commits checked out at once.
const JOBS: usize = 2;
/// The most objects one `git_sizes` asks about.
const MAX_SIZES: usize = 10_000;

/// The `git_*` host functions.
pub fn host_fns(vfs: Arc<Vfs>, broker: Arc<Broker>, egress: Arc<Egress>) -> HostTable {
    let git = Arc::new(Git {
        vfs,
        broker,
        reads: Arc::new(Semaphore::new(READS)),
        jobs: Arc::new(Semaphore::new(JOBS)),
        progress: Mutex::default(),
    });
    let mut t = HostTable::new();
    let mut add = |name: &str, f: HostFn| t.insert(name.to_owned(), refuse_bufs(f));
    // Only this closure keeps the egress, never a running call: the egress closes with its runtime.
    let taken = move |args: &Value| -> Result<TakenBody, Problem> {
        #[derive(Deserialize)]
        struct Args {
            #[serde(deserialize_with = "safe_uint")]
            body: u64,
        }
        let id = parse::<Args>(args)?.body;
        egress.take_body(id).map_err(|e| network(&e))
    };
    add("git_receive", git.host_fn(taken, Git::receive));
    let nothing = |_: &Value| Ok(());
    add("git_read", git.host_fn(nothing, Git::read));
    add("git_has", git.host_fn(nothing, Git::has));
    add("git_expand", git.host_fn(nothing, Git::expand));
    add("git_sizes", git.host_fn(nothing, Git::sizes));
    add("git_hash", git.host_fn(nothing, Git::hash));
    add("git_checkout", git.host_fn(nothing, Git::checkout));
    add("git_progress", git.host_fn(nothing, Git::progress));
    t
}

struct Git {
    vfs: Arc<Vfs>,
    broker: Arc<Broker>,
    reads: Arc<Semaphore>,
    jobs: Arc<Semaphore>,
    /// What each running call is doing, by its abort id.
    progress: Mutex<HashMap<String, Arc<Mutex<Report>>>>,
}

/// A value, and the buffers it names.
type Answer = Result<(Value, Vec<Vec<u8>>), Problem>;

/// A failed call: a Durable `FileErrorCode`, or one of `aborted`, `bad_data`, `conflict`, `missing`, `network`, `remote`,
/// `storage_full` and `too_large`, with what a program needs to know in `data`.
#[derive(Debug)]
struct Problem {
    code: &'static str,
    message: String,
    data: Map<String, Value>,
}

impl Problem {
    fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            data: Map::new(),
        }
    }

    fn with(mut self, key: &str, value: impl Into<Value>) -> Self {
        self.data.insert(key.to_owned(), value.into());
        self
    }

    fn aborted() -> Self {
        Self::new("aborted", "aborted")
    }

    fn json(self) -> Value {
        let mut error = self.data;
        error.insert("code".into(), self.code.into());
        error.insert("message".into(), self.message.into());
        json!({ "ok": false, "error": error })
    }
}

impl From<FsError> for Problem {
    fn from(e: FsError) -> Self {
        Self::new(e.code, e.message)
    }
}

impl From<Error> for Problem {
    fn from(e: Error) -> Self {
        match e {
            Error::Full { needed, free } => {
                let message = match needed {
                    Some(needed) => format!(
                        "Storage is full. This checkout needs {} and {} is free.",
                        size(needed),
                        size(free)
                    ),
                    None => format!(
                        "Storage is full. {} is free, and PiDroid keeps {} free to go on working.",
                        size(free),
                        size(Limits::default().reserve)
                    ),
                };
                let problem = Self::new("storage_full", message).with("free", free);
                match needed {
                    Some(needed) => problem.with("needed", needed),
                    None => problem,
                }
            }
            Error::Stopped => Self::aborted(),
            Error::TooLarge { size: n } => Self::new(
                "too_large",
                format!(
                    "This object is {}. Contents of more than {} cannot be read here; it can still be checked out.",
                    size(n),
                    size(MAX_TO_JS)
                ),
            )
            .with("size", n),
            Error::Missing(oid) => {
                Self::new("missing", e.to_string()).with("oid", oid.to_string())
            }
            Error::Bad(_) => Self::new("bad_data", e.to_string()),
            Error::Remote(message) => {
                Self::new("remote", format!("The server reported: {message}"))
            }
            Error::Io(e) => match e.get_ref().and_then(|e| e.downcast_ref()) {
                Some(e) => network(e),
                None => FsError::io("the repository", &e).into(),
            },
        }
    }
}

impl From<Failure> for Problem {
    fn from(e: Failure) -> Self {
        match e {
            Failure::Conflicts(paths) => Self::new(
                "conflict",
                format!(
                    "Your local changes to the following files would be overwritten by checkout: {}",
                    paths.join(", ")
                ),
            )
            .with("paths", paths),
            Failure::Removes => Self::new("permission_denied", e.to_string()),
            Failure::Bad(message) => Self::new("bad_data", message),
            Failure::Git(e) => e.into(),
        }
    }
}

fn network(e: &EgressError) -> Problem {
    match e {
        EgressError::Network(message) => Problem::new("network", message),
        EgressError::BadHandle(message) => Problem::new("invalid", message),
        EgressError::Aborted(_) => Problem::aborted(),
        e => Problem::new("network", e.to_string()),
    }
}

/// `4.0 GB`, `31 MB`, `900 bytes`.
fn size(n: u64) -> String {
    let n = n as f64;
    match n {
        n if n >= 1e9 => format!("{:.1} GB", n / 1e9),
        n if n >= 1e6 => format!("{:.1} MB", n / 1e6),
        n if n >= 1e3 => format!("{:.0} KB", n / 1e3),
        n => format!("{n:.0} bytes"),
    }
}

/// The arguments every call has.
#[derive(Deserialize)]
struct CallerArgs {
    /// The tool call's lease token.
    #[serde(default, deserialize_with = "lenient")]
    call: Option<String>,
    /// Names the running call for `broker_abort` and `git_progress`. [`Git::host_fn`] gives a call without one its own,
    /// since the end of the runtime is told by it too.
    #[serde(default, rename = "abortId", deserialize_with = "lenient")]
    abort_id: Option<String>,
}

/// A call from its start to its end.
struct Caller {
    call: Option<String>,
    abort_id: String,
    /// The call's one switch, which every step looks at: a Stop between two of them counts.
    abort: AbortWatch,
}

fn parse<T: serde::de::DeserializeOwned>(args: &Value) -> Result<T, Problem> {
    host_args::parse(args)
        .map_err(|e| Problem::new("invalid", format!("bad host-call arguments: {e}")))
}

fn oid(hex: &str) -> Result<Oid, Problem> {
    Oid::from_str(hex)
        .map_err(|_| Problem::new("invalid", format!("{hex:?} is not a git object id")))
}

/// A folder to authorize for a whole call.
#[derive(Clone)]
struct Folder {
    path: String,
    op: FsOp,
    /// A repository's `.git`, or else a work folder.
    is_git: bool,
}

impl Git {
    /// `op` as a host function. `take` runs first, before the call waits for anything.
    fn host_fn<T, F>(
        self: &Arc<Self>,
        take: impl Fn(&Value) -> Result<T, Problem> + Send + Sync + 'static,
        op: fn(Arc<Self>, Value, Caller, T) -> F,
    ) -> HostFn
    where
        T: Send + 'static,
        F: Future<Output = Answer> + Send + 'static,
    {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let git = self.clone();
        Arc::new(move |msg: Message| {
            let started = serde_json::from_str::<Value>(&msg.json)
                .map_err(|e| Problem::new("invalid", format!("bad host-call arguments: {e}")))
                .and_then(|args| {
                    let taken = take(&args)?;
                    let CallerArgs { call, abort_id } = parse(&args)?;
                    let abort_id = abort_id
                        .filter(|id| !id.is_empty())
                        .unwrap_or_else(|| format!("git-{}", NEXT.fetch_add(1, Ordering::Relaxed)));
                    let caller = Caller {
                        call,
                        abort: git.broker.watch_abort(Some(&abort_id)),
                        abort_id,
                    };
                    Ok(op(git.clone(), args, caller, taken))
                });
            async move {
                let answer = match started {
                    Ok(running) => running.await,
                    Err(e) => Err(e),
                };
                Ok(match answer {
                    Ok((value, bufs)) => Message {
                        json: json!({ "ok": true, "value": value }).to_string(),
                        bufs,
                    },
                    Err(e) => Message::json(e.json().to_string()),
                })
            }
            .boxed()
        })
    }

    /// Authorizes `folders`, and with `removals` removing what the work folder holds, asking where the call may.
    /// Answers where each is on disk.
    async fn authorize(
        self: &Arc<Self>,
        caller: &Caller,
        folders: Vec<Folder>,
        removals: bool,
    ) -> Result<Vec<PathBuf>, Problem> {
        let (git, call) = (self.clone(), caller.call.clone());
        let attempt = move |folders: &mut Vec<Folder>| {
            let mut found = Vec::new();
            for folder in folders.iter() {
                let r = git.vfs.resolve_unchecked(&folder.path)?;
                let disk = r.disk()?;
                git.vfs.authorize_folder(&r, folder.op, call.as_deref())?;
                if folder.is_git {
                    // The crate looks only at a path's last name for a link.
                    let packs = format!("{}/objects/pack", r.vfs);
                    git.vfs.resolve_unchecked(&packs)?;
                } else if removals {
                    git.vfs.authorize_removals(&r, call.as_deref())?;
                }
                if !is_dir(disk) {
                    return Err(FsError::not_found(format!("{}: no such folder", r.vfs)));
                }
                found.push(disk.to_path_buf());
            }
            Ok(found)
        };
        self.ask(caller, folders, attempt).await
    }

    /// Runs `attempt`, asking where the call may ([`run_asking_watching`]).
    async fn ask<S: Send + 'static, T: Send + 'static>(
        &self,
        caller: &Caller,
        state: S,
        attempt: impl Fn(&mut S) -> Result<T, FsError> + Clone + Send + 'static,
    ) -> Result<T, Problem> {
        let abort = self.broker.abort_watch(caller.abort.signal());
        let done = run_asking_watching(&self.broker, abort, state, attempt).await;
        if caller.abort.is_aborted() {
            return Err(Problem::aborted());
        }
        Ok(done?)
    }

    async fn gitdir(
        self: &Arc<Self>,
        caller: &Caller,
        path: String,
        op: FsOp,
    ) -> Result<PathBuf, Problem> {
        let mut found = self
            .authorize(
                caller,
                vec![Folder {
                    path,
                    op,
                    is_git: true,
                }],
                false,
            )
            .await?;
        Ok(found.remove(0))
    }

    /// Runs `work` on a blocking thread when `slots` has a free one, until it ends or the call does.
    async fn run<T, E>(
        self: &Arc<Self>,
        caller: &Caller,
        slots: &Arc<Semaphore>,
        work: impl FnOnce(&Job) -> Result<T, E> + Send + 'static,
    ) -> Result<Result<T, E>, Problem>
    where
        T: Send + 'static,
        E: Send + 'static,
    {
        let mut abort = self.broker.abort_watch(caller.abort.signal());
        let slot = tokio::select! {
            biased;
            () = abort.aborted() => return Err(Problem::aborted()),
            slot = slots.clone().acquire_owned() => slot,
        };
        let slot = slot.map_err(|_| Problem::aborted())?;
        let report = Arc::new(Mutex::new(Report::default()));
        let _listed = Listed::add(self, &caller.abort_id, &report);
        let job = Job {
            stop: abort.signal(),
            report,
        };
        // The thread keeps the data folder's lock (the VFS has it) until it has ended.
        let vfs = self.vfs.clone();
        blocking(move || {
            let _held = (slot, vfs);
            work(&job)
        })
        .await
    }

    async fn receive(self: Arc<Self>, args: Value, caller: Caller, body: TakenBody) -> Answer {
        let gitdir = parse::<GitDir>(&args)?.gitdir;
        let gitdir = self.gitdir(&caller, gitdir, FsOp::Write).await?;
        let work = move |job: &Job| {
            let body = body.into_read(IDLE, || job.stopped());
            let received = gitpack::receive(body, &gitdir, &Limits::default(), job);
            received.map_err(|e| match Problem::from(e) {
                full if full.code == "storage_full" => {
                    let arrived = job.report().received;
                    let message = full.message.replacen(
                        '.',
                        &format!(" after {} had arrived.", size(arrived)),
                        1,
                    );
                    Problem { message, ..full }
                }
                // Reading ended first, with an error of its own.
                _ if job.stopped() => Problem::aborted(),
                e => e,
            })
        };
        let received = self.run(&caller, &self.jobs, work).await??;
        let mut value = json!({ "preamble": { "$buf": 0 } });
        if let Some(pack) = received.pack {
            value["pack"] = pack.to_string().into();
        }
        Ok((value, vec![received.preamble]))
    }

    /// Runs `work` on the repository's objects.
    async fn objects<T: Send + 'static>(
        self: &Arc<Self>,
        args: &Value,
        caller: &Caller,
        work: impl FnOnce(&Store, &Job) -> Result<T, Error> + Send + 'static,
    ) -> Result<T, Problem> {
        let gitdir = parse::<GitDir>(args)?.gitdir;
        let gitdir = self.gitdir(caller, gitdir, FsOp::Read).await?;
        let work = move |job: &Job| work(&Store::open(&gitdir)?, job);
        Ok(self.run(caller, &self.reads, work).await??)
    }

    async fn read(self: Arc<Self>, args: Value, caller: Caller, (): ()) -> Answer {
        let id = oid(&parse::<ObjectArgs>(&args)?.oid)?;
        let read = move |store: &Store, job: &Job| store.read(&id, MAX_TO_JS, job);
        let (kind, data) = self.objects(&args, &caller, read).await?;
        let value = json!({ "type": kind.name(), "object": { "$buf": 0 } });
        Ok((value, vec![data]))
    }

    async fn has(self: Arc<Self>, args: Value, caller: Caller, (): ()) -> Answer {
        let id = oid(&parse::<ObjectArgs>(&args)?.oid)?;
        let has = move |store: &Store, _: &Job| store.contains(&id);
        let has = self.objects(&args, &caller, has).await?;
        Ok((json!(has), Vec::new()))
    }

    async fn expand(self: Arc<Self>, args: Value, caller: Caller, (): ()) -> Answer {
        #[derive(Deserialize)]
        struct Args {
            prefix: String,
        }
        let prefix = parse::<Args>(&args)?.prefix;
        let expand = move |store: &Store, _: &Job| store.expand(&prefix);
        let found = self.objects(&args, &caller, expand).await?;
        let found: Vec<String> = found.iter().map(Oid::to_string).collect();
        Ok((json!(found), Vec::new()))
    }

    async fn sizes(self: Arc<Self>, args: Value, caller: Caller, (): ()) -> Answer {
        #[derive(Deserialize)]
        struct Args {
            oids: Vec<String>,
        }
        let oids = parse::<Args>(&args)?.oids;
        if oids.len() > MAX_SIZES {
            return Err(Problem::new(
                "invalid",
                format!("at most {MAX_SIZES} objects at once"),
            ));
        }
        let ids = oids.iter().map(|o| oid(o)).collect::<Result<Vec<_>, _>>()?;
        let sizes = move |store: &Store, job: &Job| {
            let size = |id| store.header(id, job).map(|(_, size)| size);
            ids.iter().map(size).collect::<Result<Vec<_>, _>>()
        };
        let sizes = self.objects(&args, &caller, sizes).await?;
        Ok((json!(sizes), Vec::new()))
    }

    async fn hash(self: Arc<Self>, args: Value, caller: Caller, (): ()) -> Answer {
        #[derive(Deserialize)]
        struct Args {
            path: String,
            #[serde(default, rename = "storeIn")]
            store_in: Option<String>,
        }
        let Args { path, store_in } = parse(&args)?;
        let (git, call) = (self.clone(), caller.call.clone());
        let attempt = move |path: &mut String| {
            let r: Resolved = git.vfs.resolve(path, FsOp::Read, call.as_deref())?;
            Ok((r.disk()?.to_path_buf(), r.vfs))
        };
        let (file, vfs) = self.ask(&caller, path, attempt).await?;
        let store_in = match store_in {
            Some(gitdir) => Some(self.gitdir(&caller, gitdir, FsOp::Write).await?),
            None => None,
        };
        let work = move |job: &Job| gitpack::hash_file(&file, store_in.as_deref(), job);
        let hashed = self.run(&caller, &self.jobs, work).await?;
        let (id, _) = hashed.map_err(|e| match e {
            Error::Io(e) => FsError::io(&vfs, &e).into(),
            e => Problem::from(e),
        })?;
        Ok((json!(id.to_string()), Vec::new()))
    }

    async fn checkout(self: Arc<Self>, args: Value, caller: Caller, (): ()) -> Answer {
        #[derive(Deserialize)]
        struct Args {
            dir: String,
            gitdir: String,
            commit: String,
            #[serde(default, deserialize_with = "lenient")]
            force: bool,
            #[serde(default)]
            filepaths: Option<Vec<String>>,
            #[serde(default, rename = "dryRun", deserialize_with = "lenient")]
            dry_run: bool,
        }
        let a: Args = parse(&args)?;
        let commit = oid(&a.commit)?;
        let folder = |path: &str, op, is_git| Folder {
            path: path.to_owned(),
            op,
            is_git,
        };
        let folders = vec![
            folder(&a.dir, FsOp::Write, false),
            folder(&a.gitdir, FsOp::Write, true),
            folder(&a.gitdir, FsOp::Read, true),
        ];
        // Whether files have to be removed is known once the work has begun. It asks for that only then.
        let mut may_remove = self.may_remove(&a.dir, caller.call.as_deref()).await;
        loop {
            let found = self.authorize(&caller, folders.clone(), may_remove).await?;
            let options = checkout::Options {
                force: a.force,
                filepaths: a.filepaths.clone(),
                dry_run: a.dry_run,
                may_remove,
            };
            let work = move |job: &Job| {
                let progress = |step, done, total| job.step(step, done, total);
                checkout::checkout(&found[1], &found[0], commit, &options, job, &progress)
            };
            match self.run(&caller, &self.jobs, work).await? {
                Err(Failure::Removes) if !may_remove => may_remove = true,
                done => return Ok((json!({ "skipped": done?.skipped }), Vec::new())),
            }
        }
    }

    /// Whether the call may remove files in `dir` without asking.
    async fn may_remove(self: &Arc<Self>, dir: &str, call: Option<&str>) -> bool {
        let (git, dir, call) = (self.clone(), dir.to_owned(), call.map(str::to_owned));
        let check = move || {
            let Ok(r) = git.vfs.resolve_unchecked(&dir) else {
                return false;
            };
            let removing = Request::fs_contents(FsOp::Write.verb(), &r.vfs)
                .or_else(|_| Request::fs(FsOp::Write.verb(), &r.vfs).map(Request::removing));
            removing.is_ok_and(|req| git.broker.check(&req, call.as_deref()) == Mode::Allow)
        };
        tokio::task::spawn_blocking(check).await.unwrap_or(false)
    }

    async fn progress(self: Arc<Self>, args: Value, _: Caller, (): ()) -> Answer {
        #[derive(Deserialize)]
        struct Args {
            id: String,
        }
        let id = parse::<Args>(&args)?.id;
        let report = lock(&self.progress).get(&id).cloned();
        let value = report.map_or(Value::Null, |r| lock(&r).json());
        Ok((value, Vec::new()))
    }
}

#[derive(Deserialize)]
struct GitDir {
    gitdir: String,
}

#[derive(Deserialize)]
struct ObjectArgs {
    oid: String,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `work` on a blocking thread. A panic in it is this call's error, and nothing else's.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, Problem> {
    tokio::task::spawn_blocking(work).await.map_err(|e| {
        log::error!(target: "pidroid::git", "git work failed: {}", panic_text(e));
        Problem::new(
            "unknown",
            "PiDroid could not work with this repository: something in it was not expected.",
        )
    })
}

fn panic_text(e: tokio::task::JoinError) -> String {
    let Ok(panic) = e.try_into_panic() else {
        return "it was cancelled".into();
    };
    let panic: &(dyn Any + Send) = &*panic;
    let text = panic.downcast_ref::<String>().map(String::as_str);
    text.or_else(|| panic.downcast_ref::<&str>().copied())
        .unwrap_or("a panic")
        .to_owned()
}

/// What a running call is doing.
#[derive(Default)]
struct Report {
    /// The phase as isomorphic-git or git names it.
    phase: &'static str,
    /// What `done` and `total` count: `bytes`, `objects` or `files`.
    unit: &'static str,
    done: u64,
    total: Option<u64>,
    /// The server's last line.
    message: Option<String>,
    /// Bytes of the pack that have come.
    received: u64,
}

impl Report {
    fn json(&self) -> Value {
        if self.phase.is_empty() && self.message.is_none() {
            return Value::Null;
        }
        let mut value = json!({ "phase": self.phase, "unit": self.unit, "loaded": self.done });
        if let Some(total) = self.total {
            value["total"] = total.into();
        }
        if let Some(message) = &self.message {
            value["message"] = message.as_str().into();
        }
        value
    }
}

/// A call in [`Git::progress`], until it is dropped.
struct Listed {
    git: Arc<Git>,
    id: String,
}

impl Listed {
    fn add(git: &Arc<Git>, id: &str, report: &Arc<Mutex<Report>>) -> Self {
        lock(&git.progress).insert(id.to_owned(), report.clone());
        Self {
            git: git.clone(),
            id: id.to_owned(),
        }
    }
}

impl Drop for Listed {
    fn drop(&mut self) {
        lock(&self.git.progress).remove(&self.id);
    }
}

/// A running call, as its blocking thread sees it.
struct Job {
    stop: Option<watch::Receiver<bool>>,
    report: Arc<Mutex<Report>>,
}

impl Job {
    fn report(&self) -> MutexGuard<'_, Report> {
        lock(&self.report)
    }

    fn set(&self, phase: &'static str, unit: &'static str, done: u64, total: Option<u64>) {
        let mut report = self.report();
        (report.phase, report.unit) = (phase, unit);
        (report.done, report.total) = (done, total);
    }

    fn step(&self, step: Step, done: u64, total: Option<u64>) {
        let phase = match step {
            Step::Comparing => "Analyzing workdir",
            Step::Writing => "Updating workdir",
        };
        self.set(phase, "files", done, total);
    }
}

impl Watch for Job {
    /// Also when the host call is gone: its end of the switch goes with it.
    fn stopped(&self) -> bool {
        self.stop
            .as_ref()
            .is_some_and(|s| *s.borrow() || s.has_changed().is_err())
    }

    fn progress(&self, phase: Phase, done: u64, total: Option<u64>) {
        let (name, unit) = match phase {
            Phase::Receiving => {
                self.report().received = done;
                ("Receiving objects", "bytes")
            }
            Phase::Resolving => ("Resolving deltas", "objects"),
            Phase::Indexing => ("Indexing objects", "objects"),
            Phase::Hashing => ("Hashing", "bytes"),
            Phase::Storing => ("Storing", "bytes"),
        };
        self.set(name, unit, done, total);
    }

    fn message(&self, line: &str) {
        self.report().message = Some(line.to_owned());
    }

    fn free_space(&self, path: &Path) -> io::Result<u64> {
        crate::disk_space::free_bytes(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::broker::capability::Defaults;
    use crate::broker::SystemClock;
    use crate::policy::PolicyStore;
    use crate::vfs::WatchBackend;

    #[tokio::test]
    async fn a_panic_is_the_calls_error() {
        let failed = blocking(|| -> u8 { panic!("index out of bounds") }).await;
        assert_eq!(failed.unwrap_err().code, "unknown");
        assert_eq!(blocking(|| 7).await.unwrap(), 7);
    }

    /// The end of the runtime drops the host call and with it the switch, never set.
    #[test]
    fn a_dropped_call_stops_its_job() {
        let (tx, rx) = watch::channel(false);
        let job = Job {
            stop: Some(rx),
            report: Arc::default(),
        };
        assert!(!job.stopped());
        drop(tx);
        assert!(job.stopped());
    }

    /// The call's switch is one from its start to its end, so a Stop between two steps is not lost.
    #[tokio::test]
    async fn a_stop_while_permission_is_checked_ends_the_call() {
        let dir = tempfile::tempdir().unwrap();
        let policy = PolicyStore::open(&dir.path().join("policy.db")).unwrap();
        let broker = Broker::new(policy, Defaults::default(), Arc::new(SystemClock));
        let vfs = Vfs::new(
            dir.path().join("vfs"),
            broker.clone(),
            WatchBackend::Polling,
        );
        let git = Arc::new(Git {
            vfs,
            broker: broker.clone(),
            reads: Arc::new(Semaphore::new(1)),
            jobs: Arc::new(Semaphore::new(1)),
            progress: Mutex::default(),
        });
        let caller = Caller {
            call: None,
            abort_id: "stop".into(),
            abort: broker.watch_abort(Some("stop")),
        };
        let checked = move |_: &mut ()| {
            broker.abort_host_call("stop");
            Ok(())
        };
        let asked = git.ask(&caller, (), checked).await;
        assert_eq!(asked.map_err(|e| e.code), Err("aborted"));
        let work = |_: &Job| Ok::<_, Problem>(());
        let ran = git.run(&caller, &git.jobs, work).await;
        assert_eq!(ran.map(|_| ()).map_err(|e| e.code), Err("aborted"));
    }

    #[test]
    fn errors_say_what_a_person_or_a_program_needs() {
        let full = Problem::from(Error::Full {
            needed: Some(4_000_000_000),
            free: 1_200_000_000,
        });
        assert_eq!(
            full.message,
            "Storage is full. This checkout needs 4.0 GB and 1.2 GB is free."
        );
        let large = Problem::from(Error::TooLarge { size: 50_000_000 }).json();
        assert_eq!(large["error"]["code"], "too_large");
        assert_eq!(large["error"]["size"], 50_000_000);
        let lost = io::Error::other(EgressError::Network("the connection was lost".into()));
        let lost = Problem::from(Error::Io(lost));
        assert_eq!(
            (lost.code, &*lost.message),
            ("network", "the connection was lost")
        );
    }
}
