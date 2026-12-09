//! `pidroid:device` (spec §7.2, §7.3; plan 1d Tasks 9, 15): the device actions an extension may
//! ask for, `share` (a VFS file or text, through Android's share sheet), `notify.post` (an agent
//! notification; tapping it opens its conversation) and `intents.open` (a link of any scheme,
//! opened with Android's `ACTION_VIEW`; G2: every scheme asks, and the card shows the exact URI)
//! and `calendar.read` (the read-only calendar tools, Phase 6; its arguments and card fields are
//! [`crate::calendar`]'s).
//!
//! The host function `device_call` `{ext, call?, op, args}` validates `args` ([`validate`]: the
//! caps of the Global Constraints, card-safe titles (F4), no title posing as PiDroid (F10)),
//! authorizes `device:<op>` with exactly those `args` through the broker (so an `Allow once`
//! answer to the call's card covers it, ruling O9), and for a shared file also `fs:<mount>:read`
//! on its path, which the VFS resolves to the real file (symlinks refused). Only then does it
//! reach the platform's [`Device`] (Android: `HostBridge.deviceCall`, `DeviceProvider.kt`).
//! `notify.post` is capped at [`NOTIFY_PER_HOUR`] per rolling hour.
//!
//! A calendar read has its own path ([`DeviceHost::calendar_call`], Phase 6): before a card,
//! Rust lists the calendars itself (P1), which also finds Android's permission off before any
//! card (P18); the card carries the picker; Kotlin reads only Rust's intersection of the grant
//! and the request (D2), at most [`crate::calendar::READS_PER_HOUR`] times an hour; and its reply
//! is shaped by [`crate::calendar::shape_reply`] before the agent sees it.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use serde_json::{json, Map, Value};

use crate::broker::capability::{
    card_unsafe, Capability, CapabilityRequest, FsOp, Mode, Mount, Params,
};
use crate::broker::{Authorized, Broker, Clock, Target};
use crate::calendar::{self, CalendarTool};
use crate::policy::{AuditEvent, AuditKind};
use crate::runtime::{json_host_fn, HostFn};
use crate::vfs::Vfs;

pub use crate::broker::capability::DeviceOp;

/// Longest `title` (a notification's, or a shared text's), in characters.
pub const MAX_TITLE_CHARS: usize = 100;
/// Longest notification text, in characters.
pub const MAX_NOTIFY_TEXT_CHARS: usize = 1_000;
/// Largest shared text, in UTF-8 bytes: nothing larger ever travels as an intent extra.
pub const MAX_SHARE_TEXT_BYTES: usize = 100 * 1024;
/// Largest shared file.
pub const MAX_SHARE_FILE_BYTES: u64 = 64 * 1024 * 1024;
/// Longest URL (`intents.open`, Task 15), in bytes.
pub const MAX_URL_BYTES: usize = 8 * 1024;
/// `notify.post` calls allowed per rolling hour.
pub const NOTIFY_PER_HOUR: usize = 20;
const HOUR_MS: u64 = 3_600_000;
/// The approval card shows this many characters of a `text`.
pub const CARD_TEXT_CHARS: usize = 500;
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

/// A test device's calendar ([`RecordingDevice::with_calendar`]).
#[cfg(feature = "test-hooks")]
type CalendarFixture = Box<dyn Fn(&Value) -> Result<Value, String> + Send + Sync>;

/// Test-only: a [`Device`] that records each call and answers `{"shown": "activity"}`; a
/// calendar read is answered by its calendar ([`RecordingDevice::with_calendar`]), or
/// `Err("permission")` (Android's permission off) without one. Every call is recorded (G15).
#[cfg(feature = "test-hooks")]
#[derive(Default)]
pub struct RecordingDevice {
    /// `(op, args)` of each call, oldest first.
    pub calls: Mutex<Vec<(String, Value)>>,
    calendar: Option<CalendarFixture>,
}

#[cfg(feature = "test-hooks")]
impl RecordingDevice {
    /// A device whose calendar reads `f` answers, given the call's `args`.
    pub fn with_calendar(
        f: impl Fn(&Value) -> Result<Value, String> + Send + Sync + 'static,
    ) -> Self {
        Self {
            calls: Mutex::default(),
            calendar: Some(Box::new(f)),
        }
    }
}

