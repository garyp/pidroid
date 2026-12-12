//! Phase 5 Task 4: the pure MCP sign-in rules (`mcp/oauth/rules.rs`). `vectors_match` runs the
//! shared vectors that `runtime-js/test/mcp-oauth-parity.test.mjs` checks against pi-mcp 1.8.0.

use pidroid_core::mcp::oauth::rules::{
    as_metadata_urls, canonical_resource, check_iss, parse_www_authenticate, pick_scope, prm_urls,
    select_resource, step_up_scope, IssError,
};
use pidroid_core::mcp::oauth::token::{parse_token_answer, McpTokens, TokenFail};
use serde_json::{json, Value};
use url::Url;

const VECTORS: &str = include_str!("fixtures/mcp-oauth-vectors.json");

fn url(s: &str) -> Url {
    Url::parse(s).unwrap()
}

fn opt(v: &Value) -> Option<&str> {
    v.as_str()
}

fn rows<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v[key].as_array().unwrap_or_else(|| panic!("{key} rows"))
}

fn challenge_json(h: Option<&str>) -> Value {
    let c = parse_www_authenticate(h);
    json!({
        "bearer": c.bearer,
        "resourceMetadata": c.resource_metadata.map(String::from),
        "scope": c.scope,
        "error": c.error,
    })
}

#[test]
fn vectors_match() {
    let v: Value = serde_json::from_str(VECTORS).unwrap();

    let headers = rows(&v, "wwwAuthenticate");
    assert!(headers.len() >= 12);
    for r in headers {
        let h = opt(&r["header"]);
        assert_eq!(challenge_json(h), r["expected"], "header {h:?}");
    }

    for r in rows(&v, "prmUrls") {
        let server = url(r["server"].as_str().unwrap());
        let challenged = opt(&r["challenged"]).map(url);
        let got: Vec<String> = prm_urls(&server, challenged.as_ref())
            .into_iter()
            .map(String::from)
            .collect();
        assert_eq!(json!(got), r["expected"], "prm_urls {server}");
    }

    for r in rows(&v, "asMetadataUrls") {
        let issuer = r["issuer"].as_str().unwrap();
        let got =
            as_metadata_urls(issuer).map(|u| u.into_iter().map(String::from).collect::<Vec<_>>());
        assert_eq!(json!(got), r["expected"], "as_metadata_urls {issuer}");
    }

    let selects = rows(&v, "selectResource");
    assert!(selects.len() >= 6);
    for r in selects {
        let server = r["server"].as_str().unwrap();
        let resource = r["resource"].as_str().unwrap();
        let got = select_resource(&url(server), resource).unwrap_or_else(|()| "error".into());
        assert_eq!(
            json!(got),
            r["expected"],
            "select_resource {server} {resource}"
        );
    }

    for r in rows(&v, "stepUpScope") {
        let (granted, challenged) = (opt(&r["granted"]), opt(&r["challenged"]));
        assert_eq!(
            json!(step_up_scope(granted, challenged)),
            r["expected"],
            "step_up_scope {granted:?} {challenged:?}"
        );
    }

    let differences = rows(&v, "differences");
    assert_eq!(differences.len(), 4);
    for d in differences {
        let input = &d["input"];
        let pidroid = &d["pidroid"];
        match d["case"].as_str().unwrap() {
            "resource-without-prm" => {
                let server = url(input["server"].as_str().unwrap());
                assert_eq!(json!(canonical_resource(&server)), *pidroid);
            }
            "issuer-trailing-slash" => {
                let (expected, issuer) = (
                    input["expected"].as_str().unwrap(),
                    input["issuer"].as_str().unwrap(),
                );
                assert_eq!(
                    check_iss(expected, true, &[issuer]),
                    Err(IssError::Mismatch)
                );
                assert_eq!(pidroid, "mismatch");
            }
            "dpop-challenge" => {
                assert_eq!(challenge_json(input["header"].as_str()), *pidroid);
            }
            // PiDroid's side is discovery's (Task 5); here only the row's shape is checked.
            "invalid-prm" => assert_eq!(pidroid, "error"),
            other => panic!("unknown difference {other}"),
        }
    }
}

