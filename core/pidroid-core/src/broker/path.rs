//! Resource paths, verbs and matching (Phase 6 design "Verbs", "Paths", "Matching"; B2, B3,
//! B14, B39).
//!
//! A [`ResourcePath`] names what a request uses and what a grant covers: an absolute,
//! `/`-separated string whose first segment is a namespace root ([`Root`]). Only this module's
//! builders write one, and [`parse`] accepts only what a builder would write (canonical only):
//! a non-canonical path is refused, never fixed. The runtime builds the same paths with
//! `runtime-js/src/paths.ts`; both pass `core/schema/tests/path-vectors.json`.
//!
//! | Root | Path |
//! |---|---|
//! | `fs` | `/fs` + the normalized VFS path (`/fs/files/a.md`) |
//! | `net` | `/net/<scheme>[:<port>]/<reversed host>/<url path>`, or the "site and subdomains" form `/net/<scheme>[:<port>]/<reversed registrable domain>` |
//! | `mcp` | `/mcp/<server>/<tool>` |
//! | `model` | `/model/<provider>` |
//! | `ui` | `/ui/surfaces` |
//! | `ext` | `/ext/<extension>/<segment>[/<segment>…][/@net/<address as net>]`, what an extension asks for of its own ([`ext`], [`ext_net`]) |
//! | `schedules` | `/schedules/<conversationId>`, and `/schedules/<conversationId>/run` for scheduled agent runs |
//! | `device` | `/device/<source>[/<segment>…]`; links: `/device/open/<http(s) as net>` or `/device/open/<scheme>/<percent-encoded rest>` |
//!
//! Segments are non-empty, never `.` or `..`, and hold no `/` or [card-unsafe] character, except
//! the URL-path tail of a `net` or `http(s)` `/device/open` path: that is the normalized URL's
//! path text, unchanged, empty segments included (B39).

use std::fmt;
use std::net::Ipv4Addr;

use percent_encoding::{percent_decode_str, utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};

use super::capability::{card_unsafe, is_identifier, Mount};
use super::site::registrable_domain;

/// What a request does at a path (owner decision 4). The set is closed; no verb implies another.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Verb {
    /// Look without changing anything.
    Read,
    /// Create, change or delete data at a path that `read` can see back.
    Write,
    /// Trigger an action whose effect is not data at that path.
    Call,
}

impl Verb {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Write => "write",
            Self::Call => "call",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        [Self::Read, Self::Write, Self::Call]
            .into_iter()
            .find(|v| v.as_str() == s)
    }

    /// The verb of an HTTP request: `GET` and `HEAD` read; every other method calls (B4).
    pub fn for_method(method: &str) -> Self {
        match method {
            "GET" | "HEAD" => Self::Read,
            _ => Self::Call,
        }
    }
}

impl fmt::Display for Verb {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// How a grant's path covers a request's (design "Matching", B2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Match {
    /// The path and everything below it (see [`covers`]).
    Prefix,
    /// The path only.
    Exact,
    /// The files in an `fs` folder: the path and what is below it, for creating and changing
    /// but not removing ([`Request::removing`](super::Request::removing)). Never a
    /// [contents path](fs_contents). An answer to a folder request mints it.
    Files,
}

impl Match {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Prefix => "prefix",
            Self::Exact => "exact",
            Self::Files => "files",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        [Self::Prefix, Self::Exact, Self::Files]
            .into_iter()
            .find(|m| m.as_str() == s)
    }
}

/// A path's namespace root, its first segment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Root {
    Fs,
    Net,
    Mcp,
    Model,
    Ui,
    Device,
    Schedules,
    Ext,
}

impl Root {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Fs => "fs",
            Self::Net => "net",
            Self::Mcp => "mcp",
            Self::Model => "model",
            Self::Ui => "ui",
            Self::Device => "device",
            Self::Schedules => "schedules",
            Self::Ext => "ext",
        }
    }

    fn parse(s: &str) -> Option<Self> {
        [
            Self::Fs,
            Self::Net,
            Self::Mcp,
            Self::Model,
            Self::Ui,
            Self::Device,
            Self::Schedules,
            Self::Ext,
        ]
        .into_iter()
        .find(|r| r.as_str() == s)
    }
}

/// A canonical resource path. Only this module's builders and [`parse`] make one.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ResourcePath(String);

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid path: {0}")]
pub struct PathError(pub String);

