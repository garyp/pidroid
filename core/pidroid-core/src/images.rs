//! `image_prepare`: the runtime's [`ImageProcessor`] (plan 1d Task 11, 1d-R25).
//!
//! Pi Durable fits every image the model sees through a one-method `ImageProcessor`
//! (`@earendil-works/pi-durable` 1.6.1 `dist/tools/image-processor.d.ts`): `fitImage` for the
//! user's attachments, `createReadTool({ images })` for `read`, and `createFitImagesExtension`
//! for every tool result (README "Tools"; `test/examples/47-fit-images.ts`). Upstream's
//! processor is Photon on WebAssembly, which QuickJS lacks, so ours is this host function. It
//! follows Photon's (`dist/images/index.js` `createPhotonImages`) steps:
//!
//! - the type is read from the bytes (the declared one is ignored);
//! - every image is decoded, also one returned as it is, so a damaged file is "cannot be
//!   prepared" rather than an image the provider rejects;
//! - an upright PNG, JPEG, GIF or WebP within the limits comes back as it is;
//! - otherwise it is scaled to the maximum width and height, turned upright by its EXIF
//!   orientation and encoded as PNG, then JPEG at qualities 80, 70, 55 and 40 (JPEG first for
//!   a JPEG source), then at 3/4 of the size at a time until the base64 fits `maxBytes`.
//!
//! The bytes are untrusted (shared in from other apps, or any file the agent reads), so the
//! decoding is bounded before it starts (plan 1d lessons of Tasks 7 and 8): at most
//! [`MAX_INPUT_BYTES`] of input, a header that declares at most [`MAX_PIXELS`] pixels and no side
//! over [`MAX_SIDE`], and the `image` crate's allocation limit ([`MAX_ALLOC`]). The decoders are
//! pure Rust (`png`, `zune-jpeg`, `gif`, `image-webp`, the crate's BMP), so a hostile file costs
//! bounded time and memory but cannot corrupt the process; that is why this runs in the app
//! process, on a blocking thread, one image at a time ([`PREPARE_SLOTS`]), and not in an isolated
//! one like the HTML converter (whose cost could not be bounded before converting).

use std::io::Cursor;
use std::sync::{Arc, LazyLock};

use base64::Engine as _;
use futures::FutureExt as _;
use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::PngEncoder;
use image::imageops::FilterType;
use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder, ImageEncoder, ImageFormat, ImageReader, Limits};
use serde_json::{json, Value};

use crate::runtime::{HostFn, HostTable, Message};

/// Largest input in bytes; larger is refused before anything is decoded (the runtime's
/// boundary carries at most 32 MiB per call anyway).
pub const MAX_INPUT_BYTES: usize = 64 << 20;
/// Most pixels an image's header may declare: 50 MP, a 50-megapixel phone photo.
pub const MAX_PIXELS: u64 = 50_000_000;
/// Longest side an image's header may declare.
pub const MAX_SIDE: u32 = 16_384;
/// The `image` crate's allocation limit while decoding (the decoded pixels count towards it).
pub const MAX_ALLOC: u64 = 256 << 20;
/// Images prepared at once: each holds up to [`MAX_ALLOC`] while it decodes.
const PREPARE_SLOTS: usize = 1;
/// JPEG qualities tried in order (Photon's).
const JPEG_QUALITIES: [u8; 4] = [80, 70, 55, 40];
/// Largest `maxWidth`/`maxHeight` the runtime may ask for.
const MAX_LIMIT_SIDE: u32 = MAX_SIDE;

/// What the model may take: `limits` of `ImageProcessor.prepare`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageLimits {
    pub max_width: u32,
    pub max_height: u32,
    /// Bytes of base64.
    pub max_bytes: usize,
}

/// A prepared image (`PreparedImage`): base64 `data` of `mime_type`, and what changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prepared {
    pub data: String,
    pub mime_type: &'static str,
    /// `(from, to)` sizes, upright, when the image was scaled.
    pub resized: Option<((u32, u32), (u32, u32))>,
    /// The source type, when it differs from `mime_type`.
    pub converted_from: Option<&'static str>,
}

/// Why an image was not prepared.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PrepareError {
    /// Over [`MAX_INPUT_BYTES`].
    #[error("LimitExceeded: an image of {0} bytes; at most {MAX_INPUT_BYTES} are prepared")]
    TooLarge(usize),
}

/// The type of an image from its first bytes, among the formats this decodes.
fn sniff(bytes: &[u8]) -> Option<ImageFormat> {
    match image::guess_format(bytes).ok()? {
        f @ (ImageFormat::Png
        | ImageFormat::Jpeg
        | ImageFormat::Gif
        | ImageFormat::WebP
        | ImageFormat::Bmp) => Some(f),
        _ => None,
    }
}

