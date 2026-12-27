//! `pidroid.providers`: the model providers an extension declares in its `package.json`
//! (design `docs/superpowers/specs/2026-12-14-pidroid-v2-extension-providers-design.md`,
//! "Manifest: `pidroid.providers`").
//!
//! ```json
//! "providers": {
//!   "ext-tinfoil": {
//!     "name": "Tinfoil",
//!     "keyHint": "Create a key at tinfoil.sh",
//!     "key": { "origins": ["https://inference.tinfoil.sh"], "header": "authorization", "prefix": "Bearer " },
//!     "origins": [
//!       { "origin": "https://inference.tinfoil.sh" },
//!       { "origin": "https://kdsintf.amd.com", "methods": ["GET"] }
//!     ]
//!   }
//! }
//! ```
//!
//! [`parse_providers`] checks the shape and every value; its errors start with the field they
//! are about (`pidroid.providers.ext-tinfoil.origins[1].methods: …`). A declaration yields the
//! provider's key binding ([`ExtProviderDecl::binding`]) and one model route per origin
//! ([`ExtProviderDecl::routes`]), with the rules custom providers' routes follow. Clashes
//! between extensions need the store and are not checked here.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use url::Url;

use crate::broker::capability::card_unsafe;
use crate::egress::routes::ModelRoute;
use crate::egress::{origin_of, AuthSlot, SecretBinding};
use crate::providers::custom::CUSTOM_ID_PREFIX;

/// The prefix of every extension provider's id.
pub const EXT_ID_PREFIX: &str = "ext-";
/// Longest id after [`EXT_ID_PREFIX`].
const MAX_ID_SUFFIX: usize = 32;
/// Longest display name, in characters.
pub const MAX_NAME_CHARS: usize = 40;
/// Longest key hint, in characters.
pub const MAX_KEY_HINT_CHARS: usize = 120;
/// Longest `pathPrefix`, in bytes.
const MAX_PATH_PREFIX_BYTES: usize = 256;
/// The methods a route may be limited to.
const METHODS: [&str; 6] = ["GET", "HEAD", "POST", "PUT", "PATCH", "DELETE"];
/// The key slots a provider may use (the header presets of `secrets/presets.rs`):
/// `(header, prefix)`.
const KEY_SLOTS: [(&str, &str); 3] = [
    ("authorization", "Bearer "),
    ("x-api-key", ""),
    ("x-goog-api-key", ""),
];

/// One model provider an extension declares.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtProviderDecl {
    /// `ext-` and 1-32 of `[a-z0-9-]`: the pi-ai provider id.
    pub id: String,
    /// The display name, 1-40 characters without card-unsafe ones.
    pub name: String,
    /// What to tell the user about getting a key, card-unsafe characters replaced.
    pub key_hint: Option<String>,
    /// Where the key goes; `None`: the provider takes no key.
    pub key: Option<ExtKey>,
    /// Every origin the provider may reach, one route each.
    pub origins: Vec<ExtOrigin>,
    /// Origins the provider's key may go to that are not model routes (a tool's server, for
    /// example): no route, no model budget. Requests to them are ordinary `net` requests, so
    /// they are asked about and audited like any other.
    #[serde(default)]
    pub tool_origins: Vec<String>,
}

/// Where a provider's key may go, and in which header.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtKey {
    /// The origins (at least one, as [`Url::origin`] serializes them), each also one of the provider's
    /// `origins` or `tool_origins`.
    pub origins: Vec<String>,
    /// One of the presets' headers (`authorization`, `x-api-key`, `x-goog-api-key`).
    pub header: String,
    /// The text before the key in the header, the preset's.
    pub prefix: String,
}

/// One origin a provider may reach without a `net:` card.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtOrigin {
    /// `scheme://host[:port]` as [`Url::origin`] serializes it; plain `http` needs
    /// `local_network`.
    pub origin: String,
    /// `None`: any path. Else it starts and ends with `/`.
    pub path_prefix: Option<String>,
    /// `None`: any method. Else a non-empty list of distinct upper-case methods.
    pub methods: Option<Vec<String>>,
    /// The route may reach a private, loopback or link-local address.
    pub local_network: bool,
}