fn bad(msg: impl Into<String>) -> PathError {
    PathError(msg.into())
}

const SURFACES: &str = "/ui/surfaces";
const DEVICE_OPEN: &str = "/device/open";

/// RFC 3986 unreserved characters stay; every other byte of a link's text is percent-encoded.
const LINK_TEXT: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

/// Checks one segment outside a URL-path tail: non-empty, not `.` or `..`, no `/` and no
/// [card-unsafe] character (NUL included).
fn check_segment<'a>(what: &str, seg: &'a str) -> Result<&'a str, PathError> {
    if seg.is_empty() || seg == "." || seg == ".." {
        return Err(bad(format!("{what} {seg:?} is not a path segment")));
    }
    if seg.contains('/') || seg.chars().any(card_unsafe) {
        return Err(bad(format!(
            "{what} {seg:?} contains a '/', control or format character"
        )));
    }
    Ok(seg)
}

fn identifier<'a>(what: &str, s: &'a str) -> Result<&'a str, PathError> {
    if !is_identifier(s) {
        return Err(bad(format!(
            "{what} {s:?} must be 1-128 characters of [A-Za-z0-9._-]"
        )));
    }
    check_segment(what, s)
}

/// Resolves `.` and `..` lexically and collapses repeated `/`. The path must be absolute,
/// without a [card-unsafe] character (NUL included), and must not climb above `/`.
pub(crate) fn normalize_vfs(vfs: &str) -> Result<String, PathError> {
    if vfs.chars().any(card_unsafe) {
        return Err(bad(format!(
            "path {vfs:?} contains a control or format character"
        )));
    }
    if !vfs.starts_with('/') {
        return Err(bad(format!("path {vfs:?} must be absolute")));
    }
    crate::vfs::path::resolve_dots(
        vfs,
        |_| Ok(()),
        || bad(format!("path {vfs:?} climbs above /")),
    )
}

/// `/fs` + the normalized VFS path `vfs`, which must lie in a mount (`/files`, `/shared/<tree>/…`).
pub fn fs(vfs: &str) -> Result<ResourcePath, PathError> {
    let normalized = normalize_vfs(vfs)?;
    let first = normalized[1..].split('/').next().unwrap_or("");
    if Mount::parse(&format!("/{first}")).is_none() {
        return Err(bad(format!("path {vfs:?} is outside every mount")));
    }
    Ok(ResourcePath(format!("/fs{normalized}")))
}

/// `fs(vfs)` + `/`: what the folder `vfs` holds, which taking it away (a recursive remove, a
/// move or a rename of the folder) writes. No file has this path, so it collides with no name.
/// An exact grant on the folder's path does not cover it; a prefix grant on the folder or
/// above does. A mount is never taken away, so it has no such path.
pub fn fs_contents(vfs: &str) -> Result<ResourcePath, PathError> {
    let folder = fs(vfs)?;
    if folder == folder.family_root() {
        return Err(bad(format!(
            "{vfs:?} is a mount, which is never taken away"
        )));
    }
    Ok(ResourcePath(format!("{}/", folder.0)))
}

/// The host of an `http(s)` URL as a path segment: a DNS name lowercased (as `url` gives it,
/// IDNA included) with its labels reversed; an IP literal, a single-label host and a trailing-dot
/// host as they are. Refuses other schemes, credentials and empty labels.
fn http_parts(url: &url::Url) -> Result<(String, String), PathError> {
    let what = || format!("url {:?}", url.as_str());
    if !matches!(url.scheme(), "http" | "https") {
        return Err(bad(format!("{} is not http(s)", what())));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(bad(format!("{} has credentials", what())));
    }
    let host = match url.host() {
        Some(url::Host::Domain(d)) => {
            // `example.com.` is its own host, written unreversed (B3); any other empty label
            // (`.example.com`, `a..b`) would read as another host once reversed.
            let labels = d.strip_suffix('.').unwrap_or(d);
            if labels.is_empty() || labels.split('.').any(str::is_empty) {
                return Err(bad(format!("{} has an empty host label", what())));
            }
            if d.ends_with('.') {
                d.to_owned()
            } else {
                reverse_labels(d)
            }
        }
        Some(url::Host::Ipv4(ip)) => ip.to_string(),
        Some(url::Host::Ipv6(_)) => url.host_str().unwrap_or_default().to_owned(),
        None => return Err(bad(format!("{} has no host", what()))),
    };
    let scheme = match url.port() {
        Some(port) => format!("{}:{port}", url.scheme()),
        None => url.scheme().to_owned(),
    };
    Ok((scheme, host))
}

