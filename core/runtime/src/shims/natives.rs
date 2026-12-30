//! Rust natives behind `globals.js`, installed as `globalThis.__native`.
//!
//! Binary data crosses as `Uint8Array`s: natives copy their bytes out, and return new ones
//! allocated by QuickJS.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rquickjs::prelude::Opt;
use rquickjs::{Ctx, Exception, Function, Object, Promise, TypedArray};
use sha2::Digest;
use tokio::sync::oneshot;
use url::{quirks, Url};

use super::{HeapRoom, ResumeHook};

/// Upper bound for one `randomFill` (the Web Crypto `getRandomValues` quota).
const RANDOM_FILL_MAX: usize = 65_536;
/// Shortest timer delay. Like Node, a 0 ms timer waits 1 ms, so a timer that re-arms itself
/// with 0 ms cannot complete inside the same scheduler poll and spin the actor.
const TIMER_MIN: Duration = Duration::from_millis(1);
/// Longest timer delay (2^31 - 1 ms, as in browsers).
const TIMER_MAX_MS: f64 = 2_147_483_647.0;

#[derive(Default)]
struct Timers {
    next: u64,
    cancel: HashMap<u64, oneshot::Sender<()>>,
}

#[derive(Default)]
struct Decoders {
    next: u64,
    /// Bytes of an incomplete UTF-8 sequence carried over from a streaming `decode`.
    pending: HashMap<u64, Vec<u8>>,
}

pub(super) fn install<'js>(ctx: &Ctx<'js>) -> rquickjs::Result<()> {
    let n = Object::new(ctx.clone())?;
    let base = Instant::now();
    n.set(
        "now",
        Function::new(ctx.clone(), move || base.elapsed().as_secs_f64() * 1000.0)?,
    )?;
    n.set("heapHasRoom", Function::new(ctx.clone(), heap_has_room)?)?;
    n.set("randomFill", Function::new(ctx.clone(), random_fill)?)?;
    n.set("sha", Function::new(ctx.clone(), sha)?)?;
    install_zlib(ctx, &n)?;
    n.set("log", Function::new(ctx.clone(), log_line)?)?;
    install_utf8(ctx, &n)?;
    install_timers(ctx, &n)?;
    install_url(ctx, &n)?;
    super::webcrypto::install(ctx, &n)?;
    super::bytes::install(ctx, &n)?;
    super::timezone::install(ctx, &n)?;
    #[cfg(feature = "test-hooks")]
    ctx.globals().set(
        "__test_cpu_ms",
        Function::new(ctx.clone(), || {
            crate::runtime::ThreadCpuClock::now().map_or(f64::NAN, |d| d.as_secs_f64() * 1000.0)
        })?,
    )?;
    ctx.globals().set("__native", n)
}

/// Whether the heap has room for `bytes` more, with an eighth of it left to go on with: asked before
/// a large allocation, as one that the heap refuses ends the runtime. Garbage is collected only when
/// there would be no room with it.
fn heap_has_room(ctx: Ctx<'_>, bytes: f64) -> bool {
    let Some(room) = ctx.userdata::<HeapRoom>().map(|r| r.0.clone()) else {
        return true;
    };
    let fits = || {
        let (free, cap) = room();
        bytes <= free.saturating_sub(cap / 8) as f64
    };
    fits() || {
        ctx.run_gc();
        fits()
    }
}

/// A copy of the bytes of `arr`.
pub(super) fn bytes_arg(ctx: &Ctx<'_>, arr: &TypedArray<'_, u8>) -> rquickjs::Result<Vec<u8>> {
    // SAFETY: the slice is copied before any JS runs again.
    unsafe { arr.as_bytes() }
        .map(<[u8]>::to_vec)
        .ok_or_else(|| Exception::throw_type(ctx, "detached buffer"))
}

fn random_fill<'js>(ctx: Ctx<'js>, n: usize) -> rquickjs::Result<TypedArray<'js, u8>> {
    if n > RANDOM_FILL_MAX {
        return Err(Exception::throw_range(
            &ctx,
            &format!("randomFill: {n} bytes exceeds {RANDOM_FILL_MAX}"),
        ));
    }
    let mut buf = vec![0u8; n];
    getrandom::fill(&mut buf)
        .map_err(|e| Exception::throw_message(&ctx, &format!("randomFill: {e}")))?;
    TypedArray::new_copy(ctx, buf)
}

