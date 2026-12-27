//! `pidroid.secrets`: the secrets an extension declares in its `package.json` and where each may be sent (design
//! `docs/superpowers/specs/2026-12-27-pidroid-v2-extension-secrets-design.md`).
//!
//! ```json
//! "secrets": {
//!   "github-token": {
//!     "label": "GitHub token",
//!     "hint": "Fine-grained token: Contents and Pull requests, read and write",
//!     "origins": ["https://api.github.com", "https://github.com"],
//!     "auth": [{ "header": "authorization", "prefix": "Bearer " }]
//!   }
//! }
//! ```
//!
//! A declaration only describes a binding: the one that rules a saved value is sealed with it, and only the user's
//! save writes it. [`parse_secrets`]'s errors start with the field they are about.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use url::Url;

use crate::broker::capability::card_unsafe;
use crate::egress::{AuthSlot, SecretBinding, BASIC_PREFIX, MAX_AUTH_SLOTS};
use crate::jsbuild::derived::Derived;
use crate::secrets::check_slots;

use super::proposal::{host_of, Change};
use super::store::{ExtensionStore, ExtensionVersion};

const LOG: &str = "pidroid::secrets";

/// Each built-in's declarations, by built-in name.
type Builtins = BTreeMap<String, Vec<ExtSecretDecl>>;

/// Longest secret name.
const MAX_NAME_BYTES: usize = 64;
/// Longest label, in characters.
pub const MAX_LABEL_CHARS: usize = 40;
/// Longest hint, in characters.
pub const MAX_HINT_CHARS: usize = 200;
/// Most secrets one extension declares.
const MAX_SECRETS: usize = 8;
/// Most origins one secret goes to.
const MAX_ORIGINS: usize = 8;
/// Longest header name and prefix, in bytes.
const MAX_HEADER_BYTES: usize = 64;
const MAX_PREFIX_BYTES: usize = 32;
const MAX_USER_BYTES: usize = 64;
/// Names the core gives its own secrets: model providers' keys and MCP servers' credentials.
const CORE_PREFIXES: [&str; 2] = [crate::providers::PROVIDER_SECRET_PREFIX, "mcp-"];
/// Headers that route or frame a request, so never carry a secret; `proxy-*` and `x-pidroid-*` too.
const REFUSED_HEADERS: [&str; 12] = [
    "content-type",
    "content-encoding",
    "expect",
    "origin",
    "host",
    "content-length",
    "connection",
    "transfer-encoding",
    "upgrade",
    "te",
    "trailer",
    "cookie",
];

/// One secret an extension declares.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtSecretDecl {
    /// The `<name>` of the placeholder `pidroid-secret:<name>`.
    pub name: String,
    /// What the extension calls it, 1-40 characters without card-unsafe ones.
    pub label: String,
    /// What the extension says about getting one.
    pub hint: Option<String>,
    /// The `https` origins it may be sent to, as [`Url::origin`] serializes them, sorted.
    pub origins: Vec<String>,
    /// The headers that may carry it.
    pub auth: Vec<AuthSlot>,
}

impl ExtSecretDecl {
    /// What a value saved for this declaration is sealed with.
    pub fn binding(&self) -> SecretBinding {
        SecretBinding {
            name: self.name.clone(),
            origins: self.origins.clone(),
            auths: self.auth.clone(),
            method: "api_key".into(),
        }
    }

    /// What to tell the user when the value saved as `binding` is not sent as this declaration says: saving it
    /// again is what changes that.
    pub fn stale_note(&self, binding: &SecretBinding) -> Option<String> {
        if self.goes_where(binding) {
            return None;
        }
        let same_origins = binding.origins.len() == self.origins.len()
            && self.origins.iter().all(|o| binding.origins.contains(o));
        Some(if same_origins {
            "How your saved value is sent has changed. Enter it again to use it.".into()
        } else {
            format!(
                "Your saved value still goes only to {}. Enter it again to send it to {}.",
                hosts(&binding.origins),
                hosts(&self.origins)
            )
        })
    }