impl ExtProviderDecl {
    /// Where the provider's key may go: the secret `provider-<id>`, toward `key.origins`, in the
    /// declared slot. `None` for a provider without a key.
    pub fn binding(&self) -> Option<SecretBinding> {
        let key = self.key.as_ref()?;
        Some(SecretBinding {
            name: crate::providers::secret_name(&self.id),
            origins: key.origins.clone(),
            auths: vec![AuthSlot {
                user: None,
                header: key.header.clone(),
                prefix: key.prefix.clone(),
            }],
            method: "api_key".into(),
        })
    }

    /// Whether the key may be stored for the local network: every key origin is a declared
    /// origin with `local_network`. A key origin on the public internet makes it false.
    pub fn key_origins_local(&self) -> bool {
        self.key.as_ref().is_some_and(|k| {
            k.origins.iter().all(|o| {
                self.origins
                    .iter()
                    .any(|d| &d.origin == o && d.local_network)
            })
        })
    }

    /// Where the provider may be reached: one model route per declared origin, in order, then one
    /// tool route per tool origin.
    pub fn routes(&self) -> Vec<ModelRoute> {
        let tools = self.tool_origins.iter().map(|o| ModelRoute {
            provider: self.id.clone(),
            origin: o.clone(),
            path_prefix: None,
            methods: None,
            local_network: false,
            tool: true,
        });
        self.origins
            .iter()
            .map(|o| ModelRoute {
                tool: false,
                provider: self.id.clone(),
                origin: o.origin.clone(),
                path_prefix: o.path_prefix.clone(),
                methods: o.methods.clone(),
                local_network: o.local_network,
            })
            .chain(tools)
            .collect()
    }
}

/// Reads and checks `pidroid.providers`: an object of declarations by id. They come back in the order the object iterates (by id). Errors start `pidroid.providers…`.
pub fn parse_providers(v: &Value) -> Result<Vec<ExtProviderDecl>, String> {
    let Value::Object(providers) = v else {
        return Err("pidroid.providers: not an object".into());
    };
    providers
        .iter()
        .map(|(id, decl)| parse_one(id, decl))
        .collect()
}

fn parse_one(id: &str, decl: &Value) -> Result<ExtProviderDecl, String> {
    let at = format!("pidroid.providers.{id}");
    check_id(&at, id)?;
    let Value::Object(obj) = decl else {
        return Err(format!("{at}: not an object"));
    };
    no_other_keys(
        &at,
        obj,
        &["name", "keyHint", "key", "origins", "toolOrigins"],
    )?;
    let name = match obj.get("name") {
        Some(Value::String(s)) => s.clone(),
        Some(_) => return Err(format!("{at}.name: not a string")),
        None => return Err(format!("{at}.name: missing")),
    };
    let chars = name.chars().count();
    if !(1..=MAX_NAME_CHARS).contains(&chars) {
        return Err(format!(
            "{at}.name: {chars} characters; 1 to {MAX_NAME_CHARS}"
        ));
    }
    if name.chars().any(card_unsafe) || name.trim() != name {
        return Err(format!(
            "{at}.name: {name:?} has a control or format character, or space around it"
        ));
    }
    let key_hint = match obj.get("keyHint") {
        None => None,
        Some(Value::String(s)) => {
            let chars = s.chars().count();
            if chars > MAX_KEY_HINT_CHARS {
                return Err(format!(
                    "{at}.keyHint: {chars} characters; at most {MAX_KEY_HINT_CHARS}"
                ));
            }
            Some(
                s.chars()
                    .map(|c| if card_unsafe(c) { ' ' } else { c })
                    .collect::<String>(),
            )
        }
        Some(_) => return Err(format!("{at}.keyHint: not a string")),
    };
    let origins = origins(&at, obj.get("origins"))?;
    let tool_origins = tool_origins(&at, obj.get("toolOrigins"), &origins)?;
    let key = match obj.get("key") {
        None => None,
        Some(k) => Some(key(&format!("{at}.key"), k, &origins, &tool_origins)?),
    };
    Ok(ExtProviderDecl {
        id: id.to_owned(),
        name,
        key_hint,
        key,
        origins,
        tool_origins,
    })
}