#[test]
fn iss_table() {
    let e = "https://as.test";
    // The design's four rows: advertised and present, advertised and absent, not advertised and
    // present, not advertised and absent.
    assert_eq!(check_iss(e, true, &[e]), Ok(()));
    assert_eq!(
        check_iss(e, true, &["https://evil.test"]),
        Err(IssError::Mismatch)
    );
    assert_eq!(check_iss(e, true, &[]), Err(IssError::Missing));
    assert_eq!(check_iss(e, false, &[e]), Ok(()));
    assert_eq!(
        check_iss(e, false, &["https://evil.test"]),
        Err(IssError::Mismatch)
    );
    assert_eq!(check_iss(e, false, &[]), Ok(()));
    // A repeated `iss` is a mismatch, even when both are right.
    assert_eq!(check_iss(e, true, &[e, e]), Err(IssError::Mismatch));
    assert_eq!(check_iss(e, false, &["a", "a"]), Err(IssError::Mismatch));
    assert_eq!(check_iss("a", false, &["a", "a"]), Err(IssError::Mismatch));
    // No normalization: trailing slash, case, default port, percent-encoding.
    assert_eq!(
        check_iss("https://as.test/", true, &[e]),
        Err(IssError::Mismatch)
    );
    assert_eq!(
        check_iss(e, true, &["https://as.test/"]),
        Err(IssError::Mismatch)
    );
    assert_eq!(
        check_iss(e, true, &["https://AS.test"]),
        Err(IssError::Mismatch)
    );
    assert_eq!(
        check_iss(e, true, &["https://as.test:443"]),
        Err(IssError::Mismatch)
    );
    assert_eq!(
        check_iss(
            "https://as.test/tenant",
            true,
            &["https://as.test/%74enant"]
        ),
        Err(IssError::Mismatch)
    );
}

#[test]
fn pick_scope_order() {
    let prm = vec!["p1".to_owned(), "p2".to_owned()];
    let empty: Vec<String> = vec![];
    let as_off = vec!["x".to_owned(), "offline_access".to_owned()];
    let as_plain = vec!["x".to_owned()];

    // The challenge beats the PRM, which beats none.
    assert_eq!(
        pick_scope(Some("c"), Some(&prm), None).as_deref(),
        Some("c")
    );
    assert_eq!(pick_scope(None, Some(&prm), None).as_deref(), Some("p1 p2"));
    assert_eq!(pick_scope(None, None, None), None);
    // An empty challenge or an empty `scopes_supported` falls through.
    assert_eq!(
        pick_scope(Some(""), Some(&prm), None).as_deref(),
        Some("p1 p2")
    );
    assert_eq!(pick_scope(None, Some(&empty), None), None);
    assert_eq!(pick_scope(Some(""), Some(&empty), Some(&as_plain)), None);

    // `offline_access` only when the AS lists it, and never twice.
    assert_eq!(
        pick_scope(Some("c"), None, Some(&as_plain)).as_deref(),
        Some("c")
    );
    assert_eq!(
        pick_scope(Some("c"), None, Some(&as_off)).as_deref(),
        Some("c offline_access")
    );
    assert_eq!(
        pick_scope(None, Some(&prm), Some(&as_off)).as_deref(),
        Some("p1 p2 offline_access")
    );
    assert_eq!(
        pick_scope(Some("offline_access c"), None, Some(&as_off)).as_deref(),
        Some("offline_access c")
    );
    assert_eq!(
        pick_scope(None, Some(&empty), Some(&as_off)).as_deref(),
        Some("offline_access")
    );
    assert_eq!(
        pick_scope(None, None, Some(&as_off)).as_deref(),
        Some("offline_access")
    );
    // A scope that only contains the word is not the scope.
    assert_eq!(
        pick_scope(Some("offline_access_x"), None, Some(&as_off)).as_deref(),
        Some("offline_access_x offline_access")
    );
}

#[test]
fn canonical_resource_cases() {
    let c = |s: &str| canonical_resource(&url(s));
    assert_eq!(c("https://h/mcp/"), "https://h/mcp");
    assert_eq!(c("https://h/mcp"), "https://h/mcp");
    assert_eq!(c("https://h/"), "https://h/");
    assert_eq!(c("https://h"), "https://h/");
    assert_eq!(c("https://h/mcp#f"), "https://h/mcp");
    assert_eq!(c("https://h/mcp/#f"), "https://h/mcp");
    assert_eq!(c("https://H:443/mcp?x=1"), "https://h/mcp?x=1");
}