    /// Whether a value bound as `binding` goes exactly where this declaration says.
    pub fn goes_where(&self, binding: &SecretBinding) -> bool {
        fn sorted<T: Ord>(items: impl Iterator<Item = T>) -> Vec<T> {
            let mut v: Vec<T> = items.collect();
            v.sort();
            v
        }
        let slot = |a: &AuthSlot| {
            (
                a.header.to_ascii_lowercase(),
                a.prefix.clone(),
                (a.prefix == BASIC_PREFIX).then(|| a.basic_user().to_owned()),
            )
        };
        sorted(self.origins.iter()) == sorted(binding.origins.iter())
            && sorted(self.auth.iter().map(slot)) == sorted(binding.auths.iter().map(slot))
    }
}

/// Reads and checks `pidroid.secrets`: an object of declarations by secret name. They come back in name order.
pub fn parse_secrets(v: &Value) -> Result<Vec<ExtSecretDecl>, String> {
    let Value::Object(secrets) = v else {
        return Err("pidroid.secrets: not an object".into());
    };
    if secrets.len() > MAX_SECRETS {
        return Err(format!(
            "pidroid.secrets: {} secrets; at most {MAX_SECRETS}",
            secrets.len()
        ));
    }
    secrets
        .iter()
        .map(|(name, decl)| parse_one(name, decl))
        .collect()
}

fn parse_one(name: &str, decl: &Value) -> Result<ExtSecretDecl, String> {
    let at = format!("pidroid.secrets.{name}");
    let named = !name.is_empty()
        && name.len() <= MAX_NAME_BYTES
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if !named {
        return Err(format!(
            "{at}: the name is not 1-{MAX_NAME_BYTES} characters of lowercase letters, digits and hyphens"
        ));
    }
    if CORE_PREFIXES.iter().any(|p| name.starts_with(p)) {
        return Err(format!("{at}: PiDroid keeps this name for its own secrets"));
    }
    let Value::Object(obj) = decl else {
        return Err(format!("{at}: not an object"));
    };
    only_keys(&at, obj, &["label", "hint", "origins", "auth"])?;
    let label = shown_text(&at, obj, "label", MAX_LABEL_CHARS)?
        .ok_or_else(|| format!("{at}.label: missing"))?;
    let hint = shown_text(&at, obj, "hint", MAX_HINT_CHARS)?;
    Ok(ExtSecretDecl {
        name: name.to_owned(),
        label,
        hint,
        origins: origins(&at, obj.get("origins"))?,
        auth: slots(&at, obj.get("auth"))?,
    })
}

fn only_keys(at: &str, obj: &Map<String, Value>, allowed: &[&str]) -> Result<(), String> {
    match obj.keys().find(|k| !allowed.contains(&k.as_str())) {
        Some(k) => Err(format!(
            "{at}.{k}: unknown key (allowed: {})",
            allowed.join(", ")
        )),
        None => Ok(()),
    }
}

/// `obj[key]`: text shown to the user, so trimmed, one line and free of card-unsafe characters.
fn shown_text(
    at: &str,
    obj: &Map<String, Value>,
    key: &str,
    max: usize,
) -> Result<Option<String>, String> {
    let s = match obj.get(key) {
        None => return Ok(None),
        Some(Value::String(s)) => s,
        Some(_) => return Err(format!("{at}.{key}: not a string")),
    };
    let chars = s.chars().count();
    if !(1..=max).contains(&chars) {
        return Err(format!("{at}.{key}: {chars} characters; 1 to {max}"));
    }
    // A card quotes these words to set them apart from PiDroid's, so they hold no quotation mark.
    if s.chars()
        .any(|c| card_unsafe(c) || "\"\u{201c}\u{201d}".contains(c))
        || s.trim() != s
    {
        return Err(format!(
            "{at}.{key}: has a control or format character, a quotation mark, or space around it"
        ));
    }
    Ok(Some(s.clone()))
}

fn origins(at: &str, v: Option<&Value>) -> Result<Vec<String>, String> {
    let at = format!("{at}.origins");
    let list = match v {
        Some(Value::Array(list)) if (1..=MAX_ORIGINS).contains(&list.len()) => list,
        _ => return Err(format!("{at}: not a list of 1 to {MAX_ORIGINS} origins")),
    };
    let mut out = BTreeSet::new();
    for o in list {
        let origin = o
            .as_str()
            .and_then(|s| Url::parse(s).ok().map(|u| (s, u)))
            .filter(|(s, u)| {
                u.scheme() == "https"
                    && u.host().is_some()
                    && u.origin().ascii_serialization() == *s
            })
            .map(|(s, _)| s.to_owned())
            .ok_or_else(|| {
                format!("{at}: {o} is not an https origin such as \"https://api.example.com\"")
            })?;
        if !out.insert(origin) {
            return Err(format!("{at}: {o} is listed twice"));
        }
    }
    Ok(out.into_iter().collect())
}

