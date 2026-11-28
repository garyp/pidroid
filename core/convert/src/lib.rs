//! Untrusted content conversion (plan 1d Tasks 8b and 11b): HTML to text for `web_fetch`
//! ([`html`]) and image prepare for the model ([`image`]).
//!
//! **Where it runs.** Never inside the security boundary. html5ever and html2text have no
//! limits, and image decoders parse hostile bytes, so pidroid-core runs this code only in a
//! process it can kill: a child process on desktop (pidroid-core's `pidroid-convert` binary,
//! [`child_main`]) and Android's isolated `ConvertService`, which loads this crate's own
//! `libpidroid_convert.so` (never `libpidroid_core.so`). This crate must never depend on
//! pidroid-core; both sides share only `pidroid-convert-wire`.

use std::io::{Read, Write};
use std::process::ExitCode;
use std::time::{Duration, Instant};

pub mod html;
pub mod image;

pub use pidroid_convert_wire::{
    decode, encode, encode_image, ImageLimits, Op, Text, WireError, COMPLETE, CUT,
};

#[cfg(all(target_os = "android", feature = "jni"))]
mod android;

/// The most input `op` reads.
pub fn max_input(op: Op) -> usize {
    match op {
        Op::Html { .. } => html::MAX_INPUT_BYTES as usize,
        Op::Image { .. } => image::MAX_INPUT_BYTES,
    }
}

/// Runs `op` on `input`: its wire format, or the message of an error that is not a crash.
pub fn run(op: Op, input: &[u8]) -> Result<Vec<u8>, String> {
    match op {
        Op::Html { max_out } => html::convert(input, max_out)
            .map(|t| encode(&t))
            .map_err(|e| e.to_string()),
        Op::Image {
            limits,
            timeout_ms,
            reencode,
        } => {
            let deadline = Instant::now() + Duration::from_millis(timeout_ms);
            Ok(encode_image(&image::prepare(
                input, limits, deadline, reencode,
            )))
        }
    }
}

/// The child process's `main`: `pidroid-convert html <max_out>` or `pidroid-convert image
/// <max_width> <max_height> <max_bytes> <timeout_ms> <reencode 0|1>` reads its input from stdin (at most
/// [`max_input`]) and writes the wire format to stdout. Exits 0 on success, 2 on bad
/// arguments, 3 on an error (the message on stderr). The parent kills it at its deadline and
/// caps its memory; nothing here limits either.
pub fn child_main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = match args.first().map(String::as_str) {
        Some("html") => Op::HTML,
        Some("image") => Op::IMAGE,
        _ => 0,
    };
    let params: Option<Vec<i64>> = args.iter().skip(1).map(|a| a.parse().ok()).collect();
    let Some(op) = params.and_then(|p| Op::decode(code, &p)) else {
        eprintln!("usage: pidroid-convert html <max_out> | image <w> <h> <max_bytes> <timeout_ms> <reencode>");
        return ExitCode::from(2);
    };
    let mut input = Vec::new();
    if let Err(e) = std::io::stdin()
        .take(max_input(op) as u64)
        .read_to_end(&mut input)
    {
        eprintln!("reading input: {e}");
        return ExitCode::from(3);
    }
    let out = match run(op, &input) {
        Ok(out) => out,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(3);
        }
    };
    drop(input);
    let mut stdout = std::io::stdout().lock();
    if let Err(e) = stdout.write_all(&out).and_then(|_| stdout.flush()) {
        eprintln!("writing output: {e}");
        return ExitCode::from(3);
    }
    ExitCode::SUCCESS
}
