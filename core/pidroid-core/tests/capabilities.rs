//! The capability schema, its generated wire types, parsing and default modes (spec §6.3, §7.3).

use std::path::{Path, PathBuf};

use pidroid_core::broker::capability::{
    card_description, default_mode, parse_capability, Capability, CapabilityRequest, Defaults,
    DeviceOp, FsOp, Mode, Mount, ParsedCapability,
};
use pidroid_core::broker::wire;
use proptest::prelude::*;

fn defaults() -> Defaults {
    Defaults {
        model_providers: std::sync::RwLock::new(std::sync::Arc::new(vec!["anthropic".into()])),
        read_only_mcp_tools: std::sync::RwLock::new(vec![(
            "github".into(),
            "search_issues".into(),
        )]),
        ..Defaults::default()
    }
}

fn fs(mount: Mount, op: FsOp) -> Capability {
    Capability::Fs { mount, op }
}

#[test]
fn default_modes_match_spec() {
    use Mode::*;
    let d = defaults();
    let mode = |c: Capability| default_mode(&c, &d);
    // fs:/workspace:{read,write}: allow
    assert_eq!(mode(fs(Mount::Workspace, FsOp::Read)), Allow);
    assert_eq!(mode(fs(Mount::Workspace, FsOp::Write)), Allow);
    // fs:/files:read / fs:/files:write: allow / ask
    assert_eq!(mode(fs(Mount::Files, FsOp::Read)), Allow);
    assert_eq!(mode(fs(Mount::Files, FsOp::Write)), Ask);
    // fs:/inbox:read: allow
    assert_eq!(mode(fs(Mount::Inbox, FsOp::Read)), Allow);
    // net:<origin>: ask on first use
    assert_eq!(
        mode(Capability::Net {
            origin: "https://a.example".into()
        }),
        Ask
    );
    // secret:<name>:inject: allow (origins are enforced by the placeholder rule)
    assert_eq!(
        mode(Capability::Secret {
            name: "anthropic".into()
        }),
        Allow
    );
    // surface:write: allow
    assert_eq!(mode(Capability::Surface), Allow);
    // device:share, device:intents.open: ask; device:notify.post: allow
    assert_eq!(
        mode(Capability::Device {
            op: DeviceOp::Share
        }),
        Ask
    );
    assert_eq!(
        mode(Capability::Device {
            op: DeviceOp::IntentsOpen
        }),
        Ask
    );
    assert_eq!(
        mode(Capability::Device {
            op: DeviceOp::NotifyPost
        }),
        Allow
    );
    // model:<provider>: allow for the configured provider
    assert_eq!(
        mode(Capability::Model {
            provider: "anthropic".into()
        }),
        Allow
    );
    // mcp:<server>/<tool>: ask, unless annotated read-only
    let mcp = |s: &str, t: &str| Capability::Mcp {
        server: s.into(),
        tool: t.into(),
    };
    assert_eq!(mode(mcp("github", "create_issue")), Ask);
    assert_eq!(mode(mcp("github", "search_issues")), Allow);
    // Not in the table: deny.
    assert_eq!(mode(fs(Mount::Inbox, FsOp::Write)), Deny);
    // `/extensions` (plan 2d Task 7, owner answer 10): read allowed, write denied.
    assert_eq!(mode(fs(Mount::Extensions, FsOp::Read)), Allow);
    assert_eq!(mode(fs(Mount::Extensions, FsOp::Write)), Deny);
    // The bundled resources (plan 1d Task 4, owner-approved): read allowed, anything else denied.
    assert_eq!(mode(fs(Mount::Resources, FsOp::Read)), Allow);
    assert_eq!(mode(fs(Mount::Resources, FsOp::Write)), Deny);
    assert_eq!(
        mode(Capability::Model {
            provider: "openai".into()
        }),
        Deny
    );
}

/// Plan 2d Task 7 (owner answer 10): the agent reads every installed extension and writes none;
/// only the trusted install flow writes `/extensions`.
#[test]
fn extensions_read_allowed_write_denied() {
    let d = defaults();
    assert_eq!(
        default_mode(&fs(Mount::Extensions, FsOp::Read), &d),
        Mode::Allow
    );
    assert_eq!(
        default_mode(&fs(Mount::Extensions, FsOp::Write), &d),
        Mode::Deny
    );
}

fn examples(dir: &str) -> Vec<PathBuf> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../schema/examples")
        .join(dir);
    let mut out: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .collect();
    out.sort();
    assert!(!out.is_empty(), "no examples in {}", dir.display());
    out
}

fn load(path: &Path) -> Result<CapabilityRequest, String> {
    let text = std::fs::read_to_string(path).unwrap();
    let w: wire::CapabilityRequest = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    CapabilityRequest::try_from(w).map_err(|e| e.to_string())
}