fn reverse_labels(host: &str) -> String {
    host.rsplit('.').collect::<Vec<_>>().join(".")
}

/// The path of an `http(s)` URL under `base`: `<base>/<scheme>[:<port>]/<host>/<url path>`. The
/// query and fragment are never part of it.
fn http_path(base: &str, url: &url::Url) -> Result<ResourcePath, PathError> {
    let (scheme, host) = http_parts(url)?;
    Ok(ResourcePath(format!(
        "{base}/{scheme}/{host}{}",
        url.path()
    )))
}

/// `/net/<scheme>[:<port>]/<reversed host>/<url path>` (B3, B39).
pub fn net(url: &url::Url) -> Result<ResourcePath, PathError> {
    http_path("/net", url)
}

/// The origin path of `url`: `/net/<scheme>[:<port>]/<reversed host>/`.
pub fn net_origin(url: &url::Url) -> Result<ResourcePath, PathError> {
    let (scheme, host) = http_parts(url)?;
    Ok(ResourcePath(format!("/net/{scheme}/{host}/")))
}

/// The "site and subdomains" form of `url`: `/net/<scheme>[:<port>]/<reversed registrable
/// domain>`, no trailing `/`. `None` where [`super::site::subdomain_origin`] is `None` (an IP
/// literal, a single-label or trailing-dot host, an unknown suffix, a public suffix itself) or
/// [`net`] refuses the URL.
pub fn net_domain(url: &url::Url) -> Option<ResourcePath> {
    domain_path("/net", url)
}

fn domain_path(base: &str, url: &url::Url) -> Option<ResourcePath> {
    let (scheme, _) = http_parts(url).ok()?;
    let url::Host::Domain(host) = url.host()? else {
        return None;
    };
    let domain = registrable_domain(host)?;
    Some(ResourcePath(format!(
        "{base}/{scheme}/{}",
        reverse_labels(domain)
    )))
}

/// `/mcp/<server>/<tool>`; both are identifiers.
pub fn mcp(server: &str, tool: &str) -> Result<ResourcePath, PathError> {
    let server = identifier("server", server)?;
    let tool = identifier("tool", tool)?;
    Ok(ResourcePath(format!("/mcp/{server}/{tool}")))
}

/// `/model/<provider>`; the provider is an identifier.
pub fn model(provider: &str) -> Result<ResourcePath, PathError> {
    let provider = identifier("provider", provider)?;
    Ok(ResourcePath(format!("/model/{provider}")))
}

/// `/ui/surfaces`.
pub fn surfaces() -> ResourcePath {
    ResourcePath(SURFACES.to_owned())
}

/// Most segments below `/ext/<extension>`, before an address.
const MAX_EXT_SEGMENTS: usize = 16;
/// Most bytes of one of them, decoded.
const MAX_EXT_SEGMENT_BYTES: usize = 1_000;
/// Most bytes of an `ext` path before its address, as written.
const MAX_EXT_BYTES: usize = 4_000;
/// What stands between an extension's segments and the address of an addressed `ext` path. `@`
/// is always encoded in a segment, so no segment reads as it.
const EXT_NET: &str = "/@net";

/// `/ext/<extension>/<segment>[/<segment>…]`: a path extension `ext` owns. `segments` are any
/// non-empty texts but `.` and `..`, at least one; each is written with every byte outside RFC
/// 3986 unreserved percent-encoded, so it is one segment whatever it holds.
pub fn ext(ext: &str, segments: &[&str]) -> Result<ResourcePath, PathError> {
    if !super::ext_card::is_ext(ext) {
        return Err(bad(format!("{ext:?} is not an extension's name")));
    }
    if !(1..=MAX_EXT_SEGMENTS).contains(&segments.len()) {
        return Err(bad(format!(
            "a path of {ext} has 1 to {MAX_EXT_SEGMENTS} segments, not {}",
            segments.len()
        )));
    }
    let mut out = format!("/ext/{ext}");
    for seg in segments {
        if seg.is_empty() || matches!(*seg, "." | "..") || seg.len() > MAX_EXT_SEGMENT_BYTES {
            return Err(bad(format!(
                "a segment of a path of {ext} is 1 to {MAX_EXT_SEGMENT_BYTES} bytes and not \".\" \
                 or \"..\""
            )));
        }
        out.push('/');
        out.extend(utf8_percent_encode(seg, LINK_TEXT));
    }
    if out.len() > MAX_EXT_BYTES {
        return Err(bad(format!(
            "a path of {ext} is at most {MAX_EXT_BYTES} bytes"
        )));
    }
    Ok(ResourcePath(out))
}

