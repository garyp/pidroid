//! `pidroid:device` (spec §7.2, §7.3; plan 1d Tasks 9, 15): the device actions an extension may
//! ask for, `share` (a VFS file or text, through Android's share sheet), `notify.post` (an agent
//! notification; tapping it opens its conversation) and `intents.open` (a link of any scheme,
//! opened with Android's `ACTION_VIEW`; G2: every scheme asks, and the card shows the exact URI).
//!
//! The host function `device_call` `{ext, call?, op, args}` builds the source's request
//! ([`Request::device`]: `share` is `call /device/share`, `notify.post` `call /device/notify` op
//! `post`, `intents.open` `call /device/open` op `open`; its arguments checked by the
//! declaration), authorizes it with exactly those `args` through the broker (so an `Allow once`
//! answer to the call's card covers it, ruling O9), and for a shared file also `read` on its
//! `/fs` path, which the VFS resolves to the real file (symlinks refused). Only then does it
//! reach the platform's [`Device`] (Android: `HostBridge.deviceCall`, `DeviceProvider.kt`).
//! `notify.post` is capped at [`NOTIFY_PER_HOUR`] per rolling hour.
//!
//! Phase 6a: device sources are declared ([`decl`], `core/schema/device-sources.json`), their
//! arguments are checked by [`kinds`], and a reply is checked by [`result`]'s contract.

pub mod decl;
pub mod kinds;
pub mod result;

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};

use crate::broker::capability::{FsOp, Mount};
use crate::broker::{Broker, Clock, Request};
use crate::runtime::{json_host_fn, HostFn};
use crate::vfs::Vfs;


/// The platform's device actions, as the host call and the Android bridge name them.
/// Transitional (Phase 6a Task 3, preflight H9): Task 4 replaces it with declared sources and
/// ops ([`decl`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceOp {
    Share,
    IntentsOpen,
    NotifyPost,
}

impl DeviceOp {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Share => "share",
            Self::IntentsOpen => "intents.open",
            Self::NotifyPost => "notify.post",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        [Self::Share, Self::IntentsOpen, Self::NotifyPost]
            .into_iter()
            .find(|o| o.as_str() == s)
    }

    /// The declared source and op ([`decl`]) of this action.
    pub(crate) fn source_op(self) -> (&'static str, &'static str) {
        match self {
            Self::Share => ("/device/share", "share"),
            Self::IntentsOpen => ("/device/open", "open"),
            Self::NotifyPost => ("/device/notify", "post"),
        }
    }
}

/// Longest `title` (a notification's, or a shared text's), in characters.
pub const MAX_TITLE_CHARS: usize = 100;
/// Longest notification text, in characters.
pub const MAX_NOTIFY_TEXT_CHARS: usize = 1_000;
/// Largest shared text, in UTF-8 bytes: nothing larger ever travels as an intent extra.
pub const MAX_SHARE_TEXT_BYTES: usize = 100 * 1024;
/// Largest shared file.
pub const MAX_SHARE_FILE_BYTES: u64 = 64 * 1024 * 1024;
pub use kinds::{CARD_TEXT_CHARS, MAX_URL_BYTES};
/// `notify.post` calls allowed per rolling hour.
pub const NOTIFY_PER_HOUR: usize = 20;
const HOUR_MS: u64 = 3_600_000;
/// A platform error is cut to this many characters.
const MAX_ERROR_CHARS: usize = 500;

/// The platform's device actions. Every call reaching it was validated and authorized.
pub trait Device: Send + Sync {
    /// `op` with `args`: `share` `{realPath, mime, name}` (a regular file at most 64 MiB inside
    /// `/files`, `/workspace` or `/inbox`) or `{text, title?}`; `notify.post`
    /// `{title, text, conversationId?}`; `intents.open` `{url}` (an absolute URI). `Ok({"shown": "activity" | "notification"})`; an error
    /// is a message for the agent. Blocks; called on a blocking thread.
    fn call(&self, op: DeviceOp, args: &Value) -> Result<Value, String>;
}

/// Test-only: a [`Device`] that records each call and answers `{"shown": "activity"}`. Every
/// call is recorded (G15).
#[cfg(feature = "test-hooks")]
#[derive(Default)]
pub struct RecordingDevice {
    /// `(op, args)` of each call, oldest first.
    pub calls: Mutex<Vec<(String, Value)>>,
}

#[cfg(feature = "test-hooks")]
impl Device for RecordingDevice {
    fn call(&self, op: DeviceOp, args: &Value) -> Result<Value, String> {
        self.calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push((op.as_str().to_string(), args.clone()));
        Ok(json!({ "shown": "activity" }))
    }
}