/// `toolOrigins`: https origins (no path, no plain http) that are not also model origins.
fn tool_origins(at: &str, v: Option<&Value>, origins: &[ExtOrigin]) -> Result<Vec<String>, String> {
    let field = format!("{at}.toolOrigins");
    let list = match v {
        None => return Ok(Vec::new()),
        Some(Value::Array(list)) => list,
        Some(_) => return Err(format!("{field}: not a list")),
    };
    let mut out: Vec<String> = Vec::new();
    for (i, o) in list.iter().enumerate() {
        let at = format!("{field}[{i}]");
        let Value::String(o) = o else {
            return Err(format!("{at}: not a string"));
        };
        let o = canonical_origin(&at, o)?;
        if !o.starts_with("https://") {
            return Err(format!("{at}: {o} is not https"));
        }
        if origins.iter().any(|d| d.origin == o) {
            return Err(format!(
                "{at}: {o} is already one of the provider's model origins"
            ));
        }
        if out.contains(&o) {
            return Err(format!("{at}: {o} is listed twice"));
        }
        out.push(o);
    }
    Ok(out)
}

/// Whether `id` has the shape of an extension provider's id ([`check_id`]'s rule).
pub fn ext_id_shaped(id: &str) -> bool {
    check_id("", id).is_ok()
}

/// `ext-` and 1-32 of `[a-z0-9-]`, neither a built-in's id nor a custom provider's.
fn check_id(at: &str, id: &str) -> Result<(), String> {
    let Some(rest) = id.strip_prefix(EXT_ID_PREFIX) else {
        return Err(format!("{at}: the id must start with {EXT_ID_PREFIX}"));
    };
    if rest.is_empty()
        || rest.len() > MAX_ID_SUFFIX
        || !rest
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    {
        return Err(format!(
            "{at}: after {EXT_ID_PREFIX}, the id is 1-{MAX_ID_SUFFIX} characters of [a-z0-9-]"
        ));
    }
    if crate::providers::builtin(id).is_some() || id.starts_with(CUSTOM_ID_PREFIX) {
        return Err(format!("{at}: {id} is the id of another provider"));
    }
    Ok(())
}

fn no_other_keys(at: &str, obj: &Map<String, Value>, allowed: &[&str]) -> Result<(), String> {
    match obj.keys().find(|k| !allowed.contains(&k.as_str())) {
        Some(k) => Err(format!(
            "{at}.{k}: unknown field (allowed: {})",
            allowed.join(", ")
        )),
        None => Ok(()),
    }
}

/// `origin` as [`Url::origin`] serializes it, when it is an `http(s)` origin and nothing more.
fn canonical_origin(at: &str, origin: &str) -> Result<String, String> {
    let canonical = Url::parse(origin)
        .ok()
        .as_ref()
        .and_then(origin_of)
        .filter(|c| c == origin);
    canonical.ok_or_else(|| {
        format!(
            "{at}: {origin:?} is not an origin as written canonically \
             (lower-case scheme://host[:port], no path, no trailing slash)"
        )
    })
}

fn origins(at: &str, v: Option<&Value>) -> Result<Vec<ExtOrigin>, String> {
    let field = format!("{at}.origins");
    let Some(Value::Array(list)) = v else {
        return Err(format!("{field}: missing or not a list"));
    };
    if list.is_empty() {
        return Err(format!("{field}: an empty list; at least one origin"));
    }
    let mut out: Vec<ExtOrigin> = Vec::new();
    for (i, e) in list.iter().enumerate() {
        let at = format!("{field}[{i}]");
        let Value::Object(obj) = e else {
            return Err(format!("{at}: not an object"));
        };
        no_other_keys(
            &at,
            obj,
            &["origin", "pathPrefix", "methods", "localNetwork"],
        )?;
        let Some(Value::String(origin)) = obj.get("origin") else {
            return Err(format!("{at}.origin: missing or not a string"));
        };
        let origin = canonical_origin(&format!("{at}.origin"), origin)?;
        let local_network = match obj.get("localNetwork") {
            None => false,
            Some(Value::Bool(b)) => *b,
            Some(_) => return Err(format!("{at}.localNetwork: not true or false")),
        };
        if origin.starts_with("http://") && !local_network {
            return Err(format!(
                "{at}.origin: {origin} is plain http, which needs \"localNetwork\": true"
            ));
        }
        let path_prefix = match obj.get("pathPrefix") {
            None => None,
            Some(Value::String(p)) => Some(path_prefix(&format!("{at}.pathPrefix"), p)?),
            Some(_) => return Err(format!("{at}.pathPrefix: not a string")),
        };
        let methods = match obj.get("methods") {
            None => None,
            Some(m) => Some(methods(&format!("{at}.methods"), m)?),
        };
        if out
            .iter()
            .any(|o| o.origin == origin && o.path_prefix == path_prefix && o.methods == methods)
        {
            return Err(format!("{at}: the same route is listed twice"));
        }
        out.push(ExtOrigin {
            origin,
            path_prefix,
            methods,
            local_network,
        });
    }
    Ok(out)
}