/// [`ext`] followed by `/@net/` and the [`net`] form of `url`: a path extension `ext` owns whose
/// permission also lets a request to that address run.
pub fn ext_net(ext: &str, segments: &[&str], url: &url::Url) -> Result<ResourcePath, PathError> {
    let own = self::ext(ext, segments)?;
    http_path(&format!("{own}{EXT_NET}"), url)
}

fn parse_ext(tail: &str, s: &str) -> Result<ResourcePath, PathError> {
    let (own, address) = match tail.split_once(&format!("{EXT_NET}/")) {
        Some((own, address)) => (own, Some(address)),
        None => (tail, None),
    };
    let (name, segments) = own
        .split_once('/')
        .ok_or_else(|| bad(format!("{s:?} names nothing of its extension")))?;
    let segments = decoded_segments(segments)
        .ok_or_else(|| bad(format!("{s:?} does not encode UTF-8 text")))?;
    let segments: Vec<&str> = segments.iter().map(String::as_str).collect();
    let own = ext(name, &segments)?;
    let Some(address) = address else {
        return Ok(own);
    };
    let path = parse_http(&format!("{own}{EXT_NET}"), address, s)?;
    if path.ext_address().is_none_or(|a| a.is_domain_form()) {
        return Err(bad(format!("{s:?} has no web address")));
    }
    Ok(path)
}

/// The texts of `/`-separated percent-encoded segments; `None` when one is not UTF-8.
fn decoded_segments(segments: &str) -> Option<Vec<String>> {
    segments
        .split('/')
        .map(|seg| {
            let text = percent_decode_str(seg).decode_utf8().ok()?;
            Some(text.into_owned())
        })
        .collect()
}

/// `/schedules/<conversationId>`: work scheduled for later in one conversation. The id is a
/// decimal conversation id, written as JavaScript's `String(n)` writes it.
pub fn schedules(conversation_id: &str) -> Result<ResourcePath, PathError> {
    if !crate::ui::conversation::valid_conversation_id(conversation_id) {
        return Err(bad(format!("{conversation_id:?} is not a conversation id")));
    }
    Ok(ResourcePath(format!("/schedules/{conversation_id}")))
}

/// `/schedules/<conversationId>/run`: scheduled work that runs the agent, unattended and at a
/// cost. It is the [target](super::Request::target) of a schedule request with a `prompt`, so
/// an allow of [`schedules`] does not reach it, while a deny or ask grant there, the family root,
/// does. A deny of this path leaves reminders alone.
pub fn schedule_runs(conversation_id: &str) -> Result<ResourcePath, PathError> {
    let conversation = schedules(conversation_id)?;
    Ok(ResourcePath(format!("{}/run", conversation.0)))
}

/// `/device/<source>[/<rest>…]`: a source root, or a path below it (an item, an item's entry).
/// The source is an identifier; `/device/open/…` link paths are [`device_open`]'s alone.
pub fn device(source: &str, rest: &[&str]) -> Result<ResourcePath, PathError> {
    let source = identifier("device source", source)?;
    if source == "open" && !rest.is_empty() {
        return Err(bad("a /device/open link path is built from its link"));
    }
    let mut out = format!("/device/{source}");
    for seg in rest {
        out.push('/');
        out.push_str(check_segment("segment", seg)?);
    }
    Ok(ResourcePath(out))
}

