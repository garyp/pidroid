//! `pidroid:device` (spec §7.2, §7.3; plan 1d Tasks 9, 15; Phase 6 design "Host functions",
//! "The result contract", "Android runtime permissions (shared)"; Phase 6a Task 4): device
//! sources, declared in [`decl`] (`core/schema/device-sources.json`), run by one generic flow.
//!
//! The host functions `device_call` and `device_read` `{ext, call?, abortId?, path, args}` name
//! a source by its root `path` and an op by `args.op` (B18). [`DeviceHost`] runs every op the
//! same way:
//!
//! 1. **Prepare.** Check `ext`, look up the source and its op, refuse an op whose verb is not the
//!    host function's (P8: `device_call` runs `call` ops, `device_read` `read` ops), validate
//!    the arguments
//!    ([`decl::validate_args`], before the resource template is filled) and build the
//!    [`Request`].
//! 2. **Authorize** with [`Broker::ask_until`] (the call's card if needed). A request on a source
//!    with choices is authorized by [`Broker::authorize_items`]: covered, it runs on the covered
//!    items; otherwise Rust lists the choices ([`choices::DeviceChoices`]) and asks on a picker
//!    card, then runs on the items covered after the answer (none: `none_allowed`).
//! 3. A `vfsFile` argument runs `read /fs/<path>` through the VFS and resolves the real file.
//! 4. **Rate**: the source's hour window ([`RateWindows`], P26).
//! 5. **Platform arguments**: only the validated ones, a file as `{realPath, mime, name}`, and an
//!    items argument holding Rust's item ids, never the request's; never the choices' `askArg`.
//! 6. **Kotlin**: [`Device::call`] with the source, the op and those arguments; its raw reply.
//! 7. **Check** the reply ([`result::check_reply`]): a list entry by entry against the items
//!    covered and the limit, a single result's item against its call's; Android's permission
//!    off files the source's `DevicePermissionOff` notice once a local day (P24).
//! 8. **Audit** `DeviceRead` for a read op.
//!
//! Every refusal and failure on the way is a typed [`DeviceError`] (B46), which crosses the host
//! boundary as `DeviceError ` and its JSON (P29); neither host function writes other text.

pub mod choices;
pub mod decl;
pub mod kinds;
pub mod result;

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex};

use serde::Deserialize;
use serde_json::{json, Map, Value};

use crate::broker::capability::FsOp;
use crate::broker::path::{self, Verb};
use crate::broker::{Broker, CapabilityError, Clock, ItemsAuth, Request};
use crate::host_args;
use crate::policy::{AuditEvent, AuditKind};
use crate::runtime::{json_host_fn, HostFn};
use crate::vfs::{FsError, Vfs};

pub use result::DeviceError;

const HOUR_MS: u64 = 3_600_000;

/// The platform's device sources. Every call reaching it was validated and authorized.
pub trait Device: Send + Sync {
    /// Runs op `op` of source `source` (its root, `/device/<name>`) with `args`, the op's
    /// validated arguments without `op` (a shared file as `{realPath, mime, name}`). Returns the
    /// raw reply, which [`result::check_reply`] reads: the op's result, or `{"error": …}`.
    /// Blocks; called on a blocking thread.
    fn call(&self, source: &str, op: &str, args: &Value) -> String;

    /// Whether the device has a network. `true` where nothing can tell.
    fn online(&self) -> bool {
        true
    }
}

/// Host function `device_online` `{}` -> `{online}`: whether a run could reach a model off the
/// device. The schedule task asks before it delivers a prompt. `true` without a device. Any argument
/// is refused as `BadHandle`.
pub(crate) fn online_host_fn(device: Option<Arc<dyn Device>>) -> HostFn {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct NoArgs {}

    json_host_fn(move |json: String| {
        let device = device.clone();
        async move {
            serde_json::from_str(&json)
                .and_then(|v: Value| host_args::parse::<NoArgs>(&v))
                .map_err(|e| format!("BadHandle: bad device_online arguments: {e}"))?;
            let online = tokio::task::spawn_blocking(move || device.is_none_or(|d| d.online()))
                .await
                .unwrap_or(true);
            Ok(json!({ "online": online }).to_string())
        }
    })
}