fn sha<'js>(
    ctx: Ctx<'js>,
    alg: String,
    data: TypedArray<'js, u8>,
) -> rquickjs::Result<TypedArray<'js, u8>> {
    let data = bytes_arg(&ctx, &data)?;
    let digest = match alg.as_str() {
        "SHA-1" => sha1::Sha1::digest(&data).to_vec(),
        "SHA-256" => sha2::Sha256::digest(&data).to_vec(),
        "SHA-384" => sha2::Sha384::digest(&data).to_vec(),
        "SHA-512" => sha2::Sha512::digest(&data).to_vec(),
        _ => {
            return Err(Exception::throw_type(
                &ctx,
                &format!("unsupported digest algorithm: {alg}"),
            ))
        }
    };
    TypedArray::new_copy(ctx, digest)
}

/// The most output one `zFeed` or `zEnd` call may produce. The codec writes into Rust memory that
/// QuickJS's heap cap does not see, and deflate expands about 1000:1, so the output is bounded here.
const ZLIB_CALL_OUTPUT_MAX: usize = 16 * 1024 * 1024;
/// The most output one decompressor may produce over its life. A compressor has no such limit: its
/// output is about as long as the input its caller already had.
const ZLIB_STREAM_OUTPUT_MAX: usize = 64 * 1024 * 1024;
/// The most streams one runtime may have open at once.
const ZLIB_LIVE_MAX: usize = 64;

/// The output of a codec: a buffer that refuses to grow past the per-call limit or, for a decoder,
/// past what the stream may still produce, so a decoder stops expanding instead of allocating.
struct BoundedSink {
    buf: Vec<u8>,
    left: Option<usize>,
}

impl BoundedSink {
    fn encoder() -> Self {
        Self {
            buf: Vec::new(),
            left: None,
        }
    }
    fn decoder() -> Self {
        Self {
            buf: Vec::new(),
            left: Some(ZLIB_STREAM_OUTPUT_MAX),
        }
    }
}

impl std::io::Write for BoundedSink {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        if self.buf.len() + data.len() > ZLIB_CALL_OUTPUT_MAX
            || self.left.is_some_and(|left| data.len() > left)
        {
            return Err(std::io::Error::other("output exceeds the size limit"));
        }
        self.buf.extend_from_slice(data);
        if let Some(left) = &mut self.left {
            *left -= data.len();
        }
        Ok(data.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// An incremental compressor or decompressor of one stream format.
trait Codec: Send {
    /// Feeds `input` and returns the output produced so far.
    fn feed(&mut self, input: &[u8]) -> std::io::Result<Vec<u8>>;
    /// Ends the stream and returns the remaining output; a truncated compressed input is an error.
    fn end(self: Box<Self>) -> std::io::Result<Vec<u8>>;
}

macro_rules! codec {
    ($($ty:ty),*) => {$(
        impl Codec for $ty {
            fn feed(&mut self, input: &[u8]) -> std::io::Result<Vec<u8>> {
                std::io::Write::write_all(self, input)?;
                Ok(std::mem::take(&mut self.get_mut().buf))
            }
            fn end(self: Box<Self>) -> std::io::Result<Vec<u8>> {
                Ok((*self).finish()?.buf)
            }
        }
    )*};
}
codec!(
    flate2::write::ZlibEncoder<BoundedSink>,
    flate2::write::DeflateEncoder<BoundedSink>,
    flate2::write::GzEncoder<BoundedSink>,
    flate2::write::ZlibDecoder<BoundedSink>,
    flate2::write::DeflateDecoder<BoundedSink>,
    flate2::write::GzDecoder<BoundedSink>
);

#[derive(Default)]
struct Codecs {
    next: u64,
    live: HashMap<u64, Box<dyn Codec>>,
}

/// `zNew(format, compress)` starts a stream and returns its id (`format` is a CompressionStream
/// format; an unknown one throws `TypeError`); `zFeed(id, chunk)` returns the output for `chunk`;
/// `zEnd(id)` returns the rest and releases the stream; `zFree(id)` releases it unfinished. A
/// corrupt, truncated, over-long or over-expanding input throws `TypeError`, which releases the
/// stream; at most `ZLIB_LIVE_MAX` streams are open at once.
fn install_zlib<'js>(ctx: &Ctx<'js>, n: &Object<'js>) -> rquickjs::Result<()> {
    use flate2::write::{
        DeflateDecoder, DeflateEncoder, GzDecoder, GzEncoder, ZlibDecoder, ZlibEncoder,
    };
    use flate2::Compression;
    let codecs = Arc::new(Mutex::new(Codecs::default()));
    let c = codecs.clone();
    n.set(
        "zNew",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'js>, format: String, compress: bool| -> rquickjs::Result<u64> {
                let codec: Box<dyn Codec> = match (format.as_str(), compress) {
                    ("deflate", true) => Box::new(ZlibEncoder::new(
                        BoundedSink::encoder(),
                        Compression::default(),
                    )),
                    ("deflate-raw", true) => Box::new(DeflateEncoder::new(
                        BoundedSink::encoder(),
                        Compression::default(),
                    )),
                    ("gzip", true) => Box::new(GzEncoder::new(
                        BoundedSink::encoder(),
                        Compression::default(),
                    )),
                    ("deflate", false) => Box::new(ZlibDecoder::new(BoundedSink::decoder())),
                    ("deflate-raw", false) => Box::new(DeflateDecoder::new(BoundedSink::decoder())),
                    ("gzip", false) => Box::new(GzDecoder::new(BoundedSink::decoder())),
                    _ => {
                        return Err(Exception::throw_type(
                            &ctx,
                            &format!("unsupported compression format: {format}"),
                        ))
                    }
                };
                let mut c = c.lock().unwrap();
                if c.live.len() >= ZLIB_LIVE_MAX {
                    return Err(Exception::throw_type(
                        &ctx,
                        "too many open compression streams",
                    ));
                }
                c.next += 1;
                let id = c.next;
                c.live.insert(id, codec);
                Ok(id)
            },
        )?,
    )?;
    let c = codecs.clone();
    n.set(
        "zFeed",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'js>,
                  id: u64,
                  chunk: TypedArray<'js, u8>|
                  -> rquickjs::Result<TypedArray<'js, u8>> {
                let chunk = bytes_arg(&ctx, &chunk)?;
                let mut c = c.lock().unwrap();
                let codec = c
                    .live
                    .get_mut(&id)
                    .ok_or_else(|| Exception::throw_type(&ctx, "unknown compression stream"))?;
                match codec.feed(&chunk) {
                    Ok(out) => TypedArray::new_copy(ctx, out),
                    Err(e) => {
                        c.live.remove(&id);
                        Err(Exception::throw_type(
                            &ctx,
                            &format!("compression stream: {e}"),
                        ))
                    }
                }
            },
        )?,
    )?;
    let c = codecs.clone();
    n.set(
        "zEnd",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'js>, id: u64| -> rquickjs::Result<TypedArray<'js, u8>> {
                let codec = c
                    .lock()
                    .unwrap()
                    .live
                    .remove(&id)
                    .ok_or_else(|| Exception::throw_type(&ctx, "unknown compression stream"))?;
                let out = codec.end().map_err(|e| {
                    Exception::throw_type(&ctx, &format!("compression stream: {e}"))
                })?;
                TypedArray::new_copy(ctx, out)
            },
        )?,
    )?;
    n.set(
        "zFree",
        Function::new(ctx.clone(), move |id: u64| {
            codecs.lock().unwrap().live.remove(&id);
        })?,
    )?;
    Ok(())
}