/// The path of a link `uri` opened in another app. `http(s)`: `/device/open/` + the `net` form
/// (`/device/open/https/com.example.www/p`). Any other scheme: `/device/open/<scheme>/<the text
/// after the given URI's first ':', every byte outside RFC 3986 unreserved percent-encoded>`, so
/// the path names exactly the text that is opened (preflight H4).
pub fn device_open(uri: &str) -> Result<ResourcePath, PathError> {
    if uri.chars().any(card_unsafe) {
        return Err(bad(format!(
            "link {uri:?} contains a control or format character"
        )));
    }
    // The URL parser drops surrounding spaces; the path names the link as given.
    if uri.trim() != uri {
        return Err(bad(format!("link {uri:?} has leading or trailing spaces")));
    }
    let url = url::Url::parse(uri).map_err(|e| bad(format!("link {uri:?}: {e}")))?;
    if matches!(url.scheme(), "http" | "https") {
        return http_path(DEVICE_OPEN, &url);
    }
    let (_, rest) = uri
        .split_once(':')
        .ok_or_else(|| bad(format!("link {uri:?} has no scheme")))?;
    let rest = utf8_percent_encode(rest, LINK_TEXT).to_string();
    let rest = check_segment("link", &rest)?;
    Ok(ResourcePath(format!(
        "{DEVICE_OPEN}/{}/{rest}",
        url.scheme()
    )))
}

/// Parses a canonical path: re-builds it through its root's builder and refuses any difference.
pub fn parse(s: &str) -> Result<ResourcePath, PathError> {
    if s.chars().any(card_unsafe) {
        return Err(bad(format!("{s:?} contains a control or format character")));
    }
    let rest = s
        .strip_prefix('/')
        .ok_or_else(|| bad(format!("{s:?} is not absolute")))?;
    let (root, tail) = rest.split_once('/').unwrap_or((rest, ""));
    let root = Root::parse(root).ok_or_else(|| bad(format!("{s:?} has no known root")))?;
    let built = match root {
        Root::Fs => match s["/fs".len()..].strip_suffix('/') {
            Some(folder) => fs_contents(folder),
            None => fs(&s["/fs".len()..]),
        },
        Root::Net => parse_http("/net", tail, s),
        Root::Mcp => match tail.split('/').collect::<Vec<_>>()[..] {
            [server, tool] => mcp(server, tool),
            _ => Err(bad(format!("{s:?} is not /mcp/<server>/<tool>"))),
        },
        Root::Model => model(tail),
        Root::Ui => Ok(surfaces()),
        Root::Schedules => match tail.strip_suffix("/run") {
            Some(conversation) => schedule_runs(conversation),
            None => schedules(tail),
        },
        Root::Device => parse_device(tail, s),
        Root::Ext => parse_ext(tail, s),
    }?;
    if built.0 != s {
        return Err(bad(format!("{s:?} is not canonical")));
    }
    Ok(built)
}

/// Re-builds an `http(s)` path's `<scheme>[:<port>]/<host>[<url path>]` under `base`: with a
/// URL path through [`http_path`], without one through the subdomain form.
fn parse_http(base: &str, tail: &str, s: &str) -> Result<ResourcePath, PathError> {
    let malformed = || bad(format!("{s:?} is not an http(s) path"));
    let (scheme, after) = tail.split_once('/').ok_or_else(malformed)?;
    let (host, url_path) = match after.find('/') {
        Some(i) => (&after[..i], Some(&after[i..])),
        None => (after, None),
    };
    let (scheme, port) = match scheme.split_once(':') {
        Some((scheme, port)) => (scheme, format!(":{port}")),
        None => (scheme, String::new()),
    };
    if host.is_empty() {
        return Err(malformed());
    }
    let url = url::Url::parse(&format!(
        "{scheme}://{}{port}{}",
        unreverse(host),
        url_path.unwrap_or("/")
    ))
    .map_err(|e| bad(format!("{s:?}: {e}")))?;
    match url_path {
        Some(_) => http_path(base, &url),
        None => domain_path(base, &url)
            .ok_or_else(|| bad(format!("{s:?} is not a site and subdomains path"))),
    }
}

/// A host segment's host: an IPv6 or IPv4 literal and a trailing-dot host as they are, a DNS
/// name with its labels reversed back.
fn unreverse(host: &str) -> String {
    if host.starts_with('[') || host.ends_with('.') || host.parse::<Ipv4Addr>().is_ok() {
        host.to_owned()
    } else {
        reverse_labels(host)
    }
}