fn mime_of(f: ImageFormat) -> &'static str {
    match f {
        ImageFormat::Png => "image/png",
        ImageFormat::Jpeg => "image/jpeg",
        ImageFormat::Gif => "image/gif",
        ImageFormat::WebP => "image/webp",
        _ => "image/bmp",
    }
}

/// The base64 length of `n` bytes.
fn base64_len(n: usize) -> usize {
    n.div_ceil(3) * 4
}

/// Whether `o` swaps width and height.
fn transposes(o: Orientation) -> bool {
    matches!(
        o,
        Orientation::Rotate90
            | Orientation::Rotate270
            | Orientation::Rotate90FlipH
            | Orientation::Rotate270FlipH
    )
}

/// `bytes` prepared to fit `limits`, or `Ok(None)` when they cannot be decoded or made to fit.
/// Blocking: call it off the async runtime.
pub fn prepare(bytes: &[u8], limits: ImageLimits) -> Result<Option<Prepared>, PrepareError> {
    if bytes.len() > MAX_INPUT_BYTES {
        return Err(PrepareError::TooLarge(bytes.len()));
    }
    let Some(format) = sniff(bytes) else {
        return Ok(None);
    };
    Ok(decode_and_fit(bytes, format, limits))
}

fn decode_and_fit(bytes: &[u8], format: ImageFormat, limits: ImageLimits) -> Option<Prepared> {
    let mut decoder_limits = Limits::default();
    decoder_limits.max_image_width = Some(MAX_SIDE);
    decoder_limits.max_image_height = Some(MAX_SIDE);
    decoder_limits.max_alloc = Some(MAX_ALLOC);
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    reader.limits(decoder_limits.clone());
    // Reads the header only.
    let mut decoder = reader.into_decoder().ok()?;
    let (w, h) = decoder.dimensions();
    if w == 0 || h == 0 || u64::from(w) * u64::from(h) > MAX_PIXELS {
        return None;
    }
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut reserve = decoder_limits;
    reserve.reserve(decoder.total_bytes()).ok()?;
    // Decoded even when it is returned as it is: a damaged file is not an image.
    let image = DynamicImage::from_decoder(decoder).ok()?;
    let mime = mime_of(format);
    let inline = format != ImageFormat::Bmp;
    if inline
        && orientation == Orientation::NoTransforms
        && w <= limits.max_width
        && h <= limits.max_height
        && base64_len(bytes.len()) <= limits.max_bytes
    {
        return Some(Prepared {
            data: base64::engine::general_purpose::STANDARD.encode(bytes),
            mime_type: mime,
            resized: None,
            converted_from: None,
        });
    }
    let upright = if transposes(orientation) {
        (h, w)
    } else {
        (w, h)
    };
    let scale = (f64::from(limits.max_width) / f64::from(upright.0))
        .min(f64::from(limits.max_height) / f64::from(upright.1))
        .min(1.0);
    let mut target = (
        ((f64::from(upright.0) * scale).round() as u32).max(1),
        ((f64::from(upright.1) * scale).round() as u32).max(1),
    );
    let jpeg_first = format == ImageFormat::Jpeg;
    loop {
        // Scaled first, then turned: the copy a rotation makes is of the small image.
        let size = if transposes(orientation) {
            (target.1, target.0)
        } else {
            target
        };
        let mut scaled = if size == (w, h) {
            image.clone()
        } else {
            image.resize_exact(size.0, size.1, FilterType::Triangle)
        };
        scaled.apply_orientation(orientation);
        if let Some((data, out)) = encode_within(&scaled, limits.max_bytes, jpeg_first) {
            return Some(Prepared {
                data,
                mime_type: out,
                resized: (target != upright).then_some((upright, target)),
                converted_from: (out != mime).then_some(mime),
            });
        }
        if target == (1, 1) {
            return None;
        }
        target = ((target.0 * 3 / 4).max(1), (target.1 * 3 / 4).max(1));
    }
}