#[cfg(feature = "test-hooks")]
impl Device for RecordingDevice {
    fn call(&self, op: DeviceOp, args: &Value) -> Result<Value, String> {
        self.calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push((op.as_str().to_string(), args.clone()));
        match (op, &self.calendar) {
            (DeviceOp::CalendarRead, Some(f)) => f(args),
            (DeviceOp::CalendarRead, None) => Err(calendar::PERMISSION_ERROR.into()),
            _ => Ok(json!({ "shown": "activity" })),
        }
    }
}

/// The platform's reply to `op` (`HostBridge.deviceCall`'s JSON), as [`Device::call`] returns
/// it. `share`, `notify.post` and `intents.open`: `{"shown": …}` (only that key is kept) or
/// `{"error": message}`. `calendar.read` (P10): the whole object, unless it has an `error`
/// (`Err` with its text) or is larger than [`calendar::REPLY_BYTES`]; Rust checks its contents
/// ([`calendar::shape_reply`]).
// Called by the Android bridge only (and this module's tests).
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) fn parse_device_reply(op: DeviceOp, reply: &str) -> Result<Value, String> {
    if op == DeviceOp::CalendarRead && reply.len() > calendar::REPLY_BYTES {
        return Err(format!(
            "the calendar reply is larger than {} bytes",
            calendar::REPLY_BYTES
        ));
    }
    let v: Value = serde_json::from_str(reply).map_err(|e| format!("bad deviceCall reply: {e}"))?;
    if let Some(e) = v.get("error") {
        return Err(e.as_str().unwrap_or("device call failed").to_string());
    }
    match op {
        DeviceOp::CalendarRead if v.is_object() => Ok(v),
        DeviceOp::CalendarRead => Err("bad deviceCall reply".to_string()),
        _ => match v.get("shown").and_then(Value::as_str) {
            Some(shown) => Ok(json!({ "shown": shown })),
            None => Err("bad deviceCall reply".to_string()),
        },
    }
}

/// A Durable conversation id: a positive decimal safe integer, which the `chat:<id>`
/// route (F9) also accepts.
fn valid_conversation_id(id: &str) -> bool {
    crate::ui::conversation::valid_conversation_id(id)
}

/// A title as the card shows it: line breaks and tabs become spaces (as for the agent's own
/// text on a card); `None` if another card-unsafe character remains (F4).
fn card_title(s: &str) -> Option<String> {
    let s: String = s
        .chars()
        .map(|c| match c {
            '\n' | '\r' | '\t' | '\u{2028}' | '\u{2029}' => ' ',
            c => c,
        })
        .collect();
    (!s.chars().any(card_unsafe)).then_some(s)
}

/// A free text as the card shows it (F4): line breaks and tabs become spaces, any other
/// card-unsafe character U+FFFD; past [`CARD_TEXT_CHARS`] it is cut, with
/// `… (<n> characters)` after it.
pub(crate) fn card_text(s: &str) -> String {
    let shown = |c: char| match c {
        '\n' | '\r' | '\t' | '\u{2028}' | '\u{2029}' => ' ',
        c if card_unsafe(c) => '\u{FFFD}',
        c => c,
    };
    let n = s.chars().count();
    let mut out: String = s.chars().take(CARD_TEXT_CHARS).map(shown).collect();
    if n > CARD_TEXT_CHARS {
        out.push_str(&format!("… ({n} characters)"));
    }
    out
}

/// The canonical origin (`scheme://host[:port]`, as `net:` writes it) of an `http(s)` URL with
/// a host and no credentials; `None` for anything else.
pub(crate) fn http_origin(url: &str) -> Option<String> {
    let u = url::Url::parse(url).ok()?;
    if !matches!(u.scheme(), "http" | "https")
        || u.host_str().is_none_or(str::is_empty)
        || !u.username().is_empty()
        || u.password().is_some()
    {
        return None;
    }
    Some(u.origin().ascii_serialization())
}

/// The scheme of an absolute URI (validated by [`validate`]), lowercased.
fn scheme_of(url: &str) -> String {
    url::Url::parse(url)
        .map(|u| u.scheme().to_owned())
        .unwrap_or_else(|_| url.split(':').next().unwrap_or("").to_ascii_lowercase())
}

