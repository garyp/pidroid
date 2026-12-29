//! Request bodies on their way out: one the runtime makes as it is sent (`fetch_write`), and a whole one in pieces, so
//! that the time a request may take counts from the last piece the connection took.
//!
//! A streamed body is an [`Upload`], held by the `fetch_open` that sends it, and a [`Writer`], which `fetch_write` finds
//! by the request's id. They share one place for a chunk: a chunk is taken when the connection wants more, so what is in
//! memory is the chunk being sent and the next one. Nothing is taken before the request is allowed and connected.
//!
//! Each chunk is searched for secret placeholders as it is taken, with the end of what came before it. That is done
//! here, where the chunks have the order they are sent in, and not where they arrive. A placeholder ends the request; it
//! is itself no secret, since values are only put in headers.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bytes::Bytes;
use futures::Stream;
use reqwest::header::CONTENT_LENGTH;
use reqwest::{RequestBuilder, Response};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::Instant;

use super::secrets::{body_misuse, placeholder_in};
use super::{EgressError, PLACEHOLDER_MARKER};
use crate::gateway::ModelBudget;

/// The most bytes of one `fetch_write`.
pub(super) const MAX_CHUNK: usize = 1 << 20;
/// What the connection takes at a time. A connection must take one within the timeout.
const PIECE: usize = 64 << 10;
/// The most times a whole body is sent again when the server refused it unread ([`unread`]), as reqwest does.
const MAX_RESENDS: usize = 2;

/// When the connection last took something of a request's body.
#[derive(Clone)]
pub(super) struct Clock(Arc<Mutex<Option<Instant>>>);

impl Clock {
    pub(super) fn start() -> Self {
        Self(Arc::new(Mutex::new(Some(Instant::now()))))
    }

    fn set(&self, at: Option<Instant>) {
        *self.0.lock().unwrap() = at;
    }