// Phase 5 Task 7: the token endpoint's answer (`mcp/oauth/token.rs`).

fn answer(status: u16, body: &Value) -> Result<McpTokens, TokenFail> {
    parse_token_answer(status, body.to_string().as_bytes())
}

fn good() -> Value {
    json!({
        "access_token": "mcp-access-1",
        "token_type": "Bearer",
        "expires_in": 3600,
        "refresh_token": "mcp-refresh-1",
        "scope": "mcp.read offline_access",
    })
}

fn with(key: &str, v: Value) -> Value {
    let mut b = good();
    b[key] = v;
    b
}

#[test]
fn token_answer_errors() {
    assert_eq!(
        answer(400, &json!({"error": "invalid_grant"})).unwrap_err(),
        TokenFail::OAuth("invalid_grant".into())
    );
    // An OAuth error is reported whatever the status, before the status is looked at.
    assert_eq!(
        answer(
            200,
            &json!({"error": "invalid_client", "access_token": "a"})
        )
        .unwrap_err(),
        TokenFail::OAuth("invalid_client".into())
    );
    assert_eq!(
        answer(503, &json!({"error": "temporarily_unavailable"})).unwrap_err(),
        TokenFail::OAuth("temporarily_unavailable".into())
    );
    // A code outside `[a-z_]{1,64}` is not repeated.
    assert_eq!(
        answer(400, &json!({"error": "<b>Bad</b> things"})).unwrap_err(),
        TokenFail::OAuth("error".into())
    );
    assert_eq!(
        parse_token_answer(502, b"Bad Gateway").unwrap_err(),
        TokenFail::Http(502)
    );
    assert_eq!(
        answer(401, &json!({"error": 5})).unwrap_err(),
        TokenFail::Http(401)
    );
    assert_eq!(answer(500, &good()).unwrap_err(), TokenFail::Http(500));
    assert_eq!(
        parse_token_answer(200, b"not-json").unwrap_err(),
        TokenFail::NotUnderstood
    );
    assert_eq!(
        parse_token_answer(200, b"[1]").unwrap_err(),
        TokenFail::NotUnderstood
    );
}