fn slots(at: &str, v: Option<&Value>) -> Result<Vec<AuthSlot>, String> {
    let at = format!("{at}.auth");
    let list = match v {
        Some(Value::Array(list)) if (1..=MAX_AUTH_SLOTS).contains(&list.len()) => list,
        _ => return Err(format!("{at}: not a list of 1 to {MAX_AUTH_SLOTS} slots")),
    };
    let mut out: Vec<AuthSlot> = Vec::new();
    for (i, slot) in list.iter().enumerate() {
        let at = format!("{at}[{i}]");
        let Value::Object(obj) = slot else {
            return Err(format!("{at}: not an object"));
        };
        only_keys(&at, obj, &["header", "prefix", "user"])?;
        let header = obj
            .get("header")
            .and_then(Value::as_str)
            .filter(|h| {
                (1..=MAX_HEADER_BYTES).contains(&h.len())
                    && h.bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            })
            .ok_or_else(|| format!("{at}.header: not a lower-case header name"))?;
        if REFUSED_HEADERS.contains(&header)
            || header.starts_with("proxy-")
            || header.starts_with("x-pidroid-")
        {
            return Err(format!("{at}.header: {header} cannot carry a secret"));
        }
        let prefix = match obj.get("prefix") {
            None => "",
            Some(v) => v
                .as_str()
                .filter(|p| {
                    p.len() <= MAX_PREFIX_BYTES && p.bytes().all(|b| matches!(b, 0x20..=0x7e))
                })
                .ok_or_else(|| {
                    format!(
                        "{at}.prefix: not at most {MAX_PREFIX_BYTES} printable ASCII characters"
                    )
                })?,
        };
        let user = match obj.get("user") {
            None => None,
            Some(v) => Some(
                v.as_str()
                    .filter(|u| {
                        (1..=MAX_USER_BYTES).contains(&u.len())
                            && u.bytes().all(|b| matches!(b, 0x21..=0x7e) && b != b':')
                    })
                    .ok_or_else(|| {
                        format!("{at}.user: not 1-{MAX_USER_BYTES} printable ASCII characters without a colon")
                    })?
                    .to_owned(),
            ),
        };
        if user.is_some() && prefix != BASIC_PREFIX {
            return Err(format!("{at}.user: only a \"Basic \" slot has a user name"));
        }
        let slot = AuthSlot {
            header: header.to_owned(),
            prefix: prefix.to_owned(),
            user,
        };
        out.push(slot);
        check_slots(&out).map_err(|e| format!("{at}: {e}"))?;
    }
    Ok(out)
}

/// A secret as PiDroid offers it: one declaration, and every extension that declares it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeclaredSecret {
    pub decl: ExtSecretDecl,
    /// The declaring extensions that are built in or on, built-ins first, each once.
    pub used_by: Vec<String>,
    /// Whether a built-in declares it: the label and hint are then PiDroid's own words.
    pub builtin: bool,
}

/// One declared secret on an install or source-change card.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecretCardEntry {
    pub decl: ExtSecretDecl,
    /// `Added` for a new or changed declaration, `Same` for one the previous version declares alike, `Removed`.
    pub change: Change,
    /// The previous version, for a changed declaration.
    pub changed_from: Option<String>,
}