/// The card's fields for a device request's `args`, after `op`: `path`; for a link (G2) its
/// `scheme`, then the `origin` of an `http(s)` link, then the exact `url`; then `title` and
/// `text` when present ([`card_text`] for `text`); for a calendar read (an `args.tool`), its
/// [`crate::calendar::card_fields`].
pub(crate) fn card_fields(args: &Value) -> Vec<(&'static str, String)> {
    let mut f = Vec::new();
    for key in ["path", "url", "title", "text"] {
        if let Some(v) = args.get(key).and_then(Value::as_str) {
            if key == "url" {
                f.push(("scheme", scheme_of(v)));
                if let Some(origin) = http_origin(v) {
                    f.push(("origin", origin));
                }
            }
            let shown = match key {
                "text" => card_text(v),
                // Validated card-safe after this normalization.
                "title" => card_title(v).unwrap_or_else(|| card_text(v)),
                _ => v.to_string(),
            };
            f.push((key, shown));
        }
    }
    if args.get("tool").is_some() {
        f.extend(crate::calendar::card_fields(args));
    }
    f
}

pub(crate) fn string<'a>(
    args: &'a Map<String, Value>,
    key: &str,
) -> Result<Option<&'a str>, String> {
    match args.get(key) {
        None => Ok(None),
        Some(Value::String(s)) => Ok(Some(s)),
        Some(_) => Err(format!("{key} must be a string")),
    }
}

pub(crate) fn only_keys(args: &Map<String, Value>, allowed: &[&str]) -> Result<(), String> {
    match args.keys().find(|k| !allowed.contains(&k.as_str())) {
        Some(k) => Err(format!(
            "unknown argument {:?}",
            k.chars().take(64).collect::<String>()
        )),
        None => Ok(()),
    }
}

fn check_title(title: &str) -> Result<(), String> {
    if title.chars().count() > MAX_TITLE_CHARS {
        return Err(format!("title is longer than {MAX_TITLE_CHARS} characters"));
    }
    if card_title(title).is_none() {
        return Err("title contains a control or format character".into());
    }
    Ok(())
}

/// The mount of a shared file's `path`: normalized, inside `/files`, `/workspace` or `/inbox`
/// and not the mount itself.
fn share_mount(path: &str) -> Result<Mount, String> {
    let (mount, normalized) =
        crate::vfs::path::normalize(path).map_err(|e| format!("path: {}", e.message))?;
    if normalized != path {
        return Err(format!("path {path:?} is not normalized"));
    }
    if !matches!(mount, Mount::Files | Mount::Workspace | Mount::Inbox) || path == mount.as_str() {
        return Err(format!(
            "path {path:?} is not a file under /files, /workspace or /inbox"
        ));
    }
    if !path[1..].split('/').all(crate::vfs::path::valid_segment) {
        return Err(format!("path {path:?} has an invalid name"));
    }
    Ok(mount)
}

/// Whether `args` fit `op` (Global Constraints caps; F4, F10). The approval card shows them, so
/// every request for `device:<op>` must pass this ([`CapabilityRequest::new`]).
pub(crate) fn validate(op: DeviceOp, args: &Value) -> Result<(), String> {
    let args = args.as_object().ok_or("args must be an object")?;
    match op {
        DeviceOp::Share => {
            only_keys(args, &["path", "text", "title"])?;
            match (string(args, "path")?, string(args, "text")?) {
                (Some(path), None) => {
                    if args.contains_key("title") {
                        return Err("a shared file takes no title".into());
                    }
                    share_mount(path).map(|_| ())
                }
                (None, Some(text)) => {
                    if text.is_empty() {
                        return Err("text is empty".into());
                    }
                    if text.len() > MAX_SHARE_TEXT_BYTES {
                        return Err(format!(
                            "text is {} bytes; at most {MAX_SHARE_TEXT_BYTES}",
                            text.len()
                        ));
                    }
                    string(args, "title")?.map_or(Ok(()), check_title)
                }
                _ => Err("share takes a path or a text".into()),
            }
        }
        DeviceOp::NotifyPost => {
            only_keys(args, &["title", "text", "conversationId"])?;
            let title = string(args, "title")?.ok_or("title is required")?;
            let text = string(args, "text")?.ok_or("text is required")?;
            if title.trim().is_empty() {
                return Err("title is empty".into());
            }
            check_title(title)?;
            // F10: an agent notification cannot pose as PiDroid's own.
            if title
                .trim_start()
                .get(..7)
                .is_some_and(|p| p.eq_ignore_ascii_case("pidroid"))
            {
                return Err("an agent notification's title cannot start with \"PiDroid\"".into());
            }
            if text.chars().count() > MAX_NOTIFY_TEXT_CHARS {
                return Err(format!(
                    "text is longer than {MAX_NOTIFY_TEXT_CHARS} characters"
                ));
            }
            if let Some(id) = string(args, "conversationId")? {
                if !valid_conversation_id(id) {
                    return Err("conversationId must be a decimal conversation id".into());
                }
            }
            Ok(())
        }
        // G2: any absolute URI (every scheme asks), shown exactly as given on the card.
        DeviceOp::IntentsOpen => {
            only_keys(args, &["url"])?;
            let url = string(args, "url")?.ok_or("url is required")?;
            if url.len() > MAX_URL_BYTES {
                return Err(format!("url is longer than {MAX_URL_BYTES} bytes"));
            }
            if url.chars().any(card_unsafe) {
                return Err("url contains a control or format character".into());
            }
            // The URL parser drops surrounding spaces silently; the card shows the URI as given.
            if url.trim() != url {
                return Err("url has leading or trailing spaces".into());
            }
            let parsed =
                url::Url::parse(url).map_err(|e| format!("url is not an absolute URI: {e}"))?;
            // `https://bank.example@evil.example/` reads as the wrong host: with no user info,
            // the card's bold origin is always the host it opens.
            if matches!(parsed.scheme(), "http" | "https")
                && (!parsed.username().is_empty() || parsed.password().is_some())
            {
                return Err("an http(s) url cannot carry a user name or password".into());
            }
            Ok(())
        }
        DeviceOp::CalendarRead => crate::calendar::validate_args(args),
    }
}