/// A fixture's answer to one call: `(op, args)` → the raw reply.
#[cfg(feature = "test-hooks")]
type Fixture = Box<dyn Fn(&str, &Value) -> String + Send + Sync>;

/// Test-only: a [`Device`] that records each call and answers from the fixture of its source
/// ([`RecordingDevice::with_source`]); a source without one answers `{"shown": "activity"}`.
/// Every call is recorded (G15).
#[cfg(feature = "test-hooks")]
#[derive(Default)]
pub struct RecordingDevice {
    /// `(source, op, args)` of each call, oldest first.
    pub calls: Mutex<Vec<(String, String, Value)>>,
    /// What [`Device::online`] answers is the opposite of this.
    pub offline: std::sync::atomic::AtomicBool,
    fixtures: BTreeMap<String, Fixture>,
}

#[cfg(feature = "test-hooks")]
impl RecordingDevice {
    /// This device, answering source `path`'s calls with `f(op, args)` (one per source; a later
    /// one for the same source replaces it).
    pub fn with_source(
        mut self,
        path: &str,
        f: impl Fn(&str, &Value) -> String + Send + Sync + 'static,
    ) -> Self {
        self.fixtures.insert(path.to_owned(), Box::new(f));
        self
    }
}

#[cfg(feature = "test-hooks")]
impl Device for RecordingDevice {
    fn online(&self) -> bool {
        !self.offline.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn call(&self, source: &str, op: &str, args: &Value) -> String {
        self.calls.lock().unwrap_or_else(|e| e.into_inner()).push((
            source.to_owned(),
            op.to_owned(),
            args.clone(),
        ));
        match self.fixtures.get(source) {
            Some(f) => f(op, args),
            None => json!({ "shown": "activity" }).to_string(),
        }
    }
}

/// The times of one source's calls in the last hour.
struct HourWindow {
    cap: usize,
    times: VecDeque<u64>,
}

impl HourWindow {
    /// Counts a call at `now_ms`, or refuses it when `cap` were counted in the hour before:
    /// `Err` holds how long until the oldest leaves the window.
    fn admit(&mut self, now_ms: u64) -> Result<(), u64> {
        while self
            .times
            .front()
            .is_some_and(|t| now_ms.saturating_sub(*t) >= HOUR_MS)
        {
            self.times.pop_front();
        }
        if self.times.len() >= self.cap {
            let oldest = self.times.front().copied().unwrap_or(now_ms);
            return Err((oldest + HOUR_MS).saturating_sub(now_ms).max(1));
        }
        self.times.push_back(now_ms);
        Ok(())
    }
}

/// The rolling hour windows of the sources with a `ratePerHour` (P26), by source root. One is
/// shared by every agent an [`crate::app::App`] starts ([`crate::agent::AgentConfig`]'s
/// `rate_windows`), so stopping and starting the agent resets no window.
#[derive(Default)]
pub struct RateWindows {
    windows: Mutex<BTreeMap<String, HourWindow>>,
}

impl RateWindows {
    /// Counts a call on `src` at `now_ms`, or refuses it `rate_limited` with `retryAfterMs`
    /// until the oldest call leaves the window. A source without a rate is never refused.
    pub(crate) fn admit(&self, src: &decl::Source, now_ms: u64) -> Result<(), DeviceError> {
        let Some(cap) = src.rate_per_hour else {
            return Ok(());
        };
        let mut windows = self.windows.lock().unwrap_or_else(|e| e.into_inner());
        let window = windows
            .entry(src.path.clone())
            .or_insert_with(|| HourWindow {
                cap: cap as usize,
                times: VecDeque::new(),
            });
        window
            .admit(now_ms)
            .map_err(|retry_after_ms| DeviceError::RateLimited {
                source: src.path.clone(),
                retry_after_ms,
            })
    }
}

/// What `device_call` works with.
#[derive(Clone)]
pub struct DeviceHost {
    pub(crate) device: Option<Arc<dyn Device>>,
    pub(crate) broker: Arc<Broker>,
    pub(crate) vfs: Arc<Vfs>,
    pub(crate) clock: Arc<dyn Clock>,
    pub(crate) rates: Arc<RateWindows>,
    /// The extension names `ext` may be (plan 2a Task 7).
    pub(crate) known: crate::ext::KnownExtensions,
}

/// Host function `device_call` `{ext, call?, abortId?, path, args}` -> the op's checked result,
/// or the [`DeviceError`]'s host error text. The broker, the VFS and the platform call block, so
/// they run on a blocking thread; a check that needs the user for a live call asks on its card
/// and waits ([`Broker::ask_until`], [`crate::vfs::run_asking`]).
pub(crate) fn host_fn(host: DeviceHost) -> HostFn {
    verb_host_fn(host, Verb::Call)
}

/// Host function `device_read`: [`host_fn`]'s twin for `read` ops (design "Host functions").
pub(crate) fn read_host_fn(host: DeviceHost) -> HostFn {
    verb_host_fn(host, Verb::Read)
}

/// The host function that runs the ops of verb `verb`.
fn verb_host_fn(host: DeviceHost, verb: Verb) -> HostFn {
    json_host_fn(move |json: String| {
        let host = host.clone();
        async move {
            host.host_call(verb, &json)
                .await
                .map(|v| v.to_string())
                .map_err(|e| e.to_host_error())
        }
    })
}

/// A device call whose arguments are checked, before any grant is.
#[derive(Clone)]
struct Prepared {
    src: &'static decl::Source,
    /// The op's name and declaration.
    name: &'static str,
    op: &'static decl::Op,
    req: Request,
    ext: Option<String>,
    call: Option<String>,
    /// The host call's `abortId` ([`Broker::abort_host_call`]).
    abort: Option<String>,
    device: Arc<dyn Device>,
    /// The items Kotlin is given, Rust's ids ([`Broker::authorize_items`]), for an op of a
    /// source with choices that takes its `itemsArg`; `None` for every other request.
    items: Option<Vec<String>>,
    /// The items the call covers ([`Broker::authorize_items`]), for every op of a source with
    /// choices (a templated op's: its filled path's item); `None` on a source without choices.
    /// The reply is checked against them ([`result::ListCheck`]).
    covered: Option<Vec<String>>,
}

/// `invalid_args {arg, rule}`.
fn invalid(arg: &str, rule: &str) -> DeviceError {
    DeviceError::InvalidArgs {
        arg: arg.to_owned(),
        rule: rule.to_owned(),
    }
}

impl DeviceHost {
    /// `device_call` (`verb` `call`) or `device_read` (`read`): the host function's verb.
    async fn host_call(&self, verb: Verb, json: &str) -> Result<Value, DeviceError> {
        let v: Value = serde_json::from_str(json).map_err(|_| invalid("args", "object"))?;
        let Value::Object(top) = v else {
            return Err(invalid("args", "object"));
        };
        // B18: the op is `args.op`; the old shape's top-level `op` is refused.
        if top.contains_key("op") {
            return Err(invalid("op", "unknown"));
        }
        let text = |k: &str| top.get(k).and_then(Value::as_str).map(str::to_owned);
        // A built-in or a loaded extension: Rust wrote the name into its `pidroid:device`.
        let ext = self
            .known
            .check(top.get("ext").and_then(Value::as_str))
            .map_err(|_| invalid("ext", "unknown"))?
            .to_owned();
        let path = text("path").ok_or_else(|| invalid("path", "required"))?;
        let args = top.get("args").cloned().unwrap_or_else(|| json!({}));
        let p = self.prepare(verb, Some(ext), text("call"), text("abortId"), &path, args)?;
        self.run(p).await
    }

