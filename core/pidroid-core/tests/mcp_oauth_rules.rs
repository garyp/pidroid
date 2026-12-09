//! Phase 5 Task 4: the pure MCP sign-in rules (`mcp/oauth/rules.rs`). `vectors_match` runs the
//! shared vectors that `runtime-js/test/mcp-oauth-parity.test.mjs` checks against pi-mcp 1.8.0.

use pidroid_core::mcp::oauth::rules::{
    as_metadata_urls, canonical_resource, check_iss, parse_www_authenticate, pick_scope, prm_urls,
    select_resource, step_up_scope, IssError,
};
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
