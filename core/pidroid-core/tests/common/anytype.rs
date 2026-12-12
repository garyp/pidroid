//! A scripted Anytype bridge behind [`AnytypeHost`] (plan Decision 8: here, not in
//! `test-support`, which cannot implement a `pidroid-core` trait).

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex};

use pidroid_core::anytype::{AnytypeHost, AnytypeReply, ANYTYPE_TRUSTED_CERTS};
use pidroid_core::mcp::ANYTYPE_DEFAULT_PACKAGE;
use serde_json::json;
use zeroize::Zeroizing;

/// One scripted connect answer.
#[derive(Clone, Debug)]
pub enum Scripted {
    /// A reply: code, base URL, key.
    Reply(i32, Option<String>, Option<String>),
    /// The host call itself fails with this text.
    Err(String),
}

impl Scripted {
    pub fn reply(code: i32, base_url: Option<&str>, key: Option<&str>) -> Self {
        Self::Reply(code, base_url.map(str::to_owned), key.map(str::to_owned))
    }

    /// An OK reply at `127.0.0.1:<port>` with `key`.
    pub fn ok(port: u16, key: &str) -> Self {
        Self::reply(0, Some(&format!("http://127.0.0.1:{port}")), Some(key))
    }
}

type Hook = Box<dyn Fn() + Send + Sync>;

struct State {
    /// Answered by every connect once `seq` is empty.
    script: Scripted,
    seq: VecDeque<Scripted>,
    trusted: Vec<(String, String)>,
    untrusted: Vec<String>,
    held: bool,
    calls: Vec<String>,
    connects: usize,
    connect_times: Vec<tokio::time::Instant>,
}

pub struct FakeAnytypeHost {
    state: Mutex<State>,
    released: Condvar,
    on_connect: Mutex<Option<Hook>>,
}

impl FakeAnytypeHost {
    /// A bridge with the default package installed under the owner's pin, answering
    /// `INTERNAL` until scripted.
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(State {
                script: Scripted::reply(4, None, None),
                seq: VecDeque::new(),
                trusted: vec![(
                    ANYTYPE_DEFAULT_PACKAGE.to_owned(),
                    ANYTYPE_TRUSTED_CERTS[0].to_owned(),
                )],
                untrusted: Vec::new(),
                held: false,
                calls: Vec::new(),
                connects: 0,
                connect_times: Vec::new(),
            }),
            released: Condvar::new(),
            on_connect: Mutex::new(None),
        })
    }

    fn st(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Every connect (after the sequence) answers this.
    pub fn script(&self, code: i32, base_url: Option<&str>, key: Option<&str>) {
        self.st().script = Scripted::reply(code, base_url, key);
    }

    /// Every connect (after the sequence) fails as a host error with `msg`.
    pub fn script_err(&self, msg: &str) {
        self.st().script = Scripted::Err(msg.to_owned());
    }

    /// The next connects answer these, in order, before the script.
    pub fn script_seq(&self, seq: Vec<Scripted>) {
        self.st().seq = seq.into();
    }

    /// What find answers.
    pub fn set_found(&self, trusted: Vec<(&str, &str)>, untrusted: Vec<&str>) {
        let mut st = self.st();
        st.trusted = trusted
            .into_iter()
            .map(|(p, pin)| (p.to_owned(), pin.to_owned()))
            .collect();
        st.untrusted = untrusted.into_iter().map(str::to_owned).collect();
    }

    /// Connects wait (after being counted and recorded) until [`Self::release_connect`].
    pub fn hold_connect(&self) {
        self.st().held = true;
    }

    pub fn release_connect(&self) {
        self.st().held = false;
        self.released.notify_all();
    }

    /// Runs on every connect, before it waits or answers.
    pub fn on_connect(&self, f: impl Fn() + Send + Sync + 'static) {
        *self.on_connect.lock().unwrap() = Some(Box::new(f));
    }

    /// `"find"`, `"connect <pkg> <pin>"` and `"close <pkg>"`, in order.
    pub fn calls(&self) -> Vec<String> {
        self.st().calls.clone()
    }

    pub fn connects(&self) -> usize {
        self.st().connects
    }

    /// When each connect was called (tokio's clock, so paused time applies).
    pub fn connect_times(&self) -> Vec<tokio::time::Instant> {
        self.st().connect_times.clone()
    }
}

impl AnytypeHost for FakeAnytypeHost {
    fn find(&self, pins_json: &str) -> Result<String, String> {
        let pins: Vec<String> = serde_json::from_str(pins_json).map_err(|e| e.to_string())?;
        let mut st = self.st();
        st.calls.push("find".into());
        let trusted: Vec<_> = st
            .trusted
            .iter()
            .filter(|(_, pin)| pins.contains(pin))
            .map(|(p, pin)| json!({"package": p, "pin": pin}))
            .collect();
        Ok(json!({"trusted": trusted, "untrusted": st.untrusted}).to_string())
    }

    fn connect(&self, package: &str, pin: &str, _timeout_ms: u64) -> Result<AnytypeReply, String> {
        {
            let mut st = self.st();
            st.calls.push(format!("connect {package} {pin}"));
            st.connects += 1;
            st.connect_times.push(tokio::time::Instant::now());
        }
        if let Some(f) = self.on_connect.lock().unwrap().as_ref() {
            f();
        }
        let mut st = self.st();
        while st.held {
            st = self.released.wait(st).unwrap_or_else(|e| e.into_inner());
        }
        let next = st.seq.pop_front().unwrap_or_else(|| st.script.clone());
        match next {
            Scripted::Reply(code, base_url, key) => Ok(AnytypeReply {
                code,
                base_url,
                api_key: key.map(Zeroizing::new),
            }),
            Scripted::Err(e) => Err(e),
        }
    }

    fn close(&self, package: &str) {
        self.st().calls.push(format!("close {package}"));
    }
}