    /// Test-only: host function `function` (`device_call` or `device_read`) called with `json`,
    /// returning the typed result.
    #[cfg(feature = "test-hooks")]
    pub async fn host_call_for_test(
        &self,
        function: &str,
        json: &str,
    ) -> Result<Value, DeviceError> {
        let verb = match function {
            "device_call" => Verb::Call,
            "device_read" => Verb::Read,
            other => panic!("no device host function {other}"),
        };
        self.host_call(verb, json).await
    }

    /// Test-only: the same flow as `device_call` for a host function of verb `verb` (Task 7's
    /// reads and the picker's tests), with no extension, for tool call lease token `call`.
    #[cfg(feature = "test-hooks")]
    pub async fn run_for_test(
        &self,
        verb: Verb,
        call: Option<&str>,
        path: &str,
        args: Value,
    ) -> Result<Value, DeviceError> {
        let p = self.prepare(verb, None, call.map(str::to_owned), None, path, args)?;
        self.run(p).await
    }

    /// Step 1: the source of `path`, its op named by `args.op` (of verb `verb`), the arguments
    /// validated and the request built.
    fn prepare(
        &self,
        verb: Verb,
        ext: Option<String>,
        call: Option<String>,
        abort: Option<String>,
        path: &str,
        args: Value,
    ) -> Result<Prepared, DeviceError> {
        let src = decl::sources()
            .get(path)
            .ok_or_else(|| invalid("path", "source"))?;
        if !args.is_object() {
            return Err(invalid("args", "object"));
        }
        let (name, op) = decl::validate_args(src, &args)?;
        if op.verb != verb {
            return Err(invalid("op", "verb"));
        }
        // The arguments passed: what is left is the resource template (a link's path).
        let req = Request::device(&src.path, args).map_err(|_| template_error(op))?;
        let device = self
            .device
            .clone()
            .ok_or_else(|| DeviceError::Unsupported {
                source: src.path.clone(),
            })?;
        Ok(Prepared {
            src,
            name,
            op,
            req,
            ext,
            call,
            abort,
            device,
            items: None,
            covered: None,
        })
    }

