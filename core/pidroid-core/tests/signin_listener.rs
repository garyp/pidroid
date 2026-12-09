//! Plan 2h Task 4: PKCE, `state` and the loopback callback listener (spec C12, C20), over real
//! sockets on port 0.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures::FutureExt as _;
use pidroid_core::mcp::oauth::rules::IssError;
use pidroid_core::signin::listener::{
    check_callback_for_test, Callback, Complete, Expect, IssRule, Listener, Outcome, Reject,
};
use pidroid_core::signin::pages::{error_page, success_page};
use pidroid_core::signin::pkce::{challenge_of, pkce, random_token, uuid_v4};
use pidroid_core::signin::MAX_CONNECTIONS;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use zeroize::Zeroizing;

const STATE: &str = "right-state_value";
const PATH: &str = "/auth/callback";
const SUCCESS: &str = "PiDroid is signed in to Example. You can close this tab.";
const FAILURE: &str = "Sign-in did not finish. Return to PiDroid to try again.";

/// What the listener handed to `complete`.
#[derive(Clone, Default)]
struct Seen(Arc<Mutex<Vec<Outcome>>>, Arc<AtomicUsize>);

impl Seen {
    fn len(&self) -> usize {
        self.0.lock().unwrap().len()
    }
    /// Completions that ran to their end.
    fn finished(&self) -> usize {
        self.1.load(Ordering::SeqCst)
    }
    fn take(&self) -> Vec<Outcome> {
        std::mem::take(&mut *self.0.lock().unwrap())
    }
}

fn expect_with(state: Option<&str>, need_client_id: bool) -> Expect {
    Expect {
        path: PATH.into(),
        state: state.map(|s| Zeroizing::new(s.to_string())),
        need_client_id,
        iss: None,
        claimed: Arc::new(AtomicBool::new(false)),
    }
}

fn complete(seen: &Seen, delay: Duration, result: bool) -> Complete {
    let seen = seen.clone();
    Arc::new(move |o: Outcome| {
        let seen = seen.clone();
        async move {
            seen.0.lock().unwrap().push(o);
            tokio::time::sleep(delay).await;
            seen.1.fetch_add(1, Ordering::SeqCst);
            result
        }
        .boxed()
    })
}

async fn start(expect: Expect, seen: &Seen, delay: Duration, result: bool) -> Listener {
    Listener::bind(0, expect, "Example".into(), complete(seen, delay, result))
        .await
        .unwrap()
}

async fn chatgpt(seen: &Seen) -> Listener {
    start(expect_with(Some(STATE), true), seen, Duration::ZERO, true).await
}

struct Answer {
    status: u16,
    head: String,
    body: String,
}

/// Sends one raw request and reads the whole answer up to EOF.
async fn raw(port: u16, request: &str) -> Answer {
    let mut s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    s.write_all(request.as_bytes()).await.unwrap();
    let mut buf = Vec::new();
    tokio::time::timeout(Duration::from_secs(5), s.read_to_end(&mut buf))
        .await
        .expect("answer within 5 s")
        .unwrap();
    parse(&buf)
}

fn parse(buf: &[u8]) -> Answer {
    let text = String::from_utf8_lossy(buf).to_string();
    let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    let status = head
        .split(' ')
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or_else(|| panic!("no status in {head:?}"));
    Answer {
        status,
        head: head.to_ascii_lowercase(),
        body: body.to_string(),
    }
}

async fn get(port: u16, target: &str) -> Answer {
    raw(
        port,
        &format!("GET {target} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n"),
    )
    .await
}

fn good_target() -> String {
    format!("{PATH}?code=the-code&state={STATE}&client_id=issued-client")
}

fn ended(l: &Listener) -> bool {
    *l.ended().borrow()
}

async fn wait_ended(l: &Listener) {
    let mut rx = l.ended();
    tokio::time::timeout(Duration::from_secs(5), rx.wait_for(|e| *e))
        .await
        .expect("listener ended")
        .unwrap();
}