    /// Returns once `most` has passed with nothing taken. The time the runtime needs for its next chunk does not count.
    pub(super) async fn silence(&self, most: Duration) {
        loop {
            let now = Instant::now();
            let until = self.0.lock().unwrap().unwrap_or(now) + most;
            if until <= now {
                return;
            }
            tokio::time::sleep_until(until).await;
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum State {
    /// The body is being sent, or will be.
    Sending,
    /// All of it was taken.
    Sent,
    /// No more of it is wanted: the server has answered, or the connection is gone.
    Stopped,
    /// The request is over.
    Over,
}

/// A chunk on its way to the connection. `taken` is told when that has it.
struct Chunk {
    data: Vec<u8>,
    last: bool,
    taken: oneshot::Sender<()>,
}

/// The side of a streamed body that `fetch_write` uses.
#[derive(Clone)]
pub(super) struct Writer {
    chunks: mpsc::Sender<Chunk>,
    state: Arc<watch::Sender<State>>,
}

impl Writer {
    /// Waits until the connection has taken `data`; `false` when the request wants no more.
    pub(super) async fn write(&self, data: Vec<u8>, last: bool) -> bool {
        let (taken, wait) = oneshot::channel();
        let mut state = self.state.subscribe();
        let sent = async {
            let chunk = Chunk { data, last, taken };
            self.chunks.send(chunk).await.is_ok() && wait.await.is_ok()
        };
        tokio::select! {
            biased;
            sent = sent => sent,
            _ = state.wait_for(|s| *s >= State::Stopped) => false,
        }
    }

    /// Ends the request if it is being sent: nobody will write the rest.
    pub(super) fn abandon(&self) {
        advance(&self.state, State::Over);
    }
}

fn advance(state: &watch::Sender<State>, to: State) {
    state.send_if_modified(|s| {
        let on = *s < to;
        if on {
            *s = to;
        }
        on
    });
}

/// Takes no more of a body that is still being sent.
fn stop(state: &watch::Sender<State>) {
    state.send_if_modified(|s| {
        let on = *s == State::Sending;
        if on {
            *s = State::Stopped;
        }
        on
    });
}

/// A streamed body, as `fetch_open` has it. The connection is closed when it is dropped before all was sent, so it is
/// kept until the answer has been read.
pub(super) struct Upload {
    chunks: Mutex<Option<mpsc::Receiver<Chunk>>>,
    state: Arc<watch::Sender<State>>,
    sent: Arc<AtomicU64>,
    refusal: Arc<Mutex<Option<EgressError>>>,
}

impl Drop for Upload {
    fn drop(&mut self) {
        advance(&self.state, State::Over);
    }
}

impl Upload {
    pub(super) fn new() -> (Self, Writer) {
        let (tx, rx) = mpsc::channel(1);
        let state = Arc::new(watch::Sender::new(State::Sending));
        let upload = Self {
            chunks: Mutex::new(Some(rx)),
            state: state.clone(),
            sent: Arc::default(),
            refusal: Arc::default(),
        };
        (upload, Writer { chunks: tx, state })
    }

    /// The bytes taken so far.
    pub(super) fn sent(&self) -> u64 {
        self.sent.load(Ordering::Relaxed)
    }

    pub(super) fn is_sent(&self) -> bool {
        *self.state.borrow() == State::Sent
    }

    /// Why this body may not be sent, once that was found.
    pub(super) fn refusal(&self) -> Option<EgressError> {
        self.refusal.lock().unwrap().clone()
    }

    /// The server has answered: no more is taken.
    pub(super) fn stop(&self) {
        stop(&self.state);
    }

    /// Returns when all was sent, or the connection takes no more.
    pub(super) async fn ended(&self) {
        let _ = self
            .state
            .subscribe()
            .wait_for(|s| *s != State::Sending)
            .await;
    }

    /// The body for the connection, which can be had once. Its bytes are counted in `budget`.
    pub(super) fn body(&self, clock: Clock, budget: Option<Arc<ModelBudget>>) -> reqwest::Body {
        let feed = self.chunks.lock().unwrap().take().map(|chunks| Feed {
            chunks,
            state: self.state.clone(),
            sent: self.sent.clone(),
            refusal: self.refusal.clone(),
            piece: Bytes::new(),
            last: false,
            tail: Vec::new(),
            clock,
            budget,
        });
        reqwest::Body::wrap_stream(futures::stream::unfold(feed, |feed| async {
            let mut feed = feed?;
            match feed.next().await {
                Ok(Some(piece)) => Some((Ok(piece), Some(feed))),
                Ok(None) => None,
                Err(e) => Some((Err(e), None)),
            }
        }))
    }
}

/// The side of a streamed body that the connection reads.
struct Feed {
    chunks: mpsc::Receiver<Chunk>,
    state: Arc<watch::Sender<State>>,
    sent: Arc<AtomicU64>,
    refusal: Arc<Mutex<Option<EgressError>>>,
    /// What is left of the chunk at hand, and whether it is the last.
    piece: Bytes,
    last: bool,
    /// The end of what was taken before, where a placeholder may have begun.
    tail: Vec<u8>,
    clock: Clock,
    budget: Option<Arc<ModelBudget>>,
}

impl Drop for Feed {
    fn drop(&mut self) {
        // The connection is gone, or has its answer.
        stop(&self.state);
    }
}

impl Feed {
    async fn next(&mut self) -> Result<Option<Bytes>, EgressError> {
        while self.piece.is_empty() {
            if self.last {
                advance(&self.state, State::Sent);
                self.clock.set(Some(Instant::now()));
                return Ok(None);
            }
            self.take().await?;
        }
        self.clock.set(Some(Instant::now()));
        let n = self.piece.len().min(PIECE);
        Ok(Some(self.piece.split_to(n)))
    }

    /// Takes the next chunk, however long that needs.
    async fn take(&mut self) -> Result<(), EgressError> {
        self.clock.set(None);
        let mut state = self.state.subscribe();
        let chunk = tokio::select! {
            biased;
            _ = state.wait_for(|s| *s >= State::Stopped) => None,
            chunk = self.chunks.recv() => chunk,
        };
        self.clock.set(Some(Instant::now()));
        let Some(Chunk { data, last, taken }) = chunk else {
            // An end here would tell the server that it has the whole body, and an error would close the connection
            // before its answer is read.
            let _ = state.wait_for(|s| *s == State::Over).await;
            return Err(EgressError::Aborted("the request is over".into()));
        };
        if let Some(found) = self.placeholder(&data) {
            let e = body_misuse(found);
            *self.refusal.lock().unwrap() = Some(e.clone());
            stop(&self.state);
            return Err(e);
        }
        self.sent.fetch_add(data.len() as u64, Ordering::Relaxed);
        if let Some(budget) = self.budget.as_ref().filter(|_| !data.is_empty()) {
            budget.add_bytes(data.len() as u64);
        }
        self.piece = data.into();
        self.last = last;
        let _ = taken.send(());
        Ok(())
    }

    /// A placeholder in `data`, or one that began before it.
    fn placeholder(&mut self, data: &[u8]) -> Option<String> {
        let overlap = PLACEHOLDER_MARKER.len() - 1;
        let mut across = std::mem::take(&mut self.tail);
        // Enough of `data` for the rest of the marker and the name after it.
        across.extend_from_slice(&data[..data.len().min(overlap + 64)]);
        let found = placeholder_in(&across).or_else(|| placeholder_in(data));
        let from = if data.len() >= overlap { data } else { &across };
        self.tail = from[from.len().saturating_sub(overlap)..].to_vec();
        found
    }
}

/// `body` in pieces, each marked on `clock` when the connection takes it.
fn pieces(body: Bytes, clock: Clock) -> impl Stream<Item = Result<Bytes, std::io::Error>> {
    futures::stream::unfold(body, move |mut body| {
        clock.set(Some(Instant::now()));
        let piece = body.split_to(body.len().min(PIECE));
        async move { (!piece.is_empty()).then_some((Ok(piece), body)) }
    })
}

/// Sends `rb`, a request without a body yet, with all of `body`.
pub(super) async fn send_whole(
    rb: RequestBuilder,
    body: Vec<u8>,
    clock: &Clock,
) -> reqwest::Result<Response> {
    if body.len() <= PIECE {
        return rb.body(body).send().await;
    }
    let body = Bytes::from(body);
    let rb = rb.header(CONTENT_LENGTH, body.len());
    let mut resends = 0;
    loop {
        let stream = pieces(body.clone(), clock.clone());
        let this = rb.try_clone().expect("a request without a body");
        let sent = this.body(reqwest::Body::wrap_stream(stream)).send().await;
        match sent {
            // reqwest sends such a request again itself, but only one whose body it can copy.
            Err(e) if resends < MAX_RESENDS && unread(&e) => resends += 1,
            sent => return sent,
        }
    }
}

/// Whether the server refused the request before it looked at it, so that it can be sent again: it was closing the
/// connection, or refused the stream (RFC 9113, section 8.7).
fn unread(e: &reqwest::Error) -> bool {
    let mut cur = std::error::Error::source(e);
    while let Some(s) = cur {
        if let Some(e) = s.downcast_ref::<h2::Error>() {
            return e.is_remote()
                && (e.is_go_away() && e.reason() == Some(h2::Reason::NO_ERROR)
                    || e.is_reset() && e.reason() == Some(h2::Reason::REFUSED_STREAM));
        }
        cur = s.source();
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A server that refuses the first `refusals` requests unread and answers those after with 200.
    async fn refusing(refusals: usize) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            let mut n = 0;
            loop {
                let (stream, _) = listener.accept().await.unwrap();
                let mut conn = h2::server::handshake(stream).await.unwrap();
                while let Some(Ok((_, mut answer))) = conn.accept().await {
                    n += 1;
                    if n <= refusals {
                        answer.send_reset(h2::Reason::REFUSED_STREAM);
                    } else {
                        let _ = answer.send_response(Default::default(), true);
                    }
                }
            }
        });
        origin
    }

    #[tokio::test]
    async fn a_large_whole_body_the_server_refused_unread_is_sent_again() {
        let client = reqwest::Client::builder()
            .tls_backend_preconfigured(super::super::tls_config())
            .no_proxy()
            .http2_prior_knowledge()
            .build()
            .unwrap();
        for (refusals, works) in [(0, true), (2, true), (3, false)] {
            let url = refusing(refusals).await;
            let sent = send_whole(client.post(url), vec![1; 50 << 10 << 10], &Clock::start()).await;
            assert_eq!(sent.is_ok(), works, "{refusals}: {sent:?}");
        }
    }
}