/// A prefix a route can match, as custom providers' base paths are: it starts and ends with `/`,
/// holds no `//`, no encoded `.`, `/` or `\`, and no query, fragment or dot segment.
fn path_prefix(at: &str, p: &str) -> Result<String, String> {
    let ok = p.starts_with('/')
        && p.ends_with('/')
        && p.len() <= MAX_PATH_PREFIX_BYTES
        && p.bytes().all(|b| b.is_ascii_graphic())
        && !p.contains(['?', '#', '\\'])
        && crate::providers::custom::base_path_ok(p)
        && !p.split('/').any(|s| s == "." || s == "..");
    if ok {
        Ok(p.to_owned())
    } else {
        Err(format!(
            "{at}: {p:?} is not a path prefix (starts and ends with /, at most \
             {MAX_PATH_PREFIX_BYTES} visible ASCII characters, no //, ., .. or encoded separators)"
        ))
    }
}

fn methods(at: &str, v: &Value) -> Result<Vec<String>, String> {
    let Value::Array(list) = v else {
        return Err(format!("{at}: not a list"));
    };
    if list.is_empty() {
        return Err(format!("{at}: an empty list"));
    }
    let mut out: Vec<String> = Vec::new();
    for m in list {
        match m {
            Value::String(m) if METHODS.contains(&m.as_str()) => {
                if out.contains(m) {
                    return Err(format!("{at}: {m} is listed twice"));
                }
                out.push(m.clone());
            }
            _ => {
                return Err(format!(
                    "{at}: each method is one of {}",
                    METHODS.join(", ")
                ))
            }
        }
    }
    Ok(out)
}