    /// Steps 2–8 of a prepared call.
    async fn run(&self, mut p: Prepared) -> Result<Value, DeviceError> {
        if let Some(covered) = self.authorize(&p).await? {
            let takes_items = matches!(p.op.resource, decl::Resource::Items)
                && p.src
                    .choices
                    .as_ref()
                    .is_some_and(|c| p.op.args.contains_key(&c.items_arg));
            p.items = takes_items.then(|| covered.clone());
            p.covered = Some(covered);
        }
        let host = self.clone();
        // A shared file's `read /fs/<path>` may ask too: the step runs again once answered.
        let finish = move |p: &mut Prepared| host.finish(p);
        let abort = p.abort.clone();
        let ended = DeviceError::CapabilityRequired {
            verb: p.req.verb().as_str().to_owned(),
            path: p.req.target().to_string(),
        };
        match crate::vfs::run_asking(&self.broker, abort.as_deref(), p, finish).await {
            Ok(done) => done,
            // Only a wait that ended (an abort) or a second ask of the same file ends here.
            Err(e) => Err(fs_error(&e, ended)),
        }
    }

    /// Step 2: the request authorized, asking on the call's card if needed. On a source with
    /// choices, the picker's flow ([`Broker::authorize_items`]): the items it runs on (`Some`),
    /// which step 5 gives Kotlin when the op takes them and step 7 checks the reply against.
    async fn authorize(&self, p: &Prepared) -> Result<Option<Vec<String>>, DeviceError> {
        let refused = |e: CapabilityError| capability_error(&p.req, &e);
        if p.src.choices.is_none() {
            return self
                .broker
                .ask_until(
                    &p.req,
                    p.ext.as_deref(),
                    p.call.as_deref(),
                    None,
                    p.abort.as_deref(),
                )
                .await
                .map(|_| None)
                .map_err(refused);
        }
        let auth = self
            .broker
            .authorize_items(
                &p.req,
                p.ext.as_deref(),
                p.call.as_deref(),
                p.abort.as_deref(),
            )
            .await;
        match auth {
            ItemsAuth::Runs(ids) => Ok(Some(ids)),
            ItemsAuth::Refused(e) => Err(refused(e)),
            ItemsAuth::Failed(e) => Err(e),
        }
    }

