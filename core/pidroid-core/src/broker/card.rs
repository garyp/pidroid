//! Rust-owned copy for requests and grants (Phase 6 design "Card copy", "Settings"): the
//! approval card's line and detail fields, a grant's sentence and status, and the install card's
//! line for a manifest template. Text comes from a table keyed by root and verb and, for device
//! sources, from the declaration (B16).

use std::net::IpAddr;
use std::ops::Range;

use percent_encoding::percent_decode_str;
use serde_json::{Map, Value};
use time::OffsetDateTime;

use super::capability::{card_arguments, Mode};
use super::grants::{Grant, GrantKind, GrantScope};
use super::path::{Match, ResourcePath, Root, Verb};
use super::request::{RefChange, RefOp, Request};
use crate::device::decl;
use crate::device::kinds::{card_text, card_text_whole};
use crate::ext::manifest::{Template, TemplateTarget};

/// The card's one line ([`card_what`]) and where its parts are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardWhat {
    /// "`<tool>` wants to …".
    pub text: String,
    /// The byte range of the tool's name in `text`, which the card sets apart as code: the
    /// name is the caller's, so it must never read as part of Rust's sentence.
    pub tool: Range<usize>,
    /// The byte range of the text to show bold: the host the request goes to, or the VFS path
    /// it reads or changes; `None` when the line names none.
    pub host: Option<Range<usize>>,
}

/// The host a `net` card names: the URL's host, then `:<port>` when the URL gives one that is
/// not the scheme's default (the URL is normalized, so only such a port is explicit).
fn url_host(url: &str) -> Option<String> {
    let url = url::Url::parse(url).ok()?;
    let host = url.host_str()?;
    Some(match url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_owned(),
    })
}

/// `host[:port]` of a `net` or `http(s)` `/device/open` path.
fn path_host(path: &ResourcePath) -> Option<String> {
    let host = path.display_host()?;
    let s = path.as_str();
    let scheme_seg = if path.root() == Root::Net { 2 } else { 3 };
    let scheme = s.split('/').nth(scheme_seg)?;
    Some(match scheme.split_once(':') {
        Some((_, port)) => format!("{host}:{port}"),
        None => host,
    })
}

/// The URL a `net` or `http(s)` `/device/open` path names (no query: a path has none).
fn path_url(path: &ResourcePath) -> Option<String> {
    let host = path.display_host()?;
    let s = path.as_str();
    let skip = if path.root() == Root::Net { 3 } else { 4 };
    let scheme = s.split('/').nth(skip - 1)?;
    let (scheme, port) = match scheme.split_once(':') {
        Some((s, p)) => (s, format!(":{p}")),
        None => (scheme, String::new()),
    };
    let rest: Vec<&str> = s.split('/').skip(skip + 1).collect();
    Some(format!("{scheme}://{host}{port}/{}", rest.join("/")))
}

/// The link a `/device/open` path names: its URL for `http(s)`, else `<scheme>:<text>`.
fn open_link(path: &ResourcePath) -> String {
    if let Some(url) = path_url(path) {
        return url;
    }
    let mut segs = path.as_str().splitn(5, '/').skip(3);
    let scheme = segs.next().unwrap_or_default();
    let rest = segs.next().unwrap_or_default();
    format!("{scheme}:{}", percent_decode_str(rest).decode_utf8_lossy())
}

/// The `/mcp/<server>/<tool>` segments.
fn mcp_parts(path: &ResourcePath) -> (&str, &str) {
    let mut segs = path.as_str().split('/').skip(2);
    (
        segs.next().unwrap_or_default(),
        segs.next().unwrap_or_default(),
    )
}

/// The declared source of a `/device/…` path.
fn source_of(path: &ResourcePath) -> Option<&'static decl::Source> {
    decl::sources().get(path.family_root().as_str())
}

/// The declared card line of `op` of `src`, or of its only op when `op` is `None`.
fn device_line(src: &decl::Source, op: Option<&str>) -> Option<String> {
    let op = match op {
        Some(op) => src.ops.get(op)?,
        None if src.ops.len() == 1 => src.ops.values().next()?,
        None => return None,
    };
    Some(op.card.line.clone())
}