/// The times of one kind of device action in the last hour (P19), shared by every runtime of
/// an agent: notifications ([`HourWindow::notify`]) and calendar reads
/// ([`HourWindow::calendar`]).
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

    /// `calendar.read`: [`calendar::READS_PER_HOUR`] an hour (D9).
    pub(crate) fn calendar() -> Self {
        Self::new(calendar::READS_PER_HOUR, "calendar reads")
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
    /// The calendar reads' window (D9), shared per agent as `notify` is.
    pub calendar: Arc<HourWindow>,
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
    req: CapabilityRequest,
    ext: String,
    call: Option<String>,
    /// The host call's `abortId` ([`Broker::abort_host_call`]).
    abort: Option<String>,
    device: Arc<dyn Device>,
}

impl DeviceHost {
    async fn call(&self, json: &str) -> Result<Value, String> {
        let p = self.prepare(json)?;
        if p.op == DeviceOp::CalendarRead {
            return self.calendar_call(p).await;
        }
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

    /// Parses and validates the arguments (`CapabilityRequest::new` validates `args`).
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
        let req = CapabilityRequest::new(
            Capability::Device { op },
            Params::Device { args: args.clone() },
        )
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
            // Never with the request's own arguments: only `calendar_call` reaches the device.
            (DeviceOp::CalendarRead, _) => return Ok(Err(calendar::EMPTY_INTERSECTION.into())),
            _ => p.args.clone(),
        };
        Ok(p.device.call(p.op, &platform_args).map_err(device_failed))
    }

    /// A calendar read (Phase 6). The mode decides first: a deny refuses with no device call
    /// (R20). When it would ask, Rust lists the calendars for the card's picker (P1); Android's
    /// permission off ends the read there, with one Inbox notice a day and no card (P18). The
    /// card is always filed with the picker ([`Broker::ask_calendar`]); a read a grant already
    /// allows (or refuses) files none ([`Broker::authorize`]). Then [`DeviceHost::calendar_read`].
    async fn calendar_call(&self, p: Prepared) -> Result<Value, String> {
        let call = p.call.as_deref();
        let mode = {
            let (b, req, call) = (self.broker.clone(), p.req.clone(), p.call.clone());
            blocking(move || b.check(&req, call.as_deref())).await?
        };
        let auth = if mode == Mode::Ask {
            let host = self.clone();
            let device = p.device.clone();
            let listed =
                blocking(move || host.calendar_device(&device, &json!({"tool": "list"}))).await??;
            let requested = calendar::requested_ids(&p.args);
            let choices = calendar::choices_from_list(&listed, requested.as_deref())
                .map_err(device_failed)?;
            if choices.is_empty() {
                return Err(match requested {
                    Some(_) => "invalid: none of the calendars asked for is on this device, or \
                                each is hidden. Call calendar_list for their ids."
                        .to_owned(),
                    None => device_failed("There is no visible calendar on this device.".into()),
                });
            }
            self.broker
                .ask_calendar(&p.req, Some(&p.ext), call, p.abort.as_deref(), choices)
                .await
        } else {
            let (b, req, ext, call) = (
                self.broker.clone(),
                p.req.clone(),
                p.ext.clone(),
                p.call.clone(),
            );
            blocking(move || b.authorize(&req, Some(&ext), call.as_deref())).await?
        }
        .map_err(|e| e.to_string())?;
        let host = self.clone();
        blocking(move || host.calendar_read(&p, &auth)).await?
    }

    /// After a calendar read is authorized (`auth`): the grant's calendars narrowed to the
    /// request's (D2; none in common is the empty-intersection `CapabilityDenied`, and Kotlin
    /// is not called), the hourly cap (D9), Kotlin's read of exactly those calendars, its reply
    /// shaped for the agent, and a `CalendarRead` audit row of counts only (P21).
    /// `{"text", "count", "truncated"}`.
    fn calendar_read(&self, p: &Prepared, auth: &Authorized) -> Result<Value, String> {
        let set = match auth.grant_id.map(|id| self.broker.grant_by_id(id)) {
            Some(Ok(Some(g))) if g.mode == Mode::Allow => match g.target {
                Target::Calendars(set) => set,
                _ => return Err(calendar::EMPTY_INTERSECTION.into()),
            },
            _ => return Err(calendar::EMPTY_INTERSECTION.into()),
        };
        let requested = calendar::requested_ids(&p.args);
        let ids = calendar::effective_ids(&set, requested.as_deref());
        if ids.is_empty() {
            return Err(calendar::EMPTY_INTERSECTION.into());
        }
        let tool = p
            .args
            .get("tool")
            .and_then(Value::as_str)
            .and_then(CalendarTool::parse)
            .ok_or("invalid: tool is required")?;
        self.calendar.admit(self.clock.now_ms())?;
        let args = calendar::platform_args(&p.args, &ids);
        let reply = self.calendar_device(&p.device, &args)?;
        let text = |key: &str| p.args.get(key).and_then(Value::as_str);
        let range = text("from").zip(text("to"));
        let answer = calendar::shape_answer(tool, &reply, &set, range).map_err(device_failed)?;
        self.broker.audit(AuditEvent {
            ext: Some(p.ext.clone()),
            kind: AuditKind::CalendarRead {
                tool: tool.as_str().to_owned(),
                from: text("from").map(str::to_owned),
                to: text("to").map(str::to_owned),
                calendars: if tool == CalendarTool::List {
                    0
                } else {
                    ids.len()
                },
                rows: answer.count,
                truncated: answer.truncated,
            },
        });
        Ok(json!({
            "text": answer.text,
            "count": answer.count,
            "truncated": answer.truncated,
        }))
    }

    /// Kotlin's calendar call with `args`. Android's permission off is the
    /// [`calendar::PERMISSION_OFF`] tool error, after the Inbox notice (once a day, P18); any
    /// other failure is `DeviceFailed: …`.
    fn calendar_device(&self, device: &Arc<dyn Device>, args: &Value) -> Result<Value, String> {
        match device.call(DeviceOp::CalendarRead, args) {
            Ok(v) => Ok(v),
            Err(e) if e == calendar::PERMISSION_ERROR => {
                self.broker.notice_calendar_off();
                Err(calendar::PERMISSION_OFF.into())
            }
            Err(e) => Err(device_failed(e)),
        }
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

/// `f` on a blocking thread (the policy store and the platform call block).
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T, String> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| format!("device task failed: {e}"))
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
    fn card_text_cuts_and_flattens() {
        assert_eq!(card_text("a\nb\tc"), "a b c");
        assert_eq!(card_text("a\u{202E}b"), "a\u{FFFD}b");
        let long = "é".repeat(600);
        assert_eq!(
            card_text(&long),
            format!("{}… (600 characters)", "é".repeat(500))
        );
    }

    #[test]
    fn link_card_fields() {
        let fields = |url: &str| card_fields(&json!({ "url": url }));
        assert_eq!(
            fields("HTTPS://A.example:443/x?y"),
            vec![
                ("scheme", "https".to_string()),
                ("origin", "https://a.example".to_string()),
                ("url", "HTTPS://A.example:443/x?y".to_string()),
            ]
        );
        assert_eq!(
            fields("mailto:a@b"),
            vec![
                ("scheme", "mailto".to_string()),
                ("url", "mailto:a@b".to_string())
            ]
        );
        assert_eq!(http_origin("https://u:p@a.example/"), None);
        assert_eq!(http_origin("geo:0,0"), None);
    }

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
        let c = HourWindow::calendar();
        for _ in 0..calendar::READS_PER_HOUR {
            c.admit(0).unwrap();
        }
        assert_eq!(
            c.admit(1).unwrap_err(),
            "LimitExceeded: at most 60 calendar reads per hour"
        );
    }

    /// R12, P10: what `AndroidBridge::call` keeps of Kotlin's reply.
    #[test]
    fn calendar_reply_passthrough() {
        assert_eq!(
            parse_device_reply(DeviceOp::Share, r#"{"shown":"sheet","x":1}"#).unwrap(),
            json!({"shown": "sheet"})
        );
        assert!(parse_device_reply(DeviceOp::Share, r#"{"events":[]}"#).is_err());
        assert_eq!(
            parse_device_reply(DeviceOp::NotifyPost, r#"{"error":"no channel"}"#).unwrap_err(),
            "no channel"
        );
        let full = json!({"events": [{"eventId": "1"}], "truncated": false, "missing": [],
                          "now": "2027-01-07T09:00:00+01:00", "timeZone": "Europe/Berlin"});
        assert_eq!(
            parse_device_reply(DeviceOp::CalendarRead, &full.to_string()).unwrap(),
            full
        );
        assert_eq!(
            parse_device_reply(DeviceOp::CalendarRead, r#"{"error":"permission"}"#).unwrap_err(),
            "permission"
        );
        assert!(parse_device_reply(DeviceOp::CalendarRead, "[1]").is_err());
        assert!(parse_device_reply(DeviceOp::CalendarRead, "not json").is_err());
        let big = json!({"events": [], "pad": "x".repeat(calendar::REPLY_BYTES)}).to_string();
        assert!(parse_device_reply(DeviceOp::CalendarRead, &big).is_err());
    }

    #[test]
    fn validate_rules() {
        let share = |a: Value| validate(DeviceOp::Share, &a);
        assert!(share(json!({"path": "/files/a.txt"})).is_ok());
        assert!(share(json!({"path": "/workspace/d/a"})).is_ok());
        assert!(share(json!({"path": "/inbox/x"})).is_ok());
        assert!(share(json!({"path": "/files/a", "text": "x"})).is_err());
        assert!(share(json!({"path": "/files/a", "title": "x"})).is_err());
        assert!(share(json!({"path": "/files/./a"})).is_err());
        assert!(share(json!({})).is_err());
        assert!(share(json!({"text": "x", "title": "t".repeat(101)})).is_err());
        assert!(share(json!({"text": "x", "title": "a\nb"})).is_ok());
        let notify = |a: Value| validate(DeviceOp::NotifyPost, &a);
        assert!(notify(json!({"title": "PiDroi", "text": ""})).is_ok());
        assert!(notify(json!({"title": "PIDROID!", "text": ""})).is_err());
        assert!(notify(json!({"title": "é", "text": "x", "conversationId": "12"})).is_ok());
        assert!(notify(json!({"title": "é", "text": "x", "conversationId": "c_1-A"})).is_err());
        assert!(notify(json!({"title": "t", "text": 1})).is_err());
        let open = |a: Value| validate(DeviceOp::IntentsOpen, &a);
        for url in [
            "https://a.example/x",
            "mailto:a@b",
            "tel:1",
            "geo:0,0",
            "intent://x#Intent;end",
        ] {
            assert!(open(json!({ "url": url })).is_ok(), "{url}");
        }
        for url in [
            "x/y",
            " https://a.example/",
            "https://a.example/\u{202E}",
            "https://bank.example@evil.example/",
            "http://u:p@a.example/",
        ] {
            assert!(open(json!({ "url": url })).is_err(), "{url}");
        }
        assert!(
            open(json!({ "url": format!("https://a.example/{}", "x".repeat(8 * 1024)) })).is_err()
        );
        assert!(open(json!({})).is_err());
        assert!(open(json!({"url": "tel:1", "x": 1})).is_err());
    }
}