    /// Steps 3–8, after the request is authorized: a shared file's checks, the rate, the
    /// platform call and its checks. An `Err` is only a VFS check that asks
    /// ([`FsError`] with its approval); every other failure is the inner `Err`.
    fn finish(&self, p: &mut Prepared) -> Result<Result<Value, DeviceError>, FsError> {
        let mut platform: Map<String, Value> = p.req.args().clone();
        platform.remove("op");
        // P8: the picker on demand is Rust's; Kotlin refuses unknown keys.
        if let Some(ask) = p.src.choices.as_ref().and_then(|c| c.ask_arg.as_ref()) {
            platform.remove(ask);
        }
        if let (Some(ids), Some(choices)) = (&p.items, &p.src.choices) {
            platform.insert(choices.items_arg.clone(), json!(ids));
        }
        for (arg, kind) in &p.op.args {
            let decl::ArgKind::VfsFile {
                mounts, max_bytes, ..
            } = kind
            else {
                continue;
            };
            let Some(vfs) = platform.remove(arg) else {
                continue;
            };
            let vfs = vfs.as_str().unwrap_or_default().to_owned();
            match self.shared_file(&vfs, p.call.as_deref(), mounts, *max_bytes) {
                Ok(file) => platform.extend(file),
                Err(e) if e.ask.is_some() => return Err(e),
                Err(e) => return Ok(Err(fs_error(&e, invalid(arg, "vfsFile")))),
            }
        }
        if let Err(e) = self.rates.admit(p.src, self.clock.now_ms()) {
            return Ok(Err(e));
        }
        // A wall-clock time with no offset is the phone's, resolved here in the zone the clock reports
        // (the one the model is told), so Kotlin reads instants.
        let zone = self.clock.zone();
        for (arg, kind) in &p.op.args {
            if !matches!(kind, decl::ArgKind::When { .. }) {
                continue;
            }
            let at = platform
                .get(arg)
                .and_then(Value::as_str)
                .and_then(|text| kinds::local_in_zone(text, &zone));
            if let Some(at) = at {
                platform.insert(arg.clone(), Value::String(at));
            }
        }
        // The range rule measured wall times as written; across a DST change the instants can differ
        // (a `to` in the skipped hour resolves before its `from`), so measure the resolved values too.
        for rule in &p.op.rules {
            let decl::Rule::Range { from, to, max_days } = rule else {
                continue;
            };
            let text = |k: &String| platform.get(k).and_then(Value::as_str);
            if let (Some(f), Some(t)) = (text(from), text(to)) {
                if kinds::check_range(f, t, *max_days).is_err() {
                    return Ok(Err(invalid(from, rule.name())));
                }
            }
        }
        let platform = Value::Object(platform);
        let covered = |id: &str| {
            p.covered
                .as_ref()
                .is_some_and(|c| c.iter().any(|x| x == id))
        };
        let check = result::ListCheck {
            covered: &covered,
            limit: limit_of(p.op, p.req.args()),
        };
        let checked = call_checked(
            p.device.as_ref(),
            p.src,
            p.name,
            p.op,
            &platform,
            Some(&check),
        );
        if let Err(DeviceError::PermissionOff { .. }) = &checked {
            self.broker.notice_permission_off(p.src);
        }
        if p.op.verb == Verb::Read {
            self.audit_read(p, checked.as_ref().ok());
        }
        Ok(checked)
    }