fn parse_device(tail: &str, s: &str) -> Result<ResourcePath, PathError> {
    let (source, rest) = tail.split_once('/').unwrap_or((tail, ""));
    if source != "open" || rest.is_empty() {
        let rest: Vec<&str> = if tail.contains('/') {
            rest.split('/').collect()
        } else {
            Vec::new()
        };
        return device(source, &rest);
    }
    let scheme = rest.split('/').next().unwrap_or_default();
    if matches!(scheme.split(':').next(), Some("http" | "https")) {
        return parse_http(DEVICE_OPEN, rest, s);
    }
    let (scheme, encoded) = rest
        .split_once('/')
        .ok_or_else(|| bad(format!("{s:?} is not a link path")))?;
    let text = percent_decode_str(encoded)
        .decode_utf8()
        .map_err(|_| bad(format!("{s:?} does not encode UTF-8 text")))?;
    device_open(&format!("{scheme}:{text}"))
}

impl ResourcePath {
    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn root(&self) -> Root {
        let first = self.0[1..].split('/').next().unwrap_or_default();
        Root::parse(first).expect("a built path has a known root")
    }

    /// The family root: deny and ask granularity, and default modes (plan "Values"). `fs`:
    /// `/fs/<mount>`; `net`: the origin path; `device`: `/device/<source>`; `schedules`:
    /// `/schedules/<conversationId>`; `mcp`, `model`, `ui`, `ext`: the path itself. The one deny below
    /// a family root is of scheduled agent runs, on `/schedules/<conversationId>/run`.
    pub fn family_root(&self) -> ResourcePath {
        match self.root() {
            Root::Fs | Root::Device | Root::Schedules => {
                let end = self.segment_end(2);
                ResourcePath(self.0[..end].to_owned())
            }
            Root::Net => {
                let end = self.segment_end(3);
                ResourcePath(format!("{}/", &self.0[..end]))
            }
            Root::Mcp | Root::Model | Root::Ui | Root::Ext => self.clone(),
        }
    }

    /// The byte index where segment `n` (1-based) ends, or the path's length.
    fn segment_end(&self, n: usize) -> usize {
        self.0
            .match_indices('/')
            .nth(n)
            .map_or(self.0.len(), |(i, _)| i)
    }

    /// The VFS path of an `fs` path: `/files/a.md` for `/fs/files/a.md`.
    pub fn vfs_path(&self) -> Option<&str> {
        (self.root() == Root::Fs).then(|| &self.0["/fs".len()..])
    }

    /// The VFS folder whose contents this path names ([`fs_contents`]).
    pub fn contents_of(&self) -> Option<&str> {
        self.vfs_path()?.strip_suffix('/')
    }

    /// The extension that owns an `ext` path.
    pub fn ext_owner(&self) -> Option<&str> {
        Some(self.ext_parts()?.0)
    }

    /// The segments below the extension of an `ext` path, decoded, without its address.
    pub fn ext_segments(&self) -> Option<Vec<String>> {
        decoded_segments(self.ext_parts()?.1)
    }

    /// The address of an addressed `ext` path ([`ext_net`]), as its `net` path.
    pub fn ext_address(&self) -> Option<ResourcePath> {
        let address = self.ext_parts()?.2?;
        Some(ResourcePath(format!("/net/{address}")))
    }

    /// An `ext` path's extension, its segments and its address, as written.
    fn ext_parts(&self) -> Option<(&str, &str, Option<&str>)> {
        let tail = self.0.strip_prefix("/ext/")?;
        let (name, rest) = tail.split_once('/')?;
        Some(match rest.split_once(EXT_NET) {
            Some((segments, address)) => (name, segments, address.strip_prefix('/')),
            None => (name, rest, None),
        })
    }

    /// The byte range of the host segment of a `net` or `http(s)` `/device/open` path.
    fn host_span(&self) -> Option<(usize, usize)> {
        let scheme_at = match self.root() {
            Root::Net => 2,
            Root::Device if self.0.starts_with("/device/open/http") => 3,
            _ => return None,
        };
        let start = self.segment_end(scheme_at - 1) + 1;
        let scheme = &self.0[start..self.segment_end(scheme_at)];
        if !matches!(scheme.split(':').next(), Some("http" | "https")) {
            return None;
        }
        let start = self.segment_end(scheme_at) + 1;
        Some((start, self.segment_end(scheme_at + 1)))
    }

    /// The host segment's span when it is a DNS name written reversed: not an IP literal, and not
    /// a trailing-dot host (written unreversed: `app.shop.` is not under `shop.app`, preflight H2).
    fn dns_host_span(&self) -> Option<(usize, usize)> {
        let (start, end) = self.host_span()?;
        let host = &self.0[start..end];
        let dns =
            !host.starts_with('[') && !host.ends_with('.') && host.parse::<Ipv4Addr>().is_err();
        dns.then_some((start, end))
    }