/// `image` in the first encoding whose base64 fits `max_bytes`: PNG, then JPEG at falling
/// qualities, or the JPEG qualities first when `jpeg_first`.
fn encode_within(
    image: &DynamicImage,
    max_bytes: usize,
    jpeg_first: bool,
) -> Option<(String, &'static str)> {
    let png = || -> Option<Vec<u8>> {
        let img = if image.color().has_alpha() {
            DynamicImage::ImageRgba8(image.to_rgba8())
        } else {
            DynamicImage::ImageRgb8(image.to_rgb8())
        };
        let mut out = Vec::new();
        PngEncoder::new(&mut out)
            .write_image(img.as_bytes(), img.width(), img.height(), img.color().into())
            .ok()?;
        Some(out)
    };
    let rgb = image.to_rgb8();
    let jpeg = |q: u8| -> Option<Vec<u8>> {
        let mut out = Vec::new();
        JpegEncoder::new_with_quality(&mut out, q)
            .write_image(
                rgb.as_raw(),
                rgb.width(),
                rgb.height(),
                image::ExtendedColorType::Rgb8,
            )
            .ok()?;
        Some(out)
    };
    let mut candidates: Vec<(&'static str, Option<u8>)> = Vec::with_capacity(5);
    if !jpeg_first {
        candidates.push(("image/png", None));
    }
    candidates.extend(JPEG_QUALITIES.iter().map(|q| ("image/jpeg", Some(*q))));
    if jpeg_first {
        candidates.push(("image/png", None));
    }
    for (mime, quality) in candidates {
        let encoded = match quality {
            None => png(),
            Some(q) => jpeg(q),
        };
        if let Some(bytes) = encoded {
            if base64_len(bytes.len()) <= max_bytes {
                return Some((base64::engine::general_purpose::STANDARD.encode(&bytes), mime));
            }
        }
    }
    None
}

/// Only one image is decoded at a time ([`PREPARE_SLOTS`]).
static SLOTS: LazyLock<Arc<tokio::sync::Semaphore>> =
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
        return Err("BadHandle: image_prepare takes {bytes, mimeType, limits} with one buffer".into());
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

/// The reply: `{data, mimeType, resized?: {from, to}, convertedFrom?}`, or `{}`.
fn reply(p: Option<Prepared>) -> Value {
    let Some(p) = p else {
        return json!({});
    };
    let mut v = json!({ "data": p.data, "mimeType": p.mime_type });
    if let Some(((fw, fh), (tw, th))) = p.resized {
        v["resized"] = json!({
            "from": {"width": fw, "height": fh},
            "to": {"width": tw, "height": th},
        });
    }
    if let Some(from) = p.converted_from {
        v["convertedFrom"] = json!(from);
    }
    v
}

/// The `image_prepare` host function (no capability: it reads and writes nothing).
pub fn host_fns() -> HostTable {
    let f: HostFn = Arc::new(move |m: Message| {
        async move {
            let (bytes, limits) = parse(m)?;
            if bytes.len() > MAX_INPUT_BYTES {
                return Err(PrepareError::TooLarge(bytes.len()).to_string());
            }
            let _slot = SLOTS
                .clone()
                .acquire_owned()
                .await
                .map_err(|e| format!("BadHandle: image_prepare: {e}"))?;
            let out = tokio::task::spawn_blocking(move || prepare(&bytes, limits))
                .await
                .map_err(|_| "BadHandle: image_prepare panicked".to_string())?
                .map_err(|e| e.to_string())?;
            Ok(Message::json(reply(out).to_string()))
        }
        .boxed()
    });
    HostTable::from([("image_prepare".to_string(), f)])
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{GenericImageView, Rgb, RgbImage, Rgba, RgbaImage};

    const LIMITS: ImageLimits = ImageLimits {
        max_width: 2000,
        max_height: 2000,
        max_bytes: 4_718_592,
    };

    fn png_of(img: &DynamicImage) -> Vec<u8> {
        let mut out = Vec::new();
        img.write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
            .unwrap();
        out
    }

    fn jpeg_of(img: &RgbImage) -> Vec<u8> {
        let mut out = Vec::new();
        JpegEncoder::new_with_quality(&mut out, 90)
            .write_image(
                img.as_raw(),
                img.width(),
                img.height(),
                image::ExtendedColorType::Rgb8,
            )
            .unwrap();
        out
    }

    /// `jpeg` with an EXIF APP1 segment (little-endian TIFF) carrying `orientation`, right after
    /// the SOI marker.
    fn with_exif_orientation(jpeg: &[u8], orientation: u16) -> Vec<u8> {
        let mut tiff = Vec::new();
        tiff.extend_from_slice(b"II*\0");
        tiff.extend_from_slice(&8u32.to_le_bytes()); // IFD0 offset
        tiff.extend_from_slice(&1u16.to_le_bytes()); // one entry
        tiff.extend_from_slice(&0x0112u16.to_le_bytes()); // Orientation
        tiff.extend_from_slice(&3u16.to_le_bytes()); // SHORT
        tiff.extend_from_slice(&1u32.to_le_bytes()); // count
        tiff.extend_from_slice(&orientation.to_le_bytes());
        tiff.extend_from_slice(&[0, 0]);
        tiff.extend_from_slice(&0u32.to_le_bytes()); // no next IFD
        let mut app1 = b"Exif\0\0".to_vec();
        app1.extend_from_slice(&tiff);
        let mut out = jpeg[..2].to_vec();
        out.extend_from_slice(&[0xFF, 0xE1]);
        out.extend_from_slice(&((app1.len() + 2) as u16).to_be_bytes());
        out.extend_from_slice(&app1);
        out.extend_from_slice(&jpeg[2..]);
        out
    }

    fn decoded(p: &Prepared) -> DynamicImage {
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(&p.data)
            .unwrap();
        image::load_from_memory(&bytes).unwrap()
    }

    /// A noisy image: hard to compress.
    fn noise(w: u32, h: u32) -> RgbImage {
        let mut s: u32 = 0x1234_5678;
        RgbImage::from_fn(w, h, |_, _| {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            Rgb([s as u8, (s >> 8) as u8, (s >> 16) as u8])
        })
    }

    #[test]
    fn exif_rotation_applied() {
        // 40 wide, 20 high, left half red: orientation 6 (rotate 90° clockwise) shows it 20
        // wide and 40 high with the red half on top.
        let img = RgbImage::from_fn(40, 20, |x, _| {
            if x < 20 {
                Rgb([255, 0, 0])
            } else {
                Rgb([0, 0, 255])
            }
        });
        let bytes = with_exif_orientation(&jpeg_of(&img), 6);
        let p = prepare(&bytes, LIMITS).unwrap().unwrap();
        assert_eq!(p.resized, None, "turning is not resizing");
        let out = decoded(&p).to_rgb8();
        assert_eq!(out.dimensions(), (20, 40));
        let top = out.get_pixel(10, 5);
        let bottom = out.get_pixel(10, 35);
        assert!(top[0] > 200 && top[2] < 60, "top {top:?}");
        assert!(bottom[2] > 200 && bottom[0] < 60, "bottom {bottom:?}");
        // Upright, small: the original bytes as they are.
        let plain = jpeg_of(&img);
        let p = prepare(&plain, LIMITS).unwrap().unwrap();
        assert_eq!(
            base64::engine::general_purpose::STANDARD
                .decode(&p.data)
                .unwrap(),
            plain
        );
    }

    #[test]
    fn type_from_bytes() {
        // The runtime may declare anything (a PNG named `.jpg`): the bytes decide.
        let png = png_of(&DynamicImage::ImageRgba8(RgbaImage::from_pixel(
            8,
            8,
            Rgba([1, 2, 3, 255]),
        )));
        let p = prepare(&png, LIMITS).unwrap().unwrap();
        assert_eq!(p.mime_type, "image/png");
        assert_eq!(p.converted_from, None);
        // BMP becomes PNG.
        let mut bmp = Vec::new();
        DynamicImage::ImageRgb8(RgbImage::from_pixel(8, 8, Rgb([9, 9, 9])))
            .write_to(&mut Cursor::new(&mut bmp), ImageFormat::Bmp)
            .unwrap();
        let p = prepare(&bmp, LIMITS).unwrap().unwrap();
        assert_eq!((p.mime_type, p.converted_from), ("image/png", Some("image/bmp")));
        // Not an image, a damaged one, and one whose header declares too many pixels.
        assert_eq!(prepare(b"%PDF-1.7 hello", LIMITS).unwrap(), None);
        assert_eq!(prepare(&png[..png.len() / 2], LIMITS).unwrap(), None);
        let mut huge = png.clone();
        huge[16..20].copy_from_slice(&16_000u32.to_be_bytes());
        huge[20..24].copy_from_slice(&16_000u32.to_be_bytes());
        assert_eq!(prepare(&huge, LIMITS).unwrap(), None);
        assert_eq!(
            prepare(&vec![0u8; MAX_INPUT_BYTES + 1], LIMITS),
            Err(PrepareError::TooLarge(MAX_INPUT_BYTES + 1))
        );
    }

    #[test]
    fn fits_max_bytes() {
        // 600x400 of noise: about 720 KB raw, so PNG cannot fit 100 KB of base64 and JPEG
        // qualities (then smaller sizes) are tried.
        let png = png_of(&DynamicImage::ImageRgb8(noise(600, 400)));
        let limits = ImageLimits {
            max_width: 2000,
            max_height: 2000,
            max_bytes: 100_000,
        };
        let p = prepare(&png, limits).unwrap().unwrap();
        assert!(p.data.len() <= 100_000, "{} bytes of base64", p.data.len());
        assert_eq!(p.mime_type, "image/jpeg");
        assert_eq!(p.converted_from, Some("image/png"));
        // Over the dimensions: scaled to fit, the size before and after reported.
        let big = jpeg_of(&RgbImage::from_pixel(4000, 3000, Rgb([100, 150, 200])));
        let p = prepare(&big, LIMITS).unwrap().unwrap();
        assert_eq!(p.resized, Some(((4000, 3000), (2000, 1500))));
        assert_eq!(p.mime_type, "image/jpeg");
        assert_eq!(decoded(&p).dimensions(), (2000, 1500));
    }
}
