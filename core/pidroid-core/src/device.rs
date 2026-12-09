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

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use serde_json::{json, Map, Value};

use crate::broker::capability::{card_unsafe, Capability, CapabilityRequest, FsOp, Mount, Params};
use crate::broker::{Broker, Clock};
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

/// Test-only: a [`Device`] that records each call and answers `{"shown": "activity"}`.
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

/// The `notify.post` times of the last hour, shared by every runtime of an agent.
#[derive(Default)]
pub(crate) struct NotifyWindow(Mutex<VecDeque<u64>>);

impl NotifyWindow {
    /// Counts a post at `now_ms`, or refuses it when [`NOTIFY_PER_HOUR`] posts were counted in
    /// the hour before.
    fn admit(&self, now_ms: u64) -> Result<(), String> {
        let mut times = self.0.lock().unwrap_or_else(|e| e.into_inner());
        while times
            .front()
            .is_some_and(|t| now_ms.saturating_sub(*t) >= HOUR_MS)
        {
            times.pop_front();
        }
        if times.len() >= NOTIFY_PER_HOUR {
            return Err(format!(
                "LimitExceeded: at most {NOTIFY_PER_HOUR} agent notifications per hour"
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
    pub notify: Arc<NotifyWindow>,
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
            _ => p.args.clone(),
        };
        Ok(p.device.call(p.op, &platform_args).map_err(|e| {
            format!(
                "DeviceFailed: {}",
                e.chars().take(MAX_ERROR_CHARS).collect::<String>()
            )
        }))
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
    fn notify_window_rolls() {
        let w = NotifyWindow::default();
        for i in 0..NOTIFY_PER_HOUR as u64 {
            w.admit(i).unwrap();
        }
        assert!(w.admit(HOUR_MS - 1).is_err());
        w.admit(HOUR_MS).unwrap();
        assert!(w.admit(HOUR_MS).is_err());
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