    /// The host of a `net` or `http(s)` `/device/open` path, un-reversed: `www.example.com`.
    pub fn display_host(&self) -> Option<String> {
        let (start, end) = self.host_span()?;
        Some(unreverse(&self.0[start..end]))
    }

    /// The origin of a `net` path as a URL writes it, `<scheme>://<host>[:<port>]`
    /// (`https://www.example.com`): what egress, saved keys and media refusals name.
    pub fn display_origin(&self) -> Option<String> {
        if self.root() != Root::Net {
            return None;
        }
        let host = self.display_host()?;
        let scheme = &self.0[self.segment_end(1) + 1..self.segment_end(2)];
        Some(match scheme.split_once(':') {
            Some((scheme, port)) => format!("{scheme}://{host}:{port}"),
            None => format!("{scheme}://{host}"),
        })
    }

    /// Whether the last segment is a DNS host segment with no trailing `/`: the "site and
    /// subdomains" form.
    pub fn is_domain_form(&self) -> bool {
        self.dns_host_span()
            .is_some_and(|(_, end)| end == self.0.len())
    }

    /// Every grant path that can cover this path by prefix ([`covers`]): the path itself and
    /// each prefix ending where the next character is `/` (with and without that `/`), or is `.`
    /// inside a DNS host segment.
    pub fn candidate_prefixes(&self) -> Vec<String> {
        let mut out = vec![self.0.clone()];
        for (i, _) in self.0.match_indices('/') {
            if i > 0 {
                out.push(self.0[..i].to_owned());
            }
            out.push(self.0[..=i].to_owned());
        }
        if let Some((start, end)) = self.dns_host_span() {
            for (i, _) in self.0[start..end].match_indices('.') {
                out.push(self.0[..start + i].to_owned());
            }
        }
        out.sort();
        out.dedup();
        out
    }
}

impl fmt::Display for ResourcePath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Whether a grant on `grant` with match `m` covers a request on `req` (design "Matching", B2);
/// the verbs are compared apart. Exact: the same path. Prefix: the same path, or `req` starts
/// with `grant` and `grant` ends with `/`, or the next character of `req` is `/`, or it is `.`
/// inside `req`'s DNS host segment (a label boundary; never in an IP literal or a trailing-dot
/// host, preflight H2). An `ext` path with an address is covered only by itself: what lets a
/// network request run names its address.
pub fn covers(grant: &ResourcePath, m: Match, req: &ResourcePath) -> bool {
    let (g, p) = (grant.as_str(), req.as_str());
    if g == p {
        return true;
    }
    if m == Match::Files && req.contents_of().is_some() {
        return false;
    }
    if m == Match::Exact || !p.starts_with(g) || req.ext_address().is_some() {
        return false;
    }
    if g.ends_with('/') {
        return true;
    }
    match p.as_bytes()[g.len()] {
        b'/' => true,
        b'.' => req
            .dns_host_span()
            .is_some_and(|(start, end)| start < g.len() && g.len() < end),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw(s: &str) -> ResourcePath {
        ResourcePath(s.to_owned())
    }

    /// `covers` itself, on grants no builder writes: an IP literal has no label boundary, and a
    /// trailing-dot host is not under the name it spells (H2).
    #[test]
    fn no_label_boundary_outside_dns_names() {
        let req = parse("/net/https/192.168.1.10/").unwrap();
        assert!(!covers(&raw("/net/https/192.168.1"), Match::Prefix, &req));
        assert!(!covers(&raw("/net/https/192.168.1.1"), Match::Prefix, &req));
        let v6 = parse("/net/http/[fe80::1]/").unwrap();
        assert!(!covers(&raw("/net/http/[fe80:"), Match::Prefix, &v6));
        let dotted = parse("/net/https/app.shop./x").unwrap();
        assert!(!covers(&raw("/net/https/app"), Match::Prefix, &dotted));
        assert!(!covers(&raw("/net/https/app.shop"), Match::Prefix, &dotted));
        // A `.` after the host segment is no boundary either.
        let page = parse("/net/https/com.example/a.b").unwrap();
        assert!(!covers(
            &raw("/net/https/com.example/a"),
            Match::Prefix,
            &page
        ));
    }
}
