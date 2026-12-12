//! `image_prepare` through the converter's child process (plan 1d Task 11b): hostile images
//! (a decompression bomb, a header claiming huge dimensions, a tiny progressive JPEG of 99 scans
//! claiming 50 MP) give a bounded answer within the deadline plus a second, and a converter that
//! runs past its deadline is killed. Nothing is decoded in this process.

use std::io::Cursor;
use std::time::{Duration, Instant};

use image::{DynamicImage, GrayImage, ImageFormat};
use pidroid_core::convert::{ChildRunner, ImageLimits};
use pidroid_core::images::{prepare, prepare_within, PREPARE_TIMEOUT};
use serde_json::Value;

const LIMITS: ImageLimits = ImageLimits {
    max_width: 2000,
    max_height: 2000,
    max_bytes: 4_718_592,
};

/// A progressive JPEG of 64x64 pixels with 99 scans (jpegtran `-scans`, successive
/// approximation), 3,428 bytes.
const PROGRESSIVE: &[u8] = include_bytes!("fixtures/progressive-99-scans.jpg");

fn runner() -> ChildRunner {
    ChildRunner::new(env!("CARGO_BIN_EXE_pidroid-convert"))
}

/// `PROGRESSIVE` with its frame header claiming `w`x`h`: the scans then cover a few blocks and
/// the decoder fills the rest, a 50 MP decode from 3 KB.
fn progressive_claiming(w: u16, h: u16) -> Vec<u8> {
    let mut b = PROGRESSIVE.to_vec();
    let sof = (0..b.len() - 1)
        .find(|&i| b[i] == 0xFF && b[i + 1] == 0xC2)
        .unwrap();
    b[sof + 5..sof + 7].copy_from_slice(&h.to_be_bytes());
    b[sof + 7..sof + 9].copy_from_slice(&w.to_be_bytes());
    b
}

/// A PNG whose IHDR claims `w`x`h` RGB, with a valid checksum, and one tiny IDAT.
fn png_claiming(w: u32, h: u32) -> Vec<u8> {
    fn chunk(out: &mut Vec<u8>, kind: &[u8], data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let mut crc = flate2::Crc::new();
        crc.update(kind);
        crc.update(data);
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        out.extend_from_slice(&crc.sum().to_be_bytes());
    }
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&w.to_be_bytes());
    ihdr.extend_from_slice(&h.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(
        &mut out,
        b"IDAT",
        &[0x78, 0x9c, 0x03, 0x00, 0x00, 0x00, 0x00, 0x01],
    );
    chunk(&mut out, b"IEND", &[]);
    out
}

/// A decompression bomb: 7000x7000 (49 MP) of zeros, about 250 KB of PNG, 49 MB decoded.
fn bomb() -> Vec<u8> {
    let mut out = Vec::new();
    DynamicImage::ImageLuma8(GrayImage::new(7000, 7000))
        .write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
        .unwrap();
    out
}

fn timed(bytes: &[u8]) -> (Value, Duration) {
    let started = Instant::now();
    let v = prepare(&runner(), bytes, LIMITS);
    (v, started.elapsed())
}

#[test]
fn hostile_images_bounded() {
    let bound = PREPARE_TIMEOUT + Duration::from_secs(1);
    // The bomb decodes within its budget and is fitted.
    let b = bomb();
    assert!(b.len() < 1_000_000, "{} bytes", b.len());
    let (v, t) = timed(&b);
    assert!(t < bound, "bomb took {t:?}");
    assert_eq!(v["mimeType"], "image/png", "{v}");
    assert_eq!(v["resized"]["to"]["width"], 2000, "{v}");
    // Huge dimensions: refused from the header.
    for (w, h) in [(100_000, 100_000), (16_000, 16_000)] {
        let (v, t) = timed(&png_claiming(w, h));
        assert!(t < Duration::from_secs(1), "{w}x{h} took {t:?}");
        assert_eq!(
            v["error"], "the image is too large to prepare",
            "{w}x{h}: {v}"
        );
    }
    // 50 MP progressive from 3 KB: bounded (decoded within the budget, or refused).
    let (v, t) = timed(&progressive_claiming(8000, 6250));
    assert!(t < bound, "progressive took {t:?}");
    assert!(v.get("data").is_some() || v.get("error").is_some(), "{v}");
    // HEIF is never decoded on the desktop (Android decodes it with the platform's media
    // service before the converter), and the message says so.
    let (v, _) = timed(b"\0\0\0\x18ftypheic\0\0\0\0mif1heic");
    assert_eq!(
        v["error"],
        "image/heic images can be converted only by PiDroid on Android, not on the desktop"
    );
}

/// A converter past its deadline is killed: the answer comes within the deadline plus a margin.
#[test]
fn deadline_kills_the_converter() {
    let started = Instant::now();
    let v = prepare_within(
        &runner(),
        &progressive_claiming(8000, 6250),
        LIMITS,
        Duration::from_millis(150),
    );
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "{:?}",
        started.elapsed()
    );
    assert!(
        v["error"] == "the image is too complex to prepare"
            || v["error"] == "the image took too long to prepare",
        "{v}"
    );
}

/// An address space too small for the decode crashes the child: the short error, not a panic.
#[test]
fn memory_cap_crashes_the_converter() {
    let v = prepare(&runner().with_memory(64 << 20), &bomb(), LIMITS);
    assert_eq!(v["error"], "the image is too complex to prepare", "{v}");
}

/// The converter missing: the image is left out with a short reason.
#[test]
fn missing_converter_fails() {
    let v = prepare(
        &ChildRunner::new("/nonexistent/pidroid-convert"),
        &bomb(),
        LIMITS,
    );
    assert_eq!(v["error"], "the image could not be prepared", "{v}");
}