    /// `{realPath, mime, name}` of the file at VFS `path`, after `read /fs/<path>` on it for
    /// tool call `call`: a regular file (no symlink on the way) in one of `mounts`, of at most
    /// `max_bytes`.
    fn shared_file(
        &self,
        path: &str,
        call: Option<&str>,
        mounts: &[crate::broker::capability::Mount],
        max_bytes: u64,
    ) -> Result<Map<String, Value>, FsError> {
        let r = self.vfs.resolve(path, FsOp::Read, call)?;
        if !mounts.contains(&r.mount) {
            return Err(FsError::invalid(format!(
                "{path} is not in an allowed mount"
            )));
        }
        let disk = r.disk()?;
        let meta = std::fs::symlink_metadata(disk)
            .map_err(|e| FsError::invalid(format!("{path}: {e}")))?;
        if !meta.file_type().is_file() {
            return Err(FsError::invalid(format!("{path} is not a file")));
        }
        if meta.len() > max_bytes {
            return Err(FsError::invalid(format!(
                "{path} is {} bytes; at most {max_bytes} can be shared",
                meta.len()
            )));
        }
        let real = disk.to_str().ok_or_else(|| {
            FsError::invalid(format!("{path}: the data directory's path is not UTF-8"))
        })?;
        let name = crate::vfs::vfs_name(&r.vfs);
        let mime = mime_guess::from_path(name)
            .first_raw()
            .unwrap_or("application/octet-stream");
        let Value::Object(file) = json!({ "realPath": real, "mime": mime, "name": name }) else {
            unreachable!("an object literal")
        };
        Ok(file)
    }