#[test]
fn pkce_rfc7636_vector() {
    assert_eq!(
        challenge_of("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
        "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
    );
    let p = pkce();
    assert_eq!(p.verifier.len(), 43);
    assert_eq!(p.challenge, challenge_of(&p.verifier));
    assert_ne!(pkce().verifier, p.verifier);
    let t = random_token();
    assert_eq!(t.len(), 43);
    assert!(t
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'));
}

#[test]
fn uuid_v4_shape() {
    let re =
        regex::Regex::new("^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$")
            .unwrap();
    for _ in 0..64 {
        let u = uuid_v4();
        assert!(re.is_match(&u), "{u}");
    }
    assert_ne!(uuid_v4(), uuid_v4());
}

#[tokio::test]
async fn wrong_method_or_path_404_keeps_waiting() {
    let seen = Seen::default();
    let l = chatgpt(&seen).await;
    let port = l.port();
    let a = raw(
        port,
        &format!(
            "POST {} HTTP/1.1\r\nHost: x\r\nContent-Length: 0\r\n\r\n",
            good_target()
        ),
    )
    .await;
    assert_eq!(a.status, 404);
    let a = get(
        port,
        &format!("/auth/callbackx?code=c&state={STATE}&client_id=x"),
    )
    .await;
    assert_eq!(a.status, 404);
    assert_eq!(get(port, "/").await.status, 404);
    assert!(!ended(&l));
    assert_eq!(seen.len(), 0);
    let a = get(port, &good_target()).await;
    assert_eq!(a.status, 200);
    assert!(a.body.contains(SUCCESS), "{}", a.body);
    wait_ended(&l).await;
}

#[tokio::test]
async fn state_checked_first() {
    let seen = Seen::default();
    let l = chatgpt(&seen).await;
    let port = l.port();
    assert_eq!(
        get(port, &format!("{PATH}?code=c&client_id=x"))
            .await
            .status,
        400
    );
    assert_eq!(
        get(port, &format!("{PATH}?code=c&state=wrong&client_id=x"))
            .await
            .status,
        400
    );
    assert!(!ended(&l));
    assert_eq!(seen.len(), 0);
}

#[tokio::test]
async fn signin_error_without_matching_state_is_ignored() {
    let seen = Seen::default();
    let l = chatgpt(&seen).await;
    let port = l.port();
    assert_eq!(
        get(port, &format!("{PATH}?error=access_denied"))
            .await
            .status,
        400
    );
    assert_eq!(
        get(port, &format!("{PATH}?error=access_denied&state=wrong"))
            .await
            .status,
        400
    );
    assert!(!ended(&l));
    assert_eq!(seen.len(), 0);
    assert_eq!(get(port, &good_target()).await.status, 200);
    wait_ended(&l).await;
    let got = seen.take();
    assert_eq!(got.len(), 1);
    assert!(matches!(&got[0], Outcome::Claimed(c) if c.code.as_str() == "the-code"));
}

#[tokio::test]
async fn state_param_variants() {
    // Refused, each keeps the sign-in waiting.
    let seen = Seen::default();
    let l = chatgpt(&seen).await;
    let port = l.port();
    for q in [
        "code=c&client_id=x&state=".to_string(),
        format!("code=c&client_id=x&state={STATE}&state={STATE}"),
    ] {
        assert_eq!(get(port, &format!("{PATH}?{q}")).await.status, 400, "{q}");
    }
    assert!(!ended(&l));
    // The right value percent-encoded in full is the same value.
    let enc: String = STATE.bytes().map(|b| format!("%{b:02X}")).collect();
    assert_eq!(
        get(port, &format!("{PATH}?code=c&client_id=x&state={enc}"))
            .await
            .status,
        200
    );
    wait_ended(&l).await;

    // A state holding `+`: `%2B` is accepted, a literal `+` decodes to a space and is refused.
    let seen = Seen::default();
    let l = start(expect_with(Some("a+b"), true), &seen, Duration::ZERO, true).await;
    let port = l.port();
    assert_eq!(
        get(port, &format!("{PATH}?code=c&client_id=x&state=a+b"))
            .await
            .status,
        400
    );
    assert!(!ended(&l));
    assert_eq!(
        get(port, &format!("{PATH}?code=c&client_id=x&state=a%2Bb"))
            .await
            .status,
        200
    );
    wait_ended(&l).await;
}

#[tokio::test]
async fn error_with_state_ends() {
    let seen = Seen::default();
    let l = chatgpt(&seen).await;
    let a = get(
        l.port(),
        &format!("{PATH}?error=not_eligible&state={STATE}"),
    )
    .await;
    assert_eq!(a.status, 400);
    assert!(a.body.contains(FAILURE), "{}", a.body);
    wait_ended(&l).await;
    let got = seen.take();
    assert!(
        matches!(&got[..], [Outcome::ProviderError(e)] if e == "not_eligible"),
        "{got:?}"
    );

    let seen = Seen::default();
    let l = chatgpt(&seen).await;
    let a = get(
        l.port(),
        &format!("{PATH}?error=%3Cscript%3E&state={STATE}"),
    )
    .await;
    assert_eq!(a.status, 400);
    assert!(!a.body.contains("<script"), "{}", a.body);
    wait_ended(&l).await;
    let got = seen.take();
    assert!(
        matches!(&got[..], [Outcome::ProviderError(e)] if e == "error"),
        "{got:?}"
    );
}

#[tokio::test]
async fn missing_code_or_client_id_400() {
    let seen = Seen::default();
    let l = chatgpt(&seen).await;
    let port = l.port();
    for q in [
        format!("state={STATE}&client_id=x"),
        format!("state={STATE}&client_id=x&code="),
        format!("state={STATE}&code=c"),
        format!("state={STATE}&code=c&client_id="),
    ] {
        assert_eq!(get(port, &format!("{PATH}?{q}")).await.status, 400, "{q}");
    }
    assert!(!ended(&l));
    assert_eq!(seen.len(), 0);

    // OpenRouter: no `state`, no `client_id`; only `code` is needed.
    let seen = Seen::default();
    let l = start(expect_with(None, false), &seen, Duration::ZERO, true).await;
    assert_eq!(get(l.port(), PATH).await.status, 400);
    assert_eq!(get(l.port(), &format!("{PATH}?code=k")).await.status, 200);
    wait_ended(&l).await;
    let got = seen.take();
    assert!(
        matches!(&got[..], [Outcome::Claimed(c)] if c.code.as_str() == "k" && c.client_id.is_none()),
        "{got:?}"
    );
}

#[tokio::test]
async fn exchange_before_page() {
    for (result, status, text) in [(true, 200, SUCCESS), (false, 502, FAILURE)] {
        let seen = Seen::default();
        let l = start(
            expect_with(Some(STATE), true),
            &seen,
            Duration::from_millis(300),
            result,
        )
        .await;
        let mut s = TcpStream::connect(("127.0.0.1", l.port())).await.unwrap();
        let t0 = Instant::now();
        s.write_all(format!("GET {} HTTP/1.1\r\nHost: x\r\n\r\n", good_target()).as_bytes())
            .await
            .unwrap();
        let mut first = [0u8; 1];
        let early = tokio::time::timeout(Duration::from_millis(200), s.read(&mut first)).await;
        assert!(early.is_err(), "answered before the exchange finished");
        let mut buf = Vec::new();
        s.read_to_end(&mut buf).await.unwrap();
        assert!(t0.elapsed() >= Duration::from_millis(300));
        let a = parse(&buf);
        assert_eq!(a.status, status);
        assert!(a.body.contains(text), "{}", a.body);
        assert!(a.head.contains("cache-control: no-store"), "{}", a.head);
        assert!(a.head.contains("connection: close"), "{}", a.head);
        wait_ended(&l).await;
        assert_eq!(seen.len(), 1);
    }
}

#[tokio::test]
async fn second_callback_refused() {
    let seen = Seen::default();
    let l = chatgpt(&seen).await;
    let port = l.port();
    assert_eq!(get(port, &good_target()).await.status, 200);
    wait_ended(&l).await;
    assert!(TcpStream::connect(("127.0.0.1", port)).await.is_err());
    assert_eq!(seen.len(), 1);
}

#[tokio::test]
async fn listener_preconnect_then_callback() {
    let seen = Seen::default();
    let l = chatgpt(&seen).await;
    let port = l.port();
    let mut idle = Vec::new();
    for _ in 0..3 {
        idle.push(TcpStream::connect(("127.0.0.1", port)).await.unwrap());
    }
    // A wrong-path request asking for keep-alive: 404, then EOF at once (`Connection: close`).
    let mut s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    s.write_all(b"GET /nope HTTP/1.1\r\nHost: x\r\nConnection: keep-alive\r\n\r\n")
        .await
        .unwrap();
    let mut buf = Vec::new();
    tokio::time::timeout(Duration::from_secs(2), s.read_to_end(&mut buf))
        .await
        .expect("EOF after the 404")
        .unwrap();
    let a = parse(&buf);
    assert_eq!(a.status, 404);
    assert!(a.head.contains("connection: close"), "{}", a.head);
    // The idle preconnects are still open.
    for sock in &mut idle {
        let mut b = [0u8; 1];
        let r = tokio::time::timeout(Duration::from_millis(100), sock.read(&mut b)).await;
        assert!(r.is_err(), "an idle preconnect was closed early: {r:?}");
    }
    assert_eq!(get(port, &good_target()).await.status, 200);
    wait_ended(&l).await;
    for mut sock in idle {
        let mut b = Vec::new();
        let n = tokio::time::timeout(Duration::from_secs(2), sock.read_to_end(&mut b))
            .await
            .expect("idle preconnect closed after the end");
        // EOF or a reset both mean closed; nothing was ever sent on it.
        if let Ok(n) = n {
            assert_eq!(n, 0);
        }
    }
}

/// Floods a fresh ChatGPT listener with `target` on new connections until it stops answering:
/// the first 32 get `status`, the 33rd gets 429 and ends the sign-in (`TooManyRequests`), and
/// the port is free again.
async fn flood_bounded(target: &str, status: u16) {
    let seen = Seen::default();
    let l = chatgpt(&seen).await;
    let port = l.port();
    let mut answered = Vec::new();
    for _ in 0..40 {
        let Ok(mut s) = TcpStream::connect(("127.0.0.1", port)).await else {
            break;
        };
        let request = format!("GET {target} HTTP/1.1\r\nHost: x\r\n\r\n");
        if s.write_all(request.as_bytes()).await.is_err() {
            break;
        }
        let mut buf = Vec::new();
        let _ = tokio::time::timeout(Duration::from_secs(2), s.read_to_end(&mut buf)).await;
        if buf.is_empty() {
            break;
        }
        answered.push(parse(&buf).status);
        if answered.len() == 33 {
            wait_ended(&l).await;
        }
    }
    assert_eq!(answered.len(), 33, "{target}: {answered:?}");
    assert!(
        answered[..32].iter().all(|s| *s == status),
        "{target}: {answered:?}"
    );
    assert_eq!(answered[32], 429, "{target}");
    wait_ended(&l).await;
    let got = seen.take();
    assert!(
        matches!(&got[..], [Outcome::TooManyRequests]),
        "{target}: {got:?}"
    );
    // The port is free again.
    std::net::TcpListener::bind(("127.0.0.1", port)).expect("port free after the end");
}

/// Rust bounds a flood: 32 requests on a wrong path get 404, the 33rd ends the sign-in.
/// Class D (Decision 20; Phase 4b G2): guessing `state` on the right path is bounded the same
/// way, 32 wrong `state`s (400) and the 33rd ends it, so `state` cannot be brute-forced.
#[tokio::test]
async fn listener_flood_bounded_and_closed() {
    flood_bounded("/flood", 404).await;
    for guess in ["", "wrong", "right-state_valuX", "right-state_value2"] {
        let target = format!("{PATH}?code=c&state={guess}&client_id=issued-client");
        flood_bounded(&target, 400).await;
    }
}

#[tokio::test]
async fn check_callback_shared() {
    let seen = Seen::default();
    let expect = expect_with(Some(STATE), true);
    let claimed = expect.claimed.clone();
    let paste = expect_with(Some(STATE), true);
    let paste = Expect {
        claimed: claimed.clone(),
        ..paste
    };
    let cb: Callback =
        check_callback_for_test(&paste, &format!("code=pasted&state={STATE}&client_id=cid"))
            .unwrap();
    assert_eq!(cb.code.as_str(), "pasted");
    assert_eq!(cb.client_id.as_deref(), Some("cid"));
    assert!(matches!(
        check_callback_for_test(&paste, "code=c&state=wrong&client_id=x"),
        Err(Reject::KeepWaiting)
    ));
    assert!(matches!(
        check_callback_for_test(&paste, &format!("error=access_denied&state={STATE}")),
        Err(Reject::Ended(Outcome::ProviderError(e))) if e == "access_denied"
    ));
    // check_callback does not claim.
    assert!(!claimed.load(Ordering::SeqCst));

    let l = start(expect, &seen, Duration::ZERO, true).await;
    assert!(paste.try_claim_for_test());
    assert!(!paste.try_claim_for_test());
    let a = get(l.port(), &good_target()).await;
    assert_eq!(a.status, 409);
    assert_eq!(seen.len(), 0);
}

#[tokio::test]
async fn head_over_8k_431() {
    let seen = Seen::default();
    let l = chatgpt(&seen).await;
    let pad = "a".repeat(9000);
    let a = raw(
        l.port(),
        &format!(
            "GET {} HTTP/1.1\r\nHost: x\r\nX-Pad: {pad}\r\n\r\n",
            good_target()
        ),
    )
    .await;
    assert_eq!(a.status, 431);
    assert_eq!(seen.len(), 0);
    assert!(!ended(&l));
}

/// Class D (Decision 20; Phase 4b G2, the 2h ledger minor): requests hyper refuses before the
/// listener's handler runs, a head over 8 KiB (431) and an unparsable request (400), count
/// toward the 32-request cap like any other, so they cannot flood the listener unbounded: after
/// 32 of them the next request, even the right callback, gets 429 and ends the sign-in.
#[tokio::test]
async fn hyper_431_and_400_count_toward_cap() {
    let seen = Seen::default();
    let l = chatgpt(&seen).await;
    let pad = "a".repeat(9000);
    let over = format!("GET /x HTTP/1.1\r\nHost: x\r\nX-Pad: {pad}\r\n\r\n");
    for i in 0..16 {
        assert_eq!(raw(l.port(), &over).await.status, 431, "request {i}");
        assert_eq!(
            raw(l.port(), "NOT A REQUEST\r\n\r\n").await.status,
            400,
            "request {i}"
        );
    }
    assert!(!ended(&l));
    assert_eq!(seen.len(), 0);
    assert_eq!(get(l.port(), &good_target()).await.status, 429);
    wait_ended(&l).await;
    let got = seen.take();
    assert!(matches!(&got[..], [Outcome::TooManyRequests]), "{got:?}");
}

#[tokio::test]
async fn binds_loopback_only() {
    let seen = Seen::default();
    let l = chatgpt(&seen).await;
    let port = l.port();
    assert!(TcpStream::connect(("127.0.0.1", port)).await.is_ok());
    // The host's non-loopback address, found without sending anything.
    let host = std::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))
        .and_then(|u| u.connect(("192.0.2.1", 9)).map(|_| u))
        .and_then(|u| u.local_addr())
        .ok()
        .map(|a| a.ip())
        .filter(|ip| !ip.is_loopback() && !ip.is_unspecified());
    let Some(ip) = host else {
        eprintln!("no non-loopback IPv4 address; skipped");
        return;
    };
    let r = tokio::time::timeout(
        Duration::from_secs(2),
        TcpStream::connect(SocketAddr::new(ip, port)),
    )
    .await;
    assert!(
        !matches!(r, Ok(Ok(_))),
        "the listener answered on {ip}:{port}"
    );
    assert!(matches!(ip, IpAddr::V4(_)));
}

