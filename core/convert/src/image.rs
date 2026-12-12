//! Image prepare (plan 1d Tasks 11 and 11b): the work behind the runtime's `ImageProcessor`.
//!
//! Pi Durable fits every image the model sees through a one-method `ImageProcessor`
//! (`@earendil-works/pi-durable` 1.6.1 `dist/tools/image-processor.d.ts`). Upstream's processor
//! is Photon on WebAssembly, which QuickJS lacks, so ours is the `image` crate here, following
//! Photon's steps (`dist/images/index.js` `createPhotonImages`):
//!
//! - the type is read from the bytes (the declared one is ignored);
//! - every image is decoded, also one returned as it is, so a damaged file is "cannot be
//!   prepared" rather than an image the provider rejects;
//! - an upright PNG, JPEG, GIF or WebP within the limits comes back as it is, unless
//!   `reencode` asks for every image to be encoded again (a surface's image, Task 15: only
//!   bytes this converter wrote reach Flutter's decoder; an animation keeps its first frame);
//! - otherwise it is scaled to the maximum width and height, turned upright by its EXIF
//!   orientation and encoded as PNG, then JPEG at qualities 80, 70, 55 and 40 (JPEG first for
//!   a JPEG source), then at 3/4 of the size at a time until it fits `maxBytes` of base64.
//!
//! **Where it runs.** The bytes are untrusted (picked files, any file the agent reads), so this
//! runs only in the converter process (a desktop child, Android's isolated service), never in
//! pidroid-core (owner decision 2026-11-28). The decode is still bounded before it starts, to
//! keep the converter's own peak sane: a header that declares at most [`MAX_PIXELS`] pixels and
//! no side over [`MAX_SIDE`], and an estimate of the decoder's memory within
//! [`MAX_DECODE_BYTES`]. The estimate counts the decoded pixels and, for a progressive JPEG,
//! zune-jpeg's coefficient buffers: 2 bytes per sample of every component for the whole image
//! (zune-jpeg 0.5.15 `mcu_prog.rs`), which the `image` crate's `max_alloc` does not see.
//!
//! **Memory while scaling.** The full-size image is scaled once with `imageops::thumbnail`
//! (integer box averaging into the output buffer, no full-size float copy as `resize` makes),
//! then dropped; the 3/4 steps scale that small result again, and orientation is applied to the
//! small image.

use std::io::Cursor;
use std::time::Instant;

use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::PngEncoder;
use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder, ImageEncoder, ImageFormat, ImageReader, Limits};
pub use pidroid_convert_wire::{ImageLimits, ImageOutcome, ImageType, Prepared, Refusal};

/// Largest input in bytes the converter reads.
pub const MAX_INPUT_BYTES: usize = 64 << 20;
/// Most pixels an image's header may declare: 50 MP, a 50-megapixel phone photo.
pub const MAX_PIXELS: u64 = 50_000_000;
/// Longest side an image's header may declare.
pub const MAX_SIDE: u32 = 16_384;
/// The most memory a decode may need by the estimate above: a 50 MP baseline JPEG needs
/// 150 MB, a 50 MP progressive JPEG of three full-size components 450 MB.
pub const MAX_DECODE_BYTES: u64 = 480 << 20;
/// JPEG qualities tried in order (Photon's).
const JPEG_QUALITIES: [u8; 4] = [80, 70, 55, 40];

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

