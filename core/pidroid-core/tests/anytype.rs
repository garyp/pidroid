//! The Anytype link (Anytype phase Task 3): each connect code's state, the memory-only key,
//! single flight, the backoff, loss handling and late connects, against a scripted bridge.

mod common;

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::anytype::{FakeAnytypeHost, Scripted};
use pidroid_core::anytype::{
    code, trusted_certs, AnytypeHost, AnytypeLink, AnytypeServer, AnytypeState, HopFailure,
    ANYTYPE_TRUSTED_CERTS,
};
use pidroid_core::egress::EgressSecrets;
use pidroid_core::mcp::{AnytypeTier, ANYTYPE_DEFAULT_PACKAGE};

const NAME: &str = "anytype";
const SECRET: &str = "mcp-anytype";
/// Test values only; never a real key.
const KEY: &str = "test-key";
const KEY2: &str = "test-key-2";

fn server(on: bool) -> AnytypeServer {
    AnytypeServer {
        name: NAME.into(),
        package: ANYTYPE_DEFAULT_PACKAGE.into(),
        tier: AnytypeTier::Small,
        on,
    }
}

fn new_link(host: &Arc<FakeAnytypeHost>) -> Arc<AnytypeLink> {
    let host: Arc<dyn AnytypeHost> = host.clone();
    let link = AnytypeLink::new(Some(host), Arc::default(), trusted_certs(None));
    link.configure(Some(server(true)));
    link
}

fn addr(port: u16) -> SocketAddr {
    SocketAddr::from(([127, 0, 0, 1], port))
}

fn has_key(secrets: &EgressSecrets) -> bool {
    secrets.bindings().iter().any(|b| b.name == SECRET)
}

fn state(link: &AnytypeLink) -> AnytypeState {
    link.state(NAME).expect("the Anytype server's state")
}

/// Waits (up to `secs` of tokio time) for the state to satisfy `f`.
async fn until_in(
    link: &AnytypeLink,
    secs: u64,
    f: impl Fn(&AnytypeState) -> bool,
) -> AnytypeState {
    let mut rx = link.changes();
    tokio::time::timeout(Duration::from_secs(secs), async {
        loop {
            let s = state(link);
            if f(&s) {
                return s;
            }
            rx.changed().await.unwrap();
        }
    })
    .await
    .unwrap_or_else(|_| panic!("state stayed {:?}", state(link)))
}

async fn until(link: &AnytypeLink, f: impl Fn(&AnytypeState) -> bool) -> AnytypeState {
    until_in(link, 10, f).await
}

fn settled(s: &AnytypeState) -> bool {
    !matches!(s, AnytypeState::Connecting)
}