fn log_line(level: String, msg: String) {
    let level = match level.as_str() {
        "error" => log::Level::Error,
        "warn" => log::Level::Warn,
        "info" => log::Level::Info,
        "debug" => log::Level::Debug,
        _ => log::Level::Info,
    };
    log::log!(target: "pidroid::js", level, "{msg}");
}

fn install_utf8<'js>(ctx: &Ctx<'js>, n: &Object<'js>) -> rquickjs::Result<()> {
    n.set(
        "utf8Encode",
        Function::new(
            ctx.clone(),
            |ctx: Ctx<'js>, s: String| -> rquickjs::Result<TypedArray<'js, u8>> {
                TypedArray::new_copy(ctx, s.as_bytes())
            },
        )?,
    )?;
    let decoders = Arc::new(Mutex::new(Decoders::default()));
    let d = decoders.clone();
    n.set(
        "utf8DecoderNew",
        Function::new(ctx.clone(), move || {
            let mut d = d.lock().unwrap();
            d.next += 1;
            let id = d.next;
            d.pending.insert(id, Vec::new());
            id
        })?,
    )?;
    let d = decoders.clone();
    n.set(
        "utf8Decode",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'js>,
                  id: u64,
                  input: TypedArray<'js, u8>,
                  stream: bool,
                  fatal: bool|
                  -> rquickjs::Result<String> {
                let mut d = d.lock().unwrap();
                let pending = d
                    .pending
                    .get_mut(&id)
                    .ok_or_else(|| Exception::throw_type(&ctx, "unknown TextDecoder"))?;
                // SAFETY: the slice is copied before any JS runs again.
                let input = unsafe { input.as_bytes() }
                    .ok_or_else(|| Exception::throw_type(&ctx, "detached buffer"))?;
                let mut bytes = std::mem::take(pending);
                bytes.extend_from_slice(input);
                // A fatal decoder that meets invalid input drops what it held, so it starts clean.
                let (text, rest) = utf8_decode(&bytes, stream, fatal).ok_or_else(|| {
                    Exception::throw_type(&ctx, "The encoded data was not valid UTF-8")
                })?;
                *pending = rest;
                Ok(text)
            },
        )?,
    )?;
    let d = decoders;
    n.set(
        "utf8DecoderFree",
        Function::new(ctx.clone(), move |id: u64| {
            d.lock().unwrap().pending.remove(&id);
        })?,
    )?;
    Ok(())
}

