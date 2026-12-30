//! HTML to plain text for the `web_fetch` built-in (plan 1d Tasks 8 and 8b), outside the
//! security boundary: the conversion (html2text over html5ever's tree builder, the
//! `pidroid-convert` crate) runs in a process this core can kill, never in this one
//! ([`crate::convert`]).
//!
//! html5ever and html2text have no depth, size or time limits, and hostile markup makes them
//! quadratic in time (one tag with 100k attributes; 100k nested `<div>`s) or memory (deep quotes
//! around `pre` line breaks). Rather than bounding the markup before it reaches them (Task 8's
//! outline, now gone), the whole fetched body (up to `web_fetch`'s `maxBytes`, at most
//! [`MAX_HTML_BYTES`]) goes to a [`Converter`], which gives up after [`CONVERT_TIMEOUT`]: a
//! desktop child capped at [`crate::convert::CHILD_MEMORY_BYTES`], or Android's isolated
//! `ConvertService`.
//!
//! A conversion that times out, crashes (out of memory included) or fails reaches the model as
//! a short message ([`TOO_COMPLEX`], [`NOT_CONVERTED`]; [`crate::convert::BUSY`] for a call that
//! waited for an earlier one until its deadline); the runtime never sees the cause.
//!
//! Host function:
//!
//! | Function | Arguments | Result |
//! |---|---|---|
//! | `html_text` | `{html: {$buf}, maxBytes}` | `{text, cut}` or `{error}` |
//!
//! `cut` is true when the text was longer than `maxBytes` (at most [`MAX_TEXT_BYTES`]; cut at a
//! character boundary); `error` is the message for the model.

use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::FutureExt;
use serde_json::{json, Value};

pub use pidroid_convert_wire::Text;
use pidroid_convert_wire::{Op, WireError};

pub use crate::convert::{ChildRunner, ConvertError, Converter, CHILD_MEMORY_BYTES};
use crate::runtime::{HostFn, HostTable, Message};

/// The most HTML converted: `web_fetch`'s largest `maxBytes` (4 MiB). The JS tool never sends
/// more; a larger buffer is refused.
pub const MAX_HTML_BYTES: usize = 4 * 1024 * 1024;
/// The most text returned.
pub const MAX_TEXT_BYTES: usize = 1024 * 1024;
/// How long one conversion may take, process start (or service bind) and data transfer included.
/// Measured (task-8b-report.md): real 4 MiB pages take at most 0.4 s on a desktop (release) and
/// 0.6 s on the run.cloud emulator with a cold service bind; a dense synthetic 4 MiB article
/// 0.8 s and 1.5 s. 3 s leaves a 2x margin over the emulator's worst ordinary case for slower
/// phones, while a hostile page costs at most 3 s of one core.
pub const CONVERT_TIMEOUT: Duration = Duration::from_secs(3);
/// The message for a page whose conversion timed out or crashed.
pub const TOO_COMPLEX: &str = "This page is too complex to convert to text.";
/// The message for a conversion that failed otherwise.
pub const NOT_CONVERTED: &str = "This page could not be converted to text.";

/// `html` as text, at most `max_out` bytes, through `converter`, within about `timeout`.
pub fn convert(
    converter: &dyn Converter,
    html: &[u8],
    max_out: usize,
    timeout: Duration,
) -> Result<Text, ConvertError> {
    let out = converter.run(Op::Html { max_out }, html, max_out + 1, timeout)?;
    decode(out, max_out)
}

/// Reads the converter's output: a stream without its status byte (a converter that died or was
/// killed part way, whatever its exit status) is `Crashed`.
pub fn decode(out: Vec<u8>, max_out: usize) -> Result<Text, ConvertError> {
    pidroid_convert_wire::decode(out, max_out).map_err(|e| match e {
        WireError::Incomplete => ConvertError::Crashed(e.to_string()),
        WireError::Invalid(_) | WireError::NotRun(_) => ConvertError::Failed(e.to_string()),
    })
}

/// The model's message for a conversion that gave no text.
pub fn message(e: &ConvertError) -> &'static str {
    match e {
        ConvertError::Timeout | ConvertError::Crashed(_) | ConvertError::Panicked(_) => TOO_COMPLEX,
        ConvertError::Failed(_) => NOT_CONVERTED,
        ConvertError::Busy => crate::convert::BUSY,
    }
}

/// The `html_text` host function over `runner`.
pub fn host_fns(runner: Arc<dyn Converter>, timeout: Duration) -> HostTable {
    let f: HostFn = Arc::new(move |m: Message| {
        let runner = runner.clone();
        async move {
            let args: Value = serde_json::from_str(&m.json)
                .map_err(|e| format!("BadHandle: bad html_text arguments: {e}"))?;
            let idx = args["html"]["$buf"]
                .as_u64()
                .ok_or("BadHandle: html_text takes {html: bytes, maxBytes}")?;
            let max = args["maxBytes"]
                .as_u64()
                .map_or(MAX_TEXT_BYTES, |n| (n as usize).min(MAX_TEXT_BYTES));
            let mut bufs = m.bufs;
            if idx as usize >= bufs.len() {
                return Err("BadHandle: html_text: no such buffer".to_string());
            }
            let html = std::mem::take(&mut bufs[idx as usize]);
            if html.len() > MAX_HTML_BYTES {
                return Err(format!(
                    "BadHandle: html_text takes at most {MAX_HTML_BYTES} bytes, not {}",
                    html.len()
                ));
            }
            let started = Instant::now();
            let len = html.len();
            let res =
                tokio::task::spawn_blocking(move || convert(runner.as_ref(), &html, max, timeout))
                    .await
                    .map_err(|e| format!("BadHandle: html_text panicked: {e}"))?;
            let reply = match res {
                Ok(t) => json!({ "text": t.text, "cut": t.cut }),
                Err(e) => {
                    log::warn!(
                        target: "pidroid::html_text",
                        "converting {len} bytes of HTML {e} after {} ms",
                        started.elapsed().as_millis()
                    );
                    json!({ "error": message(&e) })
                }
            };
            Ok(Message::json(reply.to_string()))
        }
        .boxed()
    });
    HostTable::from([("html_text".to_string(), f)])
}