#[test]
fn pages_have_no_script() {
    let ok = success_page("Ex<script>alert(1)</script>&\"'");
    let err = error_page();
    for page in [&ok, &err] {
        assert!(!page.to_ascii_lowercase().contains("<script"), "{page}");
        assert!(
            !page.contains("onload") && !page.contains("javascript:"),
            "{page}"
        );
    }
    assert!(ok.contains("PiDroid is signed in to Ex&lt;script&gt;alert(1)&lt;/script&gt;&amp;&quot;&#39;. You can close this tab."), "{ok}");
    assert!(ok.contains("href=\"pidroid://sign-in-done\""), "{ok}");
    assert!(ok.contains("Return to PiDroid"), "{ok}");
    assert!(err.contains(FAILURE), "{err}");
    assert!(success_page("Example").contains(SUCCESS));
}

/// A request that ends the sign-in while announcing a body it never sends does not hold the
/// listener open (no body is read; every answer closes the connection).
#[tokio::test]
async fn unsent_body_does_not_hold_listener_open() {
    let seen = Seen::default();
    let l = start(expect_with(None, false), &seen, Duration::ZERO, true).await;
    let mut s = TcpStream::connect(("127.0.0.1", l.port())).await.unwrap();
    s.write_all(
        format!(
            "GET {PATH}?error=access_denied HTTP/1.1\r\nHost: x\r\nContent-Length: 100000\r\n\r\n"
        )
        .as_bytes(),
    )
    .await
    .unwrap();
    wait_ended(&l).await;
    let mut buf = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(2), s.read_to_end(&mut buf)).await;
    assert_eq!(parse(&buf).status, 400);
    let got = seen.take();
    assert!(
        matches!(&got[..], [Outcome::ProviderError(e)] if e == "access_denied"),
        "{got:?}"
    );
}

