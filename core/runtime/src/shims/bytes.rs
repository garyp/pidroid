//! The natives behind `pidroid:bytes` (`runtime-js/src/pidroid/bytes.ts`): inflating a stream in pieces with the
//! input it used, hashing in pieces, and CRC-32. `__native.inflater(zlib, ext)` and `__native.hasher(algorithm)` make
//! the objects that hold the state, so it goes when they do; `__native.crc32` is a function.
//!
//! Input is read where it lies: no JS runs while a native does, so nothing can change or free it.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use flate2::{Decompress, FlushDecompress, Status};
use rquickjs::class::Trace;
use rquickjs::{Class, Ctx, Exception, Function, JsLifetime, Object, TypedArray, Value};
use sha2::Digest;

/// The most bytes one `push` makes. They are made in memory QuickJS's heap cap does not see.
const PUSH_OUTPUT_MAX: usize = 4 << 20;
/// Each open inflater holds about 44 KB outside the heap. An extension's share is counted under the name JavaScript
/// gives, so the runtime has a total of its own.
const OPEN_MAX_PER_EXT: usize = 64;
const OPEN_MAX: usize = 256;

/// How many inflaters are open, by extension.
#[derive(Default)]
struct Open {
    all: usize,
    by_ext: HashMap<String, usize>,
}

/// One open inflater's place in the count, given back when it is dropped.
struct Slot {
    open: Arc<Mutex<Open>>,
    ext: String,
}

impl Slot {
    fn take(open: &Arc<Mutex<Open>>, ext: String) -> Option<Self> {
        let mut o = open.lock().unwrap();
        let mine = o.by_ext.get(&ext).copied().unwrap_or(0);
        if o.all >= OPEN_MAX || mine >= OPEN_MAX_PER_EXT {
            return None;
        }
        o.all += 1;
        o.by_ext.insert(ext.clone(), mine + 1);
        drop(o);
        Some(Self {
            open: open.clone(),
            ext,
        })
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        let mut o = self.open.lock().unwrap();
        o.all -= 1;
        if let Some(n) = o.by_ext.get_mut(&self.ext) {
            *n -= 1;
            if *n == 0 {
                o.by_ext.remove(&self.ext);
            }
        }
    }
}

fn closed(ctx: &Ctx<'_>) -> rquickjs::Error {
    Exception::throw_type(ctx, "closed")
}

fn bad_range(ctx: &Ctx<'_>) -> rquickjs::Error {
    Exception::throw_range(ctx, "bad range")
}

/// `v` as a whole number from 0 to `most`.
fn whole(v: f64, most: usize) -> Option<usize> {
    #[allow(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss
    )]
    (v >= 0.0 && v <= most as f64 && v.fract() == 0.0).then_some(v as usize)
}

/// `[start, end)` of the bytes of `arr`.
fn range<'a>(
    ctx: &Ctx<'_>,
    arr: &'a TypedArray<'_, u8>,
    start: f64,
    end: f64,
) -> rquickjs::Result<&'a [u8]> {
    // SAFETY: no JS runs while the slice is in use (the module comment).
    let all = unsafe { arr.as_bytes() }
        .ok_or_else(|| Exception::throw_type(ctx, "the array's buffer is detached"))?;
    whole(end, all.len())
        .and_then(|end| Some(&all[whole(start, end)?..end]))
        .ok_or_else(|| bad_range(ctx))
}

struct Stream {
    z: Decompress,
    zlib: bool,
    done: bool,
    /// Why the stream is bad, once it is.
    bad: Option<String>,
    _slot: Slot,
}

/// Inflates one stream at a time. The state is `None` once closed.
#[derive(Trace, JsLifetime)]
#[rquickjs::class(rename = "NativeInflater")]
struct Inflater {
    #[qjs(skip_trace)]
    stream: Option<Stream>,
    #[qjs(skip_trace)]
    used: usize,
    #[qjs(skip_trace)]
    scratch: Arc<Mutex<Vec<u8>>>,
}

#[rquickjs::methods]
impl Inflater {
    #[qjs(get)]
    fn used(&self) -> f64 {
        self.used as f64
    }

    #[qjs(get)]
    fn done(&self) -> bool {
        self.stream.as_ref().is_some_and(|s| s.done)
    }