#[test]
fn examples_roundtrip() {
    for p in examples("valid") {
        let req = load(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
        let card = card_description(&req);
        assert!(
            !card.contains('{'),
            "{}: unfilled template {card:?}",
            p.display()
        );
    }
    for p in examples("invalid") {
        assert!(load(&p).is_err(), "{} was accepted", p.display());
    }
}

#[test]
fn conversion_normalizes() {
    let req = |json: &str| {
        let w: wire::CapabilityRequest = serde_json::from_str(json).unwrap();
        CapabilityRequest::try_from(w).unwrap()
    };
    let r =
        req(r#"{"kind":"fs","mount":"/workspace","op":"read","path":"/workspace//a/./b/../c"}"#);
    assert_eq!(*r.capability(), fs(Mount::Workspace, FsOp::Read));
    assert_eq!(
        *r.params(),
        pidroid_core::broker::capability::Params::Fs {
            path: "/workspace/a/c".into()
        }
    );
    let r = req(
        r#"{"kind":"net","origin":"HTTPS://A.Example:443","method":"post","url":"https://a.example/v1?q=1"}"#,
    );
    assert_eq!(
        *r.capability(),
        Capability::Net {
            origin: "https://a.example".into()
        }
    );
    assert_eq!(
        *r.params(),
        pidroid_core::broker::capability::Params::Net {
            method: "POST".into(),
            url: "https://a.example/v1?q=1".into()
        }
    );
    let r = req(r#"{"kind":"device","op":"intents.open","args":{"url":"tel:1"}}"#);
    assert_eq!(
        *r.capability(),
        Capability::Device {
            op: DeviceOp::IntentsOpen
        }
    );
}

fn one_of_each() -> Vec<Capability> {
    vec![
        fs(Mount::Files, FsOp::Write),
        fs(Mount::Workspace, FsOp::Read),
        Capability::Net {
            origin: "https://a.example".into(),
        },
        Capability::Net {
            origin: "http://localhost:8080".into(),
        },
        Capability::Secret {
            name: "anthropic".into(),
        },
        Capability::Surface,
        Capability::Device {
            op: DeviceOp::IntentsOpen,
        },
        Capability::Model {
            provider: "anthropic".into(),
        },
        Capability::Mcp {
            server: "srv".into(),
            tool: "tool".into(),
        },
    ]
}

#[test]
fn display_parse_roundtrip() {
    let shown: Vec<String> = one_of_each().iter().map(|c| c.to_string()).collect();
    assert_eq!(
        shown,
        [
            "fs:/files:write",
            "fs:/workspace:read",
            "net:https://a.example",
            "net:http://localhost:8080",
            "secret:anthropic:inject",
            "surface:write",
            "device:intents.open",
            "model:anthropic",
            "mcp:srv/tool",
        ]
    );
    for c in one_of_each() {
        match parse_capability(&c.to_string()) {
            Ok(ParsedCapability::Capability(p)) => assert_eq!(p, c),
            other => panic!("{c}: {other:?}"),
        }
    }
    assert!(matches!(
        parse_capability("core:grants"),
        Ok(ParsedCapability::CoreOnly(s)) if s == "core:grants"
    ));
    for bad in [
        "",
        "core:",
        "fs:/sdcard:read",
        "fs:/files:delete",
        "net:ftp://a.example",
        "net:https://a.example/path",
        "secret:anthropic",
        "secret::inject",
        "db:notes",
        "surface:read",
        "device:vibrate",
        "mcp:srv",
        "mcp:/tool",
        "camera:front",
    ] {
        assert!(parse_capability(bad).is_err(), "{bad:?} parsed");
    }
}

#[test]
fn card_text() {
    let w: wire::CapabilityRequest =
        serde_json::from_str(r#"{"kind":"fs","mount":"/files","op":"write","path":"/files/a.md"}"#)
            .unwrap();
    let req = CapabilityRequest::try_from(w).unwrap();
    assert_eq!(card_description(&req), "Write files at /files/a.md");
}

proptest! {
    #[test]
    fn prop_display_parse(
        https in any::<bool>(),
        labels in prop::collection::vec("[a-z0-9]([a-z0-9-]{0,10}[a-z0-9])?", 1..4),
        port in prop::option::of(1u16..),
        name in "[A-Za-z0-9._-]{1,64}",
    ) {
        let scheme = if https { "https" } else { "http" };
        let default_port = if https { 443 } else { 80 };
        let host = format!("{}.example", labels.join("."));
        let origin = match port {
            Some(p) if p != default_port => format!("{scheme}://{host}:{p}"),
            _ => format!("{scheme}://{host}"),
        };
        for c in [Capability::Net { origin }, Capability::Model { provider: name }] {
            match parse_capability(&c.to_string()) {
                Ok(ParsedCapability::Capability(p)) => prop_assert_eq!(p, c),
                other => prop_assert!(false, "{}: {:?}", c, other),
            }
        }
    }
}

fn convert(json: &str) -> Result<CapabilityRequest, String> {
    let w: wire::CapabilityRequest = serde_json::from_str(json).map_err(|e| e.to_string())?;
    CapabilityRequest::try_from(w).map_err(|e| e.to_string())
}

/// Spec §7.3 step 4: a `net` request without a URL declares no parameters, so it is decided
/// at origin scope, never as a `GET /`.
#[test]
fn net_without_url_is_origin_scope() {
    use pidroid_core::broker::capability::Params;
    let r = convert(r#"{"kind":"net","origin":"https://a.example"}"#).unwrap();
    assert_eq!(*r.params(), Params::None);
    let r = convert(r#"{"kind":"net","origin":"https://a.example","url":"https://a.example/"}"#)
        .unwrap();
    assert_eq!(
        *r.params(),
        Params::Net {
            method: "GET".into(),
            url: "https://a.example/".into()
        }
    );
    // The card shows exactly what an allow grants: this method and URL.
    assert_eq!(
        card_description(&r),
        "Make a GET request to https://a.example/"
    );
    let r = convert(r#"{"kind":"net","origin":"https://a.example"}"#).unwrap();
    assert_eq!(card_description(&r), "Connect to https://a.example");
    // A method needs a URL to apply to.
    assert!(convert(r#"{"kind":"net","origin":"https://a.example","method":"POST"}"#).is_err());
}

#[test]
fn origins_canonicalize_on_conversion_but_parse_only_canonical() {
    for o in [
        "https://a.example/",
        "HTTPS://A.Example:443",
        "https://a.example/.",
    ] {
        let r = convert(&format!(r#"{{"kind":"net","origin":"{o}"}}"#)).unwrap();
        assert_eq!(
            *r.capability(),
            Capability::Net {
                origin: "https://a.example".into()
            },
            "{o}"
        );
    }
    for bad in [
        "net:https://a.example/",
        "net:HTTPS://a.example",
        "net:https://A.example",
        "net:https://a.example:443",
        "net:https://a.example.",
    ] {
        assert!(parse_capability(bad).is_err(), "{bad:?} parsed");
    }
}

#[test]
fn conversion_refuses_trailing_dot_userinfo_and_control_chars() {
    for json in [
        r#"{"kind":"net","origin":"https://a.example."}"#,
        r#"{"kind":"net","origin":"https://a.example","url":"https://u:p@a.example/x"}"#,
        r#"{"kind":"net","origin":"https://a.example","url":"https://a.example/x\ty"}"#,
        r#"{"kind":"net","origin":"https://a.exa\nmple"}"#,
        r#"{"kind":"fs","mount":"/files","op":"read","path":"/files/a\u001b[2Jb"}"#,
        r#"{"kind":"fs","mount":"/files","op":"read","path":"/files/a\u0000b"}"#,
    ] {
        assert!(convert(json).is_err(), "{json} was accepted");
    }
}

/// Known leniency: typify makes `surface` a unit variant, and serde ignores extra fields on
/// it although the schema forbids them. Harmless: `surface` carries no parameters.
#[test]
fn surface_extra_fields_are_ignored() {
    let r = convert(r#"{"kind":"surface","extra":true}"#).unwrap();
    assert_eq!(*r.capability(), Capability::Surface);
}

/// `/shared` (plan 1b Task 4): both fs capabilities parse, round-trip and default to ask.
#[test]
fn shared_capabilities_parse_and_ask() {
    for (name, op) in [
        ("fs:/shared:read", FsOp::Read),
        ("fs:/shared:write", FsOp::Write),
    ] {
        let cap = fs(Mount::Shared, op);
        assert_eq!(
            parse_capability(name).unwrap(),
            ParsedCapability::Capability(cap.clone())
        );
        assert_eq!(cap.to_string(), name);
        assert_eq!(default_mode(&cap, &defaults()), Mode::Ask);
    }
    let r =
        convert(r#"{"kind":"fs","mount":"/shared","op":"read","path":"/shared/docs/a"}"#).unwrap();
    assert_eq!(*r.capability(), fs(Mount::Shared, FsOp::Read));
    assert!(convert(r#"{"kind":"fs","mount":"/shared","op":"read","path":"/files/a"}"#).is_err());
}

/// Plan 2e decision 2: an `mcp` request carries the call's arguments, an object; without them
/// it is decided at capability scope.
#[test]
fn mcp_params_args_roundtrip() {
    use pidroid_core::broker::capability::Params;
    let r = convert(r#"{"kind":"mcp","server":"docs","tool":"search","args":{"q":"x"}}"#).unwrap();
    assert_eq!(
        *r.capability(),
        Capability::Mcp {
            server: "docs".into(),
            tool: "search".into()
        }
    );
    assert_eq!(*r.params(), Params::mcp(serde_json::json!({"q": "x"})));
    assert!(convert(r#"{"kind":"mcp","server":"docs","tool":"search","args":3}"#).is_err());
    // Absent arguments are `{}`, never capability scope.
    let r = convert(r#"{"kind":"mcp","server":"docs","tool":"search"}"#).unwrap();
    assert_eq!(*r.params(), Params::mcp(serde_json::json!({})));
    // Built directly, the arguments must be an object too.
    let cap = Capability::Mcp {
        server: "docs".into(),
        tool: "search".into(),
    };
    assert!(CapabilityRequest::new(cap.clone(), Params::mcp(serde_json::json!([1]))).is_err());
    assert!(CapabilityRequest::new(cap, Params::mcp(serde_json::json!({}))).is_ok());
}

/// The card's `arguments`: compact JSON, cut at 2000 characters with `… (<n> characters)`,
/// card-unsafe characters replaced.
#[test]
fn card_shows_arguments_cut() {
    use pidroid_core::broker::capability::{card_fields, Params};
    let req = |args: serde_json::Value| {
        CapabilityRequest::new(
            Capability::Mcp {
                server: "docs".into(),
                tool: "search".into(),
            },
            Params::mcp(args),
        )
        .unwrap()
    };
    let field = |r: &CapabilityRequest| {
        let f = card_fields(r);
        assert_eq!(f[0], ("server", "docs".to_owned()));
        assert_eq!(f[1], ("tool", "search".to_owned()));
        assert_eq!(f[2].0, "arguments");
        assert_eq!(f.len(), 3);
        f[2].1.clone()
    };
    let short = req(serde_json::json!({"q": "x", "n": 1}));
    assert_eq!(field(&short), r#"{"n":1,"q":"x"}"#);
    assert_eq!(
        card_description(&short),
        "Call the tool search on the MCP server docs"
    );
    // Cut at 2000 characters, saying so (W3 C4): `… (<n> characters)`.
    let long = field(&req(serde_json::json!({ "q": "a".repeat(5000) })));
    assert!(long.ends_with("… (5008 characters)"), "{long}");
    assert_eq!(
        long.chars().count(),
        2000 + "… (5008 characters)".chars().count()
    );
    assert!(long.starts_with(r#"{"q":"aaa"#));
    let bidi = field(&req(serde_json::json!({ "q": "a\u{202E}b" })));
    assert!(!bidi.contains('\u{202E}'), "{bidi:?}");
    assert_eq!(bidi, "{\"q\":\"a\u{FFFD}b\"}");
    // No arguments: shown as `{}`.
    let bare = convert(r#"{"kind":"mcp","server":"docs","tool":"search"}"#).unwrap();
    assert_eq!(field(&bare), "{}");
}

/// Phase 6 Task 1: `device:calendar.read` parses, displays and converts from the wire.
#[test]
fn calendar_read_round_trips() {
    let cap = Capability::Device {
        op: DeviceOp::CalendarRead,
    };
    assert_eq!(
        parse_capability("device:calendar.read").unwrap(),
        ParsedCapability::Capability(cap.clone())
    );
    assert_eq!(cap.to_string(), "device:calendar.read");
    let r = convert(r#"{"kind":"device","op":"calendar.read","args":{"tool":"list"}}"#).unwrap();
    assert_eq!(*r.capability(), cap);
    // The arguments are checked on conversion too.
    assert!(convert(r#"{"kind":"device","op":"calendar.read","args":{"tool":"write"}}"#).is_err());
}

/// D3: a calendar read asks by default.
#[test]
fn calendar_default_ask() {
    let cap = Capability::Device {
        op: DeviceOp::CalendarRead,
    };
    assert_eq!(default_mode(&cap, &defaults()), Mode::Ask);
}

/// P14, R23: the card line comes from the device template's first alternative, which a
/// calendar request's `tool` field selects; other device cards keep the second.
#[test]
fn calendar_card_line() {
    use pidroid_core::broker::capability::{card_details, card_what};
    let req = convert(
        r#"{"kind":"device","op":"calendar.read","args":{"tool":"events","from":"2026-12-10","to":"2026-12-11"}}"#,
    )
    .unwrap();
    assert_eq!(
        card_what("calendar_events", &req, None).text,
        "calendar_events wants to read your calendar (events)"
    );
    assert_eq!(
        card_details(&req, None),
        vec![
            ("tool", "events".to_owned()),
            ("range", "2026-12-10 to 2026-12-11".to_owned())
        ]
    );
    let share = convert(r#"{"kind":"device","op":"share","args":{"text":"hi"}}"#).unwrap();
    assert_eq!(
        card_what("share", &share, None).text,
        "share wants to use the device action share"
    );
}