fn type_of(f: ImageFormat) -> ImageType {
    match f {
        ImageFormat::Png => ImageType::Png,
        ImageFormat::Jpeg => ImageType::Jpeg,
        ImageFormat::Gif => ImageType::Gif,
        ImageFormat::WebP => ImageType::Webp,
        _ => ImageType::Bmp,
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

/// A JPEG's frame header: `(progressive, components)`, from the first SOF marker.
fn jpeg_frame(bytes: &[u8]) -> Option<(bool, u8)> {
    let mut i = 2;
    while i + 4 <= bytes.len() {
        if bytes[i] != 0xFF {
            return None;
        }
        let marker = bytes[i + 1];
        if marker == 0xFF {
            i += 1;
            continue;
        }
        let len = usize::from(u16::from_be_bytes([bytes[i + 2], bytes[i + 3]]));
        // SOF0..SOF15 except DHT (C4), JPG (C8) and DAC (CC).
        if (0xC0..=0xCF).contains(&marker) && ![0xC4, 0xC8, 0xCC].contains(&marker) {
            let nf = *bytes.get(i + 9)?;
            return Some((matches!(marker, 0xC2 | 0xC6 | 0xCA | 0xCE), nf));
        }
        i += 2 + len;
    }
    None
}

/// The memory a decode needs by the module's estimate: `total` bytes of pixels, plus, for a
/// progressive JPEG (`frame`), 2 bytes per sample of every component, MCU padding included.
fn decode_cost(total: u64, (w, h): (u32, u32), frame: Option<(bool, u8)>) -> u64 {
    match frame {
        Some((true, components)) => {
            let padded = u64::from(w.div_ceil(16) * 16) * u64::from(h.div_ceil(16) * 16);
            total + 2 * padded * u64::from(components.max(1))
        }
        _ => total,
    }
}

/// `bytes` prepared to fit `limits`, giving up at `deadline` (between encodings; the caller's
/// process is killed if one step runs past it). With `reencode`, never returned as given.
pub fn prepare(
    bytes: &[u8],
    limits: ImageLimits,
    deadline: Instant,
    reencode: bool,
) -> ImageOutcome {
    if pidroid_convert_wire::heif_type(bytes).is_some() {
        // The `image` crate has no HEIF or AVIF decoder, and Android's platform decoder cannot
        // run in the isolated process (it needs the media codec services; task-11b-report.md).
        // On Android the app decodes them first with `MediaMetadataRetriever` (the parse and
        // decode run in the media service) and sends the pixels here as a JPEG; only the
        // desktop reaches this.
        return ImageOutcome::Refused(Refusal::Unsupported);
    }
    let Some(format) = sniff(bytes) else {
        return ImageOutcome::Refused(Refusal::Undecodable);
    };
    match decode_and_fit(bytes, format, limits, deadline, reencode) {
        Ok(p) => ImageOutcome::Prepared(p),
        Err(r) => ImageOutcome::Refused(r),
    }
}

fn decode_and_fit(
    bytes: &[u8],
    format: ImageFormat,
    limits: ImageLimits,
    deadline: Instant,
    reencode: bool,
) -> Result<Prepared, Refusal> {
    let mut decoder_limits = Limits::default();
    decoder_limits.max_image_width = Some(MAX_SIDE);
    decoder_limits.max_image_height = Some(MAX_SIDE);
    decoder_limits.max_alloc = Some(MAX_DECODE_BYTES);
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    reader.limits(decoder_limits);
    // Reads the header only.
    let mut decoder = reader.into_decoder().map_err(|e| match e {
        image::ImageError::Limits(_) => Refusal::TooLarge,
        _ => Refusal::Undecodable,
    })?;
    let (w, h) = decoder.dimensions();
    if w == 0 || h == 0 {
        return Err(Refusal::Undecodable);
    }
    let pixels = u64::from(w) * u64::from(h);
    if pixels > MAX_PIXELS {
        return Err(Refusal::TooLarge);
    }
    let frame = (format == ImageFormat::Jpeg)
        .then(|| jpeg_frame(bytes))
        .flatten();
    if decode_cost(decoder.total_bytes(), (w, h), frame) > MAX_DECODE_BYTES {
        return Err(Refusal::TooLarge);
    }
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    // Decoded even when it is returned as it is: a damaged file is not an image.
    let image = DynamicImage::from_decoder(decoder).map_err(|_| Refusal::Undecodable)?;
    let own = type_of(format);
    let converted_from = |out: ImageType| (out != own).then_some(own);
    let upright = if transposes(orientation) {
        (h, w)
    } else {
        (w, h)
    };
    let resized = |to: (u32, u32)| (to != upright).then_some((upright, to));
    if !reencode
        && format != ImageFormat::Bmp
        && orientation == Orientation::NoTransforms
        && w <= limits.max_width
        && h <= limits.max_height
        && base64_len(bytes.len()) <= limits.max_bytes
    {
        return Ok(Prepared {
            mime: own,
            converted_from: converted_from(own),
            resized: resized(upright),
            bytes: bytes.to_vec(),
        });
    }
    let scale = (f64::from(limits.max_width) / f64::from(upright.0))
        .min(f64::from(limits.max_height) / f64::from(upright.1))
        .min(1.0);
    let mut target = (
        ((f64::from(upright.0) * scale).round() as u32).max(1),
        ((f64::from(upright.1) * scale).round() as u32).max(1),
    );
    // Scaled once from the full-size image, which is then dropped; turned on the small one.
    let stored = |t: (u32, u32)| {
        if transposes(orientation) {
            (t.1, t.0)
        } else {
            t
        }
    };
    let mut small = {
        let s = stored(target);
        if s == (w, h) {
            image
        } else {
            image.thumbnail_exact(s.0, s.1)
        }
    };
    small.apply_orientation(orientation);
    let jpeg_first = format == ImageFormat::Jpeg;
    loop {
        if Instant::now() > deadline {
            return Err(Refusal::TooSlow);
        }
        if let Some((out, mime)) = encode_within(&small, limits.max_bytes, jpeg_first, deadline) {
            return Ok(Prepared {
                mime,
                converted_from: converted_from(mime),
                resized: resized(target),
                bytes: out,
            });
        }
        if target == (1, 1) {
            return Err(Refusal::Undecodable);
        }
        target = ((target.0 * 3 / 4).max(1), (target.1 * 3 / 4).max(1));
        small = small.thumbnail_exact(target.0, target.1);
    }
}

/// `image` in the first encoding whose base64 fits `max_bytes`: PNG, then JPEG at falling
/// qualities, or the JPEG qualities first when `jpeg_first`. `None` when none fits (or the
/// deadline passed).
fn encode_within(
    image: &DynamicImage,
    max_bytes: usize,
    jpeg_first: bool,
    deadline: Instant,
) -> Option<(Vec<u8>, ImageType)> {
    let png = || -> Option<Vec<u8>> {
        let img = if image.color().has_alpha() {
            DynamicImage::ImageRgba8(image.to_rgba8())
        } else {
            DynamicImage::ImageRgb8(image.to_rgb8())
        };
        let mut out = Vec::new();
        PngEncoder::new(&mut out)
            .write_image(
                img.as_bytes(),
                img.width(),
                img.height(),
                img.color().into(),
            )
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
    let mut candidates: Vec<(ImageType, Option<u8>)> = Vec::with_capacity(5);
    if !jpeg_first {
        candidates.push((ImageType::Png, None));
    }
    candidates.extend(JPEG_QUALITIES.iter().map(|q| (ImageType::Jpeg, Some(*q))));
    if jpeg_first {
        candidates.push((ImageType::Png, None));
    }
    for (mime, quality) in candidates {
        if Instant::now() > deadline {
            return None;
        }
        let encoded = match quality {
            None => png(),
            Some(q) => jpeg(q),
        };
        if let Some(bytes) = encoded {
            if base64_len(bytes.len()) <= max_bytes {
                return Some((bytes, mime));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{GenericImageView, Rgb, RgbImage, Rgba, RgbaImage};
    use std::time::Duration;

    const LIMITS: ImageLimits = ImageLimits {
        max_width: 2000,
        max_height: 2000,
        max_bytes: 4_718_592,
    };

    fn later() -> Instant {
        Instant::now() + Duration::from_secs(60)
    }

    fn prepared(o: ImageOutcome) -> Prepared {
        match o {
            ImageOutcome::Prepared(p) => p,
            ImageOutcome::Refused(r) => panic!("refused: {r:?}"),
        }
    }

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
        image::load_from_memory(&p.bytes).unwrap()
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
        let p = prepared(prepare(&bytes, LIMITS, later(), false));
        assert_eq!(p.resized, None, "turning is not resizing");
        let out = decoded(&p).to_rgb8();
        assert_eq!(out.dimensions(), (20, 40));
        let top = out.get_pixel(10, 5);
        let bottom = out.get_pixel(10, 35);
        assert!(top[0] > 200 && top[2] < 60, "top {top:?}");
        assert!(bottom[2] > 200 && bottom[0] < 60, "bottom {bottom:?}");
        // Upright, small: the original bytes as they are.
        let plain = jpeg_of(&img);
        assert_eq!(
            prepared(prepare(&plain, LIMITS, later(), false)).bytes,
            plain
        );
        // Re-encoded on request: never the given bytes, still the same picture.
        let again = prepared(prepare(&plain, LIMITS, later(), true));
        assert_ne!(again.bytes, plain);
        assert_eq!(decoded(&again).dimensions(), (40, 20));
    }

    #[test]
    fn type_from_bytes() {
        // The runtime may declare anything (a PNG named `.jpg`): the bytes decide.
        let png = png_of(&DynamicImage::ImageRgba8(RgbaImage::from_pixel(
            8,
            8,
            Rgba([1, 2, 3, 255]),
        )));
        let p = prepared(prepare(&png, LIMITS, later(), false));
        assert_eq!((p.mime, p.converted_from), (ImageType::Png, None));
        // BMP becomes PNG.
        let mut bmp = Vec::new();
        DynamicImage::ImageRgb8(RgbImage::from_pixel(8, 8, Rgb([9, 9, 9])))
            .write_to(&mut Cursor::new(&mut bmp), ImageFormat::Bmp)
            .unwrap();
        let p = prepared(prepare(&bmp, LIMITS, later(), false));
        assert_eq!(
            (p.mime, p.converted_from),
            (ImageType::Png, Some(ImageType::Bmp))
        );
        // Not an image, a damaged one, one whose header declares too many pixels, and HEIF.
        let refused = |b: &[u8]| match prepare(b, LIMITS, later(), false) {
            ImageOutcome::Refused(r) => r,
            o => panic!("prepared {o:?}"),
        };
        assert_eq!(refused(b"%PDF-1.7 hello"), Refusal::Undecodable);
        assert_eq!(refused(&png[..png.len() / 2]), Refusal::Undecodable);
        // A BMP header (no checksum) declaring 16000x16000, then 100000x10.
        let mut huge = bmp.clone();
        huge[18..22].copy_from_slice(&16_000i32.to_le_bytes());
        huge[22..26].copy_from_slice(&16_000i32.to_le_bytes());
        assert_eq!(refused(&huge), Refusal::TooLarge);
        huge[18..22].copy_from_slice(&100_000i32.to_le_bytes());
        huge[22..26].copy_from_slice(&10i32.to_le_bytes());
        // Refused from the header (the BMP decoder itself rejects the size).
        assert!(matches!(
            refused(&huge),
            Refusal::TooLarge | Refusal::Undecodable
        ));
        assert_eq!(refused(b"\0\0\0\x18ftypheic\0\0\0\0"), Refusal::Unsupported);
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
        let p = prepared(prepare(&png, limits, later(), false));
        assert!(
            base64_len(p.bytes.len()) <= 100_000,
            "{} bytes",
            p.bytes.len()
        );
        assert_eq!(
            (p.mime, p.converted_from),
            (ImageType::Jpeg, Some(ImageType::Png))
        );
        // Over the dimensions: scaled to fit, the size before and after reported.
        let big = jpeg_of(&RgbImage::from_pixel(4000, 3000, Rgb([100, 150, 200])));
        let p = prepared(prepare(&big, LIMITS, later(), false));
        assert_eq!(p.resized, Some(((4000, 3000), (2000, 1500))));
        assert_eq!(p.mime, ImageType::Jpeg);
        assert_eq!(decoded(&p).dimensions(), (2000, 1500));
        // A deadline already passed stops the size steps.
        let gone = Instant::now() - Duration::from_millis(1);
        assert_eq!(
            prepare(&png, limits, gone, false),
            ImageOutcome::Refused(Refusal::TooSlow)
        );
    }

    #[test]
    fn progressive_jpeg_cost_counted() {
        // A baseline JPEG frame header: not progressive, three components.
        let jpeg = jpeg_of(&RgbImage::from_pixel(16, 16, Rgb([1, 2, 3])));
        assert_eq!(jpeg_frame(&jpeg), Some((false, 3)));
        let mut prog = jpeg.clone();
        let sof = (2..prog.len() - 1)
            .find(|&i| prog[i] == 0xFF && prog[i + 1] == 0xC0)
            .unwrap();
        prog[sof + 1] = 0xC2;
        assert_eq!(jpeg_frame(&prog), Some((true, 3)));
        // 50 MP (8000x6250) RGB: 150 MB baseline; progressive with three components adds
        // 300 MB of coefficients (within the budget), with four (CMYK) 400 MB (over it).
        let px = 8000 * 6250 * 3;
        assert_eq!(decode_cost(px, (8000, 6250), Some((false, 3))), px);
        assert!(decode_cost(px, (8000, 6256), Some((true, 3))) <= MAX_DECODE_BYTES);
        assert!(decode_cost(px, (8000, 6250), Some((true, 4))) > MAX_DECODE_BYTES);
    }
}