fn key(
    at: &str,
    v: &Value,
    origins: &[ExtOrigin],
    tool_origins: &[String],
) -> Result<ExtKey, String> {
    let Value::Object(obj) = v else {
        return Err(format!("{at}: not an object"));
    };
    no_other_keys(at, obj, &["origins", "header", "prefix"])?;
    let Some(Value::Array(list)) = obj.get("origins") else {
        return Err(format!("{at}.origins: missing or not a list"));
    };
    if list.is_empty() {
        return Err(format!("{at}.origins: an empty list; at least one origin"));
    }
    let declared: BTreeSet<&str> = origins
        .iter()
        .map(|o| o.origin.as_str())
        .chain(tool_origins.iter().map(String::as_str))
        .collect();
    let mut key_origins: Vec<String> = Vec::new();
    for (i, o) in list.iter().enumerate() {
        let at = format!("{at}.origins[{i}]");
        let Value::String(o) = o else {
            return Err(format!("{at}: not a string"));
        };
        let o = canonical_origin(&at, o)?;
        if !declared.contains(o.as_str()) {
            return Err(format!(
                "{at}: {o} is not one of the provider's origins or toolOrigins"
            ));
        }
        if o.starts_with("http://") && !origins.iter().any(|d| d.origin == o && d.local_network) {
            return Err(format!(
                "{at}: {o} is plain http, which needs \"localNetwork\": true on its origin"
            ));
        }
        if key_origins.contains(&o) {
            return Err(format!("{at}: {o} is listed twice"));
        }
        key_origins.push(o);
    }
    let header = match obj.get("header") {
        Some(Value::String(h)) => h.clone(),
        _ => return Err(format!("{at}.header: missing or not a string")),
    };
    let prefix = match obj.get("prefix") {
        Some(Value::String(p)) => p.clone(),
        _ => return Err(format!("{at}.prefix: missing or not a string")),
    };
    if !KEY_SLOTS.contains(&(header.as_str(), prefix.as_str())) {
        let presets: Vec<String> = KEY_SLOTS
            .iter()
            .map(|(h, p)| format!("{h} with prefix {p:?}"))
            .collect();
        return Err(format!(
            "{at}.header: {header:?} with prefix {prefix:?} is not a preset ({})",
            presets.join("; ")
        ));
    }
    Ok(ExtKey {
        origins: key_origins,
        header,
        prefix,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn tinfoil() -> Value {
        json!({
            "ext-tinfoil": {
                "name": "Tinfoil",
                "keyHint": "Create a key at tinfoil.sh",
                "key": { "origins": ["https://inference.tinfoil.sh"], "header": "authorization", "prefix": "Bearer " },
                "origins": [
                    { "origin": "https://inference.tinfoil.sh" },
                    { "origin": "https://tuf-repo-cdn.sigstore.dev", "methods": ["GET"] },
                    { "origin": "https://kdsintf.amd.com", "methods": ["GET"] }
                ]
            }
        })
    }

    /// The error of parsing `v` after `edit` changed Tinfoil's declaration.
    fn refused(edit: impl FnOnce(&mut Value)) -> String {
        let mut v = tinfoil();
        edit(&mut v["ext-tinfoil"]);
        parse_providers(&v).unwrap_err()
    }

    #[test]
    fn parses_full_declaration() {
        let p = parse_providers(&tinfoil()).unwrap();
        assert_eq!(p.len(), 1);
        let t = &p[0];
        assert_eq!(t.id, "ext-tinfoil");
        assert_eq!(t.name, "Tinfoil");
        assert_eq!(t.key_hint.as_deref(), Some("Create a key at tinfoil.sh"));
        assert_eq!(
            t.key,
            Some(ExtKey {
                origins: vec!["https://inference.tinfoil.sh".into()],
                header: "authorization".into(),
                prefix: "Bearer ".into(),
            })
        );
        assert_eq!(t.origins.len(), 3);
        assert_eq!(t.origins[1].methods, Some(vec!["GET".to_owned()]));
        assert!(!t.origins[0].local_network);

        let binding = t.binding().unwrap();
        assert_eq!(binding.name, "provider-ext-tinfoil");
        assert_eq!(binding.method, "api_key");
        assert_eq!(binding.origins, ["https://inference.tinfoil.sh"]);
        assert_eq!(
            binding.auths,
            [AuthSlot {
                user: None,
                header: "authorization".into(),
                prefix: "Bearer ".into()
            }]
        );
        let routes = t.routes();
        assert_eq!(routes.len(), 3);
        assert!(routes.iter().all(|r| r.provider == "ext-tinfoil"));
        assert_eq!(routes[2].origin, "https://kdsintf.amd.com");
        assert_eq!(routes[2].methods, Some(vec!["GET".to_owned()]));
        assert_eq!(routes[0].path_prefix, None);
    }

    #[test]
    fn keyless_provider_has_no_binding() {
        let mut v = tinfoil();
        v["ext-tinfoil"].as_object_mut().unwrap().remove("key");
        let p = parse_providers(&v).unwrap();
        assert!(p[0].key.is_none() && p[0].binding().is_none());
    }

    #[test]
    fn absent_providers_is_an_empty_object() {
        assert!(parse_providers(&json!({})).unwrap().is_empty());
        assert!(parse_providers(&json!([]))
            .unwrap_err()
            .starts_with("pidroid.providers:"));
    }

    #[test]
    fn local_network_http_and_path_prefix_parse() {
        let v = json!({"ext-lan": {
            "name": "LAN",
            "key": {"origins": ["http://192.168.1.2:8080"], "header": "x-api-key", "prefix": ""},
            "origins": [{"origin": "http://192.168.1.2:8080", "pathPrefix": "/v1/", "localNetwork": true,
                         "methods": ["GET", "POST"]}]
        }});
        let p = parse_providers(&v).unwrap();
        let r = &p[0].routes()[0];
        assert_eq!(r.path_prefix.as_deref(), Some("/v1/"));
        assert!(r.local_network);
    }

    #[test]
    fn id_needs_ext_prefix() {
        let v = json!({"tinfoil": {"name": "T", "origins": [{"origin": "https://a.example"}]}});
        let e = parse_providers(&v).unwrap_err();
        assert!(e.starts_with("pidroid.providers.tinfoil:"), "{e}");
        assert!(e.contains("ext-"), "{e}");
    }

    #[test]
    fn id_charset_and_length() {
        for id in [
            "ext-".to_owned(),
            "ext-Upper".to_owned(),
            "ext-under_score".to_owned(),
            format!("ext-{}", "a".repeat(33)),
        ] {
            let v =
                json!({id.clone(): {"name": "T", "origins": [{"origin": "https://a.example"}]}});
            let e = parse_providers(&v).unwrap_err();
            assert!(e.starts_with(&format!("pidroid.providers.{id}:")), "{e}");
        }
        let id = format!("ext-{}", "a".repeat(32));
        let v = json!({id: {"name": "T", "origins": [{"origin": "https://a.example"}]}});
        assert!(parse_providers(&v).is_ok());
    }

    #[test]
    fn builtin_id_refused() {
        let builtin = crate::providers::BUILTINS[0].id;
        for id in [builtin, "custom-x"] {
            let v = json!({id: {"name": "T", "origins": [{"origin": "https://a.example"}]}});
            let e = parse_providers(&v).unwrap_err();
            assert!(e.starts_with(&format!("pidroid.providers.{id}:")), "{e}");
        }
    }

    #[test]
    fn name_length_1_to_40() {
        for name in [
            "".to_owned(),
            "n".repeat(41),
            "bad\nname".into(),
            " padded".into(),
        ] {
            let e = refused(|p| p["name"] = json!(name));
            assert!(e.starts_with("pidroid.providers.ext-tinfoil.name:"), "{e}");
        }
        let e = refused(|p| p["name"] = json!(7));
        assert!(e.starts_with("pidroid.providers.ext-tinfoil.name:"), "{e}");
        let ok = accepted(|p| p["name"] = json!("n".repeat(40)));
        assert_eq!(ok[0].name.len(), 40);
        let ok = accepted(|p| p["name"] = json!("NEAR AI"));
        assert_eq!(ok[0].name, "NEAR AI");
    }

    fn accepted(edit: impl FnOnce(&mut Value)) -> Vec<ExtProviderDecl> {
        let mut v = tinfoil();
        edit(&mut v["ext-tinfoil"]);
        parse_providers(&v).unwrap()
    }

    #[test]
    fn key_hint_is_cleaned_and_bounded() {
        let ok = accepted(|p| p["keyHint"] = json!("a\u{202e}b\nc"));
        assert_eq!(ok[0].key_hint.as_deref(), Some("a b c"));
        let e = refused(|p| p["keyHint"] = json!("h".repeat(121)));
        assert!(
            e.starts_with("pidroid.providers.ext-tinfoil.keyHint:"),
            "{e}"
        );
    }

    #[test]
    fn tool_origins_hold_a_key_but_no_model_route() {
        let ok = accepted(|p| {
            p["toolOrigins"] = json!(["https://websearch.tinfoil.sh"]);
            p["key"]["origins"] = json!([
                "https://inference.tinfoil.sh",
                "https://websearch.tinfoil.sh"
            ]);
        });
        let d = &ok[0];
        assert_eq!(d.tool_origins, ["https://websearch.tinfoil.sh"]);
        let tool: Vec<_> = d.routes().into_iter().filter(|r| r.tool).collect();
        assert_eq!(tool.len(), 1);
        assert_eq!(tool[0].origin, "https://websearch.tinfoil.sh");
        assert_eq!(d.routes().len(), 4);
        assert!(!d.key_origins_local());
    }

    #[test]
    fn tool_origins_refused_when_wrong() {
        for (value, why) in [
            (json!("https://a.example"), "not a list"),
            (json!([7]), "not a string"),
            (json!(["https://a.example/x"]), "canonically"),
            (json!(["http://a.example"]), "not https"),
            (json!(["https://inference.tinfoil.sh"]), "model origins"),
            (json!(["https://a.example", "https://a.example"]), "twice"),
        ] {
            let e = refused(|p| p["toolOrigins"] = value.clone());
            assert!(
                e.starts_with("pidroid.providers.ext-tinfoil.toolOrigins"),
                "{e}"
            );
            assert!(e.contains(why), "{why}: {e}");
        }
    }

    #[test]
    fn key_origin_not_in_origins() {
        let e = refused(|p| p["key"]["origins"] = json!(["https://elsewhere.example"]));
        assert!(
            e.starts_with("pidroid.providers.ext-tinfoil.key.origins[0]:"),
            "{e}"
        );
        let e = refused(|p| p["key"]["origins"] = json!([]));
        assert!(
            e.starts_with("pidroid.providers.ext-tinfoil.key.origins:"),
            "{e}"
        );
        let e = refused(|p| {
            p["key"]["origins"] = json!([
                "https://inference.tinfoil.sh",
                "https://inference.tinfoil.sh"
            ])
        });
        assert!(e.contains("listed twice"), "{e}");
    }

    #[test]
    fn key_header_not_a_preset() {
        for (h, pre) in [
            ("x-custom", ""),
            ("authorization", ""),
            ("x-api-key", "Bearer "),
        ] {
            let e = refused(|p| {
                p["key"]["header"] = json!(h);
                p["key"]["prefix"] = json!(pre);
            });
            assert!(
                e.starts_with("pidroid.providers.ext-tinfoil.key.header:"),
                "{e}"
            );
        }
        for (h, pre) in [("x-api-key", ""), ("x-goog-api-key", "")] {
            let ok = accepted(|p| {
                p["key"]["header"] = json!(h);
                p["key"]["prefix"] = json!(pre);
            });
            assert_eq!(ok[0].key.as_ref().unwrap().header, h);
        }
    }

    #[test]
    fn origins_empty_refused() {
        let e = refused(|p| p["origins"] = json!([]));
        assert!(
            e.starts_with("pidroid.providers.ext-tinfoil.origins:"),
            "{e}"
        );
    }

    #[test]
    fn http_origin_needs_local_network() {
        let v = json!({"ext-lan": {"name": "LAN", "origins": [{"origin": "http://192.168.1.2"}]}});
        let e = parse_providers(&v).unwrap_err();
        assert!(
            e.starts_with("pidroid.providers.ext-lan.origins[0].origin:"),
            "{e}"
        );
        // A key may not go to a plain-http origin that is not on the local network either.
        let v = json!({"ext-lan": {"name": "LAN",
            "key": {"origins": ["http://192.168.1.2"], "header": "x-api-key", "prefix": ""},
            "origins": [{"origin": "http://192.168.1.2", "localNetwork": true}]}});
        assert!(parse_providers(&v).is_ok());
    }

    #[test]
    fn unknown_field_refused() {
        let e = refused(|p| p["colour"] = json!("red"));
        assert!(
            e.starts_with("pidroid.providers.ext-tinfoil.colour:"),
            "{e}"
        );
        let e = refused(|p| p["key"]["slot"] = json!(1));
        assert!(
            e.starts_with("pidroid.providers.ext-tinfoil.key.slot:"),
            "{e}"
        );
        let e = refused(|p| p["origins"][0]["tls"] = json!(false));
        assert!(
            e.starts_with("pidroid.providers.ext-tinfoil.origins[0].tls:"),
            "{e}"
        );
    }

    #[test]
    fn origin_not_canonical() {
        for o in [
            "https://Example.com/",
            "https://Example.com",
            "https://example.com/",
            "https://example.com/path",
            "https://example.com:443",
            "ftp://example.com",
            "example.com",
        ] {
            let e = refused(|p| {
                p["origins"] = json!([{ "origin": o }]);
                p.as_object_mut().unwrap().remove("key");
            });
            assert!(
                e.starts_with("pidroid.providers.ext-tinfoil.origins[0].origin:"),
                "{o}: {e}"
            );
        }
    }

    #[test]
    fn route_rules_refused() {
        for (field, value) in [
            ("pathPrefix", json!("v1/")),
            ("pathPrefix", json!("/v1")),
            ("pathPrefix", json!("/a//b/")),
            ("pathPrefix", json!("/a/%2e%2e/")),
            ("pathPrefix", json!("/a/../")),
            ("methods", json!([])),
            ("methods", json!(["get"])),
            ("methods", json!(["GET", "GET"])),
            ("methods", json!(["CONNECT"])),
            ("localNetwork", json!("yes")),
        ] {
            let e = refused(|p| p["origins"][0][field] = value.clone());
            assert!(
                e.starts_with(&format!(
                    "pidroid.providers.ext-tinfoil.origins[0].{field}:"
                )),
                "{field}={value}: {e}"
            );
        }
    }

    #[test]
    fn duplicate_route_refused() {
        let e = refused(|p| {
            p["origins"] =
                json!([{"origin": "https://a.example"}, {"origin": "https://a.example"}]);
            p.as_object_mut().unwrap().remove("key");
        });
        assert!(e.contains("origins[1]") && e.contains("twice"), "{e}");
    }
}