/// Decodes `bytes` as UTF-8, replacing invalid sequences with U+FFFD. With `stream`, an
/// incomplete sequence at the end is returned as carry-over instead of being replaced. With
/// `fatal`, invalid input gives `None` instead of a replacement.
fn utf8_decode(bytes: &[u8], stream: bool, fatal: bool) -> Option<(String, Vec<u8>)> {
    let mut out = String::with_capacity(bytes.len());
    let mut rest = bytes;
    loop {
        match std::str::from_utf8(rest) {
            Ok(s) => {
                out.push_str(s);
                return Some((out, Vec::new()));
            }
            Err(e) => {
                let (valid, after) = rest.split_at(e.valid_up_to());
                // SAFETY: `from_utf8` validated this prefix.
                out.push_str(unsafe { std::str::from_utf8_unchecked(valid) });
                match e.error_len() {
                    Some(_) if fatal => return None,
                    Some(len) => {
                        out.push(char::REPLACEMENT_CHARACTER);
                        rest = &after[len..];
                    }
                    None if stream => return Some((out, after.to_vec())),
                    None if fatal => return None,
                    None => {
                        out.push(char::REPLACEMENT_CHARACTER);
                        return Some((out, Vec::new()));
                    }
                }
            }
        }
    }
}

fn install_timers<'js>(ctx: &Ctx<'js>, n: &Object<'js>) -> rquickjs::Result<()> {
    let timers = Arc::new(Mutex::new(Timers::default()));
    let t = timers.clone();
    n.set(
        "setTimer",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'js>, ms: f64| -> rquickjs::Result<Object<'js>> {
                let ms = if ms.is_finite() {
                    ms.clamp(0.0, TIMER_MAX_MS)
                } else {
                    0.0
                };
                let delay = Duration::from_secs_f64(ms / 1000.0).max(TIMER_MIN);
                let (tx, rx) = oneshot::channel();
                let id = {
                    let mut t = t.lock().unwrap();
                    t.next += 1;
                    let id = t.next;
                    t.cancel.insert(id, tx);
                    id
                };
                let hook = ctx.userdata::<ResumeHook>().map(|h| h.0.clone());
                let state = t.clone();
                let promise = Promise::wrap_future(&ctx, async move {
                    let fired = tokio::select! {
                        _ = tokio::time::sleep(delay) => true,
                        _ = rx => false,
                    };
                    state.lock().unwrap().cancel.remove(&id);
                    // Settling the promise hands control back to JS: a new slice starts. Past a
                    // CPU trip the timer settles as cancelled instead.
                    let resume = hook.is_none_or(|hook| hook());
                    fired && resume
                })?;
                let ret = Object::new(ctx.clone())?;
                ret.set("id", id)?;
                ret.set("promise", promise)?;
                Ok(ret)
            },
        )?,
    )?;
    let t = timers;
    n.set(
        "clearTimer",
        Function::new(ctx.clone(), move |id: u64| {
            // Dropping the sender cancels the timer; its promise resolves with `false`.
            t.lock().unwrap().cancel.remove(&id);
        })?,
    )?;
    Ok(())
}

fn install_url<'js>(ctx: &Ctx<'js>, n: &Object<'js>) -> rquickjs::Result<()> {
    n.set(
        "urlParse",
        Function::new(
            ctx.clone(),
            |ctx: Ctx<'js>,
             input: String,
             base: Opt<Option<String>>|
             -> rquickjs::Result<Object<'js>> {
                // `base` may be absent or `undefined`.
                let parsed = match base.0.flatten() {
                    Some(base) => Url::parse(&base).and_then(|b| b.join(&input)),
                    None => Url::parse(&input),
                };
                let url = parsed
                    .map_err(|e| Exception::throw_type(&ctx, &format!("Invalid URL: {e}")))?;
                url_parts(&ctx, &url)
            },
        )?,
    )?;
    n.set("urlSerialize", Function::new(ctx.clone(), url_serialize)?)?;
    // URLSearchParams: name/value pairs flattened, `[n0, v0, n1, v1, ...]`.
    n.set(
        "formParse",
        Function::new(ctx.clone(), |input: String| -> Vec<String> {
            form_urlencoded::parse(input.as_bytes())
                .flat_map(|(k, v)| [k.into_owned(), v.into_owned()])
                .collect()
        })?,
    )?;
    n.set(
        "formSerialize",
        Function::new(ctx.clone(), |flat: Vec<String>| -> String {
            form_urlencoded::Serializer::new(String::new())
                .extend_pairs(flat.chunks_exact(2).map(|p| (&p[0], &p[1])))
                .finish()
        })?,
    )?;
    Ok(())
}