/// The platform's reply to `op` (`HostBridge.deviceCall`'s JSON), as [`Device::call`] returns
/// it. `share`, `notify.post` and `intents.open`: `{"shown": …}` (only that key is kept) or
/// `{"error": message}`.
// Called by the Android bridge only (and this module's tests).
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) fn parse_device_reply(_op: DeviceOp, reply: &str) -> Result<Value, String> {
    let v: Value = serde_json::from_str(reply).map_err(|e| format!("bad deviceCall reply: {e}"))?;
    if let Some(e) = v.get("error") {
        return Err(e.as_str().unwrap_or("device call failed").to_string());
    }
    match v.get("shown").and_then(Value::as_str) {
        Some(shown) => Ok(json!({ "shown": shown })),
        None => Err("bad deviceCall reply".to_string()),
    }
}

/// The times of one kind of device action in the last hour (P19), shared by every runtime of
/// an agent: notifications ([`HourWindow::notify`]).
pub(crate) struct HourWindow {
    cap: usize,
    /// What is counted, as the refusal names it.
    what: &'static str,
    times: Mutex<VecDeque<u64>>,
}

impl HourWindow {
    pub(crate) fn new(cap: usize, what: &'static str) -> Self {
        Self {
            cap,
            what,
            times: Mutex::default(),
        }
    }

    /// `notify.post`: [`NOTIFY_PER_HOUR`] an hour.
    pub(crate) fn notify() -> Self {
        Self::new(NOTIFY_PER_HOUR, "agent notifications")
    }

    /// Counts an action at `now_ms`, or refuses it (`LimitExceeded: at most <cap> <what> per
    /// hour`) when `cap` were counted in the hour before.
    pub(crate) fn admit(&self, now_ms: u64) -> Result<(), String> {
        let mut times = self.times.lock().unwrap_or_else(|e| e.into_inner());
        while times
            .front()
            .is_some_and(|t| now_ms.saturating_sub(*t) >= HOUR_MS)
        {
            times.pop_front();
        }
        if times.len() >= self.cap {
            return Err(format!(
                "LimitExceeded: at most {} {} per hour",
                self.cap, self.what
            ));
        }
        times.push_back(now_ms);
        Ok(())
    }
}

/// Arguments of `device_call`; a wrong-typed `ext` or `call` counts as absent.
#[derive(serde::Deserialize)]
struct CallArgs {
    op: String,
    #[serde(default)]
    args: Option<Value>,
    #[serde(default, deserialize_with = "crate::host_args::lenient")]
    ext: Option<String>,
    #[serde(default, deserialize_with = "crate::host_args::lenient")]
    call: Option<String>,
}

/// What `device_call` works with.
#[derive(Clone)]
pub(crate) struct DeviceHost {
    pub device: Option<Arc<dyn Device>>,
    pub broker: Arc<Broker>,
    pub vfs: Arc<Vfs>,
    pub clock: Arc<dyn Clock>,
    pub notify: Arc<HourWindow>,
    /// The extension names `ext` may be (plan 2a Task 7).
    pub known: crate::ext::KnownExtensions,
}

/// Host function `device_call` `{ext, call?, op, args}` -> the [`Device`]'s result. The
/// broker, the VFS and the platform call block, so they run on a blocking thread; a check that
/// needs the user for a live call asks on its card and waits ([`Broker::ask`],
/// [`crate::vfs::run_asking`]).
pub(crate) fn host_fn(host: DeviceHost) -> HostFn {
    json_host_fn(move |json: String| {
        let host = host.clone();
        async move { host.call(&json).await.map(|v| v.to_string()) }
    })
}

/// A `device_call` whose arguments are checked, before any capability is.
#[derive(Clone)]
struct Prepared {
    op: DeviceOp,
    args: Value,
    req: Request,
    ext: String,
    call: Option<String>,
    /// The host call's `abortId` ([`Broker::abort_host_call`]).
    abort: Option<String>,
    device: Arc<dyn Device>,
}

impl DeviceHost {
    async fn call(&self, json: &str) -> Result<Value, String> {
        let p = self.prepare(json)?;
        // An abort while it waits cancels the card: the action never runs.
        let abort = p.abort.clone();
        self.broker
            .ask_until(
                &p.req,
                Some(&p.ext),
                p.call.as_deref(),
                None,
                abort.as_deref(),
            )
            .await
            .map_err(|e| e.to_string())?;
        let host = self.clone();
        // A shared file's `fs:<mount>:read` may ask too: the step runs again once answered.
        let finish = move |p: &mut Prepared| host.finish(p);
        let res = crate::vfs::run_asking(&self.broker, abort.as_deref(), p, finish).await;
        match res {
            Ok(done) => done,
            Err(e) => Err(fs_text(e)),
        }
    }