/// pi-mcp reads only a JSON object (`isObject`, `PMO/flow.js` L118): an array is neither tokens
/// nor an OAuth error, though serde would fill a struct from it by position.
#[test]
fn token_answer_must_be_object() {
    assert_eq!(
        parse_token_answer(
            200,
            br#"["mcp-access-1","Bearer",3600,"s","mcp-refresh-1"]"#
        )
        .unwrap_err(),
        TokenFail::NotUnderstood
    );
    assert_eq!(
        parse_token_answer(200, br#"["invalid_grant"]"#).unwrap_err(),
        TokenFail::NotUnderstood
    );
    assert_eq!(
        parse_token_answer(400, br#"["invalid_grant"]"#).unwrap_err(),
        TokenFail::Http(400)
    );
    assert_eq!(
        parse_token_answer(400, b"\"invalid_grant\"").unwrap_err(),
        TokenFail::Http(400)
    );
}

#[test]
fn token_answer_checks() {
    let t = answer(200, &good()).unwrap();
    assert_eq!(t.access.as_str(), "mcp-access-1");
    assert_eq!(
        t.refresh.as_deref().map(String::as_str),
        Some("mcp-refresh-1")
    );
    assert_eq!(t.expires_in, Some(3600.0));
    assert_eq!(t.scope.as_deref(), Some("mcp.read offline_access"));
    // 8 KiB of visible ASCII is the longest access token.
    assert!(answer(200, &with("access_token", json!("a".repeat(8 * 1024)))).is_ok());

    for (key, v) in [
        ("token_type", json!("mac")),
        ("token_type", json!(null)),
        ("token_type", json!("")),
        ("access_token", json!("")),
        ("access_token", json!(null)),
        ("access_token", json!(7)),
        ("access_token", json!("a".repeat(9 * 1024))),
        ("access_token", json!("a".repeat(8 * 1024 + 1))),
        ("access_token", json!("mcp access")),
        ("access_token", json!("mcp\naccess")),
        ("access_token", json!("mcp-accès")),
        ("expires_in", json!(0)),
        ("expires_in", json!(-1)),
        ("expires_in", json!("abc")),
        ("expires_in", json!("0")),
        ("expires_in", json!(" ")),
        ("expires_in", json!("Infinity")),
        ("expires_in", json!("inf")),
        ("expires_in", json!("NaN")),
        ("expires_in", json!("0x")),
        ("expires_in", json!("0x1g")),
        ("expires_in", json!("-0x10")),
        ("expires_in", json!("é5")),
        ("expires_in", json!("5é")),
        ("expires_in", json!("1e")),
        ("expires_in", json!(".")),
        ("expires_in", json!(true)),
        ("expires_in", json!([])),
        ("scope", json!(5)),
        ("refresh_token", json!(5)),
    ] {
        assert_eq!(
            answer(200, &with(key, v.clone())).unwrap_err(),
            TokenFail::NotUnderstood,
            "{key}: {v}"
        );
    }
    let mut missing = good();
    missing.as_object_mut().unwrap().remove("access_token");
    assert_eq!(answer(200, &missing).unwrap_err(), TokenFail::NotUnderstood);
    let mut missing = good();
    missing.as_object_mut().unwrap().remove("token_type");
    assert_eq!(answer(200, &missing).unwrap_err(), TokenFail::NotUnderstood);
}

/// Review Focus 5: the shapes pi-mcp's `parseOAuthTokens` accepts.
#[test]
fn token_answer_lenient_shapes() {
    let body = json!({
        "access_token": "mcp-access-1",
        "token_type": "BEARER",
        "expires_in": "3600",
        "scope": "",
        "refresh_token": null,
    });
    let t = answer(200, &body).unwrap();
    assert_eq!(t.expires_in, Some(3600.0));
    assert_eq!(t.scope, None);
    assert!(t.refresh.is_none());

    for tt in ["bearer", "Bearer", "bEaReR"] {
        assert!(answer(200, &with("token_type", json!(tt))).is_ok(), "{tt}");
    }
    // `expires_in`: absent, null and "" are absent; strings are read as JavaScript's `Number`.
    let mut absent = good();
    absent.as_object_mut().unwrap().remove("expires_in");
    assert_eq!(answer(200, &absent).unwrap().expires_in, None);
    for (v, want) in [
        (json!(null), None),
        (json!(""), None),
        (json!(0.5), Some(0.5)),
        (json!(" 60 "), Some(60.0)),
        (json!("1e3"), Some(1000.0)),
        (json!("0x10"), Some(16.0)),
        (json!(".5"), Some(0.5)),
        (json!("+7"), Some(7.0)),
    ] {
        assert_eq!(
            answer(200, &with("expires_in", v.clone()))
                .unwrap()
                .expires_in,
            want,
            "{v}"
        );
    }
    assert_eq!(
        answer(200, &with("scope", json!(null))).unwrap().scope,
        None
    );
    let mut no_scope = good();
    no_scope.as_object_mut().unwrap().remove("scope");
    assert_eq!(answer(200, &no_scope).unwrap().scope, None);
    assert!(answer(200, &with("refresh_token", json!("")))
        .unwrap()
        .refresh
        .is_none());
    // Any 2xx carries tokens.
    assert!(answer(201, &good()).is_ok());
}

#[test]
fn token_debug_redacted() {
    let t = answer(200, &good()).unwrap();
    let d = format!("{t:?}");
    for needle in ["mcp-access-1", "mcp-refresh-1", "mcp.read"] {
        assert!(!d.contains(needle), "{d}");
    }
    assert!(d.contains("3600"), "{d}");
    for (status, body) in [
        (200, &b"secret-body-text"[..]),
        (502, &b"secret-body-text"[..]),
        (
            200,
            &br#"{"access_token":"secret-body-text","token_type":"mac"}"#[..],
        ),
        (
            400,
            &br#"{"error":"secret body text","error_description":"secret-body-text"}"#[..],
        ),
    ] {
        let e = parse_token_answer(status, body).unwrap_err();
        assert!(!format!("{e:?}").contains("secret"), "{e:?}");
    }
}