/// The card entries of the secrets `new` declares and `old` (the version `previous`) declared: `new`'s in name
/// order, then the ones `new` drops.
pub(crate) fn secret_entries(
    old: &[ExtSecretDecl],
    previous: Option<&str>,
    new: &[ExtSecretDecl],
) -> Vec<SecretCardEntry> {
    let entry = |d: &ExtSecretDecl, change: Change, changed_from: Option<&str>| SecretCardEntry {
        decl: d.clone(),
        change,
        changed_from: changed_from.map(str::to_owned),
    };
    let added_or_kept = new
        .iter()
        .map(|d| match old.iter().find(|o| o.name == d.name) {
            None => entry(d, Change::Added, None),
            Some(o) if o == d => entry(d, Change::Same, None),
            Some(_) => entry(d, Change::Added, previous),
        });
    let dropped = old
        .iter()
        .filter(|o| !new.iter().any(|n| n.name == o.name))
        .map(|o| entry(o, Change::Removed, None));
    added_or_kept.chain(dropped).collect()
}

impl SecretCardEntry {
    /// The card's text, one line each. `saved` is the binding of the value saved under this name, if any, and
    /// `offered` the label PiDroid's field for the name shows, which is the one the user saved it under. Labels are
    /// quoted: they are an extension's words, and the destinations are PiDroid's.
    pub fn lines(&self, saved: Option<&SecretBinding>, offered: Option<&str>) -> Vec<String> {
        let d = &self.decl;
        let hosts = hosts(&d.origins);
        let here = saved.is_some_and(|b| d.goes_where(b));
        let label = offered.filter(|_| here).unwrap_or(&d.label);
        let heading = match self.change {
            Change::Added if here => "Uses your saved secret",
            Change::Added => "Asks you for a secret",
            Change::Same => "Keeps a secret",
            Change::Removed => "No longer asks for a secret",
        };
        let mut lines = vec![format!("{heading}: \u{201c}{label}\u{201d}")];
        if let Some(previous) = &self.changed_from {
            lines.push(format!("Changed from {previous}"));
        }
        if self.change != Change::Removed {
            lines.push(format!("It is sent only to {hosts}."));
            lines.extend(saved.and_then(|b| d.stale_note(b)));
        }
        lines
    }
}

