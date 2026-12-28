//! What the broker decides with besides grants (spec §6.3, §7.3; Phase 6 P2): the default
//! modes ([`default_mode`], by family root and verb), their configuration ([`Defaults`]), the
//! saved-key lookup of `net` cards ([`KeyNoteLookup`]), the VFS mounts and file accesses, and the
//! text rules shared by requests and cards ([`card_unsafe`], [`is_identifier`],
//! [`parse_http_url`], [`compact_json`]). Requests are
//! [`super::request::Request`]s; their card text is [`super::card`]'s.

use std::fmt;
use std::sync::{Arc, RwLock};

use super::path::{Root, Verb};
use super::request::Request;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Mount {
    Files,
    Inbox,
    Workspace,
    Extensions,
    /// The user's picked document trees (spec §7.4), served by a
    /// [`SharedFs`](crate::vfs::SharedFs) provider; nothing of it is on disk under `<data>`.
    Shared,
    /// The bundled docs, examples, skills and package sources, unpacked from the core's
    /// embedded archive ([`crate::resources`]); read-only.
    Resources,
}

impl Mount {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Files => "/files",
            Self::Inbox => "/inbox",
            Self::Workspace => "/workspace",
            Self::Extensions => "/extensions",
            Self::Shared => "/shared",
            Self::Resources => "/resources",
        }
    }

    pub(crate) fn parse(s: &str) -> Option<Self> {
        [
            Self::Files,
            Self::Inbox,
            Self::Workspace,
            Self::Extensions,
            Self::Shared,
            Self::Resources,
        ]
        .into_iter()
        .find(|m| m.as_str() == s)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FsOp {
    Read,
    Write,
}

impl FsOp {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Write => "write",
        }
    }

    /// The verb of a request for this op.
    pub fn verb(self) -> Verb {
        match self {
            Self::Read => Verb::Read,
            Self::Write => Verb::Write,
        }
    }
}

#[derive(Debug, thiserror::Error)]
#[error("invalid capability: {0}")]
pub struct CapabilityParseError(pub String);

fn err(msg: impl Into<String>) -> CapabilityParseError {
    CapabilityParseError(msg.into())
}

/// The rule for secret names, model providers and MCP server and tool names:
/// 1–128 bytes of `[A-Za-z0-9._-]`. It keeps capability strings unambiguous (no `:` or `/`).
pub(crate) fn is_identifier(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// Whether the trusted approval card must not show `c`: a control character (Cc), a Unicode
/// format character (Cf: bidi overrides, zero-width characters, …) or a line or paragraph
/// separator (Zl, Zp). Each could make the card read differently from what it holds.
pub fn card_unsafe(c: char) -> bool {
    use unicode_general_category::{get_general_category, GeneralCategory as G};
    c.is_control()
        || matches!(
            get_general_category(c),
            G::Format | G::LineSeparator | G::ParagraphSeparator
        )
}

/// Refuses [card-unsafe](card_unsafe) characters: the URL parser would silently drop some
/// (tab, newline), and values reach the trusted card text.
fn no_card_unsafe_chars<'a>(what: &str, s: &'a str) -> Result<&'a str, CapabilityParseError> {
    if s.chars().any(card_unsafe) {
        Err(err(format!(
            "{what} {s:?} contains a control or format character"
        )))
    } else {
        Ok(s)
    }
}

/// Parses an `http`/`https` URL without credentials or a trailing-dot host.
pub(crate) fn parse_http_url(what: &str, s: &str) -> Result<url::Url, CapabilityParseError> {
    let bad = |why: &str| err(format!("{what} {s:?} {why}"));
    let url = url::Url::parse(no_card_unsafe_chars(what, s)?).map_err(|e| bad(&e.to_string()))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(bad("is not http(s)"));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(bad("has credentials"));
    }
    if url.host_str().is_none_or(|h| h.ends_with('.')) {
        return Err(bad("has no host or a trailing-dot host"));
    }
    Ok(url)
}

/// JSON text `s` without the whitespace between its tokens: the strings, numbers and escapes
/// as written (no value is parsed). `s` is valid JSON.
pub(crate) fn compact_json(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let (mut in_string, mut escaped) = (false, false);
    for c in s.chars() {
        if in_string {
            out.push(c);
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_string = false;
            }
        } else if !matches!(c, ' ' | '\t' | '\n' | '\r') {
            if c == '"' {
                in_string = true;
            }
            out.push(c);
        }
    }
    out
}

/// How a capability is decided when no grant applies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Allow,
    Ask,
    Deny,
}

/// The configuration the default modes depend on.
#[derive(Debug, Default)]
pub struct Defaults {
    /// The usable model providers; `model:<provider>` is allowed for these only. Replaced whole
    /// ([`Broker::set_model_providers`](super::Broker::set_model_providers)), so a check sees
    /// the old list or the new one, never half of a change (C19).
    pub model_providers: RwLock<Arc<Vec<String>>>,
    /// `(server, tool)` pairs whose server annotates the tool read-only, set at run time
    /// ([`Broker::set_mcp_read_only`](super::Broker::set_mcp_read_only)) and read per check.
    pub read_only_mcp_tools: RwLock<Vec<(String, String)>>,
    /// Origin → the saved keys requests to it can use, for a `net` card (spec C22); set at run
    /// time ([`Broker::set_key_notes`](super::Broker::set_key_notes)).
    pub key_notes: KeyNoteLookup,
}