    fn push<'js>(
        &mut self,
        ctx: Ctx<'js>,
        input: TypedArray<'js, u8>,
        start: f64,
        end: f64,
        max: f64,
    ) -> rquickjs::Result<TypedArray<'js, u8>> {
        self.used = 0;
        let s = self.stream.as_mut().ok_or_else(|| closed(&ctx))?;
        let input = range(&ctx, &input, start, end)?;
        // A larger `max` counts as the limit.
        let max = if max > PUSH_OUTPUT_MAX as f64 {
            PUSH_OUTPUT_MAX
        } else {
            whole(max, PUSH_OUTPUT_MAX)
                .filter(|m| *m > 0)
                .ok_or_else(|| bad_range(&ctx))?
        };
        if let Some(why) = &s.bad {
            return Err(Exception::throw_type(&ctx, why));
        }
        if s.done {
            return TypedArray::new_copy(ctx, []);
        }
        let mut out = self.scratch.lock().unwrap();
        if out.len() < max {
            out.resize(max, 0);
        }
        let (mut used, mut made) = (0, 0);
        loop {
            let (in0, out0) = (s.z.total_in(), s.z.total_out());
            let status =
                s.z.decompress(&input[used..], &mut out[made..max], FlushDecompress::None);
            let (took, gave) = (
                (s.z.total_in() - in0) as usize,
                (s.z.total_out() - out0) as usize,
            );
            used += took;
            made += gave;
            match status {
                Err(e) => {
                    let why = format!("inflate: {e}");
                    s.bad = Some(why.clone());
                    return Err(Exception::throw_type(&ctx, &why));
                }
                Ok(Status::StreamEnd) => {
                    s.done = true;
                    break;
                }
                Ok(_) if made == max || (took == 0 && gave == 0) => break,
                Ok(_) => {}
            }
        }
        self.used = used;
        TypedArray::new_copy(ctx, &out[..made])
    }

    fn reset(&mut self, ctx: Ctx<'_>) -> rquickjs::Result<()> {
        let s = self.stream.as_mut().ok_or_else(|| closed(&ctx))?;
        s.z.reset(s.zlib);
        s.done = false;
        s.bad = None;
        self.used = 0;
        Ok(())
    }

    fn close(&mut self) {
        self.stream = None;
        self.used = 0;
    }
}

enum Hash {
    Sha1(sha1::Sha1),
    Sha256(sha2::Sha256),
}

/// A digest made in pieces. The state is `None` once finished.
#[derive(Trace, JsLifetime)]
#[rquickjs::class(rename = "NativeHasher")]
struct Hasher {
    #[qjs(skip_trace)]
    hash: Option<Hash>,
}

#[rquickjs::methods]
impl Hasher {
    /// Adds the bytes of a `Uint8Array`, or a string as UTF-8.
    fn update<'js>(&mut self, ctx: Ctx<'js>, data: Value<'js>) -> rquickjs::Result<()> {
        let h = self.hash.as_mut().ok_or_else(|| closed(&ctx))?;
        let mut add = |b: &[u8]| match h {
            Hash::Sha1(h) => h.update(b),
            Hash::Sha256(h) => h.update(b),
        };
        if let Some(s) = data.as_string() {
            add(s.to_string()?.as_bytes());
            return Ok(());
        }
        let arr: TypedArray<u8> = data.get()?;
        // SAFETY: no JS runs while the slice is in use (the module comment).
        add(unsafe { arr.as_bytes() }
            .ok_or_else(|| Exception::throw_type(&ctx, "the array's buffer is detached"))?);
        Ok(())
    }

    fn finish<'js>(&mut self, ctx: Ctx<'js>) -> rquickjs::Result<TypedArray<'js, u8>> {
        match self.hash.take().ok_or_else(|| closed(&ctx))? {
            Hash::Sha1(h) => TypedArray::new_copy(ctx, h.finalize()),
            Hash::Sha256(h) => TypedArray::new_copy(ctx, h.finalize()),
        }
    }
}

pub(super) fn install<'js>(ctx: &Ctx<'js>, n: &Object<'js>) -> rquickjs::Result<()> {
    let open = Arc::new(Mutex::new(Open::default()));
    let scratch = Arc::new(Mutex::new(Vec::new()));
    n.set(
        "inflater",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'js>,
                  zlib: bool,
                  ext: String|
                  -> rquickjs::Result<Class<'js, Inflater>> {
                let slot = Slot::take(&open, ext)
                    .ok_or_else(|| Exception::throw_range(&ctx, "too many open inflaters"))?;
                let stream = Stream {
                    z: Decompress::new(zlib),
                    zlib,
                    done: false,
                    bad: None,
                    _slot: slot,
                };
                Class::instance(
                    ctx,
                    Inflater {
                        stream: Some(stream),
                        used: 0,
                        scratch: scratch.clone(),
                    },
                )
            },
        )?,
    )?;
    n.set(
        "hasher",
        Function::new(
            ctx.clone(),
            |ctx: Ctx<'js>, algorithm: String| -> rquickjs::Result<Class<'js, Hasher>> {
                let hash = match algorithm.as_str() {
                    "SHA-1" => Hash::Sha1(sha1::Sha1::new()),
                    "SHA-256" => Hash::Sha256(sha2::Sha256::new()),
                    _ => {
                        return Err(Exception::throw_type(
                            &ctx,
                            &format!("unsupported digest algorithm: {algorithm}"),
                        ))
                    }
                };
                Class::instance(ctx, Hasher { hash: Some(hash) })
            },
        )?,
    )?;
    n.set(
        "crc32",
        Function::new(
            ctx.clone(),
            |ctx: Ctx<'js>,
             data: TypedArray<'js, u8>,
             start: f64,
             end: f64,
             seed: f64|
             -> rquickjs::Result<f64> {
                let data = range(&ctx, &data, start, end)?;
                let seed = whole(seed, u32::MAX as usize).ok_or_else(|| bad_range(&ctx))?;
                let mut h = crc32fast::Hasher::new_with_initial(seed as u32);
                h.update(data);
                Ok(f64::from(h.finalize()))
            },
        )?,
    )?;
    Ok(())
}