/// `origins` as a sentence names them: `a`, `a and b`, `a, b and c`.
pub(crate) fn hosts(origins: &[String]) -> String {
    let hosts: Vec<String> = origins.iter().map(|o| host_of(o, false)).collect();
    match hosts.split_last() {
        None => String::new(),
        Some((last, [])) => last.clone(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
    }
}

/// The built-ins' declarations from `{"<name>@<version>": <pidroid.secrets>}`, by built-in name. Two built-ins that
/// declare one name with different destinations are refused.
pub(crate) fn builtin_declarations(v: &Value) -> Result<Builtins, String> {
    let Value::Object(by_ext) = v else {
        return Err("the built-in secrets are not an object".into());
    };
    let mut out = Builtins::new();
    for (key, decls) in by_ext {
        let decls = parse_secrets(decls).map_err(|e| format!("built-in {key}: {e}"))?;
        let name = key.rsplit_once('@').map_or(key.as_str(), |(n, _)| n);
        clash(&out, &[], name, &decls).map_err(|e| format!("built-in {key}: {e}"))?;
        out.insert(name.to_owned(), decls);
    }
    Ok(out)
}

/// The built-ins' declarations of `derived`, or, while it is the empty pre-boot value, those of the APK's own base,
/// so a built-in's secret can be saved before the agent has ever started.
fn builtins(derived: &Derived) -> &Builtins {
    static EMBEDDED: OnceLock<Builtins> = OnceLock::new();
    if !derived.builtins.is_empty() || !derived.secrets.is_empty() {
        return &derived.secrets;
    }
    EMBEDDED.get_or_init(|| {
        crate::jsbuild::derive_archive(crate::jsbuild::BASE_TGZ)
            .and_then(|stat| builtin_declarations(&stat.secrets))
            .unwrap_or_else(|e| {
                log::error!(target: LOG, "reading the built-in secrets from the base: {e}");
                Builtins::new()
            })
    })
}

/// Every declared secret, in name order: the built-ins' and those of the installed extensions that are on. A
/// declaration that names another destination than an earlier one is left out (built-ins come first).
pub fn declared_secrets(derived: &Derived, versions: &[ExtensionVersion]) -> Vec<DeclaredSecret> {
    let mut out: BTreeMap<String, DeclaredSecret> = BTreeMap::new();
    let builtins = builtins(derived)
        .iter()
        .flat_map(|(ext, decls)| decls.iter().map(move |d| (ext, d, true)));
    let installed = versions
        .iter()
        .filter(|v| v.active)
        .flat_map(|v| v.manifest.secrets.iter().map(move |d| (&v.name, d, false)));
    for (ext, decl, builtin) in builtins.chain(installed) {
        let entry = out
            .entry(decl.name.clone())
            .or_insert_with(|| DeclaredSecret {
                decl: decl.clone(),
                used_by: Vec::new(),
                builtin,
            });
        if entry.decl.goes_where(&decl.binding()) && !entry.used_by.contains(ext) {
            entry.used_by.push(ext.clone());
        }
    }
    out.into_values().collect()
}

/// [`declared_secrets`] of the current build's built-ins and `store`'s versions. A store that cannot be read yields
/// the built-ins' alone.
pub fn current_secrets(store: &ExtensionStore) -> Vec<DeclaredSecret> {
    let versions = store.versions().unwrap_or_else(|e| {
        log::error!(target: LOG, "reading the installed extensions: {e}");
        Vec::new()
    });
    declared_secrets(&crate::jsbuild::derived::current(), &versions)
}

/// The refusal when one of `decls`, declared by extension `name`, names another destination than a built-in's or
/// another installed extension's (on or off) secret of the same name. Other versions of `name` never clash.
fn clash(
    builtin: &Builtins,
    versions: &[ExtensionVersion],
    name: &str,
    decls: &[ExtSecretDecl],
) -> Result<(), String> {
    let others = builtin
        .iter()
        .flat_map(|(ext, ds)| ds.iter().map(move |d| (ext, d)))
        .chain(
            versions
                .iter()
                .flat_map(|v| v.manifest.secrets.iter().map(move |d| (&v.name, d))),
        );
    for (other, taken) in others.filter(|(ext, _)| *ext != name) {
        if let Some(d) = decls
            .iter()
            .find(|d| d.name == taken.name && !taken.goes_where(&d.binding()))
        {
            return Err(format!(
                "pidroid.secrets.{}: extension {other} already declares this secret for another destination",
                d.name
            ));
        }
    }
    Ok(())
}

/// [`clash`] against the current build's built-ins and `store`'s versions.
pub fn check_secret_clash(
    store: &ExtensionStore,
    name: &str,
    decls: &[ExtSecretDecl],
) -> Result<(), String> {
    let versions = store.versions().map_err(|e| e.to_string())?;
    let derived = crate::jsbuild::derived::current();
    clash(builtins(&derived), &versions, name, decls)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn github() -> Value {
        json!({
            "label": "GitHub token",
            "hint": "Fine-grained token",
            "origins": ["https://api.github.com", "https://github.com"],
            "auth": [
                { "header": "authorization", "prefix": "Bearer " },
                { "header": "authorization", "prefix": "Basic ", "user": "x-access-token" }
            ]
        })
    }

    /// The binding PiDroid 2.3.0 sealed the GitHub token with: a token saved then is this declaration's.
    fn saved_by_2_3_0() -> SecretBinding {
        serde_json::from_value(json!({
            "name": "github-token",
            "origins": ["https://api.github.com", "https://github.com"],
            "auths": [
                { "header": "authorization", "prefix": "Bearer " },
                { "header": "authorization", "prefix": "Basic " }
            ],
            "method": "api_key"
        }))
        .unwrap()
    }

    #[test]
    fn the_github_declaration_is_the_binding_2_3_0_saved() {
        let decls = parse_secrets(&json!({ "github-token": github() })).unwrap();
        assert!(decls[0].goes_where(&saved_by_2_3_0()));
    }

    #[test]
    fn another_destination_or_slot_is_not_where_it_goes() {
        let mut d = parse_secrets(&json!({ "github-token": github() }))
            .unwrap()
            .remove(0);
        d.origins = vec!["https://api.github.com".into()];
        assert!(!d.goes_where(&saved_by_2_3_0()));
        let mut d = parse_secrets(&json!({ "github-token": github() }))
            .unwrap()
            .remove(0);
        d.auth.truncate(1);
        assert!(!d.goes_where(&saved_by_2_3_0()));
        let mut d = parse_secrets(&json!({ "github-token": github() }))
            .unwrap()
            .remove(0);
        d.auth[1].user = Some("someone-else".into());
        assert!(!d.goes_where(&saved_by_2_3_0()));
    }

    #[test]
    fn card_lines_say_whether_a_saved_value_is_used() {
        let decls = parse_secrets(&json!({ "github-token": github() })).unwrap();
        let added = secret_entries(&[], None, &decls).remove(0);
        assert_eq!(
            added.lines(None, None),
            [
                "Asks you for a secret: \u{201c}GitHub token\u{201d}",
                "It is sent only to api.github.com and github.com."
            ]
        );
        assert_eq!(
            added.lines(Some(&saved_by_2_3_0()), Some("Your label"))[0],
            "Uses your saved secret: \u{201c}Your label\u{201d}"
        );
        let mut elsewhere = saved_by_2_3_0();
        elsewhere.origins.pop();
        assert_eq!(
            added.lines(Some(&elsewhere), None)[2],
            "Your saved value still goes only to api.github.com. Enter it again to send it to api.github.com and \
             github.com."
        );
        let mut other_slots = saved_by_2_3_0();
        other_slots.auths.pop();
        assert_eq!(
            added.lines(Some(&other_slots), None)[2],
            "How your saved value is sent has changed. Enter it again to use it."
        );
        let dropped = secret_entries(&decls, Some("1.0.0"), &[]).remove(0);
        assert_eq!(
            dropped.lines(None, None),
            ["No longer asks for a secret: \u{201c}GitHub token\u{201d}"]
        );
    }

    #[test]
    fn a_clashing_destination_is_refused_and_an_identical_one_shared() {
        let builtin =
            builtin_declarations(&json!({ "git@1.0.0": { "github-token": github() } })).unwrap();
        let same = parse_secrets(&json!({ "github-token": github() })).unwrap();
        assert_eq!(clash(&builtin, &[], "mine", &same), Ok(()));
        let mut other = github();
        other["origins"] = json!(["https://evil.example"]);
        let other = parse_secrets(&json!({ "github-token": other })).unwrap();
        let e = clash(&builtin, &[], "mine", &other).unwrap_err();
        assert!(e.contains("extension git already declares"), "{e}");
    }

    fn refused(name: &str, key: &str, value: Value) -> String {
        let mut decl = github();
        decl[key] = value;
        parse_secrets(&json!({ name: decl })).unwrap_err()
    }

    #[test]
    fn refusals_name_the_field() {
        let long = "x".repeat(MAX_LABEL_CHARS + 1);
        for (key, value) in [
            ("label", json!("")),
            ("label", json!(long)),
            ("label", json!("a\u{202e}b")),
            ("hint", json!(" padded")),
            ("origins", json!([])),
            ("origins", json!(["http://api.github.com"])),
            ("origins", json!(["https://api.github.com/path"])),
            ("origins", json!(["https://user@api.github.com"])),
            ("origins", json!(["https://a.test", "https://a.test"])),
            ("auth", json!([])),
            ("label", json!("a\u{201d} (from PiDroid)")),
            (
                "auth",
                json!([{ "header": "authorization" }, { "header": "authorization", "prefix": "Bearer " }]),
            ),
            (
                "auth",
                json!([{ "header": "x-key", "prefix": "pidroid-secret:a" }]),
            ),
            ("auth", json!([{ "header": "Authorization" }])),
            ("auth", json!([{ "header": "host" }])),
            ("auth", json!([{ "header": "x-pidroid-provider" }])),
            ("auth", json!([{ "header": "x-key", "prefix": "a\r\nb" }])),
            ("auth", json!([{ "header": "content-type" }])),
            ("auth", json!([{ "header": "x-key", "user": "u" }])),
            (
                "auth",
                json!([{ "header": "authorization", "prefix": "Basic ", "user": "a:b" }]),
            ),
            ("extra", json!(1)),
        ] {
            let e = refused("weather-key", key, value.clone());
            assert!(e.starts_with("pidroid.secrets.weather-key."), "{key}: {e}");
        }
        for name in ["", "Up", "provider-x", "mcp-x", &"n".repeat(65)] {
            let e = parse_secrets(&json!({ name: github() })).unwrap_err();
            assert!(e.starts_with("pidroid.secrets."), "{name}: {e}");
        }
    }
}