fn url_parts<'js>(ctx: &Ctx<'js>, url: &Url) -> rquickjs::Result<Object<'js>> {
    let o = Object::new(ctx.clone())?;
    o.set("href", quirks::href(url))?;
    o.set("origin", quirks::origin(url))?;
    o.set("protocol", quirks::protocol(url))?;
    o.set("username", quirks::username(url))?;
    o.set("password", quirks::password(url))?;
    o.set("host", quirks::host(url))?;
    o.set("hostname", quirks::hostname(url))?;
    o.set("port", quirks::port(url))?;
    o.set("pathname", quirks::pathname(url))?;
    o.set("search", quirks::search(url))?;
    o.set("hash", quirks::hash(url))?;
    Ok(o)
}

/// Applies the WHATWG URL setters for every component present in `parts` (other than
/// `href`) to `parts.href` and returns the resulting href. Like the URL API, a setter given
/// an unusable value leaves its component unchanged.
fn url_serialize<'js>(ctx: Ctx<'js>, parts: Object<'js>) -> rquickjs::Result<String> {
    let href: String = parts.get("href")?;
    let mut url =
        Url::parse(&href).map_err(|e| Exception::throw_type(&ctx, &format!("Invalid URL: {e}")))?;
    let field = |name: &str| -> rquickjs::Result<Option<String>> { parts.get(name) };
    if let Some(v) = field("protocol")? {
        let _ = quirks::set_protocol(&mut url, &v);
    }
    if let Some(v) = field("username")? {
        let _ = quirks::set_username(&mut url, &v);
    }
    if let Some(v) = field("password")? {
        let _ = quirks::set_password(&mut url, &v);
    }
    if let Some(v) = field("host")? {
        let _ = quirks::set_host(&mut url, &v);
    }
    if let Some(v) = field("hostname")? {
        let _ = quirks::set_hostname(&mut url, &v);
    }
    if let Some(v) = field("port")? {
        let _ = quirks::set_port(&mut url, &v);
    }
    if let Some(v) = field("pathname")? {
        quirks::set_pathname(&mut url, &v);
    }
    if let Some(v) = field("search")? {
        quirks::set_search(&mut url, &v);
    }
    if let Some(v) = field("hash")? {
        quirks::set_hash(&mut url, &v);
    }
    Ok(quirks::href(&url).to_string())
}

#[cfg(test)]
mod tests {
    use super::utf8_decode;

    #[test]
    fn utf8_stream_carries_incomplete_tail() {
        let d = |b: &[u8], stream| utf8_decode(b, stream, false);
        assert_eq!(
            d(&[b'a', 0xF0, 0x9F], true),
            Some(("a".into(), vec![0xF0, 0x9F]))
        );
        assert_eq!(
            d(&[0xF0, 0x9F, 0x99, 0x82], true),
            Some(("🙂".into(), vec![]))
        );
        assert_eq!(d(&[0xF0, 0x9F], false), Some(("\u{FFFD}".into(), vec![])));
        assert_eq!(
            d(&[b'a', 0xFF, b'b'], true),
            Some(("a\u{FFFD}b".into(), vec![]))
        );
    }

    #[test]
    fn utf8_fatal_refuses_invalid_input() {
        let d = |b: &[u8], stream| utf8_decode(b, stream, true);
        assert_eq!(d(&[b'a', 0xFF, b'b'], false), None);
        assert_eq!(d(&[b'a', 0xFF, b'b'], true), None);
        // An incomplete tail is invalid at the end of input and carried over mid-stream.
        assert_eq!(d(&[0xF0, 0x9F], false), None);
        assert_eq!(
            d(&[0xF0, 0x9F], true),
            Some((String::new(), vec![0xF0, 0x9F]))
        );
        assert_eq!(d(&[0xC0, 0x80], false), None);
        assert_eq!(d("é🙂".as_bytes(), false), Some(("é🙂".into(), vec![])));
    }
}