impl Defaults {
    /// The model providers now.
    pub fn model_providers(&self) -> Arc<Vec<String>> {
        self.model_providers
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
}

/// Origin → the names of the saved keys requests to it can use (spec C22): names only, never a
/// value. `Agent::start` installs one over the live egress bindings
/// ([`crate::egress::key_note_names`]).
pub type KeyNotes = Arc<dyn Fn(&str) -> Vec<String> + Send + Sync>;

/// The broker's [`KeyNotes`]; until one is set, every origin has none.
#[derive(Default)]
pub struct KeyNoteLookup(RwLock<Option<KeyNotes>>);

impl fmt::Debug for KeyNoteLookup {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("KeyNoteLookup")
    }
}

impl super::Broker {
    /// Replaces the lookup a `net` card's [`PendingApproval::uses_keys`] is read from when the
    /// card is filed.
    ///
    /// [`PendingApproval::uses_keys`]: super::PendingApproval::uses_keys
    pub fn set_key_notes(&self, f: KeyNotes) {
        *self
            .defaults
            .key_notes
            .0
            .write()
            .unwrap_or_else(|e| e.into_inner()) = Some(f);
    }

    /// The saved keys a card for `req` names: the lookup of a `net` request's origin; none for
    /// any other root.
    pub(super) fn uses_keys(&self, req: &Request) -> Vec<String> {
        let address = req.path().ext_address();
        let Some(origin) = address.as_ref().unwrap_or(req.path()).display_origin() else {
            return Vec::new();
        };
        let lookup = self
            .defaults
            .key_notes
            .0
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        lookup.map(|f| f(&origin)).unwrap_or_default()
    }
}

/// The default of an `fs` request with `verb` on `mount` (the design's namespace table).
/// `/extensions` read: every installed version, read only (plan 2d Task 7, owner answer 10); only
/// the trusted install flow writes there.
pub(crate) fn fs_default(mount: Mount, verb: Verb) -> Mode {
    use Mode::*;
    match (mount, verb) {
        (Mount::Workspace, Verb::Read | Verb::Write)
        | (Mount::Files, Verb::Read)
        | (Mount::Inbox, Verb::Read)
        | (Mount::Resources, Verb::Read)
        | (Mount::Extensions, Verb::Read) => Allow,
        (Mount::Files, Verb::Write) | (Mount::Shared, Verb::Read | Verb::Write) => Ask,
        _ => Deny,
    }
}

/// The default mode of `req` when no grant applies (the design's namespace table, by family
/// root and verb): `fs` per mount and verb ([`fs_default`]); `net` ask; `mcp` ask, or allow for
/// a tool its server annotates read-only while that opt-in holds; `model` allow for a provider
/// with a route, else deny; `ui` allow; `schedules` ask; `device` the source's declared default.
pub fn default_mode(req: &Request, d: &Defaults) -> Mode {
    let path = req.path();
    let segs: Vec<&str> = path.as_str()[1..].split('/').collect();
    match path.root() {
        Root::Fs => {
            let mount = Mount::parse(&format!("/{}", segs.get(1).unwrap_or(&"")));
            mount.map_or(Mode::Deny, |m| fs_default(m, req.verb()))
        }
        Root::Net => Mode::Ask,
        Root::Mcp => {
            let (server, tool) = (segs.get(1).copied(), segs.get(2).copied());
            let read_only = d
                .read_only_mcp_tools
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .iter()
                .any(|(s, t)| Some(s.as_str()) == server && Some(t.as_str()) == tool);
            if read_only {
                Mode::Allow
            } else {
                Mode::Ask
            }
        }
        Root::Model => {
            let provider = segs.get(1).copied().unwrap_or_default();
            if d.model_providers().iter().any(|p| p == provider) {
                Mode::Allow
            } else {
                Mode::Deny
            }
        }
        Root::Ui => Mode::Allow,
        Root::Schedules | Root::Ext => Mode::Ask,
        Root::Device => crate::device::decl::sources()
            .get(path.family_root().as_str())
            .map_or(Mode::Deny, |s| s.default_mode),
    }
}

/// The card shows an MCP call's `arguments` cut after this many characters, with
/// `… (<n> characters)` after them ([`card_arguments`]).
pub const CARD_ARGUMENTS_CHARS: usize = 2000;

/// An MCP call's arguments as its card shows them (W3 C4): their source text `args_text`,
/// compacted without parsing a value ([`compact_json`]: an integer no `f64` holds shows as
/// written, an escape as written), [card-unsafe](card_unsafe) characters replaced by U+FFFD,
/// and past [`CARD_ARGUMENTS_CHARS`] cut there, with `… (<n> characters)` after it (as a
/// device text, [`crate::device`]).
pub fn card_arguments(args_text: &str) -> String {
    let json = compact_json(args_text);
    let shown = |c: char| if card_unsafe(c) { '\u{FFFD}' } else { c };
    let n = json.chars().count();
    let mut out: String = json.chars().take(CARD_ARGUMENTS_CHARS).map(shown).collect();
    if n > CARD_ARGUMENTS_CHARS {
        out.push_str(&format!("… ({n} characters)"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_json_keeps_strings_and_numbers() {
        let spaced = "{ \"a b\" : [ 1 ,\n 1000000000000000000000000000001 ] ,\t\
                      \"c\":\"x\\\" y\\\\\" }";
        assert_eq!(
            compact_json(spaced),
            "{\"a b\":[1,1000000000000000000000000000001],\"c\":\"x\\\" y\\\\\"}"
        );
    }
}