    /// Parses and validates the arguments ([`Request::device`] checks them against the source's
    /// declaration).
    fn prepare(&self, json: &str) -> Result<Prepared, String> {
        let v: Value = serde_json::from_str(json)
            .map_err(|e| format!("BadHandle: bad device_call arguments: {e}"))?;
        let a: CallArgs = crate::host_args::parse(&v)
            .map_err(|e| format!("BadHandle: bad device_call arguments: {e}"))?;
        // A built-in or a loaded extension: Rust wrote the name into its `pidroid:device`.
        let ext = self.known.check(a.ext.as_deref())?.to_owned();
        let device = self
            .device
            .clone()
            .ok_or("Unsupported: no device provider")?;
        let op = DeviceOp::parse(&a.op).ok_or_else(|| {
            format!(
                "invalid: unknown device op {:?}",
                a.op.chars().take(64).collect::<String>()
            )
        })?;
        let args = a.args.unwrap_or_else(|| json!({}));
        let Value::Object(mut declared) = args.clone() else {
            return Err("invalid: args must be an object".into());
        };
        if declared.contains_key("op") {
            return Err("invalid: args.op is not an argument".into());
        }
        let (source, name) = op.source_op();
        declared.insert("op".into(), Value::String(name.into()));
        let req = Request::device(source, Value::Object(declared))
            .map_err(|e| format!("invalid: {}", e.0))?;
        Ok(Prepared {
            op,
            args,
            req,
            ext,
            call: a.call,
            abort: v.get("abortId").and_then(Value::as_str).map(str::to_owned),
            device,
        })
    }

    /// After `device:<op>` is authorized: a shared file's checks, then the platform call. An
    /// `Err` is only a VFS check that asks ([`crate::vfs::FsError`] with its approval); every
    /// other failure is the inner `Err`.
    fn finish(&self, p: &mut Prepared) -> Result<Result<Value, String>, crate::vfs::FsError> {
        let call = p.call.as_deref();
        let platform_args = match (p.op, p.args.get("path").and_then(Value::as_str)) {
            (DeviceOp::Share, Some(path)) => match self.shared_file(path, call) {
                Ok(v) => v,
                Err(e) if e.ask.is_some() => return Err(e),
                Err(e) => return Ok(Err(fs_text(e))),
            },
            (DeviceOp::NotifyPost, _) => {
                if let Err(e) = self.notify.admit(self.clock.now_ms()) {
                    return Ok(Err(e));
                }
                p.args.clone()
            }
            _ => p.args.clone(),
        };
        Ok(p.device.call(p.op, &platform_args).map_err(device_failed))
    }

    /// `{realPath, mime, name}` of the file at VFS `path`, after `fs:<mount>:read` on it for
    /// tool call `call`: a regular file (no symlink on the way) of at most
    /// [`MAX_SHARE_FILE_BYTES`].
    fn shared_file(&self, path: &str, call: Option<&str>) -> Result<Value, crate::vfs::FsError> {
        use crate::vfs::FsError;
        let r = self.vfs.resolve(path, FsOp::Read, call)?;
        if !matches!(r.mount, Mount::Files | Mount::Workspace | Mount::Inbox) {
            return Err(FsError::invalid(format!(
                "{path} is not under /files, /workspace or /inbox"
            )));
        }
        let disk = r.disk()?;
        let meta = std::fs::symlink_metadata(disk)
            .map_err(|e| FsError::invalid(format!("{path}: {e}")))?;
        if !meta.file_type().is_file() {
            return Err(FsError::invalid(format!("{path} is not a file")));
        }
        if meta.len() > MAX_SHARE_FILE_BYTES {
            return Err(FsError::invalid(format!(
                "{path} is {} bytes; at most {MAX_SHARE_FILE_BYTES} can be shared",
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
        Ok(json!({ "realPath": real, "mime": mime, "name": name }))
    }
}

/// A platform error as `device_call` reports it: `DeviceFailed: ` and its text, cut to
/// [`MAX_ERROR_CHARS`].
fn device_failed(e: String) -> String {
    format!(
        "DeviceFailed: {}",
        e.chars().take(MAX_ERROR_CHARS).collect::<String>()
    )
}

/// A VFS refusal as `device_call` reports it: a permission refusal's own text
/// (`CapabilityRequired: …`, `CapabilityDenied: …`), anything else as `invalid: …`.
fn fs_text(e: crate::vfs::FsError) -> String {
    match e.code {
        "permission_denied" => e.message,
        _ => format!("invalid: {}", e.message),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hour_window_rolls() {
        let w = HourWindow::notify();
        for i in 0..NOTIFY_PER_HOUR as u64 {
            w.admit(i).unwrap();
        }
        assert_eq!(
            w.admit(HOUR_MS - 1).unwrap_err(),
            "LimitExceeded: at most 20 agent notifications per hour"
        );
        w.admit(HOUR_MS).unwrap();
        assert!(w.admit(HOUR_MS).is_err());
    }

    /// What `AndroidBridge::call` keeps of Kotlin's reply.
    #[test]
    fn device_reply_passthrough() {
        assert_eq!(
            parse_device_reply(DeviceOp::Share, r#"{"shown":"sheet","x":1}"#).unwrap(),
            json!({"shown": "sheet"})
        );
        assert!(parse_device_reply(DeviceOp::Share, r#"{"events":[]}"#).is_err());
        assert_eq!(
            parse_device_reply(DeviceOp::NotifyPost, r#"{"error":"no channel"}"#).unwrap_err(),
            "no channel"
        );
        assert!(parse_device_reply(DeviceOp::Share, "not json").is_err());
    }
}