fn capitalize(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(c) => c.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// A line with a bold part: `lead` then `bold`, its range.
fn bold(lead: &str, bold: &str) -> (String, Option<Range<usize>>) {
    (
        format!("{lead}{bold}"),
        Some(lead.len()..lead.len() + bold.len()),
    )
}

/// [`bold`] for a folder request, which covers the folders below `folder` too.
fn bold_folder(lead: &str, folder: &str) -> (String, Option<Range<usize>>) {
    let (text, range) = bold(lead, folder);
    (format!("{text} and its subfolders"), range)
}

/// The line after "`<tool>` wants to" for `verb` on `path` (the request's or a template's), its
/// bold part's range in it: a `net` request names `url`'s host (else the path's), with
/// `<host> (<pinned IP>)` and "a device on your local network" when `pinned`.
fn line(
    verb: Verb,
    path: &ResourcePath,
    url: Option<&str>,
    op: Option<&str>,
    pinned: Option<IpAddr>,
    folder: bool,
) -> (String, Option<Range<usize>>) {
    match path.root() {
        Root::Fs => {
            let vfs = path.vfs_path().unwrap_or_default();
            match verb {
                Verb::Write => match path.contents_of() {
                    Some(folder) => bold("delete or move everything in ", folder),
                    None if folder => bold_folder("create and change files in ", vfs),
                    None => bold("change or delete files at ", vfs),
                },
                _ if folder => bold_folder("read the files in ", vfs),
                _ => bold("read ", vfs),
            }
        }
        Root::Net => {
            let host = url
                .and_then(url_host)
                .or_else(|| path_host(path))
                .unwrap_or_else(|| path.to_string());
            let action = match verb {
                Verb::Read => "open a page on ",
                _ => "send requests that can change things at ",
            };
            match pinned {
                Some(ip) => bold(
                    &format!("{action}a device on your local network: "),
                    &format!("{host} ({ip})"),
                ),
                None => bold(action, &host),
            }
        }
        Root::Mcp => {
            let (server, tool) = mcp_parts(path);
            (
                format!("call the tool {tool} on the MCP server {server}"),
                None,
            )
        }
        Root::Model => {
            let provider = path.as_str().trim_start_matches("/model/");
            (
                format!("send requests to the model provider {provider}, which may cost money"),
                None,
            )
        }
        Root::Ui => ("update its surface".into(), None),
        Root::Schedules => ("schedule work for later in this conversation".into(), None),
        Root::Device => {
            let line = source_of(path).and_then(|src| device_line(src, op));
            (
                line.unwrap_or_else(|| format!("{} {path}", verb.as_str())),
                None,
            )
        }
    }
}

/// The card's one line, "`<tool>` wants to …", and the places of the tool and of the bold part
/// in it. The places are Rust's, so a host that also appears earlier in the line (a tool named
/// like it) is never the part shown bold. `pinned` is the address egress pinned a hop to a
/// device on the local network to: the line says so, and names the host `<host> (<pinned IP>)`.
pub fn card_what(tool: &str, req: &Request, pinned: Option<IpAddr>) -> CardWhat {
    let (rest, host) = request_line(req, pinned);
    let lead = format!("{tool} wants to ");
    CardWhat {
        text: format!("{lead}{rest}"),
        tool: 0..tool.len(),
        host: host.map(|r| r.start + lead.len()..r.end + lead.len()),
    }
}

/// The request as a sentence (the notification's text): the card's line, capitalized.
pub fn card_description(req: &Request, pinned: Option<IpAddr>) -> String {
    let pages = req.pages().len();
    if let Some(host) = req.url().and_then(url_host).filter(|_| pages > 0) {
        let what = match pages {
            1 => "a page".to_owned(),
            n => format!("{n} pages"),
        };
        return format!("Send a request to {host} that the tool says reads {what}");
    }
    if let Some(host) = req.url().and_then(url_host).filter(|_| req.opens_pages()) {
        return format!(
            "Send a request to {host} that the tool says may open web pages you are not asked about"
        );
    }
    capitalize(&request_line(req, pinned).0)
}

/// "a branch", "a tag" or "a ref", by the ref's full name, and its short name.
fn ref_kind(name: &str) -> (&'static str, &str) {
    for (prefix, kind) in [("refs/heads/", "branch"), ("refs/tags/", "tag")] {
        if let Some(short) = name.strip_prefix(prefix).filter(|s| !s.is_empty()) {
            return (kind, short);
        }
    }
    ("ref", name)
}

/// What a git push does to `changes`: "delete a branch", "delete or overwrite 3 refs".
fn push_line(changes: &[RefChange]) -> String {
    let has = |op| changes.iter().any(|c| c.op == op);
    let verb = match (has(RefOp::Delete), has(RefOp::Force)) {
        (true, true) => "delete or overwrite",
        (true, false) => "delete",
        _ => "overwrite",
    };
    let mut kinds: Vec<&str> = changes.iter().map(|c| ref_kind(&c.name).0).collect();
    kinds.sort_unstable();
    kinds.dedup();
    let n = changes.len();
    match (n, kinds.as_slice()) {
        (1, [kind]) => format!("{verb} a {kind}"),
        (_, ["branch"]) => format!("{verb} {n} branches"),
        (_, ["tag"]) => format!("{verb} {n} tags"),
        (_, ["branch", "tag"]) => format!("{verb} {n} branches and tags"),
        _ => format!("{verb} {n} refs"),
    }
}

/// [`line`] of request `req`; an always-ask request ([`Request::always_ask`]) says what is
/// at stake, naming the same host. One that names pages ([`Request::pages`]) says the request
/// is sent there, and that reading them is the tool's claim; one that may open pages
/// ([`Request::opens_pages`]) says that too, as the tool's claim.
fn request_line(req: &Request, pinned: Option<IpAddr>) -> (String, Option<Range<usize>>) {
    let op = req.args().get("op").and_then(Value::as_str);
    if req.path().root() == Root::Schedules {
        let what = if req.target() == req.path() {
            "schedule a reminder for later in this conversation"
        } else {
            "schedule an AI run for later in this conversation, which may cost money"
        };
        return (what.into(), None);
    }
    let (text, host) = line(
        req.verb(),
        req.path(),
        req.url(),
        op,
        pinned,
        req.is_folder(),
    );
    let pages = req.pages().len();
    let changes = req.push();
    match host {
        Some(host) if !changes.is_empty() => {
            let lead = format!("{} in a repository at ", push_line(&changes));
            let named = &text[host];
            let start = lead.len();
            (
                format!("{lead}{named}, which may not be reversible"),
                Some(start..start + named.len()),
            )
        }
        Some(host) if pages > 0 => {
            let lead = "send a request to ";
            let named = &text[host];
            let what = match pages {
                1 => "this page".to_owned(),
                n => format!("these {n} pages"),
            };
            (
                format!("{lead}{named}, and says it will read {what}"),
                Some(lead.len()..lead.len() + named.len()),
            )
        }
        Some(host) if req.opens_pages() => {
            let lead = "send a request to ";
            let named = &text[host];
            (
                format!(
                    "{lead}{named}, and says the service there may open web pages. You will not \
                     be asked about those pages, and PiDroid cannot check them first"
                ),
                Some(lead.len()..lead.len() + named.len()),
            )
        }
        Some(host) if req.always_ask() => {
            let lead = "make a change that may not be reversible at ";
            let start = lead.len();
            let len = host.len();
            (
                format!("{lead}{}", &text[host.start..]),
                Some(start..start + len),
            )
        }
        host => (text, host),
    }
}

/// A device argument's value as the card shows it: a text cut for the card, anything else its
/// compact JSON.
fn shown(v: &Value) -> String {
    match v {
        Value::String(s) => card_text(s),
        v => card_text(&v.to_string()),
    }
}

/// The label of a page's row: the address is the tool's claim, which nothing checks against
/// the request's body.
const PAGE_FIELD: &str = "tool says it reads";

/// The card's detail fields, under its line ([`card_what`]): a `net` request with a URL gives
/// its `url` (`<url> (<pinned IP>)` on a pinned hop), and for `call` its `method` first, then
/// each of its [`Request::pages`] as what the tool says it reads; a git push that needs an
/// answer gives the repository's address and each ref it deletes or overwrites; an
/// `mcp` request its `arguments`; a device op the arguments its declaration's `card.fields`
/// names, when given; every other request none (the line says it all).
pub fn card_details(req: &Request, pinned: Option<IpAddr>) -> Vec<(String, String)> {
    match req.path().root() {
        Root::Net => {
            let Some(url) = req.url() else {
                return vec![];
            };
            let url = match pinned {
                Some(ip) => format!("{url} ({ip})"),
                None => url.to_owned(),
            };
            let changes = req.push();
            if let Some(repo) = req.force_push_repo().filter(|_| !changes.is_empty()) {
                let mut out = vec![("url".to_owned(), repo.to_owned())];
                out.extend(changes.iter().map(|c| {
                    let (kind, short) = ref_kind(&c.name);
                    let what = match c.op {
                        RefOp::Delete => "delete",
                        RefOp::Force => "overwrite",
                    };
                    (format!("{kind} to {what}"), short.to_owned())
                }));
                return out;
            }
            let mut out = Vec::new();
            if req.verb() == Verb::Call {
                out.push(("method".into(), req.method().unwrap_or_default().to_owned()));
            }
            out.push(("url".into(), url));
            out.extend(
                req.pages()
                    .into_iter()
                    .map(|page| (PAGE_FIELD.to_owned(), page.to_owned())),
            );
            out
        }
        Root::Mcp => vec![("arguments".into(), card_arguments(req.args_text()))],
        Root::Schedules => schedule_details(req.args()),
        Root::Fs => req
            .args()
            .get("op")
            .and_then(Value::as_str)
            .map(|op| vec![("operation".into(), op.to_owned())])
            .unwrap_or_default(),
        Root::Device => {
            let args = req.args();
            let op = args.get("op").and_then(Value::as_str);
            let fields = source_of(req.path())
                .and_then(|src| src.ops.get(op?))
                .map(|op| op.card.fields.clone())
                .unwrap_or_default();
            fields
                .into_iter()
                .filter_map(|f| {
                    let v = shown(args.get(&f)?);
                    Some((f, v))
                })
                .collect()
        }
        _ => vec![],
    }
}

/// The rows of a schedule request's card: what it is called, when, what the user and the agent
/// are told, when the agent starts and whether it reports back.
fn schedule_details(args: &serde_json::Map<String, Value>) -> Vec<(String, String)> {
    let text = |k: &str| args.get(k).and_then(Value::as_str).map(card_text_whole);
    let mut out = Vec::new();
    for (key, name) in [
        ("label", "Label"),
        ("when", "When"),
        ("message", "Message"),
        ("prompt", "Prompt"),
    ] {
        if let Some(v) = text(key) {
            out.push((name.to_owned(), v));
        }
    }
    let on_open = args.get("start").and_then(Value::as_str) == Some("on_open");
    out.push((
        "Starts".into(),
        if on_open {
            "when you tap the reminder"
        } else {
            "when due"
        }
        .into(),
    ));
    let report = args.get("report").and_then(Value::as_bool).unwrap_or(false);
    out.push((
        "Reports back".into(),
        if report { "yes" } else { "no" }.into(),
    ));
    out
}

/// Whether an `fs` VFS path is a mount root (`/files`) or a `/shared` tree root.
fn mount_root(vfs: &str) -> bool {
    let segs = vfs.split('/').filter(|s| !s.is_empty()).count();
    segs <= 1 || (vfs.starts_with("/shared/") && segs == 2)
}

/// A grant's sentence (Settings, line 1; Copy "Grant sentences").
pub fn grant_sentence(g: &Grant) -> String {
    let (path, exact) = (&g.path, g.matching == Match::Exact);
    match path.root() {
        Root::Fs => {
            let x = path.vfs_path().unwrap_or_default();
            match (g.verb, exact) {
                (Verb::Write, true) if path.contents_of().is_some() => {
                    let folder = path.contents_of().unwrap_or_default();
                    format!("Delete or move everything in {folder}")
                }
                (Verb::Write, _) if g.matching == Match::Files => {
                    format!("Create and change files in {x} and below")
                }
                (Verb::Write, true) => format!("Change or delete {x}"),
                (Verb::Write, false) => format!("Change or delete files in {x} and below"),
                (_, true) => format!("Read {x}"),
                (_, false) if mount_root(x) => format!("Read all of {x}"),
                (_, false) => format!("Read files in {x} and below"),
            }
        }
        Root::Net => {
            let host = path_host(path).unwrap_or_else(|| path.to_string());
            let url = || path_url(path).unwrap_or_else(|| path.to_string());
            match g.kind {
                GrantKind::Pages => {
                    return format!(
                        "Send requests to {} from any tool that says it reads pages there",
                        url()
                    )
                }
                GrantKind::Opens => {
                    return format!(
                        "Send requests to {} that may open web pages, from any tool",
                        url()
                    )
                }
                GrantKind::Marked => {
                    if let Some(repo) = url().strip_suffix("/force-push") {
                        return format!("Force push to, or delete, any branch or tag in {repo}");
                    }
                    return format!("Make changes that cannot be undone at {}", url());
                }
                GrantKind::Plain => {}
            }
            // A prefix grant at the site root (`/net/<scheme>/<host>/`) covers the whole host;
            // one below it covers its path and the paths below, never the whole host (final
            // review M1).
            let segs: Vec<&str> = path.as_str().split('/').collect();
            let site_root = segs.len() == 4 || (segs.len() == 5 && segs[4].is_empty());
            match (g.verb, exact) {
                (Verb::Read, false) if path.is_domain_form() => {
                    format!("Open pages on {host} and its subdomains")
                }
                (Verb::Read, false) if site_root => format!("Open pages on {host}"),
                (Verb::Read, false) => format!("Open pages at {} and below", url()),
                (Verb::Read, true) => format!("Open the page {}", url()),
                (_, true) => format!("Send requests that can change things at {}", url()),
                (_, false) if site_root => {
                    format!("Send requests that can change things at {host}")
                }
                (_, false) => {
                    format!(
                        "Send requests that can change things at {} and below",
                        url()
                    )
                }
            }
        }
        Root::Mcp => {
            let (server, tool) = mcp_parts(path);
            format!("Call the tool {tool} on the MCP server {server}")
        }
        Root::Model => format!(
            "Send requests to the model provider {}, which may cost money",
            path.as_str().trim_start_matches("/model/")
        ),
        Root::Ui => "Update its surface".into(),
        Root::Schedules => match g.mode {
            // The run path, allowed or denied.
            _ if *path != path.family_root() => "Schedule AI runs for later, which may cost money",
            Mode::Allow => "Schedule reminders for later",
            _ => "Schedule reminders and AI runs for later",
        }
        .into(),
        Root::Device => {
            let family = path.family_root();
            match family.as_str() {
                "/device/notify" => "Post notifications".into(),
                "/device/open" if exact => {
                    format!("Open the link {} in another app", open_link(path))
                }
                "/device/open" => {
                    // As `net`: a prefix below the site root (`/device/open/<scheme>/<host>/<path>`)
                    // names its path, never the whole host (P26).
                    let segs: Vec<&str> = path.as_str().split('/').collect();
                    let below_root = segs.len() > 6 || (segs.len() == 6 && !segs[5].is_empty());
                    match path_url(path) {
                        Some(url) if below_root => {
                            format!("Open links at {url} and below in other apps")
                        }
                        _ => format!(
                            "Open links on {} in other apps",
                            path_host(path).unwrap_or_else(|| path.to_string())
                        ),
                    }
                }
                _ => {
                    let src = source_of(path);
                    let op = src.and_then(|s| s.choices.as_ref()).map(|c| c.op.as_str());
                    let line = src
                        .and_then(|s| device_line(s, op))
                        .map(|l| capitalize(&l))
                        .unwrap_or_else(|| format!("{} {path}", capitalize(g.verb.as_str())));
                    match &g.label {
                        Some(label) => format!("{line}: {label}"),
                        None => line,
                    }
                }
            }
        }
    }
}

/// `HH:MM` of `ms` at `offset_secs` from UTC.
fn clock_time(ms: u64, offset_secs: i32) -> String {
    let secs = i64::try_from(ms / 1000).unwrap_or(i64::MAX) + i64::from(offset_secs);
    match OffsetDateTime::from_unix_timestamp(secs) {
        Ok(t) => format!("{:02}:{:02}", t.hour(), t.minute()),
        Err(_) => "--:--".into(),
    }
}

/// A grant's status (Settings, line 3): `Allow · Always`, `Allow · 1 hour · until 14:05` (local
/// time, `offset_secs` from UTC at `now_ms`), `Allow · This conversation`, `Allow · Once`, and
/// the same with `Ask` or `Deny`.
pub fn grant_status(g: &Grant, now_ms: u64, offset_secs: i32) -> String {
    let mode = match g.mode {
        Mode::Allow => "Allow",
        Mode::Ask => "Ask",
        Mode::Deny => "Deny",
    };
    let scope = match g.scope {
        GrantScope::Always => "Always".to_owned(),
        GrantScope::Conversation => "This conversation".to_owned(),
        GrantScope::Once => "Once".to_owned(),
        GrantScope::OneHour => match g.expires_ms {
            Some(t) if t > now_ms => format!("1 hour · until {}", clock_time(t, offset_secs)),
            Some(_) => "1 hour · expired".to_owned(),
            None => "1 hour".to_owned(),
        },
    };
    format!("{mode} · {scope}")
}

/// The install card's line for a manifest request template, after "`<tool>` wants to", its
/// placeholders shown as written.
pub fn template_line(t: &Template) -> String {
    match &t.target {
        TemplateTarget::File(f) => match t.verb {
            Verb::Write => format!("change or delete files at {f}"),
            _ => format!("read {f}"),
        },
        TemplateTarget::Url(u) => {
            let host = url_host(u).unwrap_or_else(|| u.clone());
            match t.verb {
                Verb::Read => format!("open a page on {host}"),
                _ => format!("send requests that can change things at {host}"),
            }
        }
        TemplateTarget::Path(p) => match super::path::parse(p) {
            Ok(path) => {
                let op = t
                    .args
                    .as_ref()
                    .and_then(|a: &Map<String, Value>| a.get("op"))
                    .and_then(Value::as_str);
                let folder = t.args.as_ref().is_some_and(|a| a.contains_key("folder"));
                line(t.verb, &path, None, op, None, folder).0
            }
            Err(_) => format!("{} {p}", t.verb.as_str()),
        },
    }
}
