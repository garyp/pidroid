//! A response body that core code reads in place of JS, from a blocking thread.

use std::io::{self, Read};
use std::time::{Duration, Instant};

use bytes::Bytes;
use tokio::runtime::Handle;
use tokio::sync::mpsc::{self, error::TrySendError};
use tokio::time::timeout;

use super::{network, EgressError};

/// How often a reader that waits for the server looks whether it should stop.
const TICK: Duration = Duration::from_millis(200);
/// Chunks waiting for the reader; a chunk is one read of the connection.
const WAITING: usize = 8;

/// A body taken from the runtime ([`super::Egress::take_body`]). Dropping it closes the connection.
pub(crate) struct TakenBody {
    resp: reqwest::Response,
    /// The egress's I/O thread, where its connections live.
    io: Handle,
}

impl TakenBody {
    pub(super) fn new(resp: reqwest::Response, io: Handle) -> Self {
        Self { resp, io }
    }

    /// The body as a [`Read`] for a thread that may block. A read fails once `stopped` answers
    /// `true`, within about [`TICK`], and when nothing arrives for `idle`: both, and a broken
    /// connection, with an [`EgressError`] inside the I/O error.
    pub(crate) fn into_read<S: Fn() -> bool>(self, idle: Duration, stopped: S) -> BodyReader<S> {
        let (tx, rx) = mpsc::channel(WAITING);
        self.io.spawn(pump(self.resp, idle, tx));
        BodyReader {
            rx,
            stopped,
            chunk: Bytes::new(),
            ended: false,
        }
    }
}

enum Piece {
    Data(Bytes),
    /// Nothing arrived lately.
    Tick,
    End,
    Failed(EgressError),
}

/// Sends the body piece by piece until it ends, fails or has no reader left.
async fn pump(mut resp: reqwest::Response, idle: Duration, tx: mpsc::Sender<Piece>) {
    let mut last = Instant::now();
    loop {
        let piece = match timeout(TICK.min(idle), resp.chunk()).await {
            Ok(Ok(Some(data))) => Piece::Data(data),
            Ok(Ok(None)) => Piece::End,
            Ok(Err(e)) => Piece::Failed(network(e)),
            Err(_) if last.elapsed() >= idle => Piece::Failed(EgressError::Network(format!(
                "The server stopped sending: nothing arrived for {} seconds. Try again.",
                idle.as_secs()
            ))),
            Err(_) => match tx.try_send(Piece::Tick) {
                Err(TrySendError::Closed(_)) => return,
                // A reader that has pieces waiting looks by itself.
                _ => continue,
            },
        };
        let more = matches!(piece, Piece::Data(_));
        if tx.send(piece).await.is_err() || !more {
            return;
        }
        // Counted from here: the time the reader took is not the server's.
        last = Instant::now();
    }
}

pub(crate) struct BodyReader<S> {
    rx: mpsc::Receiver<Piece>,
    stopped: S,
    chunk: Bytes,
    ended: bool,
}

impl<S: Fn() -> bool> Read for BodyReader<S> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        while self.chunk.is_empty() && !self.ended {
            if (self.stopped)() {
                return Err(io::Error::other(EgressError::Aborted(
                    "the download was stopped".into(),
                )));
            }
            match self.rx.blocking_recv() {
                Some(Piece::Data(data)) => self.chunk = data,
                Some(Piece::Tick) => {}
                Some(Piece::End) => self.ended = true,
                Some(Piece::Failed(e)) => return Err(io::Error::other(e)),
                // The egress shut down.
                None => {
                    return Err(io::Error::other(EgressError::Aborted(
                        "the connection was closed".into(),
                    )))
                }
            }
        }
        let n = self.chunk.len().min(buf.len());
        buf[..n].copy_from_slice(&self.chunk.split_to(n));
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::{TcpListener, TcpStream};

    /// A response whose headers have come, and the server's end of its connection.
    async fn response() -> (TakenBody, TcpStream) {
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let served = async {
            let (mut s, _) = listener.accept().await.unwrap();
            let mut head = [0; 1024];
            let _ = s.read(&mut head).await.unwrap();
            s.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 5\r\n\r\n")
                .await
                .unwrap();
            s
        };
        let (resp, s) = tokio::join!(client.get(url).send(), served);
        (TakenBody::new(resp.unwrap(), Handle::current()), s)
    }

    fn read(
        body: TakenBody,
        idle: u64,
        stop: &Arc<AtomicBool>,
    ) -> tokio::task::JoinHandle<Result<String, String>> {
        let stop = stop.clone();
        tokio::task::spawn_blocking(move || {
            let mut out = String::new();
            let stopped = move || stop.load(Ordering::Relaxed);
            body.into_read(Duration::from_millis(idle), stopped)
                .read_to_string(&mut out)
                .map(|_| out)
                .map_err(|e| e.to_string())
        })
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_slow_body_is_read_and_a_silent_one_fails() {
        let go = Arc::new(AtomicBool::new(false));
        let (body, mut s) = response().await;
        let slow = read(body, 1000, &go);
        // Longer in all than the limit, which is for each wait.
        for b in b"abcde" {
            tokio::time::sleep(Duration::from_millis(300)).await;
            s.write_all(&[*b]).await.unwrap();
        }
        assert_eq!(slow.await.unwrap().unwrap(), "abcde");

        let (body, mut s) = response().await;
        s.write_all(b"ab").await.unwrap();
        let e = read(body, 1000, &go).await.unwrap().unwrap_err();
        assert!(e.contains("nothing arrived for 1 seconds"), "{e}");
        assert_eq!(s.read(&mut [0]).await.unwrap_or(0), 0, "still connected");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn stop_ends_a_wait_and_closes_the_connection() {
        let stop = Arc::new(AtomicBool::new(false));
        let (body, mut s) = response().await;
        s.write_all(b"ab").await.unwrap();
        let waiting = read(body, 60_000, &stop);
        tokio::time::sleep(Duration::from_millis(300)).await;
        let asked = Instant::now();
        stop.store(true, Ordering::Relaxed);
        waiting.await.unwrap().unwrap_err();
        assert_eq!(s.read(&mut [0]).await.unwrap_or(0), 0, "still connected");
        assert!(asked.elapsed() < Duration::from_secs(1));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_connection_that_breaks_is_an_error() {
        let go = Arc::new(AtomicBool::new(false));
        let (body, mut s) = response().await;
        s.write_all(b"ab").await.unwrap();
        drop(s);
        read(body, 60_000, &go).await.unwrap().unwrap_err();
    }
}
