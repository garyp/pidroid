//! `image_prepare`: the runtime's [`ImageProcessor`] (plan 1d Tasks 11 and 11b, 1d-R25).
//!
//! Pi Durable fits every image the model sees through a one-method `ImageProcessor`
//! (`@earendil-works/pi-durable` 1.6.1 `dist/tools/image-processor.d.ts`): `fitImage` for the
//! user's attachments, `createReadTool({ images })` for `read`, and `createFitImagesExtension`
//! for every tool result (README "Tools"; `test/examples/47-fit-images.ts`). Upstream's
//! processor is Photon on WebAssembly, which QuickJS lacks, so ours is this host function.
//!
//! **Nothing is decoded here** (owner decision 2026-11-28, option A): the bytes are untrusted,
//! so this core only sniffs the first bytes and hands them to a [`Converter`]
//! ([`crate::convert`]): the `pidroid-convert` crate's `image::prepare` (the `image` crate's
//! decoders, then scale, orient and re-encode as Photon does) in a desktop child process or
//! Android's isolated `ConvertService`. HEIF (HEIC) and AVIF, which the `image` crate cannot
//! decode, are decoded on Android by the platform's media service (`MediaMetadataRetriever`,
//! owner decision 2026-11-28; Kotlin `convert.PlatformImages`), and the pixels go through the
//! same converter; the reply says `convertedFrom: image/heic|avif`. The desktop refuses them
//! (no platform decoder there). The converter is killed after
//! [`PREPARE_TIMEOUT`]; a timeout, a crash or a refusal reaches the model as a short reason in
//! upstream's omission note.
//!
//! Host function:
//!
//! | Function | Arguments | Result |
//! |---|---|---|
//! | `image_prepare` | `{bytes: {$buf}, mimeType, limits: {maxWidth, maxHeight, maxBytes}}` | `{data, mimeType, resized?, convertedFrom?}`, `{}` (cannot be decoded) or `{error}` |

use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use base64::Engine as _;
use futures::FutureExt as _;
use pidroid_convert_wire::{
    decode_image, heif_type, image_read_limit, ImageLimits, ImageOutcome, Op, Refusal,
};
use serde_json::{json, Value};

use crate::convert::{ConvertError, Converter};
use crate::runtime::{HostFn, HostTable, Message};

/// Largest input in bytes (the converter's `MAX_INPUT_BYTES`); larger is refused unread. The
/// runtime's boundary carries at most 32 MiB per call anyway.
pub const MAX_INPUT_BYTES: usize = 64 << 20;
/// How long one image may take, start (or service bind) and transfer included; the converter
/// stops its size steps there and is killed at it. Measured (task-11b-report.md, release
/// converter): a real 50 MP baseline JPEG (16.5 MB) takes 0.8 s on the desktop and 0.8 s cold on
/// the run.cloud emulator; the slowest image measured, a 50 MP progressive JPEG of 99 scans
/// (16.1 MB), 2.7 s and 2.2 s. 10 s leaves more than 4x over the emulator's worst case for
/// slower phones, while a hostile image costs at most 10 s of one core.
pub const PREPARE_TIMEOUT: Duration = Duration::from_secs(10);
/// Images prepared at once: each may hold the converter's decode budget (480 MiB).
const PREPARE_SLOTS: usize = 1;
/// Largest `maxWidth`/`maxHeight` the runtime may ask for (the converter's `MAX_SIDE`).
const MAX_LIMIT_SIDE: u32 = 16_384;

/// The reason given to the model (after upstream's "cannot be prepared for the model and was
/// left out: ") for an image the converter refused or could not finish.
fn reason(r: Refusal, mime: &str) -> Option<String> {
    match r {
        Refusal::Undecodable => None,
        Refusal::TooLarge => Some("the image is too large to prepare".into()),
        Refusal::Unsupported => Some(if cfg!(target_os = "android") {
            format!("{mime} images cannot be converted on this device")
        } else {
            format!("{mime} images can be converted only by PiDroid on Android, not on the desktop")
        }),
        Refusal::TooSlow => Some("the image took too long to prepare".into()),
    }
}

/// Only one image is prepared at a time ([`PREPARE_SLOTS`]), for the model or a surface
/// ([`crate::media`]).
pub(crate) static SLOTS: LazyLock<Arc<tokio::sync::Semaphore>> =
    LazyLock::new(|| Arc::new(tokio::sync::Semaphore::new(PREPARE_SLOTS)));

fn limit(v: &Value, key: &str, max: u64) -> Result<u64, String> {
    match v[key].as_u64() {
        Some(n) if (1..=max).contains(&n) => Ok(n),
        _ => Err(format!(
            "BadHandle: image_prepare limits.{key} must be an integer from 1 to {max}"
        )),
    }
}