/// Waits (real time) until `f` holds, for things outside the state (host calls).
async fn eventually(what: &str, f: impl Fn() -> bool) {
    for _ in 0..500 {
        if f() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("never: {what}");
}

fn closes(host: &FakeAnytypeHost) -> usize {
    host.calls()
        .iter()
        .filter(|c| c.starts_with("close "))
        .count()
}

#[tokio::test]
async fn each_code_to_its_state() {
    let base = "http://127.0.0.1:41234";
    let cases: Vec<(Scripted, AnytypeState, &str, &str)> = vec![
        (
            Scripted::ok(41234, KEY),
            AnytypeState::Ready {
                port: 41234,
                generation: 0,
            },
            "ready",
            "Connected",
        ),
        (
            Scripted::reply(code::NOT_LOGGED_IN, None, None),
            AnytypeState::NotSignedIn,
            "not-signed-in",
            "Open Anytype and sign in, then tap Reconnect.",
        ),
        (
            Scripted::reply(code::APPROVAL_REQUIRED, None, None),
            AnytypeState::ApprovalNeeded,
            "approval-needed",
            "Anytype has not allowed PiDroid yet.",
        ),
        (
            Scripted::reply(code::NOT_INSTALLED, None, None),
            AnytypeState::NotInstalled,
            "not-installed",
            "Anytype with connected apps is not installed. PiDroid works with Anytype builds that include the connected-apps bridge (Android 15 or newer).",
        ),
        (
            Scripted::reply(code::UNTRUSTED, Some(base), Some(KEY)),
            AnytypeState::Untrusted,
            "untrusted",
            "An app that offers the Anytype bridge is installed, but it is not signed by a build PiDroid trusts, so PiDroid will not connect to it.",
        ),
    ];
    for (reply, want, name, line) in cases {
        let host = FakeAnytypeHost::new();
        host.script_seq(vec![reply.clone()]);
        let link = new_link(&host);
        let secrets = EgressSecrets::default();
        link.attach(secrets.clone());
        let got = until(&link, settled).await;
        match (&got, &want) {
            (AnytypeState::Ready { port, .. }, AnytypeState::Ready { port: p, .. }) => {
                assert_eq!(port, p)
            }
            _ => assert_eq!(got, want, "{reply:?}"),
        }
        assert_eq!(got.name(), name);
        assert_eq!(got.line(), line);
        let ready = matches!(want, AnytypeState::Ready { .. });
        assert_eq!(has_key(&secrets), ready, "{reply:?}");
        assert_eq!(link.installed().is_some(), ready);
        if ready {
            let b = secrets
                .bindings()
                .into_iter()
                .find(|b| b.name == SECRET)
                .unwrap();
            assert_eq!(b.origins, ["http://127.0.0.1:41234"]);
            assert_eq!(b.method, "anytype_bridge");
            assert_eq!(b.auths[0].header, "authorization");
            assert_eq!(b.auths[0].prefix, "Bearer ");
            assert_eq!(link.installed(), Some((addr(41234), AnytypeTier::Small)));
            assert_eq!(link.last_addr(), Some(addr(41234)));
            assert!(!format!("{got:?}").contains(KEY));
        }
        let pin = ANYTYPE_TRUSTED_CERTS[0];
        assert_eq!(
            host.calls()[..2],
            [
                "find".to_string(),
                format!("connect {ANYTYPE_DEFAULT_PACKAGE} {pin}")
            ]
        );
        assert_eq!(host.connects(), 1, "no retry after {reply:?}");
        link.detach();
    }

    // The failures the backoff retries: attached, a reconnect is scheduled; from Settings
    // with no runtime, the state is Failed with the code's name.
    let failures = [
        (
            Scripted::reply(code::START_FAILED, None, None),
            2,
            "START_FAILED",
        ),
        (
            Scripted::reply(code::API_FAILED, None, None),
            3,
            "API_FAILED",
        ),
        (Scripted::reply(code::INTERNAL, None, None), 4, "INTERNAL"),
        (Scripted::reply(77, None, None), 77, "code 77"),
        (Scripted::Err("binder died".into()), 4, "INTERNAL"),
    ];
    for (reply, c, cname) in failures {
        let host = FakeAnytypeHost::new();
        host.script_seq(vec![reply.clone()]);
        host.script(code::APPROVAL_REQUIRED, None, None);
        let link = new_link(&host);
        let secrets = EgressSecrets::default();
        link.attach(secrets.clone());
        let got = until(&link, settled).await;
        assert_eq!(got, AnytypeState::Reconnecting { attempt: 2 }, "{reply:?}");
        assert_eq!(got.name(), "reconnecting");
        assert_eq!(got.line(), "Reconnecting…");
        link.detach();

        let host = FakeAnytypeHost::new();
        host.script(0, None, None);
        host.script_seq(vec![reply.clone()]);
        let link = new_link(&host);
        let got = link.connect_now().await;
        assert_eq!(got, AnytypeState::Failed { code: c }, "{reply:?}");
        assert_eq!(state(&link), got);
        assert_eq!(got.name(), "failed");
        assert_eq!(
            got.line(),
            format!("Anytype could not connect ({cname}). Tap Reconnect.")
        );
        eventually("the failed connect unbinds", || closes(&host) == 1).await;
    }

    // From Settings with no runtime, an OK connect unbinds at once and installs nothing.
    let host = FakeAnytypeHost::new();
    host.script_seq(vec![Scripted::ok(41234, KEY)]);
    let link = new_link(&host);
    assert_eq!(link.connect_now().await, AnytypeState::Idle);
    assert_eq!(state(&link).line(), "Not connected");
    assert_eq!(link.installed(), None);
    eventually("the OK connect unbinds", || {
        host.calls().last().map(String::as_str) == Some("close io.anytype.app")
    })
    .await;

    // Connecting's line.
    assert_eq!(AnytypeState::Connecting.line(), "Connecting…");
    assert_eq!(AnytypeState::Connecting.name(), "connecting");
    assert_eq!(AnytypeState::Idle.name(), "idle");
}

#[tokio::test]
async fn malformed_base_url_fails_internal() {
    for bad in [
        "http://10.0.0.1:80",
        "http://127.0.0.1:80/x",
        "https://127.0.0.1:41234",
        "http://u@127.0.0.1:41234",
    ] {
        let host = FakeAnytypeHost::new();
        host.script(code::OK, Some(bad), Some(KEY));
        let link = new_link(&host);
        let secrets = EgressSecrets::default();
        link.attach(secrets.clone());
        let got = until(&link, settled).await;
        assert_eq!(
            got,
            AnytypeState::Failed {
                code: code::INTERNAL
            },
            "{bad}"
        );
        assert!(secrets.bindings().is_empty(), "{bad}");
        assert_eq!(link.installed(), None);
        assert_eq!(link.last_addr(), None);
        eventually("the bad endpoint unbinds", || closes(&host) == 1).await;
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(host.connects(), 1, "no retry after {bad}");
        link.detach();
    }
    // An OK with no key installs nothing either.
    let host = FakeAnytypeHost::new();
    host.script(code::OK, Some("http://127.0.0.1:41234"), None);
    let link = new_link(&host);
    let secrets = EgressSecrets::default();
    link.attach(secrets.clone());
    let got = until(&link, settled).await;
    assert_eq!(
        got,
        AnytypeState::Failed {
            code: code::INTERNAL
        }
    );
    assert!(secrets.bindings().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn single_flight() {
    let host = FakeAnytypeHost::new();
    host.script(code::OK, Some("http://127.0.0.1:41234"), Some(KEY));
    host.hold_connect();
    let link = new_link(&host);
    let secrets = EgressSecrets::default();
    link.attach(secrets.clone());
    let calls: Vec<_> = (0..3)
        .map(|_| {
            let link = link.clone();
            tokio::spawn(async move { link.connect_now().await })
        })
        .collect();
    eventually("a connect is in flight", || host.connects() == 1).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(state(&link), AnytypeState::Connecting);
    host.release_connect();
    for c in calls {
        let got = c.await.unwrap();
        assert!(
            matches!(got, AnytypeState::Ready { port: 41234, .. }),
            "{got:?}"
        );
    }
    assert_eq!(host.connects(), 1);
    assert!(has_key(&secrets));
}

#[tokio::test(start_paused = true)]
async fn backoff_then_failed() {
    let host = FakeAnytypeHost::new();
    host.script(code::INTERNAL, None, None);
    let link = new_link(&host);
    let secrets = EgressSecrets::default();
    link.attach(secrets.clone());
    let got = until_in(&link, 10_000, |s| matches!(s, AnytypeState::Failed { .. })).await;
    assert_eq!(
        got,
        AnytypeState::Failed {
            code: code::INTERNAL
        }
    );
    assert_eq!(host.connects(), 10);
    let t = host.connect_times();
    let gaps: Vec<u64> = t
        .windows(2)
        .map(|w| (w[1] - w[0]).as_millis() as u64)
        .collect();
    assert_eq!(
        gaps,
        [1_000, 5_000, 30_000, 30_000, 30_000, 30_000, 30_000, 30_000, 30_000]
    );
    tokio::time::sleep(Duration::from_secs(300)).await;
    assert_eq!(host.connects(), 10, "no try after Failed");
    assert!(!has_key(&secrets));
}

#[tokio::test(start_paused = true)]
async fn backoff_stops_at_not_signed_in() {
    let host = FakeAnytypeHost::new();
    host.script_seq(vec![
        Scripted::reply(code::INTERNAL, None, None),
        Scripted::reply(code::START_FAILED, None, None),
        Scripted::reply(code::NOT_LOGGED_IN, None, None),
    ]);
    host.script(code::INTERNAL, None, None);
    let link = new_link(&host);
    link.attach(EgressSecrets::default());
    let got = until_in(&link, 1_000, |s| *s == AnytypeState::NotSignedIn).await;
    assert_eq!(got.line(), "Open Anytype and sign in, then tap Reconnect.");
    assert_eq!(host.connects(), 3);
    tokio::time::sleep(Duration::from_secs(300)).await;
    assert_eq!(host.connects(), 3);
    assert_eq!(state(&link), AnytypeState::NotSignedIn);
}

#[tokio::test(start_paused = true)]
async fn backoff_stops_on_detach() {
    let host = FakeAnytypeHost::new();
    host.script(code::INTERNAL, None, None);
    let link = new_link(&host);
    let secrets = EgressSecrets::default();
    link.attach(secrets.clone());
    until(&link, |s| *s == AnytypeState::Reconnecting { attempt: 3 }).await;
    let tries = host.connects();
    assert_eq!(tries, 2);
    link.detach();
    assert_eq!(state(&link), AnytypeState::Idle);
    tokio::time::sleep(Duration::from_secs(600)).await;
    assert_eq!(host.connects(), tries, "no connect after detach");
    assert_eq!(state(&link), AnytypeState::Idle);
    assert_eq!(host.calls().last().unwrap(), "close io.anytype.app");
    assert!(!has_key(&secrets));
}

#[tokio::test(start_paused = true)]
async fn loss_drops_key_first() {
    for how in ["lost", "unauthorized", "refused"] {
        let host = FakeAnytypeHost::new();
        host.script_seq(vec![Scripted::ok(41234, KEY), Scripted::ok(41235, KEY2)]);
        let link = new_link(&host);
        let secrets = EgressSecrets::default();
        link.attach(secrets.clone());
        until(&link, |s| matches!(s, AnytypeState::Ready { .. })).await;
        assert!(has_key(&secrets));
        let seen = Arc::new(Mutex::new(Vec::new()));
        {
            let (seen, secrets) = (seen.clone(), secrets.clone());
            host.on_connect(move || seen.lock().unwrap().push(has_key(&secrets)));
        }
        // Another package's loss or another server's hop changes nothing.
        link.lost("com.other.app");
        link.hop_failed("docs", HopFailure::Unauthorized);
        assert!(has_key(&secrets));
        match how {
            "lost" => link.lost(ANYTYPE_DEFAULT_PACKAGE),
            "unauthorized" => link.hop_failed(NAME, HopFailure::Unauthorized),
            _ => link.hop_failed(NAME, HopFailure::Refused),
        }
        // Dropped before anything is scheduled, let alone connected.
        assert!(!has_key(&secrets), "{how}");
        assert_eq!(link.installed(), None);
        assert_eq!(state(&link), AnytypeState::Reconnecting { attempt: 1 });
        assert_eq!(link.last_addr(), Some(addr(41234)));
        let got = until(&link, |s| matches!(s, AnytypeState::Ready { .. })).await;
        assert!(
            matches!(got, AnytypeState::Ready { port: 41235, .. }),
            "{got:?}"
        );
        assert_eq!(*seen.lock().unwrap(), [false], "{how}");
        assert_eq!(link.installed(), Some((addr(41235), AnytypeTier::Small)));
        assert_eq!(host.connects(), 2);
        link.detach();
    }
}

#[tokio::test(start_paused = true)]
async fn find_rechecks_pin() {
    let host = FakeAnytypeHost::new();
    host.script(code::OK, Some("http://127.0.0.1:41234"), Some(KEY));
    let link = new_link(&host);
    let secrets = EgressSecrets::default();
    link.attach(secrets.clone());
    until(&link, |s| matches!(s, AnytypeState::Ready { .. })).await;
    assert_eq!(host.connects(), 1);

    // Re-signed by someone else: found only as untrusted.
    host.set_found(vec![], vec![ANYTYPE_DEFAULT_PACKAGE]);
    link.lost(ANYTYPE_DEFAULT_PACKAGE);
    let got = until(&link, |s| *s == AnytypeState::Untrusted).await;
    assert_eq!(got.name(), "untrusted");
    assert_eq!(host.connects(), 1);
    assert!(!has_key(&secrets));

    // Uninstalled.
    host.set_found(vec![], vec![]);
    assert_eq!(link.connect_now().await, AnytypeState::NotInstalled);
    assert_eq!(host.connects(), 1);
    tokio::time::sleep(Duration::from_secs(300)).await;
    assert_eq!(host.connects(), 1, "no retry");
    let finds = host.calls().iter().filter(|c| *c == "find").count();
    assert_eq!(finds, 3);

    // Trusted only under another pin than the one passed: the answer is refused, nothing found.
    host.set_found(vec![(ANYTYPE_DEFAULT_PACKAGE, &"ab".repeat(32))], vec![]);
    assert_eq!(link.connect_now().await, AnytypeState::NotInstalled);
    assert_eq!(host.connects(), 1);
}

#[tokio::test]
async fn late_connect_after_off_installs_nothing() {
    for change in [Some(server(false)), None] {
        let host = FakeAnytypeHost::new();
        host.script(code::OK, Some("http://127.0.0.1:41234"), Some(KEY));
        host.hold_connect();
        let link = new_link(&host);
        let secrets = EgressSecrets::default();
        link.attach(secrets.clone());
        eventually("a connect is in flight", || host.connects() == 1).await;
        let deleted = change.is_none();
        link.configure(change);
        if !deleted {
            assert_eq!(state(&link), AnytypeState::Idle);
        }
        host.release_connect();
        // The late connect's binding is closed (once by configure, once when it lands).
        eventually("the late connect is closed", || closes(&host) == 2).await;
        if deleted {
            assert_eq!(link.state(NAME), None);
        } else {
            assert_eq!(state(&link), AnytypeState::Idle);
        }
        assert!(secrets.bindings().is_empty());
        assert_eq!(link.installed(), None);
        assert_eq!(link.last_addr(), None);
        assert_eq!(host.connects(), 1);
    }
}

#[tokio::test]
async fn lost_while_connect_held_returns() {
    let host = FakeAnytypeHost::new();
    host.script(code::OK, Some("http://127.0.0.1:41234"), Some(KEY));
    host.hold_connect();
    let link = new_link(&host);
    let secrets = EgressSecrets::default();
    link.attach(secrets.clone());
    eventually("a connect is in flight", || host.connects() == 1).await;
    let (tx, rx) = std::sync::mpsc::channel();
    {
        let link = link.clone();
        std::thread::spawn(move || {
            link.lost(ANYTYPE_DEFAULT_PACKAGE);
            link.hop_failed(NAME, HopFailure::Refused);
            tx.send(()).unwrap();
        });
    }
    let returned = rx.recv_timeout(Duration::from_secs(1));
    // Released first, so a failure here fails the test rather than hanging it.
    host.release_connect();
    returned.expect("lost returns while a connect is held");
    // The held connect's answer is stale; the reconnect installs a fresh one.
    let got = until(&link, |s| matches!(s, AnytypeState::Ready { .. })).await;
    assert!(matches!(got, AnytypeState::Ready { port: 41234, .. }));
    assert_eq!(host.connects(), 2);
    assert!(has_key(&secrets));
}