    /// Step 8: one `DeviceRead` row per Kotlin call of a read op, counts only (design "Audit").
    fn audit_read(&self, p: &Prepared, value: Option<&Value>) {
        let items = decl::named_items(p.src, p.op, &Value::Object(p.req.args().clone()))
            .map_or(0, |ids| ids.len());
        let (rows, truncated) = match (&p.op.result, value) {
            (
                decl::ResultDecl::Json {
                    list: Some(list), ..
                },
                Some(v),
            ) => (
                v.pointer(&list.pointer)
                    .and_then(Value::as_array)
                    .map_or(0, Vec::len),
                v.get("truncated").and_then(Value::as_bool).unwrap_or(false),
            ),
            _ => (0, false),
        };
        let crate::broker::Attribution {
            conversation,
            thread,
        } = self.broker.call_attribution(p.call.as_deref());
        self.broker.audit(AuditEvent {
            ext: p.ext.clone(),
            kind: AuditKind::DeviceRead {
                source: p.src.path.clone(),
                op: p.name.to_owned(),
                items,
                rows,
                truncated,
                conversation,
                thread,
            },
        });
    }
}

/// Steps 6–7: op `name` of `src` run on `device` with `platform` arguments, its raw reply
/// checked against the op's result contract (with `list`, entry by entry: a call's). Blocks.
pub(crate) fn call_checked(
    device: &dyn Device,
    src: &decl::Source,
    name: &str,
    op: &decl::Op,
    platform: &Value,
    list: Option<&result::ListCheck>,
) -> Result<Value, DeviceError> {
    let raw = device.call(&src.path, name, platform);
    result::check_reply(op, src, &raw, list)
}

/// The most entries a call of `op` with `args` asked for (preflight H9): its list's `limitArg`,
/// or that `int` argument's declared default; `None` without one.
fn limit_of(op: &decl::Op, args: &Map<String, Value>) -> Option<usize> {
    let decl::ResultDecl::Json {
        list: Some(list), ..
    } = &op.result
    else {
        return None;
    };
    let arg = list.limit_arg.as_ref()?;
    let n = match (args.get(arg).and_then(Value::as_i64), op.args.get(arg)) {
        (Some(n), _) => n,
        (None, Some(decl::ArgKind::Int { default, .. })) => (*default)?,
        (None, _) => return None,
    };
    usize::try_from(n).ok()
}

/// A refusal of `req` by the broker as its typed error: the verb and the path a grant would
/// cover (a templated op's filled path, P13).
fn capability_error(req: &Request, e: &CapabilityError) -> DeviceError {
    let (verb, path) = (req.verb().as_str().to_owned(), req.target().to_string());
    match e {
        CapabilityError::Required(_) => DeviceError::CapabilityRequired { verb, path },
        CapabilityError::Denied(_) => DeviceError::CapabilityDenied { verb, path },
    }
}

/// The resource template of `op` could not be filled from arguments that passed their kinds:
/// `invalid_args` on its first `{name}`.
fn template_error(op: &decl::Op) -> DeviceError {
    let arg = match &op.resource {
        decl::Resource::Path(t) => t
            .split('/')
            .find_map(|seg| seg.strip_prefix('{')?.strip_suffix('}'))
            .unwrap_or("args"),
        _ => "args",
    };
    invalid(arg, "path")
}

/// A VFS refusal of a shared file as its typed error: a grant refusal of `read /fs/<path>` as
/// `capability_required`/`capability_denied` (its text names the request,
/// [`crate::vfs::Vfs::authorize`]), anything else `otherwise`.
fn fs_error(e: &FsError, otherwise: DeviceError) -> DeviceError {
    let request = |prefix: &str| {
        e.message
            .strip_prefix(prefix)
            .map(crate::broker::DenyReason::refused_capability)
            .and_then(|what| what.split_once(' '))
            .map(|(verb, path)| (verb.to_owned(), path.to_owned()))
    };
    if e.code == "permission_denied" {
        if let Some((verb, path)) = request("CapabilityDenied: ") {
            if path::parse(&path).is_ok() {
                return DeviceError::CapabilityDenied { verb, path };
            }
        }
        if let Some((verb, path)) = request("CapabilityRequired: ") {
            if path::parse(&path).is_ok() {
                return DeviceError::CapabilityRequired { verb, path };
            }
        }
    }
    otherwise
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hour_window_rolls() {
        let mut w = HourWindow {
            cap: 20,
            times: VecDeque::new(),
        };
        for i in 0..20 {
            w.admit(i).unwrap();
        }
        // The oldest (at 0) leaves the window at HOUR_MS.
        assert_eq!(w.admit(HOUR_MS - 1).unwrap_err(), 1);
        assert_eq!(w.admit(HOUR_MS - 1_000).unwrap_err(), 1_000);
        w.admit(HOUR_MS).unwrap();
        assert_eq!(w.admit(HOUR_MS).unwrap_err(), 1);
    }

    #[tokio::test]
    async fn device_online_takes_no_arguments() {
        let online = online_host_fn(None);
        assert_eq!(
            online("{}".into()).await.unwrap().json,
            r#"{"online":true}"#
        );
        for args in [r#"{"a":1}"#, "[]", "\"x\"", ""] {
            let e = online(args.into()).await.unwrap_err();
            assert!(e.starts_with("BadHandle:"), "{args}: {e}");
        }
    }

    #[test]
    fn vfs_refusals_typed() {
        let denied = FsError::permission_denied(
            "CapabilityDenied: Blocked by a permission setting: read /fs/files/a b.txt",
        );
        assert_eq!(
            fs_error(&denied, invalid("path", "vfsFile")),
            DeviceError::CapabilityDenied {
                verb: "read".into(),
                path: "/fs/files/a b.txt".into()
            }
        );
        let required = FsError::permission_denied("CapabilityRequired: read /fs/files/a");
        assert_eq!(
            fs_error(&required, invalid("path", "vfsFile")),
            DeviceError::CapabilityRequired {
                verb: "read".into(),
                path: "/fs/files/a".into()
            }
        );
        let symlink = FsError::permission_denied("/files/a: symbolic links are refused");
        assert_eq!(
            fs_error(&symlink, invalid("path", "vfsFile")),
            invalid("path", "vfsFile")
        );
        assert_eq!(
            fs_error(
                &FsError::invalid("/files/a is not a file"),
                invalid("path", "vfsFile")
            ),
            invalid("path", "vfsFile")
        );
    }
}