/// Arguments of `image_prepare`: `{bytes: {"$buf": 0}, mimeType, limits: {maxWidth, maxHeight,
/// maxBytes}}` with one buffer. `mimeType` is accepted and ignored: the type is read from the
/// bytes.
fn parse(m: Message) -> Result<(Vec<u8>, ImageLimits), String> {
    let args: Value = serde_json::from_str(&m.json)
        .map_err(|e| format!("BadHandle: bad image_prepare arguments: {e}"))?;
    if args["bytes"]["$buf"].as_u64() != Some(0) || m.bufs.len() != 1 {
        return Err(
            "BadHandle: image_prepare takes {bytes, mimeType, limits} with one buffer".into(),
        );
    }
    let l = &args["limits"];
    let limits = ImageLimits {
        max_width: limit(l, "maxWidth", u64::from(MAX_LIMIT_SIDE))? as u32,
        max_height: limit(l, "maxHeight", u64::from(MAX_LIMIT_SIDE))? as u32,
        max_bytes: limit(l, "maxBytes", MAX_INPUT_BYTES as u64)? as usize,
    };
    let mut bufs = m.bufs;
    Ok((bufs.swap_remove(0), limits))
}

/// Prepares `bytes` through `converter` within [`PREPARE_TIMEOUT`]: the reply for the runtime.
pub fn prepare(converter: &dyn Converter, bytes: &[u8], limits: ImageLimits) -> Value {
    prepare_within(converter, bytes, limits, PREPARE_TIMEOUT)
}

/// [`prepare`] within `timeout`.
pub fn prepare_within(
    converter: &dyn Converter,
    bytes: &[u8],
    limits: ImageLimits,
    timeout: Duration,
) -> Value {
    if bytes.len() > MAX_INPUT_BYTES {
        return json!({ "error": format!("the image is over {} MiB", MAX_INPUT_BYTES >> 20) });
    }
    // Sniffed for the message and `convertedFrom` only; the converter reads the type itself. On
    // Android a HEIF/AVIF reaches the converter as the platform's decoded pixels (a JPEG).
    let heif = heif_type(bytes);
    let mime = heif.map_or("this", |t| t.mime());
    let op = Op::Image {
        limits,
        timeout_ms: timeout.as_millis() as u64,
        reencode: false,
    };
    let started = Instant::now();
    let res = converter
        .run(op, bytes, image_read_limit(limits.max_bytes), timeout)
        .and_then(|out| {
            decode_image(out, limits.max_bytes / 4 * 3 + 3).map_err(|e| match e {
                pidroid_convert_wire::WireError::Incomplete => ConvertError::Crashed(e.to_string()),
                pidroid_convert_wire::WireError::Invalid(_)
                | pidroid_convert_wire::WireError::NotRun(_) => ConvertError::Failed(e.to_string()),
            })
        });
    let outcome = match res {
        Ok(o) => o,
        Err(e) => {
            log::warn!(
                target: "pidroid::images",
                "preparing {} bytes {e} after {} ms",
                bytes.len(),
                started.elapsed().as_millis()
            );
            let msg = match e {
                ConvertError::Timeout | ConvertError::Crashed(_) | ConvertError::Panicked(_) => {
                    "the image is too complex to prepare"
                }
                ConvertError::Failed(_) => "the image could not be prepared",
                ConvertError::Busy => crate::convert::BUSY,
            };
            return json!({ "error": msg });
        }
    };
    let p = match outcome {
        ImageOutcome::Prepared(p) => p,
        ImageOutcome::Refused(r) => {
            return match reason(r, mime) {
                Some(msg) => json!({ "error": msg }),
                None => json!({}),
            };
        }
    };
    let mut v = json!({
        "data": base64::engine::general_purpose::STANDARD.encode(&p.bytes),
        "mimeType": p.mime.mime(),
    });
    if let Some(((fw, fh), (tw, th))) = p.resized {
        v["resized"] = json!({
            "from": {"width": fw, "height": fh},
            "to": {"width": tw, "height": th},
        });
    }
    if let Some(from) = heif.or(p.converted_from) {
        v["convertedFrom"] = json!(from.mime());
    }
    v
}

/// The `image_prepare` host function over `converter` (no capability: it reads and writes
/// nothing).
pub fn host_fns(converter: Arc<dyn Converter>, timeout: Duration) -> HostTable {
    let f: HostFn = Arc::new(move |m: Message| {
        let converter = converter.clone();
        async move {
            let (bytes, limits) = parse(m)?;
            let _slot = SLOTS
                .clone()
                .acquire_owned()
                .await
                .map_err(|e| format!("BadHandle: image_prepare: {e}"))?;
            let reply = tokio::task::spawn_blocking(move || {
                prepare_within(converter.as_ref(), &bytes, limits, timeout)
            })
            .await
            .map_err(|_| "BadHandle: image_prepare panicked".to_string())?;
            Ok(Message::json(reply.to_string()))
        }
        .boxed()
    });
    HostTable::from([("image_prepare".to_string(), f)])
}