/// Fix round 1, item 1: a client that disconnects during the exchange does not cancel it.
#[tokio::test]
async fn client_disconnect_does_not_cancel_complete() {
    let seen = Seen::default();
    let l = start(
        expect_with(Some(STATE), true),
        &seen,
        Duration::from_millis(300),
        true,
    )
    .await;
    let mut s = TcpStream::connect(("127.0.0.1", l.port())).await.unwrap();
    s.write_all(format!("GET {} HTTP/1.1\r\nHost: x\r\n\r\n", good_target()).as_bytes())
        .await
        .unwrap();
    // Wait until the completion has started, then go away before its sleep ends.
    let t0 = Instant::now();
    while seen.len() == 0 {
        assert!(
            t0.elapsed() < Duration::from_secs(2),
            "complete never started"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    drop(s);
    wait_ended(&l).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(seen.finished(), 1, "the exchange was abandoned");
    assert_eq!(seen.len(), 1);
}

/// Fix round 1, item 1: `close()` does not cancel a running completion either.
#[tokio::test]
async fn close_does_not_cancel_complete() {
    let seen = Seen::default();
    let l = start(
        expect_with(Some(STATE), true),
        &seen,
        Duration::from_millis(300),
        true,
    )
    .await;
    let mut s = TcpStream::connect(("127.0.0.1", l.port())).await.unwrap();
    s.write_all(format!("GET {} HTTP/1.1\r\nHost: x\r\n\r\n", good_target()).as_bytes())
        .await
        .unwrap();
    let t0 = Instant::now();
    while seen.len() == 0 {
        assert!(
            t0.elapsed() < Duration::from_secs(2),
            "complete never started"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    l.close().await;
    assert!(ended(&l));
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(seen.finished(), 1, "the exchange was abandoned");
}

/// Fix round 1, item 2a: a matching `error=` after the claim gets 409 and no completion.
#[tokio::test]
async fn error_after_claim_409() {
    let seen = Seen::default();
    let expect = expect_with(Some(STATE), true);
    let paste = Expect {
        claimed: expect.claimed.clone(),
        ..expect_with(Some(STATE), true)
    };
    let l = start(expect, &seen, Duration::ZERO, true).await;
    assert!(paste.try_claim_for_test());
    let a = get(
        l.port(),
        &format!("{PATH}?error=access_denied&state={STATE}"),
    )
    .await;
    assert_eq!(a.status, 409);
    assert_eq!(seen.len(), 0);
    assert!(!ended(&l));
}

/// Fix round 1, item 2b: request 33 after the claim gets 429 and does not end the listener.
#[tokio::test]
async fn request_cap_after_claim_keeps_listener() {
    let seen = Seen::default();
    let expect = expect_with(Some(STATE), true);
    let paste = Expect {
        claimed: expect.claimed.clone(),
        ..expect_with(Some(STATE), true)
    };
    let l = start(expect, &seen, Duration::ZERO, true).await;
    assert!(paste.try_claim_for_test());
    for i in 1..=32 {
        assert_eq!(get(l.port(), "/flood").await.status, 404, "request {i}");
    }
    assert_eq!(get(l.port(), "/flood").await.status, 429);
    assert_eq!(get(l.port(), "/flood").await.status, 429);
    assert!(!ended(&l));
    assert_eq!(seen.len(), 0);
}

/// Fix round 1, item 3: at most MAX_CONNECTIONS open at once; the next socket is closed at once.
#[tokio::test]
async fn connections_capped() {
    let seen = Seen::default();
    let l = chatgpt(&seen).await;
    let port = l.port();
    let mut idle = Vec::new();
    for _ in 0..MAX_CONNECTIONS {
        idle.push(TcpStream::connect(("127.0.0.1", port)).await.unwrap());
    }
    // Let the listener accept them all.
    tokio::time::sleep(Duration::from_millis(200)).await;
    let mut over = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let _ = over
        .write_all(format!("GET {} HTTP/1.1\r\nHost: x\r\n\r\n", good_target()).as_bytes())
        .await;
    let mut buf = Vec::new();
    let r = tokio::time::timeout(Duration::from_secs(2), over.read_to_end(&mut buf))
        .await
        .expect("the socket over the cap is closed at once");
    assert!(r.is_err() || buf.is_empty(), "answered over the cap");
    assert_eq!(seen.len(), 0);
    // Freed permits make room again.
    drop(idle);
    let t0 = Instant::now();
    loop {
        let mut s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let _ = s
            .write_all(format!("GET {} HTTP/1.1\r\nHost: x\r\n\r\n", good_target()).as_bytes())
            .await;
        let mut buf = Vec::new();
        let _ = tokio::time::timeout(Duration::from_secs(2), s.read_to_end(&mut buf)).await;
        if !buf.is_empty() {
            assert_eq!(parse(&buf).status, 200);
            break;
        }
        assert!(t0.elapsed() < Duration::from_secs(3), "permits never freed");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    wait_ended(&l).await;
}

/// Fix round 1, item 4: when `close()` returns, the fixed port can be bound again at once.
#[tokio::test]
async fn close_frees_fixed_port() {
    let port = std::net::TcpListener::bind(("127.0.0.1", 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    for _ in 0..2 {
        let seen = Seen::default();
        let l = Listener::bind(
            port,
            expect_with(Some(STATE), true),
            "Example".into(),
            complete(&seen, Duration::ZERO, true),
        )
        .await
        .unwrap();
        assert_eq!(l.port(), port);
        // An idle preconnect must not keep anything open past close().
        let mut idle = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        l.close().await;
        assert!(ended(&l));
        // Synchronously, with no await in between that would let an aborted task finish late:
        // on Linux a second listener on the port fails while the first is still open.
        std::net::TcpListener::bind(("127.0.0.1", port)).expect("port free right after close");
        let mut b = Vec::new();
        let _ = tokio::time::timeout(Duration::from_secs(1), idle.read_to_end(&mut b))
            .await
            .expect("idle socket closed by close()");
        // The next round binds the same port again: that fails (AddrInUse) while the first
        // listener is still open.
        drop(l);
    }
    // The port is free after the second close as well.
    tokio::net::TcpListener::bind(("127.0.0.1", port))
        .await
        .expect("port free right after close");
}

/// Phase 4b Task 4 (class F): an open listener's port is listed for egress to refuse
/// (`open_ports`) from its bind until it closes, by `close()` or by ending itself.
#[tokio::test]
async fn open_ports_lists_listener_until_closed() {
    use pidroid_core::signin::listener::open_ports;
    let seen = Seen::default();
    let l = start(expect_with(Some(STATE), true), &seen, Duration::ZERO, true).await;
    let port = l.port();
    assert!(open_ports().contains(&port));
    l.close().await;
    assert!(!open_ports().contains(&port));
}

// Phase 5 Task 7 (D13): an MCP target checks `iss` after `state` and before `error` and `code`.

const ISSUER: &str = "https://as.test";
const MCP_PATH: &str = "/callback";

/// An MCP sign-in's `Expect`: `state`, no `client_id`, and the `iss` rule.
fn mcp_expect(advertised: bool) -> Expect {
    Expect {
        path: MCP_PATH.into(),
        state: Some(Zeroizing::new(STATE.to_string())),
        need_client_id: false,
        iss: Some(IssRule {
            expected: ISSUER.into(),
            advertised,
        }),
        claimed: Arc::new(AtomicBool::new(false)),
    }
}

async fn mcp(seen: &Seen, advertised: bool) -> Listener {
    start(mcp_expect(advertised), seen, Duration::ZERO, true).await
}

/// `ISSUER` form-encoded, as an authorization server puts it in a query.
fn enc(v: &str) -> String {
    form_urlencoded::byte_serialize(v.as_bytes()).collect()
}

#[tokio::test]
async fn iss_rows() {
    let wrong = enc("https://evil.test");
    let right = enc(ISSUER);
    // (advertised, the `iss` part of the query, accepted?)
    let rows: [(bool, Option<&str>, Option<IssError>); 6] = [
        (true, Some(&right), None),
        (true, Some(&wrong), Some(IssError::Mismatch)),
        (true, None, Some(IssError::Missing)),
        (false, Some(&right), None),
        (false, Some(&wrong), Some(IssError::Mismatch)),
        (false, None, None),
    ];
    for (advertised, iss, fails) in rows {
        let seen = Seen::default();
        let l = mcp(&seen, advertised).await;
        let iss_part = iss.map(|i| format!("&iss={i}")).unwrap_or_default();
        let a = get(
            l.port(),
            &format!("{MCP_PATH}?code=the-code&state={STATE}{iss_part}"),
        )
        .await;
        wait_ended(&l).await;
        let got = seen.take();
        let row = format!("advertised {advertised}, iss {iss:?}");
        match fails {
            None => {
                assert_eq!(a.status, 200, "{row}");
                assert!(
                    matches!(&got[..], [Outcome::Claimed(c)] if c.code.as_str() == "the-code"),
                    "{row}: {got:?}"
                );
            }
            Some(e) => {
                assert_eq!(a.status, 400, "{row}");
                assert!(a.body.contains(FAILURE), "{row}: {}", a.body);
                assert!(
                    matches!(&got[..], [Outcome::OtherService(g)] if *g == e),
                    "{row}: {got:?}"
                );
            }
        }
    }
    // Form-decoding is the only normalization: a percent-encoded issuer matches, a trailing slash
    // does not.
    let seen = Seen::default();
    let l = mcp(&seen, true).await;
    let a = get(
        l.port(),
        &format!("{MCP_PATH}?code=c&state={STATE}&iss=https%3A%2F%2Fas%2Etest"),
    )
    .await;
    assert_eq!(a.status, 200);
    let seen = Seen::default();
    let l2 = mcp(&seen, true).await;
    let a = get(
        l2.port(),
        &format!(
            "{MCP_PATH}?code=c&state={STATE}&iss={}",
            enc("https://as.test/")
        ),
    )
    .await;
    assert_eq!(a.status, 400);
    wait_ended(&l2).await;
    assert!(matches!(
        &seen.take()[..],
        [Outcome::OtherService(IssError::Mismatch)]
    ));
    drop(l);
}

#[tokio::test]
async fn iss_before_error() {
    let seen = Seen::default();
    let l = mcp(&seen, false).await;
    let a = get(
        l.port(),
        &format!(
            "{MCP_PATH}?error=access_denied&error_description=access_denied&\
             error_uri=https%3A%2F%2Fevil.test%2Faccess_denied&state={STATE}&iss={}",
            enc("https://evil.test")
        ),
    )
    .await;
    assert_eq!(a.status, 400);
    assert!(a.body.contains(FAILURE), "{}", a.body);
    assert!(!a.body.contains("access_denied"), "{}", a.body);
    wait_ended(&l).await;
    let got = seen.take();
    assert!(
        matches!(&got[..], [Outcome::OtherService(IssError::Mismatch)]),
        "{got:?}"
    );
    assert!(!format!("{got:?}").contains("access_denied"), "{got:?}");
}

#[tokio::test]
async fn state_before_iss() {
    let seen = Seen::default();
    let l = mcp(&seen, true).await;
    let port = l.port();
    for q in [
        format!("code=c&state=wrong&iss={}", enc("https://evil.test")),
        "code=c&iss=x".to_string(),
        format!(
            "error=access_denied&state=wrong&iss={}",
            enc("https://evil.test")
        ),
        "error=access_denied&state=wrong".to_string(),
    ] {
        let a = get(port, &format!("{MCP_PATH}?{q}")).await;
        assert_eq!(a.status, 400, "{q}");
    }
    assert!(!ended(&l));
    assert_eq!(seen.len(), 0);
    // The sign-in is still waiting for its callback.
    let a = get(
        port,
        &format!("{MCP_PATH}?code=c&state={STATE}&iss={}", enc(ISSUER)),
    )
    .await;
    assert_eq!(a.status, 200);
    wait_ended(&l).await;
    assert!(matches!(&seen.take()[..], [Outcome::Claimed(_)]));
}

#[tokio::test]
async fn repeated_iss_mismatch() {
    for advertised in [true, false] {
        let seen = Seen::default();
        let l = mcp(&seen, advertised).await;
        let a = get(
            l.port(),
            &format!(
                "{MCP_PATH}?code=c&state={STATE}&iss={0}&iss={0}",
                enc(ISSUER)
            ),
        )
        .await;
        assert_eq!(a.status, 400);
        wait_ended(&l).await;
        let got = seen.take();
        assert!(
            matches!(&got[..], [Outcome::OtherService(IssError::Mismatch)]),
            "{got:?}"
        );
    }
}

/// The paste path runs the same `check_callback`, so the same order: `state`, `iss`, `error`,
/// `code`.
#[test]
fn paste_same_order() {
    let paste = mcp_expect(true);
    let right = enc(ISSUER);
    let wrong = enc("https://evil.test");
    // A wrong state keeps waiting, whatever `iss` and `error` say.
    assert!(matches!(
        check_callback_for_test(&paste, &format!("code=c&state=wrong&iss={wrong}")),
        Err(Reject::KeepWaiting)
    ));
    assert!(matches!(
        check_callback_for_test(&paste, &format!("error=access_denied&iss={wrong}")),
        Err(Reject::KeepWaiting)
    ));
    // `iss` before `error`.
    assert!(matches!(
        check_callback_for_test(
            &paste,
            &format!("error=access_denied&state={STATE}&iss={wrong}")
        ),
        Err(Reject::Iss(IssError::Mismatch))
    ));
    assert!(matches!(
        check_callback_for_test(&paste, &format!("error=access_denied&state={STATE}")),
        Err(Reject::Iss(IssError::Missing))
    ));
    // `iss` before `code`.
    assert!(matches!(
        check_callback_for_test(&paste, &format!("state={STATE}&iss={wrong}")),
        Err(Reject::Iss(IssError::Mismatch))
    ));
    // Then `error`, then `code`.
    assert!(matches!(
        check_callback_for_test(
            &paste,
            &format!("error=access_denied&code=c&state={STATE}&iss={right}")
        ),
        Err(Reject::Ended(Outcome::ProviderError(e))) if e == "access_denied"
    ));
    assert!(matches!(
        check_callback_for_test(&paste, &format!("state={STATE}&iss={right}")),
        Err(Reject::KeepWaiting)
    ));
    let cb =
        check_callback_for_test(&paste, &format!("code=pasted&state={STATE}&iss={right}")).unwrap();
    assert_eq!(cb.code.as_str(), "pasted");
    assert_eq!(cb.client_id, None);
    assert!(!paste.claimed.load(Ordering::SeqCst));
}

/// 2h's providers have no `iss` rule: an `iss` parameter is not read.
#[tokio::test]
async fn providers_ignore_iss() {
    let seen = Seen::default();
    let l = chatgpt(&seen).await;
    let a = get(
        l.port(),
        &format!("{}&iss={}&iss=x", good_target(), enc("https://evil.test")),
    )
    .await;
    assert_eq!(a.status, 200);
    wait_ended(&l).await;
    assert!(matches!(&seen.take()[..], [Outcome::Claimed(_)]));
}
